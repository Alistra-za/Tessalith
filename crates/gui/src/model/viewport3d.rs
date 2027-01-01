//! The 3D viewport of the Meshes view (plan B Task B8): the selected NIF drawn with the Community Shaders
//! `Lighting.hlsl` bundled in the exe, under CS's default settings, by `render3d` (D3D11; Note GT). Nothing is
//! located: the user's CS is never read.
//!
//! The `Renderer` lives on one long-lived worker thread (D3D11's immediate context is single-threaded); this model
//! sends it commands and drains its replies (`WorkerMsg::Viewport3d`) on the UI thread. The model holds pixels,
//! never egui textures: `ui::viewport3d` uploads a frame when its id changes.
use crate::worker::{spawn_guarded, WorkerMsg};
use nif::material::{MaterialState, SkinPreview};
use render3d::builtin::Builtin;
use render3d::device::Gpu;
use render3d::scene::{Background, Camera, PointLight, Scene, AUTO_DISTANCE, AUTO_PITCH, AUTO_YAW};
#[cfg(feature = "test-hooks")]
use render3d::FrameTiming;
use render3d::{
    Availability, CompileDone, CompilePool, DebugOutput, EditKind, LoadReport, ParsedNif, Place,
    ProjectedLayer, Renderer, ShapeId, ShapeInfo, ShapeStatus, Variant,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The CS-features toggle (on by default). Off compiles without CS feature defines (P0: no `ENABLE_LL`).
pub const FEATURES_LABEL: &str = "Community Shaders features";
/// The View menu's deferred toggle (v2 D8, on by default): opaque shapes through CS's deferred pass.
pub const DEFERRED_LABEL: &str = "Accurate (deferred)";

/// `DynamicCubemaps` → `Dynamic Cubemaps`, `LODBlending` → `LOD Blending` (CS feature short names as CS's menu
/// spells them).
fn spaced(name: &str) -> String {
    let c: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &ch) in c.iter().enumerate() {
        let after_lower = i > 0 && c[i - 1].is_lowercase();
        let acronym_end =
            i > 0 && c[i - 1].is_uppercase() && c.get(i + 1).is_some_and(|n| n.is_lowercase());
        if ch.is_uppercase() && (after_lower || acronym_end) {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// The panel's off-in-preview line: the bundled CS's visual features this preview does not compile
/// (`Renderer::off_in_preview`); `None` when nothing is off (D-P31).
pub fn off_line(off: &[String]) -> Option<String> {
    if off.is_empty() {
        return None;
    }
    let names: Vec<String> = off.iter().map(|n| spaced(n)).collect();
    Some(format!("Off in this preview: {}", names.join(", ")))
}
/// Accessible name of the drawn frame.
pub const FRAME_LABEL: &str = "3D preview";

#[derive(Debug, Clone, PartialEq)]
pub enum V3State {
    Ready,
    Rendering,
    Error(String),
}

/// Where a file's bytes are: a loose file, an entry of a BSA, or bytes made in memory (a set-preview encode).
#[derive(Clone)]
pub enum FileSource {
    Loose(PathBuf),
    /// The worker's exact bytes or read error. The renderer must not reopen a different version (Note TZ).
    Profile(Arc<Result<Vec<u8>, String>>),
    Bsa {
        archive: PathBuf,
        norm: String,
    },
    /// Equal by `id` only: every new encode gets a new id, and comparing DDS blobs on each `set_content` would be
    /// costly (02 §2.2).
    Memory {
        id: u64,
        bytes: Arc<Vec<u8>>,
    },
    /// A guess (a skin RFAOS candidate): a read that fails is no error, the texture is just absent.
    Optional(Box<FileSource>),
}

impl PartialEq for FileSource {
    fn eq(&self, o: &FileSource) -> bool {
        match (self, o) {
            (FileSource::Loose(a), FileSource::Loose(b)) => a == b,
            (FileSource::Profile(a), FileSource::Profile(b)) => Arc::ptr_eq(a, b),
            (
                FileSource::Bsa {
                    archive: a,
                    norm: n,
                },
                FileSource::Bsa {
                    archive: b,
                    norm: m,
                },
            ) => a == b && n == m,
            (FileSource::Memory { id: a, .. }, FileSource::Memory { id: b, .. }) => a == b,
            (FileSource::Optional(a), FileSource::Optional(b)) => a == b,
            _ => false,
        }
    }
}

impl std::fmt::Debug for FileSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FileSource::Profile(r) => f
                .debug_tuple("Profile")
                .field(&r.as_ref().as_ref().map(Vec::len))
                .finish(),
            FileSource::Loose(p) => f.debug_tuple("Loose").field(p).finish(),
            FileSource::Bsa { archive, norm } => f
                .debug_struct("Bsa")
                .field("archive", archive)
                .field("norm", norm)
                .finish(),
            FileSource::Memory { id, bytes } => f
                .debug_struct("Memory")
                .field("id", id)
                .field("len", &bytes.len())
                .finish(),
            FileSource::Optional(s) => f.debug_tuple("Optional").field(s).finish(),
        }
    }
}

impl FileSource {
    /// From a store location: (origin kind, origin root) and the canonical path.
    pub fn from_store(kind: i32, root: &str, norm: &str) -> FileSource {
        if kind == modscan::store::KIND_BSA {
            FileSource::Bsa {
                archive: root.into(),
                norm: norm.into(),
            }
        } else {
            FileSource::Loose(Path::new(root).join(norm.replace('/', "\\")))
        }
    }
}

/// What to draw: a NIF copy and the game's copy of each texture it names (canonical `textures/…` paths).
#[derive(Debug, Clone, PartialEq)]
pub struct MeshSpec {
    /// The NIF copy id (anything unique per mesh).
    pub key: i64,
    pub nif: FileSource,
    pub textures: HashMap<String, FileSource>,
    /// BSVER 83: the panel shows the LE text and nothing is loaded or rendered (00 §6.5).
    pub le_mesh: bool,
    /// A head part (Note BA: facegendata or an HDPT model): every shape is CS "head" ([`ParsedNif::head_part`]).
    pub head_part: bool,
    /// Note GO: the shape card's texture set pick, preview only: the TXST's 9 slot paths ("" = empty) in place of
    /// the shape's own. `textures` holds where each one is read.
    pub txst: BTreeMap<ShapeId, Vec<String>>,
}

impl MeshSpec {
    /// The mesh in `nif`, this one's bytes, as the view shows it.
    pub fn parse(&self, nif: &[u8]) -> ParsedNif {
        let mut p = render3d::parse(nif);
        p.head_part = self.head_part;
        for s in &mut p.shapes {
            if let Some(t) = self.txst.get(&s.id) {
                // shortcut: only the slots change, not the TXST's DNAM flags or decal data; apply those if a
                // preview mismatch is traced to them.
                s.material.slots = t.iter().map(|t| nif::path::canon_texture_str(t)).collect();
            }
        }
        p
    }
}

/// One shape's Advanced Skin card picks (Note GN): the renderer's preview and where each picked key is read (added
/// to the content's texture map when the preview is applied).
#[derive(Debug, Clone, PartialEq)]
pub struct SkinEntry {
    pub preview: SkinPreview,
    pub sources: Vec<(String, FileSource)>,
}

/// Every shape's skin card picks, by shape (= NIF block).
pub type SkinPreviews = BTreeMap<ShapeId, SkinEntry>;

/// What the panel draws: a NIF read through a [`MeshSpec`] (the Meshes view), a parsed NIF whose shape materials
/// the caller set (the set preview's simulated PGPatcher patch, P1-A), or a built-in shape.
#[derive(Debug, Clone)]
pub enum Content {
    Mesh(Arc<MeshSpec>),
    Parsed {
        /// Unique per (mesh, materials, textures): a new key is a new load.
        key: u64,
        nif: Arc<ParsedNif>,
        textures: Arc<HashMap<String, FileSource>>,
    },
    Builtin {
        key: u64,
        shape: Builtin,
        material: MaterialState,
        textures: Arc<HashMap<String, FileSource>>,
    },
}

impl PartialEq for Content {
    fn eq(&self, o: &Content) -> bool {
        match (self, o) {
            (Content::Mesh(a), Content::Mesh(b)) => a == b,
            (
                Content::Parsed {
                    key: a,
                    nif: n,
                    textures: t,
                },
                Content::Parsed {
                    key: b,
                    nif: m,
                    textures: u,
                },
            ) => a == b && Arc::ptr_eq(n, m) && t == u,
            (
                Content::Builtin {
                    key: a,
                    shape: s,
                    material: x,
                    textures: t,
                },
                Content::Builtin {
                    key: b,
                    shape: r,
                    material: y,
                    textures: u,
                },
            ) => a == b && s == r && x == y && t == u,
            _ => false,
        }
    }
}

impl Content {
    /// BSVER 83: the panel shows the LE text and nothing is loaded (00 §6.5).
    pub fn le_mesh(&self) -> bool {
        match self {
            Content::Mesh(m) => m.le_mesh,
            Content::Parsed { nif, .. } => nif.le_mesh,
            Content::Builtin { .. } => false,
        }
    }

    fn add_profiles(&mut self, files: &SkinFiles) {
        if files.is_empty() {
            return;
        }
        let textures = match self {
            Content::Mesh(spec) => &mut Arc::make_mut(spec).textures,
            Content::Parsed { textures, .. } | Content::Builtin { textures, .. } => {
                Arc::make_mut(textures)
            }
        };
        for (path, source) in files {
            if !textures.contains_key(path) {
                textures.insert(path.clone(), source.clone());
            }
        }
    }

    fn replace_profiles(&mut self, base: Content, files: &SkinFiles) {
        // The old profile and the textures it named may have disappeared (Note TZ).
        *self = base;
        self.add_profiles(files);
    }

    fn load_cmd(&self, id: u64, files: &SkinFiles) -> V3Cmd {
        let mut content = self.clone();
        content.add_profiles(files);
        match content {
            Content::Mesh(spec) => V3Cmd::Load { id, spec },
            Content::Parsed { nif, textures, .. } => V3Cmd::LoadParsed { id, nif, textures },
            Content::Builtin {
                shape,
                material,
                textures,
                ..
            } => V3Cmd::LoadBuiltin {
                id,
                shape,
                material,
                textures,
            },
        }
    }

    fn textures(&self) -> &HashMap<String, FileSource> {
        match self {
            Content::Mesh(s) => &s.textures,
            Content::Parsed { textures, .. } | Content::Builtin { textures, .. } => textures,
        }
    }
}

/// A rendered frame: RGBA8, sRGB-encoded for display when Linear Lighting is on.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// The render request it answers; the UI uploads again when it changes.
    pub id: u64,
}

/// Orbit camera relative to the model's bounds; the default is `Camera::Auto` (in front, a little above).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
    /// Distance in multiples of the auto distance.
    pub zoom: f32,
    /// Pan: the target's offset from the bounds centre, in bounding radii (world axes).
    pub pan: [f32; 3],
}

impl Default for Orbit {
    fn default() -> Orbit {
        Orbit {
            yaw: AUTO_YAW,
            pitch: AUTO_PITCH,
            zoom: 1.0,
            pan: [0.0; 3],
        }
    }
}

/// Pan per point of drag, in camera distances: about a pixel at the model in a 500 px tall frame.
const PAN_SPEED: f32 = 0.002;
/// Sun turn per point of Shift+right drag, in radians.
const SUN_SPEED: f32 = 0.01;

impl Orbit {
    pub fn camera(&self, bounds: Option<([f32; 3], f32)>) -> Camera {
        match bounds {
            None => Camera::Auto,
            Some((c, r)) => Camera::Orbit {
                target: [0, 1, 2].map(|i| c[i] + self.pan[i] * r.max(1e-3)),
                yaw: self.yaw,
                pitch: self.pitch,
                distance: r.max(1e-3) * AUTO_DISTANCE * self.zoom,
            },
        }
    }
    /// A drag of (dx, dy) points: right turns the model to the right, down tilts the view down.
    pub fn drag(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.01;
        // Short of straight up and down, where `render3d::scene::View::new` takes its up vector from the yaw.
        self.pitch = (self.pitch + dy * 0.01).clamp(-1.52, 1.52);
    }
    /// A pan drag of (dx, dy) points (middle, or Shift+left): the model follows the cursor in the view plane, by an
    /// amount that grows with the camera distance.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let s = PAN_SPEED * AUTO_DISTANCE * self.zoom;
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        // The view's right and up vectors as `render3d::scene::View::new` builds them (Z-up world).
        let right = [cy, sy, 0.0];
        let up = [-sy * sp, cy * sp, cp];
        for i in 0..3 {
            self.pan[i] += (up[i] * dy - right[i] * dx) * s;
        }
    }
    /// Multiplies the distance by `factor` (> 1 is further away).
    pub fn zoom(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(0.05, 20.0);
    }
    /// Double-click: frame the bounds again from the front.
    pub fn reset(&mut self) {
        *self = Orbit::default();
    }
}

/// The edit preview's animation clock (v2 B3, spec §6.3). `t` is scene time in seconds; each track maps it through
/// its own controller time (`nif::anim::apply_anim`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    pub t: f32,
    /// Seconds the particles have run: as `t`, but a loop doesn't set them back (Note KN).
    pub particles: f32,
    pub playing: bool,
    pub looping: bool,
    /// Playback speed, [`Clock::RATE_RANGE`]; 1 = game speed.
    pub rate: f32,
    /// The Time slider's span: (earliest start, latest stop) of the animated tracks.
    pub range: (f32, f32),
}

impl Clock {
    pub const RATE_RANGE: (f32, f32) = (0.1, 4.0);
    /// The most time one frame may advance (the rate cap, spec §6.3): below 30 fps the animation slows down
    /// instead of skipping states.
    pub const MAX_DT: f32 = 1.0 / 30.0;

    /// Paused at the start, looping, at game speed.
    pub fn new(range: (f32, f32)) -> Clock {
        Clock {
            t: range.0,
            particles: 0.0,
            playing: false,
            looping: true,
            rate: 1.0,
            range,
        }
    }

    /// Plays; at the end of a non-looping clip it starts again from the start.
    pub fn play(&mut self) {
        if !self.looping && self.t >= self.range.1 {
            self.t = self.range.0;
            self.particles = 0.0;
        }
        self.playing = true;
    }

    /// The Time slider: jumps to `t` (clamped to the range) and pauses.
    pub fn scrub(&mut self, t: f32) {
        self.t = t.clamp(self.range.0, self.range.1);
        self.particles = self.t - self.range.0;
        self.playing = false;
    }

