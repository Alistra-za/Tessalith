//! `render`: pictures of NIFs by the app's own renderer, lit so that a material shows how it reflects (Note KJ).
mod textures;

use super::files::{collect, Input};
use super::out::{kept, no_clash, real_output, usage, write, Looked, WriteTo};
use super::rows::{Done, PictureRow, Row, SetState, Usage};
use super::{guarded, Tally};
use crate::model::code_text::counted;
use crate::model::viewport3d::{BgMode, Look};
use engine::api::CancelToken;
use nif::anim::{apply_anim, free_tracks_in, Track};
use nif::header::Header;
use nif::model::read_model;
use render3d::hdri::{self, Environment};
use render3d::scene::{srgb_to_linear, Background, Camera, Scene, AUTO_DISTANCE, AUTO_YAW};
use render3d::{DebugOutput, ParsedNif, ParsedShape, Renderer, ShapeId, ShapeStatus};
use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use textures::Textures;

/// Words are checked before anything is drawn.
#[derive(Debug, Clone, Default)]
pub struct RenderRequest {
    /// Names of [`VIEWS`], or `<name>=<yaw>,<pitch>,<zoom>`; none for the first of them.
    pub views: Vec<String>,
    /// The shapes of this name fill the picture.
    pub look_at: Option<String>,
    /// All files are one model.
    pub together: bool,
    /// Folders laid out like the game's Data folder, the one that wins first.
    pub data: Vec<PathBuf>,
    /// An MO2 instance, looked in after `data`.
    pub mo2: Option<PathBuf>,
    pub profile: Option<String>,
    /// A `.hdr` file in place of the built-in studio.
    pub hdri: Option<PathBuf>,
    /// Turns the light further than the camera, degrees.
    pub turn: f32,
    /// `rrggbb`, with or without `#`.
    pub background: Option<String>,
    /// One of [`SHOWS`] in place of the lit picture.
    pub show: Option<String>,
    /// `<width>x<height>`.
    pub size: Option<String>,
    /// Leaves out smoke, haze and other shapes with an effect shader.
    pub no_effects: bool,
    /// A missing texture is told, but is no failure.
    pub allow_missing: bool,
    /// The folder of the compiled shaders.
    pub cache: PathBuf,
}

/// Name, yaw from the front (to the model's own left), pitch and zoom.
const VIEWS: [(&str, f32, f32, f32); 5] = [
    ("three-quarter", 35.0, 15.0, 1.0),
    ("front", 0.0, 5.0, 1.0),
    ("back", 180.0, 5.0, 1.0),
    ("left", 90.0, 5.0, 1.0),
    ("right", -90.0, 5.0, 1.0),
];

const SHOWS: [(&str, DebugOutput); 6] = [
    ("lit", DebugOutput::Lit),
    ("albedo", DebugOutput::Albedo),
    ("normal", DebugOutput::NormalWorld),
    ("roughness", DebugOutput::Roughness),
    ("metallic", DebugOutput::Metallic),
    ("ao", DebugOutput::Ao),
];

const SIDES: std::ops::RangeInclusive<u32> = 16..=4096;
/// The time of a [`Scene`] in which nothing plays.
const MOMENT: f32 = 1.0;
/// The missing colour of the 3D view.
const MAGENTA: [u8; 4] = [255, 0, 255, 255];

#[derive(Debug, Clone, PartialEq)]
struct View {
    name: String,
    /// From the front, radians.
    yaw: f32,
    pitch: f32,
    zoom: f32,
}

/// A checked [`RenderRequest`].
struct Plan {
    views: Vec<View>,
    size: (u32, u32),
    show: DebugOutput,
    env: Arc<Environment>,
    /// What the rows call the light.
    light: String,
    /// Behind the model, linear; `None` shows the environment itself.
    behind: Option<[f32; 3]>,
    turn: f32,
}

fn unknown<T>(
    word: &str,
    what: &str,
    known: impl Iterator<Item = &'static str>,
) -> Result<T, Usage> {
    let known: Vec<String> = known.map(String::from).collect();
    Err(Usage {
        text: format!("{word}: no such {what}; there are {}", known.join(", ")),
        word: word.into(),
        known,
    })
}