    /// Advances a playing clock by `dt` (capped at `MAX_DT`) × `rate`: wraps when looping, else stops at the end.
    /// True when `t` changed.
    fn advance(&mut self, dt: f32) -> bool {
        if !self.playing {
            return false;
        }
        let (a, b) = self.range;
        let old = self.t;
        let step = dt.clamp(0.0, Self::MAX_DT) * self.rate;
        let t = self.t + step;
        self.particles += step;
        self.t = if t <= b {
            t
        } else if self.looping && b > a {
            a + (t - a) % (b - a)
        } else {
            self.playing = false;
            b
        };
        self.t != old
    }
}

/// The background of the 3D preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BgMode {
    /// A flat colour ([`Look::bg`]).
    #[default]
    Solid,
    /// Black above the middle of the frame, a warm grey at the bottom, and a floor of that grey under the model that
    /// takes the sun's and the point light's shadows (Note IH4). No colour to pick.
    Gradient,
    /// The user's HDRI file ([`Viewport3d::hdri_file`]) behind the model and as ambient light; a flat colour while
    /// none is loaded.
    Hdri,
}

impl BgMode {
    /// The name saved in `gui.toml` (`[layout.look] mode`).
    pub fn name(self) -> &'static str {
        match self {
            BgMode::Solid => "solid",
            BgMode::Gradient => "gradient",
            BgMode::Hdri => "hdri",
        }
    }

    /// The mode a saved name means; an unknown name is Solid.
    pub fn from_name(s: &str) -> BgMode {
        match s {
            "gradient" => BgMode::Gradient,
            "hdri" => BgMode::Hdri,
            _ => BgMode::Solid,
        }
    }
}

/// The "View" controls of the panel: background and lights. Saved in `gui.toml` (`[layout.look]`, AG17); a fresh
/// install begins at the defaults (the look the preview always had).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// What is behind the model.
    pub mode: BgMode,
    /// The flat background colour, sRGB 0..=1 per channel: `[0.0; 3]` = black.
    pub bg: [f32; 3],
    /// Multiplier on the directional light, 0..=4.
    pub sun: f32,
    /// Point light brightness, 0..=4; 0 is off.
    pub point: f32,
    /// Point light falloff radius in multiples of the model's bounding radius, [`Look::RADIUS_RANGE`].
    pub radius: f32,
    /// The sun's turn about the vertical (world Z), radians in 0..2π (Shift+right drag). The HDRI turns with it
    /// (owner D4: `Scene::env_yaw`).
    pub sun_yaw: f32,
    /// Opaque shapes through CS's deferred pass (v2 D8); `false` = forward.
    pub deferred: bool,
    /// Shapes with an effect shader are drawn: smoke, haze, glow (Note KM).
    pub effects: bool,
    /// Collision is drawn over the model (Note KW), until the app closes.
    pub collision: bool,
}

impl Look {
    pub const SUN_RANGE: (f32, f32) = (0.0, 4.0);
    pub const POINT_RANGE: (f32, f32) = (0.0, 4.0);
    pub const RADIUS_RANGE: (f32, f32) = (0.1, 10.0);

    /// The scene for this look: `camera`, and the point light placed around `bounds` (none loaded: off). In Hdri mode
    /// `env` is the loaded file; without one the background is the solid colour.
    pub fn scene(
        &self,
        camera: Camera,
        bounds: Option<([f32; 3], f32)>,
        env: Option<&Arc<render3d::hdri::Environment>>,
    ) -> Scene {
        let mut s = Scene {
            camera,
            background: match (self.mode, env) {
                (BgMode::Gradient, _) => Background::Gradient,
                (BgMode::Hdri, Some(e)) => Background::Hdri(e.clone()),
                _ => Background::rgb(self.bg),
            },
            sun_brightness: self.sun.clamp(Self::SUN_RANGE.0, Self::SUN_RANGE.1),
            env_yaw: self.sun_yaw,
            // Always on in the preview (Note IH3); `Scene::neutral` keeps them off for the renderer's pins.
            shadows: true,
            effects: self.effects,
            collision: self.collision,
            ..Scene::neutral()
        };
        let [x, y, z] = s.dir_light.direction;
        let (sn, cs) = self.sun_yaw.sin_cos();
        s.dir_light.direction = [x * cs - y * sn, x * sn + y * cs, z];
        if let Some(b) = bounds {
            let radius = self
                .radius
                .clamp(Self::RADIUS_RANGE.0, Self::RADIUS_RANGE.1);
            s.point_light = PointLight::around(
                b,
                self.point.clamp(Self::POINT_RANGE.0, Self::POINT_RANGE.1),
                radius,
            );
        }
        s
    }

    /// A Shift+right drag of `dx` points turns the sun about the vertical.
    pub fn rotate_sun(&mut self, dx: f32) {
        let a = (self.sun_yaw + dx * SUN_SPEED).rem_euclid(std::f32::consts::TAU);
        // rem_euclid of a tiny negative rounds up to TAU itself.
        self.sun_yaw = if a < std::f32::consts::TAU { a } else { 0.0 };
    }
}

impl Look {
    /// The saved look; a field it lacks keeps the default.
    pub fn from_settings(s: Option<&crate::settings::LookSettings>) -> Look {
        let d = Look::default();
        let Some(s) = s else { return d };
        Look {
            mode: s.mode.as_deref().map_or(d.mode, BgMode::from_name),
            bg: s.bg.unwrap_or(d.bg),
            sun: s.sun.unwrap_or(d.sun),
            point: s.point.unwrap_or(d.point),
            radius: s.radius.unwrap_or(d.radius),
            sun_yaw: s.sun_yaw.unwrap_or(d.sun_yaw),
            deferred: s.deferred.unwrap_or(d.deferred),
            effects: s.effects.unwrap_or(d.effects),
            collision: d.collision,
        }
    }
}

impl crate::settings::LookSettings {
    pub fn of(l: &Look) -> Self {
        Self {
            mode: Some(l.mode.name().to_owned()),
            bg: Some(l.bg),
            sun: Some(l.sun),
            point: Some(l.point),
            radius: Some(l.radius),
            sun_yaw: Some(l.sun_yaw),
            deferred: Some(l.deferred),
            effects: Some(l.effects),
        }
    }
}

impl Default for Look {
    fn default() -> Look {
        Look {
            mode: BgMode::Solid,
            bg: [0.0; 3],
            sun: 1.0,
            point: 0.0,
            radius: 2.0,
            sun_yaw: 0.0,
            deferred: true,
            effects: true,
            collision: false,
        }
    }
}

/// The 3D panel's debug views (GJ8, GUI suggestions item 1). Lit is always offered; the others
/// when render3d reports the CS anchor (`V3Reply::DebugSupport`) and a loaded shape has the term ([`Viewport3d::offered`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugView {
    #[default]
    Lit,
    Albedo,
    Normals,
    Roughness,
    Metallic,
    Ao,
}

impl DebugView {
    pub const ALL: [DebugView; 6] = [
        DebugView::Lit,
        DebugView::Albedo,
        DebugView::Normals,
        DebugView::Roughness,
        DebugView::Metallic,
        DebugView::Ao,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DebugView::Lit => "Lit",
            DebugView::Albedo => "Albedo",
            DebugView::Normals => "Normals",
            DebugView::Roughness => "Roughness",
            DebugView::Metallic => "Metallic",
            DebugView::Ao => "AO",
        }
    }

    /// The render3d output of this view.
    pub fn output(self) -> DebugOutput {
        match self {
            DebugView::Lit => DebugOutput::Lit,
            DebugView::Albedo => DebugOutput::Albedo,
            DebugView::Normals => DebugOutput::NormalWorld,
            DebugView::Roughness => DebugOutput::Roughness,
            DebugView::Metallic => DebugOutput::Metallic,
            DebugView::Ao => DebugOutput::Ao,
        }
    }

    /// The next of `offered`, wrapping (the V key); a view not in it goes to the first.
    pub fn next(self, offered: &[DebugView]) -> DebugView {
        match offered.iter().position(|d| *d == self) {
            Some(i) => offered[(i + 1) % offered.len()],
            None => offered.first().copied().unwrap_or(DebugView::Lit),
        }
    }
}

/// The status line when render3d cannot draw the selected debug view any more (`DebugSupport(false)`).
pub const DEBUG_UNSUPPORTED: &str =
    "Lighting.hlsl has no debug-view anchor for this view: back to Lit";

/// Commands to the render thread.
pub enum V3Cmd {
    /// The "Community Shaders features" toggle (`Renderer::set_features_on`): no reload, changed shapes recompile.
    SetFeatures(bool),
    /// The "Accurate (deferred)" toggle (`Renderer::set_deferred`): no reload; every shape re-permutes in the
    /// background while its old draw stays.
    SetDeferred(bool),
    Load {
        id: u64,
        spec: Arc<MeshSpec>,
    },
    /// A parsed NIF drawn with the materials in its shapes (the set preview).
    LoadParsed {
        id: u64,
        nif: Arc<ParsedNif>,
        textures: Arc<HashMap<String, FileSource>>,
    },
    LoadBuiltin {
        id: u64,
        shape: Builtin,
        material: MaterialState,
        textures: Arc<HashMap<String, FileSource>>,
    },
    /// One shape's new material on the loaded content (a JSON-only edit); applied after the load it follows and
    /// dropped by a later load in the same batch.
    SetMaterial {
        /// The load id of the content it was made for (replies echo it so stale ones are dropped).
        content: u64,
        id: ShapeId,
        material: MaterialState,
    },
    /// Where the shapes are now (`Renderer::set_places`, Note KU); none for where they were loaded.
    SetPlaces {
        content: u64,
        places: Vec<Place>,
    },
    /// New DDS bytes for a texture path as one variant (`Renderer::replace_texture`); empty bytes drop that copy.
    /// Applied after the load it follows; a later load in the same batch drops it.
    SwapTexture {
        path: String,
        bytes: Arc<Vec<u8>>,
        variant: Variant,
    },
    /// Makes one variant of a path the bound one (`Renderer::set_texture_variant`): the instant A/B flip.
    SetTextureVariant {
        path: String,
        variant: Variant,
    },
    /// The variant the next loads' resolver bytes count as (`Renderer::set_load_variant`); sticky.
    SetLoadVariant(Variant),
    /// The material-object layer (`Renderer::set_projected_layer`, Note GG); sticky. Applied once content is loaded,
    /// with that content's texture map, before a load in the same batch; answered with `ProjectedMissing`.
    SetProjectedLayer(Option<ProjectedLayer>),
    /// The skin card's picks for every shape (Note GN); sticky: applied to the loaded content now and after every
    /// load. The model sends an empty map when the content becomes another model.
    SetSkinPreviews(Arc<SkinPreviews>),
    /// A late profile augments one load, keeping its material edits, places and swapped textures.
    SkinFiles {
        content: u64,
        base: Content,
        files: Arc<SkinFiles>,
    },
    /// The debug view (sticky, answered with `Reconfigured`).
    SetDebug(DebugView),
    Render {
        id: u64,
        camera: Camera,
        w: u32,
        h: u32,
        look: Look,
        /// Scene time (`Scene.time`, CS's `Timer`): the clock's, else 1.0.
        time: f32,
        /// `Scene::particles`: the clock's, else 0.
        particles: f32,
        /// The loaded HDRI, sent in Hdri mode only (`Look::scene` draws Solid without it).
        env: Option<Arc<render3d::hdri::Environment>>,
    },
    /// A finished background compile, sent by the pool into the render loop's own queue.
    Compiled(CompileDone),
    /// Test seam: the next render fails as a lost device, so the render thread rebuilds it and replays its logs.
    #[cfg(feature = "test-hooks")]
    LoseDevice,
    /// The model is gone: end the loop (the pool's sink holds a sender to the loop's queue, so the channel no
    /// longer closes by itself).
    Quit,
}

/// Replies from the render thread.
#[derive(Debug)]
pub enum V3Reply {
    /// The renderer exists: adapter name, and whether it is WARP (software).
    Ready {
        adapter: String,
        warp: bool,
    },
    /// No renderer could be made (no D3D11 device at all).
    Failed(String),
    Loaded {
        id: u64,
        report: LoadReport,
        bounds: Option<([f32; 3], f32)>,
    },
    /// Warnings found after load `id`'s report went out (its last async compile landed); appended to that load's notes.
    LateWarnings(u64, Vec<String>),
    Frame {
        frame: Arc<Frame>,
        #[cfg(feature = "test-hooks")]
        timing: FrameTiming,
    },
    /// A frame the render thread made on its own because a compile landed (same camera as the last `Render`).
    /// Its id comes from a private range, so the UI uploads it; it never counts as an answered `Render`.
    Refresh {
        frame: Arc<Frame>,
        #[cfg(feature = "test-hooks")]
        timing: FrameTiming,
    },
    RenderError {
        id: u64,
        message: String,
    },
    /// A one-line problem the viewport shows above the frame (the HDRI backdrop could not be made).
    Notice(String),
    /// An HDRI file read on a spawned thread (`Viewport3d::load_hdri`): the environment, or why it is refused.
    Hdri {
        seq: u64,
        path: PathBuf,
        choose: bool,
        result: Result<Arc<render3d::hdri::Environment>, String>,
    },
    /// `n` features/settings commands are answered, after all the replies they caused (no wake-up otherwise).
    Reconfigured(u64),
    /// The shapes of the loaded `Parsed`/`Builtin` content: after each load and after each batch of edits.
    Shapes(Vec<ShapeInfo>),
    /// `Renderer::effect_counts`, before every `Shapes`.
    Effects {
        drawing: usize,
        waiting: usize,
    },
    /// One `SetMaterial` applied: its kind (`Cbuffer`/`Textures` compile nothing), or why it failed (the old draw
    /// stays).
    MaterialSet {
        content: u64,
        result: Result<EditKind, String>,
    },
    /// One `SwapTexture` applied (or why it was not: the old texture stays).
    TextureSwap {
        content: u64,
        path: String,
        result: Result<(), String>,
    },
    /// `Renderer::off_in_preview()`, after the thread starts and after each settings or features change.
    OffInPreview(Vec<String>),
    /// `Renderer::debug_supported()`: after the thread starts, and `false` when a `SetDebug` was refused.
    DebugSupport(bool),
    /// `Renderer::projected_missing()` after each applied `SetProjectedLayer`.
    ProjectedMissing(Vec<String>),
}

/// `%LOCALAPPDATA%\sdc\shader-cache`.
pub fn default_cache_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("sdc").join("shader-cache"))
}

/// How long the viewport must be busy without a break before the spinner shows.
pub const SPINNER_DELAY: Duration = Duration::from_millis(300);