fn view(text: &str) -> Result<View, Usage> {
    let (name, [yaw, pitch, zoom]) = match text.split_once('=') {
        None => match VIEWS.iter().find(|v| v.0.eq_ignore_ascii_case(text)) {
            Some(&(name, yaw, pitch, zoom)) => (name, [yaw, pitch, zoom]),
            None => return unknown(text, "view", VIEWS.iter().map(|v| v.0)),
        },
        Some((name, rest)) => {
            // The name goes into a file name.
            let fits = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
            if name.is_empty() || !name.chars().all(fits) {
                return usage(format!(
                    "{text}: a view's name has letters, digits, - and _ only"
                ));
            }
            let n: Result<Vec<f32>, _> = rest.split(',').map(|n| n.trim().parse()).collect();
            let n: Option<[f32; 3]> = n.ok().and_then(|n| n.try_into().ok());
            match n {
                Some(n) => (name, n),
                None => return usage(format!("{text}: a view is <name>=<yaw>,<pitch>,<zoom>")),
            }
        }
    };
    if !yaw.is_finite() || !(-89.0..=89.0).contains(&pitch) || !(0.1..=20.0).contains(&zoom) {
        return usage(format!(
            "{text}: the pitch is -89 to 89 and the zoom 0.1 to 20"
        ));
    }
    Ok(View {
        name: name.into(),
        yaw: yaw.to_radians(),
        pitch: pitch.to_radians(),
        zoom,
    })
}

fn colour(text: &str) -> Result<[f32; 3], Usage> {
    let hex = text.strip_prefix('#').unwrap_or(text);
    let ok = hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    match u32::from_str_radix(hex, 16) {
        Ok(n) if ok => Ok([n >> 16, n >> 8, n].map(|c| srgb_to_linear((c & 0xFF) as f32 / 255.0))),
        _ => usage(format!("{text}: a colour is six hex digits, as 404040")),
    }
}

fn size(text: &str) -> Result<(u32, u32), Usage> {
    let sides = text.to_ascii_lowercase();
    let sides = sides.split_once('x');
    let sides = sides.and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    match sides {
        Some((w, h)) if SIDES.contains(&w) && SIDES.contains(&h) => Ok((w, h)),
        _ => usage(format!(
            "{text}: a size is <width>x<height>, each {} to {}",
            SIDES.start(),
            SIDES.end()
        )),
    }
}

fn plan(req: &RenderRequest) -> Result<Plan, Usage> {
    let mut views: Vec<View> = vec![];
    let first = [VIEWS[0].0.to_string()];
    let asked = match req.views.is_empty() {
        true => &first[..],
        false => &req.views,
    };
    for v in asked {
        let v = view(v)?;
        if views.iter().any(|w| w.name.eq_ignore_ascii_case(&v.name)) {
            return usage(format!("two views have the name {}", v.name));
        }
        views.push(v);
    }
    if !req.turn.is_finite() {
        return usage(format!("{}: the turn is a number of degrees", req.turn));
    }
    let show = match &req.show {
        None => DebugOutput::Lit,
        Some(s) => match SHOWS.iter().find(|x| x.0.eq_ignore_ascii_case(s)) {
            Some(x) => x.1,
            None => return unknown(s, "picture", SHOWS.iter().map(|x| x.0)),
        },
    };
    let mut behind = req.background.as_deref().map(colour).transpose()?;
    let (env, light) = match &req.hdri {
        None => {
            behind = behind.or(Some([srgb_to_linear(0.25); 3]));
            (hdri::studio(), "studio".to_string())
        }
        Some(p) => match Environment::from_path(p) {
            Ok(e) => (e, p.display().to_string()),
            Err(e) => return usage(format!("{}: {e}", p.display())),
        },
    };
    Ok(Plan {
        views,
        size: match &req.size {
            None => (1024, 1024),
            Some(s) => size(s)?,
        },
        show,
        env: Arc::new(env),
        light: match show {
            DebugOutput::Lit => light,
            _ => "none".into(),
        },
        behind,
        turn: req.turn.to_radians(),
    })
}