pub struct Viewport3d {
    pub state: V3State,
    pub orbit: Orbit,
    /// Background and light controls; changing one re-renders (never reloads).
    pub look: Look,
    pub report: Option<LoadReport>,
    pub features_on: bool,
    /// The bundled CS's visual features this preview leaves off (`V3Reply::OffInPreview`), for the panel line.
    pub off_in_preview: Vec<String>,
    pub notice: Option<String>,
    pub(crate) profile_notice: Option<String>,
    /// The last frame.
    pub frame: Option<Arc<Frame>>,
    /// Render-thread timing of the last frame; the ignored perf gates read it.
    #[cfg(feature = "test-hooks")]
    pub timing: Option<FrameTiming>,
    /// The kind of every `SetMaterial` the render thread applied (`Ok` replies), for the perf gate.
    #[cfg(feature = "test-hooks")]
    pub edit_kinds: Vec<EditKind>,
    /// (adapter, software renderer).
    pub adapter: Option<(String, bool)>,
    /// Which panel owns this viewport: keys its frame texture in the UI.
    pub panel: &'static str,
    pub render_error: Option<String>,
    pub cache_dir: Option<PathBuf>,
    pub bounds: Option<([f32; 3], f32)>,
    /// Shapes of the loaded `Parsed`/`Builtin` content (empty for a `Mesh`).
    pub shapes: Vec<ShapeInfo>,
    /// The effects that draw and that wait for a shader; `None` until the render thread says.
    effects: Option<(usize, usize)>,
    /// The NIF editor shows one shape alone, so no effect either.
    pub solo: bool,
    /// The `Parsed` content is the NIF editor's (v2 A16): its failed shapes are listed like a mesh's.
    pub nif_view: bool,
    /// The edit preview's animation clock; `None` when the content has no animated controller (v2 B3). Owned by
    /// `MeshesModel::tick_anim`.
    pub clock: Option<Clock>,
    /// Texture swaps the render thread refused (a bad DDS, a kind the slot does not read); the set preview lists them.
    pub swap_errors: Vec<String>,
    /// The last Copy image note ("Copied 3D view (W×H)"), shown in the panel's toolbar: the Meshes view has no
    /// status bar.
    pub status: Option<String>,
    /// Copy results for the toast and the Messages log (item 20); `SdcApp` drains them.
    notices: Vec<(bool, String)>,
    /// For each `report.missing_textures` entry, the Textures item with that game path in the open folder; filled
    /// by `SdcApp::route_3d`.
    pub missing_items: Vec<Option<String>>,
    /// "Open in Textures" clicked on a missing path: the item key, taken by `SdcApp::route_3d`.
    pub show_in_textures: Option<String>,
    debug: DebugView,
    /// The last `V3Reply::DebugSupport`: render3d can draw Albedo … AO with these shaders.
    debug_support: bool,
    /// The variant the next load's resolver bytes count as, and the one the render thread was last told.
    load_variant: Variant,
    load_variant_sent: Variant,
    /// The material-object layer (Note GG), as last set; replayed to a new render thread.
    projected: Option<ProjectedLayer>,
    /// The layer's canonical texture paths the content's texture map could not give (`V3Reply::ProjectedMissing`).
    pub projected_missing: Vec<String>,
    /// The Advanced Skin card's picks (Note GN), as last set; replayed to a new render thread.
    skins: Arc<SkinPreviews>,
    profiles: Arc<SkinFiles>,
    profiles_paused: bool,
    profile_rx: Option<Receiver<Result<SkinFiles, String>>>,
    profile_key: Option<(PathBuf, Vec<String>)>,
    last_profiles: Option<Arc<SkinFiles>>,
    // Only workers take this lock. A refresh starts a separate cache even if the old drive is stuck.
    profile_reader: Arc<std::sync::Mutex<ProfileReader>>,
    content: Option<Content>,
    need_load: bool,
    /// The pending load is a reload of the same model (`set_content(.., true)`): a compile failure keeps the frame.
    kept_view: bool,
    /// A reload left shapes with no draw (failed, or still compiling): the previous image stays and no render goes
    /// out until they have resolved (a render would blank or half-fill it).
    held_frame: bool,
    loaded: Option<u64>,
    pending_load: Option<u64>,
    last_sent: Option<(Camera, u32, u32, u64, Look, Times)>,
    /// The environment of the last `Render` (Hdri mode only), compared by `Arc::ptr_eq`.
    last_env: Option<Arc<render3d::hdri::Environment>>,
    /// The HDRI file decoded for this panel and its environment (the other panel holds the same `Arc`, Note IH2).
    hdri: Option<(PathBuf, Arc<render3d::hdri::Environment>)>,
    /// The shared file this panel knows by name only (the saved one at start): decoded when the app finds the panel
    /// needs it (`wants_saved_hdri`).
    hdri_saved: Option<PathBuf>,
    /// The latest decode asked for and how many are out: an older answer is dropped, and `busy` holds while any is.
    hdri_want: u64,
    hdri_out: u32,
    /// A file this panel decoded and took (chosen here, or the saved one): the app saves its path and hands it to the
    /// other panel (`take_accepted_hdri`).
    hdri_accepted: Option<(PathBuf, Arc<render3d::hdri::Environment>)>,
    /// Background actions taken here (`background_action`); and, while the latest decode asked for is a pick that has
    /// not landed, that count and the mode when it was asked for: it switches the background only if neither moved
    /// since, and a file the other panel takes meanwhile does not drop it (`adopt_hdri`).
    bg_actions: u64,
    hdri_choice: Option<(u64, BgMode)>,
    /// This panel's own file dialog; its result is taken in `poll`.
    pub picker: crate::model::picker::Picker,
    render_sent: u64,
    render_done: u64,
    edits_sent: u64,
    edits_done: u64,
    /// Features/settings commands sent to the render thread and answered: busy until they match.
    reconf_sent: u64,
    reconf_done: u64,
    next_id: u64,
    /// Since when `busy()` has held without a break (for `show_spinner`).
    busy_since: Option<Instant>,
    thread: Option<Sender<V3Cmd>>,
    /// Where the render thread reads shader text: the bundle, or a test's stand-in folder.
    source: render3d::ShaderSource,
    /// Test seam: the channel `ensure_thread` takes instead of spawning the render loop.
    #[cfg(feature = "test-hooks")]
    fake_thread: Option<Sender<V3Cmd>>,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
}

impl Viewport3d {
    pub fn new() -> Viewport3d {
        let (tx, rx) = channel();
        Viewport3d {
            state: V3State::Ready,
            orbit: Orbit::default(),
            look: Look::default(),
            report: None,
            features_on: true,
            off_in_preview: vec![],
            notice: None,
            profile_notice: None,
            frame: None,
            #[cfg(feature = "test-hooks")]
            timing: None,
            #[cfg(feature = "test-hooks")]
            edit_kinds: vec![],
            adapter: None,
            panel: "meshes",
            render_error: None,
            cache_dir: None, // set by `SdcApp::new` from `AppModel::shader_cache`, so tests never use the real cache
            bounds: None,
            content: None,
            shapes: vec![],
            effects: None,
            solo: false,
            nif_view: false,
            clock: None,
            swap_errors: vec![],
            status: None,
            notices: vec![],
            missing_items: vec![],
            show_in_textures: None,
            debug: DebugView::Lit,
            debug_support: false,
            load_variant: Variant::Source,
            load_variant_sent: Variant::Source,
            projected: None,
            projected_missing: vec![],
            skins: Arc::default(),
            profiles: Arc::default(),
            profiles_paused: false,
            profile_rx: None,
            profile_key: None,
            last_profiles: None,
            profile_reader: Arc::default(),
            edits_sent: 0,
            edits_done: 0,
            reconf_sent: 0,
            reconf_done: 0,
            need_load: false,
            kept_view: false,
            held_frame: false,
            loaded: None,
            pending_load: None,
            last_sent: None,
            last_env: None,
            hdri: None,
            hdri_saved: None,
            hdri_want: 0,
            hdri_out: 0,
            hdri_accepted: None,
            bg_actions: 0,
            hdri_choice: None,
            picker: crate::model::picker::Picker::shared(),
            render_sent: 0,
            render_done: 0,
            next_id: 0,
            busy_since: None,
            thread: None,
            source: render3d::ShaderSource::Bundled,
            #[cfg(feature = "test-hooks")]
            fake_thread: None,
            tx,
            rx,
        }
    }

    /// For UI tests: the given state.
    pub fn with_state(state: V3State) -> Viewport3d {
        let mut v = Viewport3d::new();
        v.state = state;
        v
    }

    /// Test seam: the render thread reads the shaders in `folder` (a stand-in) instead of the bundled tree.
    #[cfg(feature = "test-hooks")]
    pub fn use_shader_folder(&mut self, folder: PathBuf) {
        self.source = render3d::ShaderSource::Folder(folder);
    }

    /// Test seam: the render thread's next render fails as a lost device (a rebuild follows).
    #[cfg(feature = "test-hooks")]
    pub fn lose_device_for_test(&mut self) {
        if let Some(t) = &self.thread {
            let _ = t.send(V3Cmd::LoseDevice);
        }
    }

    /// Test seam: stands in for the render thread; the returned receiver gets the commands.
    #[cfg(feature = "test-hooks")]
    pub fn attach_test_thread(&mut self) -> Receiver<V3Cmd> {
        let (t, r) = channel();
        self.thread = Some(t);
        r
    }

    /// Test seam: the next `ensure_thread` uses this channel instead of spawning the render loop, so its start-up
    /// commands are seen in order (`attach_test_thread` skips them).
    #[cfg(feature = "test-hooks")]
    pub fn fake_render_thread(&mut self) -> Receiver<V3Cmd> {
        let (t, r) = channel();
        self.fake_thread = Some(t);
        r
    }