type Sphere = ([f32; 3], f32);

impl Plan {
    /// `v` of what `framed` holds. The light turns with the camera, so that the back is lit like the front.
    fn scene(&self, v: &View, model: Sphere, framed: Sphere) -> Scene {
        let (w, h) = self.size;
        // The renderer's field of view is the picture's height.
        let tall = (h as f32 / w as f32).max(1.0);
        let camera = Camera::Orbit {
            target: framed.0,
            yaw: AUTO_YAW + v.yaw,
            pitch: v.pitch,
            distance: framed.1.max(1e-3) * AUTO_DISTANCE / v.zoom * tall,
        };
        let look = Look {
            mode: BgMode::Hdri,
            sun_yaw: v.yaw + self.turn,
            ..Look::default()
        };
        let mut s = look.scene(camera, Some(model), Some(&self.env));
        if let Some(c) = self.behind {
            s.background = Background::Lit(c, self.env.clone());
        }
        s
    }
}

/// The renderer, set up as the 3D view's is, and what is wrong with every picture it draws.
struct Stage {
    r: Renderer,
    lasting: Vec<String>,
}

impl Stage {
    fn new(cache: &Path, show: DebugOutput) -> Result<Stage, String> {
        let mut r = Renderer::new(cache.to_path_buf())?;
        // Not only the features: the output is encoded for the screen from here on.
        r.set_features_on(true);
        r.set_missing_texture(Some(MAGENTA));
        // Its error stays in `deferred_error`, which `problems` reads.
        let _ = r.set_deferred(true);
        r.set_debug_output(show)?;
        Ok(Stage { r, lasting: vec![] })
    }

    /// What the last picture lacks although it was drawn.
    fn problems(&mut self) -> Vec<String> {
        // Told once by the renderer, true from then on.
        let shadow = self.r.take_shadow_error();
        self.lasting
            .extend(shadow.map(|e| format!("drawn without shadows: {e}")));
        let mut out = self.lasting.clone();
        out.extend(self.r.deferred_error().map(String::from));
        out.extend(
            self.r
                .backdrop_error()
                .map(|e| format!("no background: {e}")),
        );
        out
    }
}

/// Every material as its controllers have it [`MOMENT`] seconds after the mesh appears. They run by themselves in the
/// game, and a glow is often stored as 0.
fn animate(p: &mut ParsedNif, bytes: &[u8]) {
    // A file whose controllers can't be read is drawn as it is stored.
    let (Ok(h), Ok(m)) = (Header::parse(bytes), read_model(bytes)) else {
        return;
    };
    for s in &mut p.shapes {
        let Some(shape) = m.shape(s.id.0) else {
            continue;
        };
        let props = [shape.shader, shape.alpha].into_iter().flatten();
        let tracks: Vec<Track> = props
            .flat_map(|prop| free_tracks_in(&m, &h, bytes, prop))
            .collect();
        if !tracks.is_empty() {
            s.material = apply_anim(&s.material, &tracks, MOMENT);
        }
    }
}

/// Whether the shape is somewhere a camera can look: a transform can hold anything, NaN too.
fn in_reach(s: &ParsedShape) -> bool {
    // Room for the camera, which stands up to thousands of radii away and squares its distance.
    let near = |v: f32| v.abs() < 1e15;
    let row = |p: &[f32; 3], t: &[f32; 4]| t[0] * p[0] + t[1] * p[1] + t[2] * p[2] + t[3];
    let at = |p: &[f32; 3]| s.world.iter().all(|t| near(row(p, t)));
    // Bones alone place a skinned shape.
    s.material.skinned || s.mesh.positions.iter().all(at)
}