    /// Test seam: the render thread panicked (`tx` is private); `poll` applies it.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn panic_for_test(&mut self, message: &str) {
        let _ = self.tx.send(WorkerMsg::Panicked {
            what: "viewport3d",
            message: message.into(),
        });
    }

    #[cfg(feature = "test-hooks")]
    pub fn render_sent_for_test(&self) -> u64 {
        self.render_sent
    }

    #[cfg(feature = "test-hooks")]
    pub fn loaded_for_test(&self) -> Option<u64> {
        self.loaded
    }

    /// One drawn frame of the clock (v2 B3): advances it when playing. True when its time changed.
    pub fn tick(&mut self, dt: f32) -> bool {
        self.clock.as_mut().is_some_and(|c| c.advance(dt))
    }

    /// A load, a render, a material edit or a background compile is in flight.
    pub fn busy(&self) -> bool {
        self.profile_rx.is_some()
            || self.pending_load.is_some()
            || self.render_done < self.render_sent
            || self.edits_done < self.edits_sent
            || self.reconf_done < self.reconf_sent
            || self.compiling() > 0
            || self.hdri_out > 0
    }

    /// The content is a Meshes-view mesh (the set preview lists its own shape errors).
    pub fn is_mesh(&self) -> bool {
        matches!(self.content, Some(Content::Mesh(_)))
    }

    /// Shapes waiting for a shader program: the latest `Shapes` reply, or the load report until the first one.
    /// Zero when the render thread is gone, so a dead worker cannot keep the panel busy.
    pub fn compiling(&self) -> usize {
        if self.thread.is_none() {
            return 0;
        }
        if self.shapes.is_empty() && self.effects.is_none() {
            return self.report.as_ref().map_or(0, |r| r.pending);
        }
        self.shapes
            .iter()
            .filter(|s| matches!(s.status, ShapeStatus::Pending { .. }))
            .count()
            + self.effects.map_or(0, |e| e.1)
    }

    /// Whether to draw the busy spinner at `now`: only after `SPINNER_DELAY` of continuous work, so an ordinary frame
    /// render does not flash it. Call once per frame; the repaints `busy()` already asks for keep it ticking.
    pub fn show_spinner(&mut self, now: Instant) -> bool {
        if !self.busy() {
            self.busy_since = None;
            return false;
        }
        let since = *self.busy_since.get_or_insert(now);
        now.duration_since(since) >= SPINNER_DELAY
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// The "Community Shaders features" toggle (C8). The render thread recomputes the defines. Shapes whose
    /// permutation changes recompile in the background while their old draw stays. Nothing reloads.
    pub fn set_features(&mut self, on: bool) {
        if self.features_on == on {
            return;
        }
        self.features_on = on;
        if let Some(t) = &self.thread {
            self.reconf_sent += 1;
            let _ = t.send(V3Cmd::SetFeatures(on));
        }
    }

    /// The "Accurate (deferred)" toggle (v2 D8): the render thread re-permutes every shape in the background while
    /// the old draws stay. Nothing reloads.
    pub fn set_deferred(&mut self, on: bool) {
        if self.look.deferred == on {
            return;
        }
        self.look.deferred = on;
        if let Some(t) = &self.thread {
            self.reconf_sent += 1;
            let _ = t.send(V3Cmd::SetDeferred(on));
        }
    }

    /// The mesh the Meshes view shows (`None`: nothing selected). Loaded on the next `request_frame`.
    pub fn set_mesh(&mut self, spec: Option<MeshSpec>) {
        let same = match (&self.content, &spec) {
            (Some(Content::Mesh(a)), Some(b)) => **a == *b,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.set_content(spec.map(|s| Content::Mesh(Arc::new(s))), false);
        }
    }

    /// What to draw (`None`: nothing), loaded on the next `request_frame`. `keep_view`: the same model with new
    /// data (re-encoded textures, P1-A): the camera, the bounds and the last frame stay until the reload lands.
    pub fn set_content(&mut self, c: Option<Content>, keep_view: bool) {
        if self.content == c {
            return;
        }
        // Note IW6: a new selection retries a dead preview (`thread` is `None`, so `ensure_thread` respawns it).
        if matches!(self.state, V3State::Error(_)) {
            self.state = V3State::Ready;
        }
        self.cancel_profiles();
        self.content = c;
        let le = self.content.as_ref().is_some_and(Content::le_mesh);
        self.need_load = self.content.is_some() && !le;
        self.loaded = None;
        self.pending_load = None;
        // Renders and edits in flight are for the old content; the thread drops those queued behind a new load
        // without a reply.
        self.render_done = self.render_sent;
        self.edits_done = self.edits_sent;
        self.shapes.clear();
        self.effects = None;
        self.render_error = None;
        self.last_sent = None;
        self.kept_view = keep_view && !le;
        self.held_frame = false;
        if self.kept_view {
            return;
        }
        // Another model: the skin card's picks were for the old one's shapes (Note GN).
        self.set_skin_previews(SkinPreviews::new());
        self.report = le.then(|| LoadReport {
            le_mesh: true,
            ..Default::default()
        });
        self.bounds = None;
        self.frame = None;
        self.orbit.reset();
    }

    fn stop_profile_read(&mut self) {
        self.profile_notice = None;
        // A worker blocked on a dead drive may hold its reader lock indefinitely.
        if self.profile_rx.take().is_some() {
            self.profile_reader = Arc::default();
        }
    }

    /// Returns true on resuming. A scan disables origins even for a scene built during the scan.
    pub(crate) fn set_profiles_paused(&mut self, paused: bool) -> bool {
        let was = std::mem::replace(&mut self.profiles_paused, paused);
        if paused && !was {
            self.stop_profile_read();
            self.last_profiles = None;
        }
        was && !paused
    }

    pub(super) fn cancel_profiles(&mut self) {
        self.stop_profile_read();
        if !self.profiles.is_empty() {
            self.profiles = Arc::default();
        }
    }

    pub(super) fn refresh_profiles(&mut self) {
        self.stop_profile_read();
        self.profile_reader = Arc::default();
        self.profile_key = None;
        self.last_profiles = None;
    }

    /// A new scene or a settled scan asks. Parsed scenes carry their own shapes.
    pub(super) fn read_profiles(
        &mut self,
        db: Option<&Path>,
        shapes: &[modscan::store::ShapeView],
    ) {
        let (Some(db), Some(c)) = (db, &self.content) else {
            return;
        };
        if self.profiles_paused || c.le_mesh() {
            return;
        }
        let mut paths = Vec::new();
        let mut add = |ty, normal: &str, diffuse: &str| {
            if matches!(ty, 4 | 5) {
                paths.extend(render3d::skin_file::candidates(normal, diffuse));
            }
        };
        let mut material = |m: &MaterialState| {
            let slot = |i: usize| m.slots.get(i).map_or("", |p| p.norm.as_str());
            add(m.shader_type, slot(1), slot(0));
        };
        match c {
            Content::Mesh(spec) => {
                for s in shapes.iter().filter(|s| s.shader_kind == 1) {
                    let txst = spec.txst.get(&ShapeId(s.block));
                    let slot = |i: usize| {
                        match txst {
                            Some(slots) => slots.get(i).map(String::as_str),
                            None => s.textures.get(i).and_then(Option::as_deref),
                        }
                        .unwrap_or("")
                    };
                    add(s.shader_type.unwrap_or(0), slot(1), slot(0));
                }
            }
            Content::Parsed { nif, .. } => {
                for s in &nif.shapes {
                    material(&s.material);
                }
            }
            Content::Builtin { material: m, .. } => material(m),
        }
        if paths.is_empty() {
            return;
        }
        paths.sort_unstable();
        paths.dedup();
        // Winners, including misses, belong to a scan. A scene rebuild with the same candidates
        // can use the complete answer immediately, without a second store or file read (Note TZ).
        if self
            .profile_key
            .as_ref()
            .is_some_and(|(p, names)| p == db && names == &paths)
        {
            if let Some(files) = &self.last_profiles {
                self.profiles = files.clone();
                return;
            }
            if self.profile_rx.is_some() {
                return;
            }
        }
        self.last_profiles = None;
        self.profile_key = Some((db.to_owned(), paths.clone()));
        let (tx, rx) = channel();
        self.profile_rx = Some(rx);
        let reader = self.profile_reader.clone();
        let db = db.to_owned();
        super::set_preview::spawn(
            tx,
            move || {
                reader
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .resolve(&db, paths)
            },
            Err,
        );
    }

    fn poll_profiles(&mut self) -> bool {
        let Some(rx) = &self.profile_rx else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err("worker stopped".into()),
        };
        self.profile_rx = None;
        let files = match result {
            Err(e) => {
                self.profile_notice = Some(format!("Skin profile: {e}"));
                return true;
            }
            Ok(f) => f,
        };
        self.profile_notice = None;
        let replacing = !self.profiles.is_empty();
        self.profiles = Arc::new(files);
        if !self
            .profiles
            .values()
            .any(|f| matches!(f, FileSource::Profile(r) if r.is_err()))
        {
            self.last_profiles = Some(self.profiles.clone());
        }
        if self.profiles.is_empty() && !replacing {
            return true;
        }
        if let (Some(thread), Some(content), Some(base)) = (
            &self.thread,
            self.loaded.or(self.pending_load),
            &self.content,
        ) {
            if thread
                .send(V3Cmd::SkinFiles {
                    content,
                    base: base.clone(),
                    files: self.profiles.clone(),
                })
                .is_ok()
            {
                self.reconf_sent += 1;
                self.last_sent = None;
            }
        }
        true
    }

    /// The Advanced Skin card's picks for shape `id` (Note GN), if any.
    pub fn skin_preview(&self, id: ShapeId) -> Option<&SkinEntry> {
        self.skins.get(&id)
    }

    /// Shape `id`'s skin card picks (`None` = the shape as loaded). The render thread applies them to the loaded
    /// content, and again after every reload of it; a new model clears them ([`Viewport3d::set_content`]).
    pub fn set_skin_preview(&mut self, id: ShapeId, e: Option<SkinEntry>) {
        let mut all = (*self.skins).clone();
        match e {
            Some(e) => all.insert(id, e),
            None => all.remove(&id),
        };
        self.set_skin_previews(all);
    }

    fn set_skin_previews(&mut self, all: SkinPreviews) {
        if *self.skins == all {
            return;
        }
        self.skins = Arc::new(all);
        if let Some(t) = &self.thread {
            if t.send(V3Cmd::SetSkinPreviews(self.skins.clone())).is_ok() {
                self.last_sent = None;
            }
        }
    }

    /// A JSON-only edit (spec §2.3): one shape's material on the current `Parsed`/`Builtin` content, applied by the
    /// thread after the load it follows. False when no load of this content has been sent yet (the caller then puts
    /// the material into a new content instead).
    pub fn set_material(&mut self, id: ShapeId, material: MaterialState) -> bool {
        let content = self.loaded.or(self.pending_load);
        let (Some(t), Some(content)) = (self.content_thread(), content) else {
            return false;
        };
        let cmd = V3Cmd::SetMaterial {
            content,
            id,
            material,
        };
        if t.send(cmd).is_err() {
            return false;
        }
        self.edits_sent += 1;
        // The next request_frame draws the edit.
        self.last_sent = None;
        true
    }

    /// The render thread, once a load of the current `Parsed`/`Builtin` content has been sent: the guard of every
    /// edit that follows a load.
    /// Whether the current content is drawn. With a kept view the old report and picture stand until then, also while its
    /// shaders are compiled.
    #[cfg(feature = "physics")]
    pub(super) fn has_loaded(&self) -> bool {
        self.loaded.is_some() && !self.held_frame
    }

    fn content_thread(&self) -> Option<Sender<V3Cmd>> {
        if !matches!(
            self.content,
            Some(Content::Parsed { .. } | Content::Builtin { .. })
        ) {
            return None;
        }
        if self.need_load || (self.loaded.is_none() && self.pending_load.is_none()) {
            return None;
        }
        self.thread.clone()
    }

    /// Where the shapes of the current content are now; none for where they were loaded. False as in
    /// [`Viewport3d::set_material`].
    pub fn set_places(&mut self, places: Vec<Place>) -> bool {
        let content = self.loaded.or(self.pending_load);
        let (Some(t), Some(content)) = (self.content_thread(), content) else {
            return false;
        };
        let sent = t.send(V3Cmd::SetPlaces { content, places }).is_ok();
        if sent {
            // The next request_frame draws them.
            self.last_sent = None;
        }
        sent
    }

    /// New DDS bytes for `path` as `variant` on the current content (empty bytes drop that copy), applied by the
    /// thread after the load it follows. False when no load of this content has been sent yet: the caller then puts
    /// the bytes into a new content instead.
    pub fn swap_texture(&mut self, path: String, bytes: Arc<Vec<u8>>, variant: Variant) -> bool {
        self.send_texture_cmd(V3Cmd::SwapTexture {
            path,
            bytes,
            variant,
        })
    }

    /// Shows `variant` of `path` (both copies are already on the thread). False as [`Viewport3d::swap_texture`].
    pub fn set_texture_variant(&mut self, path: String, variant: Variant) -> bool {
        self.send_texture_cmd(V3Cmd::SetTextureVariant { path, variant })
    }

    fn send_texture_cmd(&mut self, cmd: V3Cmd) -> bool {
        let Some(t) = self.content_thread() else {
            return false;
        };
        if t.send(cmd).is_err() {
            return false;
        }
        // The next request_frame draws it.
        self.last_sent = None;
        true
    }

    /// The variant the next load's resolver bytes count as (the set preview's current mode). Announced to the
    /// thread with the next load, and only when it differs from what the thread has.
    pub fn set_load_variant(&mut self, v: Variant) {
        self.load_variant = v;
    }

    pub fn content(&self) -> Option<&Content> {
        self.content.as_ref()
    }

    /// The shipped render thread: its command sender.
    fn spawn_render_thread(&self, cache: PathBuf) -> Sender<V3Cmd> {
        let (ctx, crx) = channel();
        let features = self.features_on;
        let source = self.source.clone();
        let me = ctx.clone();
        spawn_guarded(self.tx.clone(), "viewport3d", move |tx| {
            render_loop(crx, me, tx, source, cache, features)
        });
        ctx
    }

    fn ensure_thread(&mut self) -> bool {
        if self.thread.is_some() {
            return true;
        }
        let Some(cache) = self.cache_dir.clone() else {
            return false;
        };
        #[cfg(feature = "test-hooks")]
        let ctx = match self.fake_thread.take() {
            Some(t) => t,
            None => self.spawn_render_thread(cache),
        };
        #[cfg(not(feature = "test-hooks"))]
        let ctx = self.spawn_render_thread(cache);
        self.load_variant_sent = Variant::Source; // a new thread starts at the default
        if self.debug != DebugView::Lit && ctx.send(V3Cmd::SetDebug(self.debug)).is_ok() {
            self.reconf_sent += 1;
        }
        // The thread starts forward; sent before request_frame's first Load, so nothing compiles twice.
        if self.look.deferred && ctx.send(V3Cmd::SetDeferred(true)).is_ok() {
            self.reconf_sent += 1;
        }
        if self.projected.is_some() {
            let _ = ctx.send(V3Cmd::SetProjectedLayer(self.projected.clone()));
        }
        if !self.skins.is_empty() {
            let _ = ctx.send(V3Cmd::SetSkinPreviews(self.skins.clone()));
        }
        self.thread = Some(ctx);
        true
    }

    /// The material-object layer (Note GG) as last set.
    pub fn projected(&self) -> Option<&ProjectedLayer> {
        self.projected.as_ref()
    }

    /// The material-object layer for every eligible shape (Note GG). The render thread resolves its four textures
    /// through the loaded content's texture map, only when the layer turns on (None to Some); a value change rewrites
    /// constants only. Nothing reloads.
    pub fn set_projected_layer(&mut self, layer: Option<ProjectedLayer>) {
        if self.projected == layer {
            return;
        }
        if layer.is_none() {
            self.projected_missing.clear();
        }
        self.projected.clone_from(&layer);
        if let Some(t) = &self.thread {
            if t.send(V3Cmd::SetProjectedLayer(layer)).is_ok() {
                // The next request_frame draws it.
                self.last_sent = None;
            }
        }
    }

    /// The HDRI file shown beside "HDRI file…": the one decoded here, else the shared one known by name only.
    pub fn hdri_file(&self) -> Option<&Path> {
        self.hdri
            .as_ref()
            .map(|(p, _)| p.as_path())
            .or(self.hdri_saved.as_deref())
    }

    /// The environment decoded for this panel, if any.
    pub fn hdri_env(&self) -> Option<&Arc<render3d::hdri::Environment>> {
        self.hdri.as_ref().map(|(_, e)| e)
    }

    /// The saved file at start: shown by name, decoded only once a panel needs it (`wants_saved_hdri`).
    pub fn set_saved_hdri(&mut self, path: PathBuf) {
        self.hdri_saved = Some(path);
    }

    /// The panel shows the HDRI background with nothing decoded, and knows a file it has not asked to decode yet.
    pub fn wants_saved_hdri(&self) -> bool {
        self.look.mode == BgMode::Hdri
            && self.hdri.is_none()
            && self.hdri_saved.is_some()
            && self.hdri_out == 0
    }

    /// A decode of this panel is out.
    pub fn hdri_decoding(&self) -> bool {
        self.hdri_out > 0
    }

    /// Decodes the file known by name only ([`Viewport3d::load_hdri`], not chosen). It keeps its name meanwhile (the
    /// radio only switches, Change… shows); a failure forgets it.
    pub fn decode_saved_hdri(&mut self) {
        if let Some(p) = self.hdri_saved.clone() {
            self.load_hdri(p, false);
        }
    }

    /// The user chose a background here (a background radio, Change…, Reset view): a chosen file that is still
    /// decoding no longer switches the background when it lands.
    pub fn background_action(&mut self) {
        self.bg_actions += 1;
    }

    /// Decodes `path` on a spawned thread and takes it as this panel's HDRI when it is good; the app then saves its
    /// path and hands it to the other panel (`take_accepted_hdri`). `choose`: the user picked it here, so the panel
    /// also switches to the HDRI background, unless a background action came or the mode changed since. A refused
    /// file leaves the previous HDRI and mode and shows the reason; a file that fails with nothing loaded (the saved
    /// one is gone) drops the HDRI background back to Solid.
    pub fn load_hdri(&mut self, path: PathBuf, choose: bool) {
        self.hdri_want += 1;
        self.hdri_out += 1;
        // Some while the latest request is a pick and has not landed.
        self.hdri_choice = choose.then_some((self.bg_actions, self.look.mode));
        let seq = self.hdri_want;
        let tx = self.tx.clone();
        let spawned = std::thread::Builder::new()
            .name("tessalith-hdri".into())
            .spawn({
                let (tx, path) = (tx.clone(), path.clone());
                move || {
                    let result = std::panic::catch_unwind(|| {
                        render3d::hdri::Environment::from_path(&path).map(Arc::new)
                    })
                    .unwrap_or_else(|_| Err("internal error while reading it".into()));
                    let _ = tx.send(WorkerMsg::Viewport3d(V3Reply::Hdri {
                        seq,
                        path,
                        choose,
                        result,
                    }));
                }
            });
        if spawned.is_err() {
            let _ = tx.send(WorkerMsg::Viewport3d(V3Reply::Hdri {
                seq,
                path,
                choose,
                result: Err("no thread to read it on".into()),
            }));
        }
    }

    /// The file this panel decoded and took since the last call, with its environment: the app saves the path and
    /// hands both to the other panel ([`Viewport3d::adopt_hdri`]).
    pub fn take_accepted_hdri(&mut self) -> Option<(PathBuf, Arc<render3d::hdri::Environment>)> {
        self.hdri_accepted.take()
    }

    /// The file the other panel took, decoded there: this panel shows it too, with its mode unchanged. A decode of the
    /// saved file still out here is dropped when it lands; a file the user picked here and still decoding is not: when
    /// it lands it is taken and handed over in turn.
    pub fn adopt_hdri(&mut self, path: PathBuf, env: Arc<render3d::hdri::Environment>) {
        if self.hdri_choice.is_none() {
            self.hdri_want += 1;
        }
        self.hdri = Some((path, env));
        self.hdri_saved = None;
    }

    /// The decode of `path` landed (or failed).
    fn hdri_loaded(
        &mut self,
        seq: u64,
        path: PathBuf,
        choose: bool,
        result: Result<Arc<render3d::hdri::Environment>, String>,
    ) {
        self.hdri_out = self.hdri_out.saturating_sub(1);
        if seq != self.hdri_want {
            return; // a newer file was asked for since
        }
        let choice = self.hdri_choice.take();
        match result {
            Ok(env) => {
                // The picker's request is still the latest background choice: nothing since moved the count or the mode.
                if choose && choice == Some((self.bg_actions, self.look.mode)) {
                    self.look.mode = BgMode::Hdri;
                }
                self.hdri = Some((path.clone(), env.clone()));
                self.hdri_saved = None;
                self.hdri_accepted = Some((path, env));
            }
            Err(e) => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into(),
                );
                self.notice = Some(format!("HDRI file {name} not used: {e}"));
                // The saved file that failed is not offered by name any more.
                if !choose && self.hdri_saved.as_ref() == Some(&path) {
                    self.hdri_saved = None;
                }
                if self.hdri.is_none() && self.look.mode == BgMode::Hdri {
                    self.look.mode = BgMode::Solid;
                }
            }
        }
    }

    /// Effects and particles are to be seen: switched on, not in a debug view, and not all failed.
    pub fn draws_effects(&self) -> bool {
        self.look.effects && self.debug == DebugView::Lit && self.effects != Some((0, 0))
    }

    pub fn debug(&self) -> DebugView {
        self.debug
    }

    /// The debug view selector (GJ8). The render thread applies it without a new load of the content.
    pub fn set_debug(&mut self, d: DebugView) {
        if self.debug == d {
            return;
        }
        self.debug = d;
        if let Some(t) = &self.thread {
            if t.send(V3Cmd::SetDebug(d)).is_ok() {
                self.reconf_sent += 1;
            }
        }
    }

    /// The views the selector and the V key offer: Lit always; each other view when render3d supports
    /// debug views and at least one loaded shape has that term (`Availability` not `None`).
    pub fn offered(&self) -> Vec<DebugView> {
        DebugView::ALL
            .into_iter()
            .filter(|d| match d.output() {
                DebugOutput::Lit => true,
                o => {
                    self.debug_support
                        && self
                            .shapes
                            .iter()
                            .any(|s| o.availability(&s.material) != Availability::None)
                }
            })
            .collect()
    }

    /// The stand-in a view uses for some loaded shape, for the hover text.
    pub fn stand_in(&self, d: DebugView) -> Option<&'static str> {
        self.shapes
            .iter()
            .find_map(|s| match d.output().availability(&s.material) {
                Availability::StandIn(n) => Some(n),
                _ => None,
            })
    }

    /// Copy image (Ctrl+Shift+C): the last frame's RGBA8 to `put` (the clipboard), and the status note.
    pub fn copy_image(&mut self, put: impl FnOnce(usize, usize, &[u8]) -> Result<(), String>) {
        let Some(f) = &self.frame else {
            self.status = Some("Nothing to copy yet".into());
            return;
        };
        let (ok, text) = match put(f.width as usize, f.height as usize, &f.rgba) {
            Ok(()) => (true, format!("Copied 3D view ({}×{})", f.width, f.height)),
            Err(e) => (false, format!("Copy failed: {e}")),
        };
        self.notices.push((ok, text.clone()));
        self.status = Some(text);
    }

    /// The copy results since the last call: (copied, text).
    pub fn take_notices(&mut self) -> Vec<(bool, String)> {
        std::mem::take(&mut self.notices)
    }

    /// The panel wants a `w × h` frame of the current content and orbit: loads and renders only what changed.
    pub fn request_frame(&mut self, w: u32, h: u32) {
        if matches!(self.state, V3State::Error(_)) {
            return;
        }
        if self.content.as_ref().is_some_and(Content::le_mesh) {
            return;
        }
        if self.content.is_none() || w == 0 || h == 0 || !self.ensure_thread() {
            return;
        }
        let Some(thread) = self.thread.clone() else {
            return;
        };
        if self.need_load {
            self.need_load = false;
            let id = self.id();
            let cmd = self
                .content
                .as_ref()
                .expect("content checked above")
                .load_cmd(id, &self.profiles);
            if self.load_variant != self.load_variant_sent
                && thread
                    .send(V3Cmd::SetLoadVariant(self.load_variant))
                    .is_ok()
            {
                self.load_variant_sent = self.load_variant;
            }
            if thread.send(cmd).is_ok() {
                // A queued Render is dropped by the thread when this load reaches it, with no reply.
                self.render_done = self.render_sent;
                self.pending_load = Some(id);
                self.state = V3State::Rendering;
            }
            return;
        }
        let (Some(loaded), None) = (self.loaded, self.pending_load) else {
            return;
        };
        if !self.renderable() {
            self.drop_picture();
            return;
        }
        if self.held_frame || self.report.as_ref().is_some_and(|r| r.le_mesh) {
            return;
        }
        let camera = self.orbit.camera(self.bounds);
        let mut look = self.look;
        look.effects &= !self.solo;
        look.collision &= !self.solo;
        let (time, particles) = self.clock.map_or((1.0, 0.0), |c| (c.t, c.particles));
        let want = (camera, w, h, loaded, look, (time, particles));
        let env = match look.mode {
            BgMode::Hdri => self.hdri.as_ref().map(|(_, e)| e.clone()),
            BgMode::Solid | BgMode::Gradient => None,
        };
        let same_env = match (&self.last_env, &env) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if self.last_sent == Some(want) && same_env {
            return;
        }
        let id = self.id();
        if thread
            .send(V3Cmd::Render {
                id,
                camera,
                w,
                h,
                look,
                time,
                particles,
                env: env.clone(),
            })
            .is_ok()
        {
            self.last_sent = Some(want);
            self.last_env = env;
            self.render_sent = id;
            self.state = V3State::Rendering;
        }
    }

    /// Nothing is left to draw (Note KP), so no frame comes that would replace the picture. A held one goes only when
    /// the shapes themselves say so: a failed reload also has nothing to draw.
    fn drop_picture(&mut self) {
        let hidden = |s: &ShapeInfo| s.status == ShapeStatus::Hidden;
        let all_hidden = !self.shapes.is_empty() && self.shapes.iter().all(hidden);
        if self.held_frame && !all_hidden {
            return;
        }
        self.held_frame = false;
        self.frame = None;
        self.last_sent = None;
    }

    /// Something may be drawn. Parsed/Builtin content follows the current shapes: any not Hidden (a Failed shape keeps its old draw or draws nothing, and a compile failure must never freeze the panel); an edit can un-hide or repair the
    /// only shape); until the first `Shapes` reply the load report decides. Mesh: the load report.
    fn renderable(&self) -> bool {
        let report = self.report.as_ref();
        if self.look.collision && !self.solo && report.is_some_and(|r| r.collision > 0) {
            return true;
        }
        let n = report.map_or(0, |r| r.shapes);
        match self.content {
            Some(Content::Parsed { .. } | Content::Builtin { .. }) if !self.shapes.is_empty() => {
                let effects = self.effects.is_some_and(|(d, w)| d + w > 0);
                self.shapes.iter().any(|s| s.status != ShapeStatus::Hidden)
                    || (effects && !self.solo)
            }
            _ => n > 0,
        }
    }

    /// Drain replies. True when anything changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = self.poll_profiles();
        for d in self.picker.take() {
            changed = true;
            if let (crate::model::picker::PickerPurpose::HdriFile, Some(p)) = (d.purpose, d.path) {
                self.load_hdri(p, true);
            }
        }
        while let Ok(msg) = self.rx.try_recv() {
            changed = true;
            match msg {
                WorkerMsg::Viewport3d(r) => self.handle(r),
                WorkerMsg::Panicked { message, .. } => {
                    self.thread = None;
                    self.pending_load = None;
                    self.render_done = self.render_sent;
                    self.edits_done = self.edits_sent;
                    self.reconf_done = self.reconf_sent;
                    self.state =
                        V3State::Error(format!("internal error in the 3D preview: {message}"));
                }
                _ => {}
            }
        }
        if self.state == V3State::Rendering && !self.busy() {
            self.state = V3State::Ready;
        }
        // Work ended (replies are applied here): the next work starts its own spinner delay, drawn or not.
        if !self.busy() {
            self.busy_since = None;
        }
        changed
    }

    /// Applies one reply (what `poll` does with each message; public for tests).
    pub fn handle(&mut self, r: V3Reply) {
        match r {
            V3Reply::Ready { adapter, warp } => self.adapter = Some((adapter, warp)),
            V3Reply::Failed(e) => {
                self.thread = None;
                self.pending_load = None;
                self.render_done = self.render_sent;
                self.edits_done = self.edits_sent;
                self.reconf_done = self.reconf_sent;
                self.state = V3State::Error(format!("3D preview unavailable: {e}"));
            }
            V3Reply::Loaded { id, report, bounds } => {
                if self.pending_load == Some(id) {
                    // A reload of the same mesh (shaders or features changed) keeps its id. When its permutations
                    // fail or are still compiling, the last frame stays (Review Focus #3).
                    let reload = self.loaded == Some(id) || self.kept_view;
                    let reload_failed = reload && !report.compile_errors.is_empty();
                    // Programs still compiling after a reload: load_parsed dropped the old draws, so the old
                    // image is all that is left to show (held until the new content is ready).
                    let reload_pending = reload && report.pending > 0;
                    self.pending_load = None;
                    self.loaded = Some(id);
                    self.held_frame = (reload_failed || reload_pending) && self.frame.is_some();
                    if (report.le_mesh || report.shapes == 0) && !reload_failed {
                        self.frame = None;
                    }
                    self.report = Some(report);
                    self.bounds = bounds;
                    self.last_sent = None;
                } else if self.loaded == Some(id) && self.pending_load.is_none() {
                    // Reloaded after a device rebuild: same mesh, fresh report.
                    self.report = Some(report);
                    self.bounds = bounds;
                }
            }
            V3Reply::LateWarnings(id, w) => {
                if self.loaded == Some(id) {
                    if let Some(rep) = &mut self.report {
                        rep.warnings.extend(w);
                    }
                }
            }
            V3Reply::Frame {
                frame,
                #[cfg(feature = "test-hooks")]
                timing,
            } => {
                self.render_done = self.render_done.max(frame.id);
                if self.loaded.is_some() && self.pending_load.is_none() {
                    self.render_error = None;
                    self.frame = Some(frame);
                    #[cfg(feature = "test-hooks")]
                    {
                        self.timing = Some(timing);
                    }
                }
            }
            V3Reply::Refresh {
                frame,
                #[cfg(feature = "test-hooks")]
                timing,
            } => {
                // Not an answered Render: render_done is untouched. Ignored while the old image is held.
                if self.loaded.is_some() && self.pending_load.is_none() && !self.held_frame {
                    self.render_error = None;
                    self.frame = Some(frame);
                    #[cfg(feature = "test-hooks")]
                    {
                        self.timing = Some(timing);
                    }
                }
            }
            V3Reply::Notice(text) => self.notice = Some(text),
            V3Reply::Hdri {
                seq,
                path,
                choose,
                result,
            } => self.hdri_loaded(seq, path, choose, result),
            V3Reply::RenderError { id, message } => {
                self.render_done = self.render_done.max(id);
                if self.loaded.is_some() && self.pending_load.is_none() {
                    self.render_error = Some(message);
                }
            }
            V3Reply::Reconfigured(n) => {
                self.reconf_done = (self.reconf_done + n).min(self.reconf_sent)
            }
            V3Reply::Effects { drawing, waiting } => {
                if self.pending_load.is_none() && self.loaded.is_some() {
                    self.effects = Some((drawing, waiting));
                }
            }
            V3Reply::Shapes(s) => {
                // Only for the loaded content: a reply for content replaced since is dropped.
                if self.pending_load.is_none() && self.loaded.is_some() {
                    let first_time = |x: &ShapeInfo| {
                        matches!(
                            x.status,
                            ShapeStatus::Pending {
                                showing_previous: false
                            }
                        )
                    };
                    let (drawing, waiting) = self.effects.unwrap_or_default();
                    if (drawing > 0 || s.iter().any(|x| x.status == ShapeStatus::Drawing))
                        && waiting == 0
                        && !s.iter().any(first_time)
                    {
                        self.held_frame = false;
                    }
                    self.shapes = s;
                    // A load that leaves the current view not offered falls back to Lit.
                    if !self.offered().contains(&self.debug) {
                        self.set_debug(DebugView::Lit);
                    }
                }
            }
            V3Reply::MaterialSet { content, result } => {
                // A reply for content replaced since: its count was reset with the content.
                if self.loaded.or(self.pending_load) != Some(content) {
                    return;
                }
                self.edits_done = (self.edits_done + 1).min(self.edits_sent);
                match result {
                    // The kind is only recorded for the perf gate ("cbuffer edits only").
                    Ok(_kind) => {
                        #[cfg(feature = "test-hooks")]
                        self.edit_kinds.push(_kind);
                    }
                    Err(e) => self.render_error = Some(e),
                }
            }
            V3Reply::TextureSwap {
                content,
                path,
                result,
            } => {
                if self.loaded.or(self.pending_load) != Some(content) {
                    return;
                }
                if let Err(e) = result {
                    self.swap_errors.push(format!("{path}: {e}"));
                }
            }
            V3Reply::OffInPreview(off) => self.off_in_preview = off,
            V3Reply::DebugSupport(on) => {
                self.debug_support = on;
                if !on && self.debug.output() != DebugOutput::Lit {
                    self.set_debug(DebugView::Lit);
                    self.status = Some(DEBUG_UNSUPPORTED.into());
                }
            }
            // A reply for a layer turned off since is dropped.
            V3Reply::ProjectedMissing(p) if self.projected.is_some() => self.projected_missing = p,
            V3Reply::ProjectedMissing(_) => {}
        }
    }
}

impl Default for Viewport3d {
    fn default() -> Self {
        Self::new()
    }
}

/// A material-only edit can stay on the loaded scene only if it still asks for the same profile.
pub(super) fn profile_changed(a: &MaterialState, b: &MaterialState) -> bool {
    (matches!(a.shader_type, 4 | 5) || matches!(b.shader_type, 4 | 5))
        && (a.shader_type != b.shader_type
            || !a
                .slots
                .iter()
                .take(2)
                .map(|p| &p.norm)
                .eq(b.slots.iter().take(2).map(|p| &p.norm)))
}

const PROFILE_LIMIT: u64 = 1024 * 1024;

fn check_size(n: u64) -> Result<(), String> {
    if n > PROFILE_LIMIT {
        Err("the material file exceeds 1 MiB".into())
    } else {
        Ok(())
    }
}

fn loose_profile(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    check_size(len)?;
    // Keep the bound even if another program grows the file after the length check.
    let mut bytes = vec![0; len as usize];
    f.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    if f.metadata().map_err(|e| e.to_string())?.len() != len {
        return Err("profile changed while reading".into());
    }
    Ok(bytes)
}

type Stamp = (u64, std::time::SystemTime);
type ProfileBytes = Arc<Result<Vec<u8>, String>>;

struct ProfileArchive {
    stamp: Stamp,
    archive: vfs::archive::Archive,
    names: HashMap<String, usize>,
}