/// The files as one model.
fn read(files: &[Input], effects: bool) -> Result<ParsedNif, String> {
    let mut model = ParsedNif {
        head_part: true,
        ..ParsedNif::default()
    };
    for f in files {
        let why = |e: String| match files.len() {
            1 => e,
            _ => format!("{}: {e}", f.path.display()),
        };
        let bytes = std::fs::read(&f.path).map_err(|e| why(e.to_string()))?;
        let mut p = render3d::parse(&bytes);
        if p.le_mesh {
            return Err(why(
                "a Skyrim LE mesh, which the 3D view doesn't draw".into()
            ));
        }
        for s in p.shapes.extract_if(.., |s| !in_reach(s)) {
            let name = nif::text::label(&s.name);
            p.errors.push(format!(
                "{name}: its transform puts it too far away to draw"
            ));
        }
        if !effects {
            p.effects.clear();
        }
        if p.shapes.is_empty() && p.effects.is_empty() {
            let first = p.errors.into_iter().chain(p.warnings).next();
            return Err(why(first.unwrap_or("no shape to draw".into())));
        }
        animate(&mut p, &bytes);
        // Named from inside its folder, a file doesn't say that it is a face.
        let full = std::path::absolute(&f.path).unwrap_or_else(|_| f.path.clone());
        let mesh = nif::path::canon_model(full.to_string_lossy().as_bytes());
        model.head_part &= nif::path::is_facegen(&mesh);
        model.shapes.extend(p.shapes);
        model.effects.extend(p.effects);
        model.warnings.extend(p.warnings.into_iter().map(&why));
        model.errors.extend(p.errors.into_iter().map(&why));
    }
    let lit = model.shapes.iter_mut().map(|s| &mut s.id);
    let fx = model.effects.iter_mut().map(|e| &mut e.id);
    for (i, id) in lit.chain(fx).enumerate() {
        *id = ShapeId(i as u32);
    }
    Ok(model)
}

/// What is true of every picture of one model.
struct Loaded {
    model: Sphere,
    framed: Sphere,
    missing: Vec<String>,
    problems: Vec<String>,
    notes: Vec<String>,
}

fn load(
    stage: &mut Stage,
    files: &[Input],
    textures: &Textures,
    req: &RenderRequest,
) -> Result<Loaded, String> {
    let model = read(files, !req.no_effects)?;
    let unread = RefCell::new(vec![]);
    let nifs: Vec<&Path> = files.iter().map(|f| f.path.as_path()).collect();
    let rep = stage
        .r
        .load_parsed_sync(&model, &textures.of(&nifs, &unread));
    let mut problems = rep.errors;
    problems.extend(rep.compile_errors);
    problems.extend(unread.into_inner());
    let mut notes = rep.warnings;
    notes.extend(stage.r.take_late_warnings());
    for s in stage.r.shapes() {
        if let ShapeStatus::Failed { error, .. } = &s.status {
            if !problems.iter().any(|p| p.contains(error)) {
                problems.push(format!("{}: {error}", nif::text::label(&s.name)));
            }
        }
    }
    let why = problems.iter().chain(&notes).next().cloned();
    let missing = rep.missing_textures;
    if !missing.is_empty() {
        let n = counted(missing.len(), "texture", "textures");
        let text = format!("{n} not found; a missing colour is drawn magenta");
        match req.allow_missing {
            true => notes.push(text),
            false => problems.push(text),
        }
    }
    if stage.r.gpu().warp {
        notes.push("drawn by Windows' software renderer, without a graphics card".into());
    }
    let model = stage.r.bounds().filter(|_| rep.shapes > 0);
    let model = model.ok_or_else(|| match why {
        Some(why) => format!("no shape could be drawn: {why}"),
        None => "no shape could be drawn".into(),
    })?;
    let framed = match &req.look_at {
        None => model,
        Some(name) => stage.r.bounds_of(name).ok_or_else(|| {
            let names: Vec<String> = stage
                .r
                .shapes()
                .iter()
                .filter(|s| s.status == ShapeStatus::Drawing)
                .map(|s| s.name.to_string())
                .collect();
            let first = names[..names.len().min(10)].join(", ");
            format!("no shape {name} to look at; there are {first}")
        })?,
    };
    Ok(Loaded {
        model,
        framed,
        missing,
        problems,
        notes,
    })
}