impl ProfileArchive {
    fn open(path: &Path, stamp: Stamp) -> Result<Self, String> {
        let archive = vfs::archive::Archive::open(path).map_err(|e| e.to_string())?;
        let names = (0..archive.items().len())
            .map(|i| (nif::path::canon_mesh(&archive.stored_name(i)), i))
            .collect();
        Ok(Self {
            stamp,
            archive,
            names,
        })
    }

    fn read(&self, norm: &str) -> Result<Vec<u8>, String> {
        let i = *self.names.get(norm).ok_or("not in the archive")?;
        let sizes = self.archive.sizes(i).map_err(|e| e.to_string())?;
        check_size(sizes.decoded)?;
        check_size(sizes.stored)?;
        self.archive.read(i).map_err(|e| e.to_string())
    }
}

#[derive(Default)]
struct ProfileReader {
    archives: HashMap<PathBuf, ProfileArchive>,
    files: HashMap<String, (PathBuf, Stamp, ProfileBytes)>,
    #[cfg(test)]
    indexed: usize,
}

impl ProfileReader {
    fn read(&mut self, norm: &str, path: &Path, packed: bool) -> Result<ProfileBytes, String> {
        let meta = path.metadata().map_err(|e| e.to_string())?;
        let stamp = (meta.len(), meta.modified().map_err(|e| e.to_string())?);
        if let Some((source, old, bytes)) = self.files.get(norm) {
            if source == path && *old == stamp {
                return Ok(bytes.clone());
            }
        }
        let bytes = if packed {
            if self.archives.get(path).is_none_or(|a| a.stamp != stamp) {
                self.archives
                    .insert(path.to_owned(), ProfileArchive::open(path, stamp)?);
                #[cfg(test)]
                {
                    self.indexed += 1;
                }
            }
            self.archives[path].read(norm)?
        } else {
            loose_profile(path)?
        };
        let bytes = Arc::new(Ok(bytes));
        self.files
            .insert(norm.to_owned(), (path.to_owned(), stamp, bytes.clone()));
        Ok(bytes)
    }

    fn resolve(&mut self, db: &Path, paths: Vec<String>) -> Result<SkinFiles, String> {
        let store = modscan::store::Store::open_read_only(db).map_err(|e| e.to_string())?;
        let find = |p: &str| store.texture_location(p).map_err(|e| e.to_string());
        let mut map = HashMap::new();
        for norm in paths {
            let Some((kind, root)) = find(&norm)? else {
                continue;
            };
            let packed = kind == modscan::store::KIND_BSA;
            let path = if packed {
                PathBuf::from(root)
            } else {
                Path::new(&root).join(&norm)
            };
            let bytes = self
                .read(&norm, &path, packed)
                .unwrap_or_else(|e| Arc::new(Err(format!("{norm} ({}): {e}", path.display()))));
            // The renderer owns precedence, defaults and parse diagnostics (Note ON).
            if let Ok(b) = bytes.as_ref() {
                if let Ok(file) = render3d::skin_file::parse(b) {
                    for t in file.textures.into_iter().flatten() {
                        if let Some((k, r)) = find(&t)? {
                            map.insert(t.clone(), FileSource::from_store(k, &r, &t));
                        }
                    }
                }
            }
            map.insert(norm, FileSource::Profile(bytes));
        }
        Ok(map)
    }
}

type SkinFiles = HashMap<String, FileSource>;

fn read_source(src: &FileSource, bsas: &FileReader) -> Result<Vec<u8>, String> {
    match src {
        FileSource::Profile(r) => r.as_ref().clone(),
        FileSource::Loose(p) if p.to_str().is_some_and(|p| p.ends_with(".csskin.json")) => {
            loose_profile(p).map_err(|e| format!("{}: {e}", p.display()))
        }
        FileSource::Bsa { archive, norm } if norm.ends_with(".csskin.json") => bsas
            .profiles
            .borrow_mut()
            .read(norm, archive, true)?
            .as_ref()
            .clone(),
        FileSource::Loose(p) => std::fs::read(p).map_err(|e| format!("{}: {e}", p.display())),
        FileSource::Memory { bytes, .. } => Ok(bytes.to_vec()),
        FileSource::Optional(s) => read_source(s, bsas),
        FileSource::Bsa { archive, norm } => {
            let mut map = bsas.archives.borrow_mut();
            let idx = map.entry(archive.clone()).or_insert_with(|| {
                vfs::bsa::Bsa::open(archive)
                    .map_err(|e| e.to_string())
                    .map(|b| {
                        let names = b
                            .entries
                            .iter()
                            .enumerate()
                            .map(|(i, e)| (e.norm.clone(), i))
                            .collect();
                        BsaIndex { bsa: b, names }
                    })
            });
            let idx = idx
                .as_ref()
                .map_err(|e| format!("{}: cannot open the archive: {e}", archive.display()))?;
            let i = *idx
                .names
                .get(norm)
                .ok_or_else(|| format!("{norm}: not in {}", archive.display()))?;
            idx.bsa
                .read(&idx.bsa.entries[i])
                .map_err(|e| format!("{norm} in {}: {e}", archive.display()))
        }
    }
}

/// The bytes of one file (a fresh BSA index per call): for workers that read a single NIF.
pub fn read_file(src: &FileSource) -> Result<Vec<u8>, String> {
    FileReader::default().read(src)
}

/// Reads files and keeps each archive it opened indexed, for a worker that reads many NIFs.
#[derive(Default)]
pub struct FileReader {
    archives: RefCell<HashMap<PathBuf, Result<BsaIndex, String>>>,
    profiles: RefCell<ProfileReader>,
}

impl FileReader {
    pub fn read(&self, src: &FileSource) -> Result<Vec<u8>, String> {
        read_source(src, self)
    }

    /// Archives opened so far (tests).
    pub fn archives(&self) -> usize {
        self.archives.borrow().len() + self.profiles.borrow().archives.len()
    }
}

struct BsaIndex {
    bsa: vfs::bsa::Bsa,
    names: HashMap<String, usize>,
}

impl Drop for Viewport3d {
    fn drop(&mut self) {
        if let Some(t) = &self.thread {
            let _ = t.send(V3Cmd::Quit);
        }
    }
}

/// Whether the file at `path` is over `max` bytes, by its metadata: an oversized skin detail map is not read.
pub(crate) fn oversized(path: &Path, max: u64) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() > max)
}

/// CS's limit on a game resource it reads (`Skin/Editor/Files.cpp`).
pub(crate) const DETAIL_MAX: u64 = 512 << 20;

/// [`read_source`] that keeps the last file on this thread and reads it again only when its size or date changes:
/// Community Shaders' skin detail map is not read for every mesh (Note OT).
fn read_kept(src: &FileSource, bsas: &FileReader, max: u64) -> Result<Vec<u8>, String> {
    type Stamp = (PathBuf, u64, Option<std::time::SystemTime>);
    thread_local! {
        static KEPT: RefCell<Option<(Stamp, Vec<u8>)>> = const { RefCell::new(None) };
    }
    let file: &FileSource = match src {
        FileSource::Optional(s) => s,
        s => s,
    };
    let path = match file {
        FileSource::Loose(p) if oversized(p, max) => {
            return Err(format!("{}: too large", p.display()))
        }
        FileSource::Loose(p) => p,
        FileSource::Bsa { archive, .. } => archive,
        _ => return read_source(file, bsas),
    };
    let Ok(m) = std::fs::metadata(path) else {
        return read_source(file, bsas);
    };
    let stamp = (path.clone(), m.len(), m.modified().ok());
    let kept = KEPT.with_borrow(|k| k.as_ref().filter(|k| k.0 == stamp).map(|k| k.1.clone()));
    if let Some(bytes) = kept {
        return Ok(bytes);
    }
    let bytes = read_source(file, bsas)?;
    KEPT.set(Some((stamp, bytes.clone())));
    Ok(bytes)
}

/// The texture resolver over `map` (canonical path → bytes); read errors are collected in `errors`.
fn resolver<'a>(
    map: &'a HashMap<String, FileSource>,
    bsas: &'a FileReader,
    errors: &'a RefCell<Vec<String>>,
) -> impl Fn(&str) -> Option<Vec<u8>> + 'a {
    move |norm: &str| {
        let src = map.get(norm)?;
        let read = match norm {
            nif::path::CS_SKIN_DETAIL => read_kept(src, bsas, DETAIL_MAX),
            _ => read_source(src, bsas),
        };
        match read {
            Ok(b) => Some(b),
            Err(_) if matches!(src, FileSource::Optional(_)) => None,
            Err(e) => {
                errors.borrow_mut().push(e);
                None
            }
        }
    }
}

/// Loads `c`, then applies the material edits made since its load again (a reload after a shaders, features or
/// device change keeps them).
fn load(r: &mut Renderer, c: &Content, edits: &BTreeMap<ShapeId, MaterialState>) -> LoadReport {
    let bsas = FileReader::default();
    let errors = RefCell::new(vec![]);
    let textures = resolver(c.textures(), &bsas, &errors);
    let mut rep = match c {
        Content::Mesh(spec) => match read_source(&spec.nif, &bsas) {
            Ok(nif) => r.load_parsed_sync(&spec.parse(&nif), &textures),
            Err(e) => {
                // Note IW6: empty the renderer, or its reply carries the previous mesh's shapes and bounds.
                r.load_parsed_sync(&render3d::ParsedNif::default(), &textures);
                return LoadReport {
                    errors: vec![format!("NIF: {e}")],
                    ..Default::default()
                };
            }
        },
        Content::Parsed { nif, .. } => r.load_parsed(nif, &textures),
        Content::Builtin {
            shape, material, ..
        } => r.load_builtin(*shape, material.clone(), &textures),
    };
    for (id, m) in edits {
        if let Err(e) = r.set_material(*id, m.clone(), &textures) {
            rep.errors.push(e);
        }
    }
    drop(textures);
    rep.errors.extend(errors.into_inner());
    rep
}

/// The render thread's texture state (P1-B A/B): the variant the load resolver's bytes count as, and the swaps and
/// flips made since the content's own load. A device rebuild loads the content's own
/// bytes again, so they are applied again, exactly as `edits` are. A device rebuild drops the renderer's texture
/// cache, so the log holds both variants of every path swapped.
#[derive(Default)]
struct TexState {
    load: Variant,
    swaps: BTreeMap<(String, Variant), Arc<Vec<u8>>>,
    active: BTreeMap<String, Variant>,
}

impl TexState {
    fn clear_log(&mut self) {
        self.swaps.clear();
        self.active.clear();
    }

    /// Swaps first, then flips (the order the set preview sends them). A failure here would have failed the
    /// original swap too, which was reported then, unless the original failed only because the device was gone
    /// ([`log_for_replay`]).
    fn replay(&self, r: &mut Renderer) {
        for ((path, v), bytes) in &self.swaps {
            let _ = r.replace_texture(path, bytes, *v);
        }
        for (path, v) in &self.active {
            r.set_texture_variant(path, *v);
        }
    }
}

enum TexCmd {
    Swap {
        path: String,
        bytes: Arc<Vec<u8>>,
        variant: Variant,
    },
    Flip {
        path: String,
        variant: Variant,
    },
}

/// [`load`] with the texture state, the skin card's picks and the places: the load variant first, the picks, the logged
/// swaps and flips and the places after.
fn load_all(
    r: &mut Renderer,
    c: &Content,
    edits: &BTreeMap<ShapeId, MaterialState>,
    tex: &TexState,
    skins: &SkinPreviews,
    places: &[Place],
) -> LoadReport {
    r.set_load_variant(tex.load);
    let mut rep = load(r, c, edits);
    for (id, e) in skins {
        rep.errors.extend(apply_skin(r, c, *id, Some(e)));
    }
    tex.replay(r);
    r.set_places(places);
    rep
}

/// One shape's skin card picks on the loaded content (`None`: back to the shape as loaded), resolved through the
/// content's texture map plus the picks' own sources. Returns the read errors; a shape this content lacks (picks
/// made for another model) is skipped.
fn apply_skin(r: &mut Renderer, c: &Content, id: ShapeId, e: Option<&SkinEntry>) -> Vec<String> {
    let mut map = c.textures().clone();
    if let Some(e) = e {
        map.extend(e.sources.iter().cloned());
    }
    let bsas = FileReader::default();
    let errors = RefCell::new(vec![]);
    let preview = e.map(|e| e.preview.clone()).unwrap_or_default();
    let _ = r.set_skin_preview(id, preview, &resolver(&map, &bsas, &errors));
    errors.into_inner()
}

/// Whether a swap or material edit goes in the replay log: on success, and on a lost device, since the rebuild
/// that follows replays the log onto the new device (trace-debug #14).
fn log_for_replay<T>(r: &Result<T, String>) -> bool {
    r.as_ref().map_or_else(
        |e| e.starts_with(render3d::device::DEVICE_REMOVED),
        |_| true,
    )
}

/// One material edit on the loaded content.
fn edit(r: &mut Renderer, c: &Content, id: ShapeId, m: MaterialState) -> Result<EditKind, String> {
    let bsas = FileReader::default();
    let errors = RefCell::new(vec![]);
    let textures = resolver(c.textures(), &bsas, &errors);
    r.set_material(id, m, &textures)
}

/// The render thread: owns the `Renderer` and the compile pool; batches queued commands, applies material edits
/// after the load they follow, and draws only the latest camera. Compile results arrive on the same queue
/// (`V3Cmd::Compiled`, sent by the pool's sink), so a burst of them and a camera drag still collapse into one
/// render. A result that changes a shape makes a `Shapes` reply and, with no `Render` in the batch, a `Refresh`
/// frame from the last camera.
/// Sends `Reconfigured(n)` when dropped, so it follows every reply of the batch whatever way the batch ends.
struct ReconfAck<'a>(u64, &'a dyn Fn(V3Reply));

impl Drop for ReconfAck<'_> {
    fn drop(&mut self) {
        if self.0 > 0 {
            (self.1)(V3Reply::Reconfigured(self.0));
        }
    }
}

/// The scene time and the particles' seconds.
type Times = (f32, f32);

/// The camera, size, look, times and HDRI of the last frame drawn.
type DrawnView = (
    Camera,
    u32,
    u32,
    Look,
    Times,
    Option<Arc<render3d::hdri::Environment>>,
);

fn render_loop(
    rx: Receiver<V3Cmd>,
    self_tx: Sender<V3Cmd>,
    tx: &Sender<WorkerMsg>,
    source: render3d::ShaderSource,
    cache: PathBuf,
    features: bool,
) {
    let send = |r: V3Reply| {
        let _ = tx.send(WorkerMsg::Viewport3d(r));
    };
    let make = |features: bool| -> Result<Renderer, String> {
        let mut r = Renderer::with_source(source.clone(), cache.clone())?;
        r.set_async_compile(true);
        // AU3: render3d's fill (GUI suggestions item 3): colour slots only, so a missing normal no longer tints.
        r.set_missing_texture(Some([255, 0, 255, 255]));
        r.set_features_on(features);
        Ok(r)
    };
    let send_shapes = |r: &Renderer| {
        let (drawing, waiting) = r.effect_counts();
        send(V3Reply::Effects { drawing, waiting });
        send(V3Reply::Shapes(r.shapes()));
    };
    let loaded = |r: &Renderer, id: u64, report: LoadReport| {
        send(V3Reply::Loaded {
            id,
            report,
            bounds: r.bounds(),
        });
        send_shapes(r);
    };
    let mut r = match make(features) {
        Ok(r) => r,
        Err(e) => return send(V3Reply::Failed(e)),
    };
    send(V3Reply::Ready {
        adapter: r.gpu().adapter.clone(),
        warp: r.gpu().warp,
    });
    send(V3Reply::OffInPreview(r.off_in_preview()));
    send(V3Reply::DebugSupport(r.debug_supported()));
    let pool = CompilePool::new(render3d::pool::WORKERS, move |d| {
        let _ = self_tx.send(V3Cmd::Compiled(d));
    });
    // Jobs queued by a load or an edit go to the workers.
    let pump = |r: &mut Renderer| {
        for job in r.take_jobs() {
            pool.submit(job);
        }
    };
    // After a device loss: a new device (maybe WARP) under the same renderer state (shaders, features and the
    // compiled programs are kept, so nothing recompiles), `Ready`, the last content loaded again with its
    // edits, and its `Loaded`. Err when no device can be made at all.
    let rebuild = |r: &mut Renderer,
                   last: &Option<(u64, Content)>,
                   edits: &BTreeMap<ShapeId, MaterialState>,
                   tex: &TexState,
                   skins: &SkinPreviews,
                   places: &[Place]|
     -> Result<(), String> {
        r.rebuild_device_on(Gpu::new()?)?;
        send(V3Reply::Ready {
            adapter: r.gpu().adapter.clone(),
            warp: r.gpu().warp,
        });
        if let Some((id, c)) = last {
            let report = load_all(r, c, edits, tex, skins, places);
            loaded(r, *id, report);
        }
        Ok(())
    };
    let mut last: Option<(u64, Content)> = None;
    // Material edits applied to `last` since its load.
    let mut edits: BTreeMap<ShapeId, MaterialState> = BTreeMap::new();
    // The places last set on `last`.
    let mut placed: Vec<Place> = vec![];
    let mut tex = TexState::default();
    // The last camera, size and look drawn: what a compile-triggered refresh renders with.
    let mut view: Option<DrawnView> = None;
    let mut refresh_id: u64 = 1 << 62;
    let mut backdrop_told: Option<String> = None;
    // The deferred failure last reported (`Renderer::deferred_error`), so a late fallback is told once.
    let mut deferred_told: Option<String> = None;
    // The look's deferred choice (the last SetDeferred): a features change retries it after a fallback (D-P36). A failed retry is told by the check after render only when its error is new.
    let mut want_deferred = false;
    #[cfg(feature = "test-hooks")]
    let mut lose_device = false;
    // A material-object layer not applied yet: it waits for content, whose texture map resolves its textures.
    let mut layer_due: Vec<Option<ProjectedLayer>> = vec![];
    // The skin card's picks (Note GN): applied after every load of `last`.
    let mut skins: Arc<SkinPreviews> = Arc::default();
    while let Ok(first) = rx.recv() {
        let mut skins_due: Option<Arc<SkinPreviews>> = None;
        // Dropped at the end of the batch, after every other reply: answers each features/settings command.
        let mut ack = ReconfAck(0, &send);
        let mut reload = false;
        let mut render = None;
        let mut compiled_changed = false;
        // A settings or features change: cbuffers rewritten, programs maybe swapped or queued; no reload.
        let mut restyled = false;
        let mut debug_changed = false;
        let mut pending: Vec<(u64, ShapeId, MaterialState)> = vec![];
        let mut moved: Option<(u64, Vec<Place>)> = None;
        let mut tex_cmds: Vec<TexCmd> = vec![];
        for c in std::iter::once(first).chain(rx.try_iter()) {
            let content = match c {
                V3Cmd::Quit => return,
                #[cfg(feature = "test-hooks")]
                V3Cmd::LoseDevice => {
                    lose_device = true;
                    None
                }
                V3Cmd::Compiled(done) => {
                    compiled_changed |= r.apply_compiled(done);
                    None
                }
                V3Cmd::SetFeatures(on) => {
                    r.set_features_on(on);
                    if want_deferred && !r.deferred() {
                        let _ = r.set_deferred(true);
                    }
                    restyled = true;
                    ack.0 += 1;
                    None
                }
                V3Cmd::SetDeferred(on) => {
                    want_deferred = on;
                    if on {
                        deferred_told = None; // turning it on reports a failure again (D-P33)
                    }
                    if let Err(e) = r.set_deferred(on) {
                        deferred_told = Some(e.clone());
                        send(V3Reply::Notice(e));
                    }
                    restyled = true;
                    ack.0 += 1;
                    None
                }
                V3Cmd::SkinFiles {
                    content,
                    base,
                    files,
                } => {
                    ack.0 += 1;
                    if let Some((_, c)) = last.as_mut().filter(|(id, _)| *id == content) {
                        c.replace_profiles(base, &files);
                        reload = true;
                    }
                    None
                }
                V3Cmd::Load { id, spec } => Some((id, Content::Mesh(spec))),
                V3Cmd::LoadParsed { id, nif, textures } => Some((
                    id,
                    Content::Parsed {
                        key: id,
                        nif,
                        textures,
                    },
                )),
                V3Cmd::LoadBuiltin {
                    id,
                    shape,
                    material,
                    textures,
                } => Some((
                    id,
                    Content::Builtin {
                        key: id,
                        shape,
                        material,
                        textures,
                    },
                )),
                V3Cmd::SetMaterial {
                    content,
                    id,
                    material,
                } => {
                    pending.push((content, id, material));
                    None
                }
                V3Cmd::SetPlaces { content, places } => {
                    moved = Some((content, places));
                    None
                }
                V3Cmd::SetLoadVariant(v) => {
                    tex.load = v;
                    None
                }
                V3Cmd::SetProjectedLayer(l) => {
                    // Off then on stay two steps (Note GI17): only a None to Some change resolves the textures again.
                    // At most two are kept: whether an off came, then the final value.
                    match layer_due.last_mut() {
                        None => layer_due.push(l),
                        Some(_) if l.is_none() => layer_due = vec![None],
                        Some(prev @ Some(_)) => *prev = l,
                        Some(None) => layer_due.push(l),
                    }
                    None
                }
                V3Cmd::SetSkinPreviews(s) => {
                    skins_due = Some(s);
                    None
                }
                V3Cmd::SetDebug(d) => {
                    if r.debug_output() != d.output() {
                        match r.set_debug_output(d.output()) {
                            Ok(()) => debug_changed = true,
                            // Only a missing anchor refuses (R8): the model goes back to Lit.
                            Err(_) => send(V3Reply::DebugSupport(false)),
                        }
                    }
                    ack.0 += 1;
                    None
                }
                V3Cmd::SwapTexture {
                    path,
                    bytes,
                    variant,
                } => {
                    tex_cmds.push(TexCmd::Swap {
                        path,
                        bytes,
                        variant,
                    });
                    None
                }
                V3Cmd::SetTextureVariant { path, variant } => {
                    tex_cmds.push(TexCmd::Flip { path, variant });
                    None
                }
                V3Cmd::Render {
                    id,
                    camera,
                    w,
                    h,
                    look,
                    time,
                    particles,
                    env,
                } => {
                    render = Some((id, camera, w, h, look, (time, particles), env));
                    None
                }
            };
            if let Some(c) = content {
                // A new load drops the queued render and the edits made for the old content (the model reset its
                // counters when it replaced the content). Results already applied or still in flight for the old
                // content are keyed by program, not by shape: they only warm the memo.
                last = Some(c);
                view = None; // the camera was for the old content: no refresh frame until a Render for this one
                edits.clear();
                placed.clear();
                moved = None;
                pending.clear();
                tex_cmds.clear();
                tex.clear_log();
                render = None;
                reload = true;
            }
        }
        // Before a load in this batch, so the load builds every shape with the layer once.
        if let (false, Some((_, c))) = (layer_due.is_empty(), &last) {
            for l in layer_due.drain(..) {
                let bsas = FileReader::default();
                let errors = RefCell::new(vec![]);
                r.set_projected_layer(l, &resolver(c.textures(), &bsas, &errors));
                for e in errors.into_inner() {
                    send(V3Reply::Notice(e));
                }
                send(V3Reply::ProjectedMissing(r.projected_missing()));
            }
            // Shapes re-permuted or rewritten: report them and redraw from the last camera (a load does both itself).
            compiled_changed |= !reload;
        }
        // A load in this batch applies the whole map; otherwise only the shapes whose picks changed.
        if let Some(new) = skins_due {
            let changed: std::collections::BTreeSet<ShapeId> = skins
                .keys()
                .chain(new.keys())
                .filter(|id| skins.get(id) != new.get(id))
                .copied()
                .collect();
            skins = new;
            if let (false, Some((_, c))) = (reload, &last) {
                for id in changed {
                    for e in apply_skin(&mut r, c, id, skins.get(&id)) {
                        send(V3Reply::Notice(e));
                    }
                    compiled_changed = true;
                }
            }
        }
        if reload {
            if let Some((id, c)) = &last {
                let report = load_all(&mut r, c, &edits, &tex, &skins, &placed);
                if r.gpu().is_removed() {
                    // Lost during the load: rebuild and load again now; with no shapes no Render would follow to
                    // trigger the rebuild.
                    if let Err(e) = rebuild(&mut r, &last, &edits, &tex, &skins, &placed) {
                        return send(V3Reply::Failed(e));
                    }
                } else {
                    loaded(&r, *id, report);
                }
            }
        }
        let pending_was_empty = pending.is_empty();
        if !pending.is_empty() {
            if let Some((lid, c)) = &last {
                for (content, id, m) in pending {
                    if content != *lid {
                        continue;
                    }
                    let result = edit(&mut r, c, id, m.clone());
                    if log_for_replay(&result) {
                        edits.insert(id, m);
                    }
                    send(V3Reply::MaterialSet { content, result });
                }
                send_shapes(&r);
            }
        }
        if let (Some((content, places)), Some((lid, _))) = (moved, &last) {
            if content == *lid {
                r.set_places(&places);
                placed = places;
            }
        }
        let swapped = !tex_cmds.is_empty();
        if swapped {
            if let Some((lid, _)) = &last {
                for t in tex_cmds {
                    match t {
                        TexCmd::Swap {
                            path,
                            bytes,
                            variant,
                        } => {
                            let result = r.replace_texture(&path, &bytes, variant).map(|_| ());
                            if log_for_replay(&result) {
                                tex.swaps.insert((path.clone(), variant), bytes);
                            }
                            send(V3Reply::TextureSwap {
                                content: *lid,
                                path,
                                result,
                            });
                        }
                        TexCmd::Flip { path, variant } => {
                            r.set_texture_variant(&path, variant);
                            tex.active.insert(path, variant);
                        }
                    }
                }
            }
        }
        pump(&mut r);
        // After the batch's loads and edits: what the renderer found belongs to the load it now holds.
        let late = r.take_late_warnings();
        if let (false, Some((lid, _))) = (late.is_empty(), &last) {
            send(V3Reply::LateWarnings(*lid, late));
        }
        if restyled {
            send(V3Reply::OffInPreview(r.off_in_preview()));
        }
        // Redraw from the last camera, and report the shapes (now pending or swapped) like a landed program.
        compiled_changed |= restyled || debug_changed;
        // A landed program changed a shape and nothing above reported it: tell the panel.
        // Sent after the refresh frame: the panel stays busy (Pending) until it reads this, so it also reads the frame.
        let shapes_due = compiled_changed && !reload && pending_was_empty;
        let (id, camera, w, h, look, time, env, refresh) = match (render, view.clone()) {
            (Some((id, camera, w, h, look, time, env)), _) => {
                (id, camera, w, h, look, time, env, false)
            }
            (None, Some((camera, w, h, look, time, env))) if compiled_changed => {
                refresh_id += 1;
                (refresh_id, camera, w, h, look, time, env, true)
            }
            _ => {
                if shapes_due {
                    send_shapes(&r);
                }
                continue;
            }
        };
        let mut scene = look.scene(camera, r.bounds(), env.as_ref());
        view = Some((camera, w, h, look, time, env));
        (scene.time, scene.particles) = time;
        let mut result = r.render(&scene, w, h);
        #[cfg(feature = "test-hooks")]
        if std::mem::take(&mut lose_device) {
            result = Err(format!("{}: test", render3d::device::DEVICE_REMOVED));
        }
        if let Err(e) = &result {
            if e.starts_with(render3d::device::DEVICE_REMOVED) {
                // Device lost (TDR, driver update): a new device (maybe WARP), the content again, one retry.
                if let Err(e) = rebuild(&mut r, &last, &edits, &tex, &skins, &placed) {
                    return send(V3Reply::Failed(e));
                }
                backdrop_told = None;
                pump(&mut r);
                result = r.render(&scene, w, h);
            }
        }
        if let Some(e) = notice_once(&mut backdrop_told, r.backdrop_error()) {
            send(V3Reply::Notice(format!("Background unavailable: {e}")));
        }
        // Note IH3: the renderer tells each shadow resource it could not make once, and draws without those shadows.
        if let Some(e) = r.take_shadow_error() {
            send(V3Reply::Notice(format!("Shadows unavailable: {e}")));
        }
        // A features change can turn deferred off during render (late fallback).
        if let Some(e) = r.deferred_error() {
            if deferred_told.as_deref() != Some(e) {
                send(V3Reply::Notice(e.to_owned()));
            }
        }
        deferred_told = r.deferred_error().map(str::to_owned);
        match result {
            Ok(rgba) => {
                let frame = Arc::new(Frame {
                    width: w,
                    height: h,
                    rgba,
                    id,
                });
                #[cfg(feature = "test-hooks")]
                let timing = r.last_timing();
                if refresh {
                    send(V3Reply::Refresh {
                        frame,
                        #[cfg(feature = "test-hooks")]
                        timing,
                    });
                } else {
                    send(V3Reply::Frame {
                        frame,
                        #[cfg(feature = "test-hooks")]
                        timing,
                    });
                }
            }
            // A failed refresh is dropped: the next real Render reports the error with an id the model knows.
            Err(message) if !refresh => send(V3Reply::RenderError { id, message }),
            Err(_) => {}
        }
        if shapes_due {
            send_shapes(&r);
        }
    }
}