/// The picture as a PNG without transparency: what the frame's alpha holds is the shader's own business.
fn png(rgba: &[u8], (w, h): (u32, u32)) -> Result<Vec<u8>, String> {
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, _]| [r, g, b])
        .collect();
    let image = image::RgbImage::from_raw(w, h, rgb).ok_or("the frame has another size")?;
    let mut out = std::io::Cursor::new(vec![]);
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// `<name>_<view>.png` beside where the file itself would go.
fn picture_of(f: &Input, v: &View) -> PathBuf {
    let mut name = OsString::from(f.rel.file_stem().unwrap_or_default());
    name.push(format!("_{}.png", v.name));
    f.rel.with_file_name(name)
}

/// One [`Row::Picture`] per file and view, or per view when the files are one model. A picture with a problem is
/// written all the same, and its file counts as failed.
pub fn render(
    inputs: &[PathBuf],
    recursive: bool,
    req: &RenderRequest,
    to: &WriteTo,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let plan = plan(req)?;
    let textures = Textures::new(&req.data, req.mo2.as_deref(), req.profile.as_deref())?;
    let (files, unread) = collect(inputs, recursive)?;
    let out = real_output(&to.out, inputs)?;
    let jobs: Vec<&[Input]> = match req.together {
        // A folder that can't be read may hold a part of the model.
        true if !unread.is_empty() || files.is_empty() => vec![],
        true => vec![&files],
        false => files.chunks(1).collect(),
    };
    let pictures: Vec<Input> = jobs
        .iter()
        .flat_map(|job| plan.views.iter().map(|v| (&job[0], v)))
        .map(|(f, v)| Input {
            path: f.path.clone(),
            rel: picture_of(f, v),
        })
        .collect();
    no_clash(&to.out, &out, &pictures, &files)?;

    let mut tally = Tally::default();
    for r in unread {
        tally.count(&r);
        row(r);
    }
    let mut stage: Option<Stage> = None;
    for (job, pictures) in jobs.iter().zip(pictures.chunks(plan.views.len())) {
        if cancel.is_cancelled() {
            tally.0.cancelled = true;
            break;
        }
        let mut job = Job {
            files: job,
            pictures,
            plan: &plan,
            textures: &textures,
            req,
            to,
            out: &out,
            failed: false,
            kept: false,
        };
        let done = guarded(|| job.draw(&mut stage, cancel, row));
        tally.0.files += 1;
        match done {
            Ok(cancelled) => tally.0.cancelled |= cancelled,
            Err(why) => {
                // Whatever went wrong in it, the next file gets a new one.
                stage = None;
                job.failed = true;
                let path = job.files[0].path.display().to_string();
                row(Row::Failed { path, why });
            }
        }
        tally.0.failed += usize::from(job.failed);
        tally.0.kept += usize::from(job.kept && !job.failed);
    }
    Ok(tally.done())
}

/// The pictures of one model.
struct Job<'a> {
    files: &'a [Input],
    /// One per view.
    pictures: &'a [Input],
    plan: &'a Plan,
    textures: &'a Textures,
    req: &'a RenderRequest,
    to: &'a WriteTo,
    out: &'a Path,
    failed: bool,
    kept: bool,
}