/// A failure that holds for as long as its cause does (`Renderer::backdrop_error`): `now` the first frame it shows,
/// or when it changes; nothing while it stays. Once it clears, `told` forgets it, so the same failure later is told
/// again.
fn notice_once(told: &mut Option<String>, now: Option<&str>) -> Option<String> {
    match now {
        None => {
            *told = None;
            None
        }
        Some(e) if told.as_deref() == Some(e) => None,
        Some(e) => {
            *told = Some(e.to_owned());
            Some(e.to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Note OT: the skin detail map is read again only when its size or date changes.
    #[test]
    fn the_skin_detail_map_is_read_once_per_change() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("detail.dds");
        std::fs::write(&p, b"one").unwrap();
        let src = FileSource::Optional(Box::new(FileSource::Loose(p.clone())));
        let read = || read_kept(&src, &FileReader::default(), 8).unwrap();
        assert_eq!(read(), b"one");
        // Same size and date: the kept bytes, so the file was not read.
        let date = std::fs::metadata(&p).unwrap().modified().unwrap();
        std::fs::write(&p, b"two").unwrap();
        let f = std::fs::File::options().write(true).open(&p).unwrap();
        f.set_modified(date).unwrap();
        assert_eq!(read(), b"one");
        std::fs::write(&p, b"three").unwrap();
        assert_eq!(read(), b"three");
        // Over the limit it is not read, and counts as absent.
        std::fs::write(&p, b"ninebytes").unwrap();
        assert!(read_kept(&src, &FileReader::default(), 8).is_err());
    }

    fn scene(key: u64, ty: u32, name: &str) -> Option<Content> {
        let mut material = MaterialState::builtin_default();
        material.shader_type = ty;
        material.set_slot_raw(0, name);
        Some(Content::Builtin {
            key,
            shape: Builtin::Sphere,
            material,
            textures: Arc::default(),
        })
    }

    fn skin_scene(key: u64) -> Option<Content> {
        scene(key, 5, "textures/head.dds")
    }

    #[test]
    fn csskin_a_stuck_reader_blocks_only_its_scene() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("scan.db");
        let _store = modscan::store::Store::open(&db).unwrap();
        let mut v = Viewport3d::new();
        v.set_content(skin_scene(1), false);
        let first = v.profile_reader.clone();
        let _held = first.lock().unwrap();
        v.read_profiles(Some(&db), &[]);
        assert!(v.busy());
        v.set_content(skin_scene(2), false);
        let second = v.profile_reader.clone();
        assert!(second.try_lock().is_ok(), "waiting on the old reader");
        v.read_profiles(Some(&db), &[]);
        let deadline = Instant::now() + Duration::from_secs(30);
        while v.busy() {
            assert!(Instant::now() < deadline);
            v.poll();
            std::thread::yield_now();
        }
        assert!(v.last_profiles.is_some());
        v.set_content(skin_scene(3), false);
        assert!(Arc::ptr_eq(&second, &v.profile_reader));
    }

    #[test]
    fn csskin_a_second_answer_replaces_the_renderers_profile() {
        let mut v = Viewport3d::new();
        v.set_content(skin_scene(1), false);
        let mut scene = v.content().unwrap().clone();
        let cmds = v.attach_test_thread();
        v.loaded = Some(42);
        let name = "textures/head.csskin.json";
        for byte in [Some(3), Some(7), None] {
            let mut answer = HashMap::new();
            if let Some(b) = byte {
                answer.insert(name.to_owned(), FileSource::Profile(Arc::new(Ok(vec![b]))));
            }
            v.refresh_profiles();
            profile_answer(&mut v, Ok(answer));
            let V3Cmd::SkinFiles {
                content,
                base,
                files,
            } = cmds.try_recv().unwrap()
            else {
                panic!()
            };
            assert_eq!(content, 42);
            scene.replace_profiles(base, &files);
            let bytes = scene.textures().get(name).map(|s| read_file(s).unwrap());
            assert_eq!(bytes, byte.map(|b| vec![b]));
        }
    }

    fn profile_answer(v: &mut Viewport3d, answer: Result<SkinFiles, String>) {
        let (tx, rx) = channel();
        v.profile_rx = Some(rx);
        tx.send(answer).unwrap();
        v.poll();
    }

    #[test]
    fn csskin_notice_ends_with_the_scene_refresh_or_success_only() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                crate::fonts::install_system_fonts(ctx).unwrap();
            })
            .build_ui_state(crate::ui::viewport3d::warnings, Viewport3d::new());
        let mut stale = vec![];
        for end in ["scene", "refresh", "success"] {
            let v = h.state_mut();
            v.set_content(skin_scene(1), false);
            v.handle(V3Reply::Notice("Other warning".into()));
            profile_answer(v, Err("busy".into()));
            h.run_steps(1);
            h.get_by_label("Skin profile: busy");
            let v = h.state_mut();
            match end {
                "scene" => v.set_content(None, false),
                "refresh" => v.refresh_profiles(),
                _ => profile_answer(v, Ok(HashMap::new())),
            }
            h.run_steps(1);
            if h.query_by_label("Skin profile: busy").is_some() {
                stale.push(end);
            }
            h.get_by_label("Other warning");
        }
        assert!(stale.is_empty(), "{stale:?}");
    }

    #[test]
    fn csskin_a_miss_ends_rendering_in_the_answer_poll() {
        let mut v = Viewport3d::new();
        v.set_content(skin_scene(1), false);
        let cmds = v.attach_test_thread();
        let (tx, rx) = channel();
        v.profile_rx = Some(rx);
        v.request_frame(64, 64);
        let V3Cmd::LoadBuiltin { id, .. } = cmds.try_recv().unwrap() else {
            panic!()
        };
        v.tx.send(WorkerMsg::Viewport3d(V3Reply::Loaded {
            id,
            report: Default::default(),
            bounds: None,
        }))
        .unwrap();
        v.poll();
        assert_eq!(v.state, V3State::Rendering);
        tx.send(Ok(HashMap::new())).unwrap();
        let changed = v.poll();
        assert_eq!(v.state, V3State::Ready);
        assert!(changed && !v.busy());
        assert!(cmds.try_recv().is_err());
    }

    #[test]
    fn csskin_drops_every_replaced_receiver() {
        let mut v = Viewport3d::new();
        let name = "textures/head.dds";
        let norm = "textures/head.csskin.json";
        let files = HashMap::from([(norm.to_owned(), FileSource::Profile(Arc::new(Ok(vec![3]))))]);
        for replacement in [
            scene(2, 5, name),
            scene(3, 4, name),
            scene(4, 5, "textures/body.dds"),
            None,
        ] {
            v.set_content(scene(1, 5, name), false);
            let (tx, rx) = channel();
            v.profile_rx = Some(rx);
            tx.send(Ok(files.clone())).unwrap();
            v.set_content(replacement, true);
            assert!(!v.poll_profiles());
            assert!(v.profiles.is_empty());
        }
    }

    #[test]
    fn csskin_rechecks_a_changed_source_and_retries_a_failed_read() {
        let dir = tempfile::tempdir().unwrap();
        let rel = "textures/head.csskin.json";
        let a = dir.path().join("a.csskin.json");
        let b = dir.path().join("b.csskin.json");
        let mut r = ProfileReader::default();
        assert!(r.read(rel, &a, false).is_err());
        std::fs::write(&a, b"first").unwrap();
        let first = r.read(rel, &a, false).unwrap();
        assert!(Arc::ptr_eq(&first, &r.read(rel, &a, false).unwrap()));
        std::fs::write(&a, b"changed").unwrap();
        assert_eq!(
            r.read(rel, &a, false).unwrap().as_deref().unwrap(),
            b"changed"
        );
        std::fs::write(&b, b"profile").unwrap();
        let time = a.metadata().unwrap().modified().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&b)
            .unwrap()
            .set_modified(time)
            .unwrap();
        assert_eq!(
            r.read(rel, &b, false).unwrap().as_deref().unwrap(),
            b"profile"
        );
    }

    #[test]
    fn csskin_two_profiles_share_one_index_until_the_archive_changes() {
        use std::io::Write;
        use vfs::bsa_write::{write_archive, Body, Entry, Layout, Tally};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("skins.bsa");
        let a = "textures/head.csskin.json";
        let b = "textures/head_n.csskin.json";
        let write = |data: &[u8]| {
            let mut t = Tally::new(Layout {
                compressed_default: false,
                embed_names: false,
                file_flags: 0,
            });
            for p in [a, b] {
                t.add(Entry {
                    name: p.replace('/', "\\"),
                    body: Body::Stored {
                        len: data.len() as u32,
                    },
                })
                .unwrap();
            }
            write_archive(&mut std::fs::File::create(&path).unwrap(), &t, |_, f| {
                f.write_all(data)
            })
            .unwrap();
        };
        let mut r = ProfileReader::default();
        write(b"old");
        for p in [a, b, a] {
            assert_eq!(r.read(p, &path, true).unwrap().as_deref().unwrap(), b"old");
        }
        assert_eq!(r.indexed, 1);
        write(b"replacement");
        assert_eq!(
            r.read(b, &path, true).unwrap().as_deref().unwrap(),
            b"replacement"
        );
        assert_eq!(r.indexed, 2);
    }

    #[test]
    fn csskin_loose_limit_applies_before_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("head.csskin.json");
        let src = FileSource::Loose(path.clone());
        let f = std::fs::File::create(&path).unwrap();
        f.set_len(1024 * 1024).unwrap();
        assert_eq!(read_file(&src).unwrap().len(), 1024 * 1024);
        f.set_len(1024 * 1024 + 1).unwrap();
        let result = read_file(&src).map(|v| v.len());
        assert!(
            matches!(&result, Err(e) if e.contains("1 MiB")),
            "{result:?}"
        );
    }

    #[test]
    fn csskin_archive_limit_precedes_decompression() {
        use std::io::Write;
        use vfs::bsa_write::{write_archive, Body, Entry, Layout, Tally};
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("skins.bsa");
        let mut tally = Tally::new(Layout::TEXTURES);
        tally
            .add(Entry {
                name: r"textures\head.csskin.json".into(),
                body: Body::Lz4 {
                    frame_len: 3,
                    orig_len: 1024 * 1024 + 1,
                },
            })
            .unwrap();
        // A reader that tries to decode this body reports a corrupt LZ4 frame.
        write_archive(
            &mut std::fs::File::create(&archive).unwrap(),
            &tally,
            |_, out| out.write_all(b"bad"),
        )
        .unwrap();
        let e = read_file(&FileSource::Bsa {
            archive,
            norm: "textures/head.csskin.json".into(),
        })
        .unwrap_err();
        assert!(e.contains("1 MiB"), "{e}");
    }

    /// Final review: a background error is told once while it holds, a new one is told, and after a frame without
    /// one (another background, or a fixed failure) the same error is told again.
    #[test]
    fn a_background_notice_is_told_again_after_its_error_clears() {
        let mut told = None;
        assert_eq!(notice_once(&mut told, Some("a")).as_deref(), Some("a"));
        assert_eq!(notice_once(&mut told, Some("a")), None);
        assert_eq!(notice_once(&mut told, Some("b")).as_deref(), Some("b"));
        assert_eq!(notice_once(&mut told, None), None);
        assert_eq!(notice_once(&mut told, Some("b")).as_deref(), Some("b"));
    }

    /// Trace-debug #14: a swap or edit that fails because the device is gone is replayed by the rebuild.
    #[test]
    fn a_device_removed_failure_is_still_logged_for_replay() {
        assert!(log_for_replay::<()>(&Ok(())));
        let lost = format!("{}: present", render3d::device::DEVICE_REMOVED);
        assert!(log_for_replay::<()>(&Err(lost)));
        assert!(!log_for_replay::<()>(&Err("bad dds".into())));
    }

    /// P1-C Task 8 fix 1: an RFAOS candidate whose file is gone is quiet (no load-report error) and the other
    /// candidate is served; an ordinary source that fails is still an error.
    #[test]
    fn a_failed_optional_source_is_quiet() {
        let gone = || FileSource::Loose(PathBuf::from(r"C:\nope\sdc\gone_rfaos.dds"));
        let map = HashMap::from([
            (
                "a_rfaos".to_string(),
                FileSource::Optional(Box::new(gone())),
            ),
            (
                "b_rfaos".to_string(),
                FileSource::Optional(Box::new(FileSource::Memory {
                    id: 1,
                    bytes: Arc::new(b"dds".to_vec()),
                })),
            ),
            ("slot".to_string(), gone()),
        ]);
        let (bsas, errors) = (FileReader::default(), RefCell::new(vec![]));
        let r = resolver(&map, &bsas, &errors);
        assert_eq!(r("a_rfaos"), None);
        assert_eq!(r("b_rfaos").as_deref(), Some(&b"dds"[..]));
        assert!(errors.borrow().is_empty(), "{:?}", errors.borrow());
        assert_eq!(r("slot"), None);
        assert_eq!(
            errors.borrow().len(),
            1,
            "a slot texture that fails is reported"
        );
    }
}