impl Job<'_> {
    /// True when it was cancelled.
    fn draw(
        &mut self,
        stage: &mut Option<Stage>,
        cancel: &CancelToken,
        row: &mut dyn FnMut(Row),
    ) -> Result<bool, String> {
        let mut loaded: Option<Loaded> = None;
        for (v, picture) in self.plan.views.iter().zip(self.pictures) {
            if cancel.is_cancelled() {
                return Ok(true);
            }
            let dest = self.out.join(&picture.rel);
            let looked = kept(self.out, &dest, self.to.overwrite)?;
            let mut r = PictureRow {
                paths: self
                    .files
                    .iter()
                    .map(|f| f.path.display().to_string())
                    .collect(),
                view: v.name.clone(),
                out: self.to.out.join(&picture.rel).display().to_string(),
                state: SetState::Unchanged,
                light: self.plan.light.clone(),
                adapter: None,
                missing_textures: vec![],
                problems: vec![],
                notes: vec![],
            };
            if let Looked::Kept(why) = looked {
                r.state = SetState::Kept(why);
            } else {
                let stage = match stage {
                    Some(s) => s,
                    None => stage.insert(Stage::new(&self.req.cache, self.plan.show)?),
                };
                let l = match &loaded {
                    Some(l) => l,
                    None => loaded.insert(load(stage, self.files, self.textures, self.req)?),
                };
                let (w, h) = self.plan.size;
                let px = stage
                    .r
                    .render(&self.plan.scene(v, l.model, l.framed), w, h)?;
                r.state = write(self.to, &dest, looked, &png(&px, (w, h))?, false)?;
                r.adapter = Some(stage.r.gpu().adapter.clone());
                r.missing_textures.clone_from(&l.missing);
                r.problems.clone_from(&l.problems);
                r.problems.extend(stage.problems());
                r.notes.clone_from(&l.notes);
            }
            self.failed |= !r.problems.is_empty();
            self.kept |= matches!(r.state, SetState::Kept(_));
            row(Row::Picture(Box::new(r)));
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render3d::scene::View as Eye;

    fn asked(f: impl FnOnce(&mut RenderRequest)) -> Result<Plan, Usage> {
        let mut r = RenderRequest::default();
        f(&mut r);
        plan(&r)
    }

    fn all_views() -> Plan {
        asked(|r| r.views = VIEWS.map(|v| v.0.to_string()).to_vec()).unwrap()
    }

    const BALL: Sphere = ([10.0, -20.0, 30.0], 7.0);

    fn eye(p: &Plan, v: &View) -> (Scene, Eye) {
        let s = p.scene(v, BALL, BALL);
        let e = Eye::new(&s.camera, Some(BALL), p.size.0, p.size.1);
        (s, e)
    }

    #[test]
    fn nothing_asked_is_one_lit_picture_in_the_studio() {
        let p = asked(|_| ()).unwrap();
        let names: Vec<_> = p.views.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["three-quarter"]);
        assert_eq!(
            (p.size, p.show, p.light.as_str()),
            ((1024, 1024), DebugOutput::Lit, "studio")
        );
        let s = p.scene(&p.views[0], BALL, BALL);
        assert!(
            matches!(s.background, Background::Lit(..)),
            "{:?}",
            s.background
        );
        assert!(s.shadows);
    }

    #[test]
    fn a_file_is_shown_unless_a_colour_is_asked_for() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("sky.hdr");
        let mut b = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 32 +X 64\n".to_vec();
        b.extend([128, 128, 128, 129].repeat(64 * 32));
        std::fs::write(&file, b).unwrap();
        let p = asked(|r| r.hdri = Some(file.clone())).unwrap();
        assert_eq!(p.light, file.display().to_string());
        let s = p.scene(&p.views[0], BALL, BALL);
        assert!(matches!(s.background, Background::Hdri(_)));
        let p = asked(|r| {
            r.hdri = Some(file.clone());
            r.background = Some("#FF0000".into());
        })
        .unwrap();
        match p.scene(&p.views[0], BALL, BALL).background {
            Background::Lit(c, e) => {
                assert_eq!(c, [1.0, 0.0, 0.0]);
                assert_eq!(e.image().width, 64);
            }
            b => panic!("{b:?}"),
        }
        assert!(asked(|r| r.hdri = Some(d.path().join("none.hdr"))).is_err());
    }

    /// Front and back alone would not tell a light that turns the other way.
    #[test]
    fn the_light_stands_the_same_to_every_camera() {
        let around = |a: f32, b: f32| (a - b + 0.001).rem_euclid(std::f32::consts::TAU);
        let mut p = all_views();
        let off = |p: &Plan| -> Vec<(f32, f32)> {
            p.views
                .iter()
                .map(|v| {
                    let (s, e) = eye(p, v);
                    let camera = (e.eye[1] - BALL.0[1]).atan2(e.eye[0] - BALL.0[0]);
                    let sun = s.dir_light.direction;
                    (
                        around(sun[1].atan2(sun[0]), camera),
                        around(s.env_yaw, camera),
                    )
                })
                .collect()
        };
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        let all = off(&p);
        assert!(all.iter().all(|o| close(*o, all[0])), "{all:?}");
        p.turn = 0.5;
        let turned = off(&p);
        assert!(
            close(turned[0], (all[0].0 + 0.5, all[0].1 + 0.5)),
            "{turned:?}"
        );
    }

    #[test]
    fn a_view_is_named_from_the_models_own_side() {
        let p = all_views();
        let at = |name: &str| {
            let v = p.views.iter().find(|v| v.name == name).unwrap();
            let e = eye(&p, v).1.eye;
            [0, 1, 2].map(|k| e[k] - BALL.0[k])
        };
        // An actor faces +Y, so its left hand is at -X.
        assert!(at("front")[1] > 10.0 && at("back")[1] < -10.0);
        assert!(at("left")[0] < -10.0 && at("right")[0] > 10.0);
        let q = at("three-quarter");
        assert!(q[0] < -5.0 && q[1] > 10.0 && q[2] > 3.0, "{q:?}");
    }

    #[test]
    fn a_model_is_whole_in_a_picture_of_any_shape() {
        for size in [(100, 100), (100, 250), (250, 100)] {
            let mut p = all_views();
            p.size = size;
            for v in &p.views {
                let e = eye(&p, v).1;
                let mut widest = 0.0f32;
                for i in 0..400 {
                    let (z, a) = (i as f32 / 199.5 - 1.0, i as f32 * 2.4);
                    let r = (1.0 - z * z).max(0.0).sqrt();
                    let n = [r * a.cos(), r * a.sin(), z];
                    let q = [0, 1, 2].map(|k| BALL.0[k] + BALL.1 * n[k] - e.eye[k]);
                    let m = &e.view_proj;
                    let at = |r: usize| m[r][0] * q[0] + m[r][1] * q[1] + m[r][2] * q[2] + m[r][3];
                    widest = widest.max((at(0) / at(3)).abs()).max((at(1) / at(3)).abs());
                }
                assert!(
                    (0.6..1.0).contains(&widest),
                    "{size:?} {}: {widest}",
                    v.name
                );
            }
        }
    }

    #[test]
    fn a_word_that_is_not_known_is_told_before_anything_is_drawn() {
        let e = asked(|r| r.views = vec!["frnt".into()]).err().unwrap();
        assert_eq!(e.word, "frnt");
        assert!(e.known.contains(&"front".to_string()));
        let e = asked(|r| r.show = Some("gloss".into())).err().unwrap();
        assert!(e.known.contains(&"roughness".to_string()));
        assert_eq!(asked(|r| r.show = Some("AO".into())).unwrap().light, "none");
        for bad in [
            "a=1,2",
            "a=1,2,3,4",
            "=0,0,1",
            "a/b=0,0,1",
            "a=nan,0,1",
            "a=0,90,1",
            "a=0,0,0",
            "a=0,0,21",
        ] {
            assert!(asked(|r| r.views = vec![bad.into()]).is_err(), "{bad}");
        }
        let two = ["Front=1,2,3", "front"].map(String::from).to_vec();
        assert!(asked(|r| r.views = two).is_err());
        for bad in ["", "10x10", "4097x64", "64", "64x", "-64x64"] {
            assert!(asked(|r| r.size = Some(bad.into())).is_err(), "{bad}");
        }
        assert_eq!(
            asked(|r| r.size = Some("640X4096".into())).unwrap().size,
            (640, 4096)
        );
        for bad in ["", "#12345", "red", "+12345", "é2345"] {
            assert!(asked(|r| r.background = Some(bad.into())).is_err(), "{bad}");
        }
        for bad in [f32::NAN, f32::INFINITY] {
            assert!(asked(|r| r.turn = bad).is_err());
        }
    }
}
