//! `render`: pictures of NIFs by the app's own renderer, lit so that a material shows how it reflects (Note KJ).
use super::files::{collect, Input};
use super::out::{kept, no_clash, real_output, usage, write, Looked};
use super::pose::Posed;
use super::rows::{Done, PictureCamera, PictureRow, RenderRequest, Row, SetState, Usage, WriteTo};
use super::sources::Sources;
use super::{guarded, Tally};
use crate::model::code_text::counted;
use crate::model::viewport3d::{BgMode, Look};
use engine::api::CancelToken;
use nif::anim::{apply_anim, clip_tracks_in, free_tracks_in, Track};
use nif::collision::{Body, Kind};
use nif::ctrl::Sequence;
use nif::header::Header;
use nif::material::MaterialState;
use nif::model::{read_model, NifModel};
use nif::motion::Motion;
use render3d::collision::{both, colour as colour_of, points as corners};
use render3d::effect::{around, points};
use render3d::hdri::{self, Environment};
use render3d::places::Rig;
use render3d::scene::View as View3d;
use render3d::scene::{srgb_to_linear, Background, Camera, Scene, AUTO_DISTANCE, AUTO_YAW, FOV_Y};
use render3d::{DebugOutput, ParsedBody, ParsedNif, Place, Renderer, ShapeId, ShapeStatus};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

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

const COLLISION: [&str; 2] = ["over", "only"];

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
    /// The times in the clip; one `None` when none is asked for.
    at: Vec<Option<f32>>,
    size: (u32, u32),
    show: DebugOutput,
    /// One of [`COLLISION`].
    collision: Option<&'static str>,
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
    if req.clip.is_some() && req.pose.is_some() {
        return usage("--clip and --pose are two ways to move the mesh: name one of them".into());
    }
    match (&req.pose, &req.skeleton) {
        (Some(_), None) => {
            return usage("--pose needs --skeleton, the skeleton.hkx that the clip moves".into())
        }
        (None, Some(_)) => return usage("--skeleton is for --pose".into()),
        _ => {}
    }
    if req.clip.is_none() && req.pose.is_none() && !req.at.is_empty() {
        return usage("--at is a time in a clip: name it with --clip or --pose".into());
    }
    let mut at: Vec<Option<f32>> = vec![];
    for t in &req.at {
        if !t.is_finite() {
            return usage(format!("{t}: a time is a number of seconds"));
        }
        // -0 is 0.
        let t = Some(t + 0.0);
        if !at.contains(&t) {
            at.push(t);
        }
    }
    if at.is_empty() {
        at.push(None);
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
    let collision = match &req.collision {
        None => None,
        Some(c) => match COLLISION.iter().find(|x| x.eq_ignore_ascii_case(c)) {
            Some(x) => Some(*x),
            None => return unknown(c, "way to show collision", COLLISION.into_iter()),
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
        at,
        size: match &req.size {
            None => (1024, 1024),
            Some(s) => size(s)?,
        },
        show,
        collision,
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
    /// The pictures of one model.
    fn pictures(&self) -> impl Iterator<Item = (&View, Option<f32>)> {
        let times = |v| self.at.iter().map(move |at| (v, *at));
        self.views.iter().flat_map(times)
    }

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
        s.collision = self.collision.is_some();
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
fn animate(p: &mut ParsedNif, h: &Header, m: &NifModel, bytes: &[u8]) {
    for s in &mut p.shapes {
        let tracks = tracks(m, s.id, |prop| free_tracks_in(m, h, bytes, prop));
        if !tracks.is_empty() {
            s.material = apply_anim(&s.material, &tracks, MOMENT);
        }
    }
}

/// What `of` finds for the blocks a shape's material is made of.
fn tracks(m: &NifModel, id: ShapeId, of: impl Fn(u32) -> Vec<Track>) -> Vec<Track> {
    let props = m.shape(id.0).map(|s| [s.shader, s.alpha]);
    props.into_iter().flatten().flatten().flat_map(of).collect()
}

/// Whether the points are somewhere a camera can look: a transform can hold anything, NaN too.
fn in_reach(mut points: impl Iterator<Item = [f32; 3]>) -> bool {
    // Room for the camera, which stands up to thousands of radii away and squares its distance.
    points.all(|p| p.iter().all(|v| v.abs() < 1e15))
}

/// What moves the nodes of a file.
enum By {
    /// A clip of its own.
    Clip(Motion),
    /// An animation file, which node goes with which of its bones, and whether they hang as the mesh has them.
    Pose(Rc<Posed>, Vec<(u32, usize)>, bool),
}

/// What the asked clip does to one of the files.
struct Moves {
    rig: Rig,
    by: By,
    /// The numbers of the shapes: in the file, in the model.
    ids: HashMap<ShapeId, ShapeId>,
    /// The materials outside the clip, and what the clip does to them.
    looks: Vec<(ShapeId, MaterialState, Vec<Track>)>,
}

impl Moves {
    fn places(&self, t: f32) -> Vec<Place> {
        let pose = match &self.by {
            By::Clip(m) => m.pose(&self.rig.graph, t),
            By::Pose(p, nodes, own_tree) => p.pose(&self.rig.graph, nodes, *own_tree, t),
        };
        let mut places = self.rig.places(&pose);
        for p in &mut places {
            p.id = self.ids[&p.id];
        }
        places
    }

    /// The first and the last second.
    fn range(&self) -> [f32; 2] {
        match &self.by {
            By::Clip(m) => [m.start, m.stop],
            By::Pose(p, ..) => [0.0, p.stop()],
        }
    }
}

/// The clip of this name, and how many have it. By case first.
fn find<'a>(m: &'a NifModel, name: &str) -> Option<(&'a Sequence, usize)> {
    let of = |same: &dyn Fn(&str) -> bool| {
        let mut all = m.sequences.iter();
        let mut all = all.by_ref().filter(|s| s.name.as_deref().is_some_and(same));
        all.next().map(|s| (s, 1 + all.count()))
    };
    of(&|n| n == name).or_else(|| of(&|n| n.eq_ignore_ascii_case(name)))
}

/// The files as one model.
struct Model {
    parsed: ParsedNif,
    /// Of the files that have the clip.
    moves: Vec<Moves>,
    /// The number of each shape in its own file.
    blocks: HashMap<ShapeId, u32>,
}

impl Model {
    /// Whether `asked` means this shape. In a model of many files a number can mean one of each.
    fn means(&self, asked: &str, id: ShapeId, name: &str) -> bool {
        let block = self.blocks.get(&id);
        block.is_some_and(|b| super::means(asked, Some(name), *b))
    }
}

/// What moves the bodies that are drawn, and the colour of each.
fn told(bodies: &[ParsedBody]) -> Vec<String> {
    let kinds = [
        (Kind::Fixed, "stands still", "stand still"),
        (Kind::Animated, "follows its node", "follow their nodes"),
        (Kind::Physics, "is moved by physics", "are moved by physics"),
        (Kind::Trigger, "is a trigger", "are triggers"),
    ];
    let some = kinds.iter().filter_map(|(kind, one, more)| {
        let drawn = |b: &&ParsedBody| b.body.kind == *kind && !b.body.solids.is_empty();
        let n = bodies.iter().filter(drawn).count();
        let what = if n == 1 { one } else { more };
        (n > 0).then(|| format!("{n} {what} ({})", colour_of(*kind).0))
    });
    let some: Vec<String> = some.collect();
    let left_out = bodies.iter().flat_map(|b| &b.body.left_out);
    let mut out: Vec<String> = left_out.map(|w| format!("collision: {w}")).collect();
    if !some.is_empty() {
        out.insert(0, format!("collision: {}", some.join(", ")));
    }
    out
}

fn read(
    files: &[Input],
    effects: bool,
    collision: Option<&str>,
    clip: Option<&str>,
    posed: Option<&Rc<Posed>>,
    hide: &[String],
    // Whether every name of `hide` must be in these files; over several models `no_file_has` asks.
    all_hidden_here: bool,
) -> Result<Model, String> {
    let only = collision == Some("only");
    let mut model = ParsedNif {
        head_part: true,
        ..ParsedNif::default()
    };
    let mut moves: Vec<Moves> = vec![];
    let mut blocks = HashMap::new();
    let mut clips: Vec<String> = vec![];
    let mut next = 0;
    // Which of `hide` a file had, and the names that can be asked for.
    let mut found = vec![false; hide.len()];
    let mut names: Vec<String> = vec![];
    for f in files {
        let why = |e: String| match files.len() {
            1 => e,
            _ => format!("{}: {e}", f.path.display()),
        };
        let bytes = f.read().map_err(why)?;
        let mut p = render3d::parse(&bytes);
        if p.le_mesh {
            return Err(why(
                "a Skyrim LE mesh, which the 3D view doesn't draw".into()
            ));
        }
        // First, so that a name counts whether or not its shape would be drawn.
        let hidden = !hide.is_empty() && leave_out(&mut p, hide, &mut found, &mut names);
        let h = Header::parse(&bytes).ok();
        let switched = h.is_some_and(|h| not_switched_on(&mut p, &h, &bytes));
        for s in p
            .shapes
            .extract_if(.., |s| !in_reach(points(&s.mesh, &s.world, None)))
        {
            let name = nif::text::label(&s.name);
            p.errors.push(format!(
                "{name}: its transform puts it too far away to draw"
            ));
        }
        if !effects || only {
            p.effects.clear();
        }
        if only {
            p.shapes.clear();
        }
        match collision {
            None => p.collision.clear(),
            Some(_) if p.collision.is_empty() => p.warnings.push("it has no collision".into()),
            Some(_) => p.warnings.extend(told(&p.collision)),
        }
        for c in p
            .collision
            .extract_if(.., |c| !in_reach(corners(&c.body, &c.world)))
        {
            let n = c.id.0;
            p.errors.push(format!(
                "collision {n}: its transform puts it too far away to draw"
            ));
        }
        let empty = p.shapes.is_empty() && p.effects.is_empty() && p.collision.is_empty();
        // One file of many may lose all it has: `load` fails a model without anything.
        if empty && !only && !((hidden || switched) && files.len() > 1) {
            let first = p.errors.into_iter().chain(p.warnings).next();
            return Err(why(first.unwrap_or("no shape to draw".into())));
        }
        // A file whose controllers can't be read is drawn as it is stored.
        let whole = Header::parse(&bytes).ok().zip(read_model(&bytes).ok());
        if let Some((h, m)) = &whole {
            animate(&mut p, h, m, &bytes);
        }
        let lit = p.shapes.iter().map(|s| s.id);
        let ids = lit.chain(p.effects.iter().map(|e| e.id));
        let ids = ids.chain(p.collision.iter().map(|c| c.id));
        let ids: HashMap<ShapeId, ShapeId> = ids.zip((next..).map(ShapeId)).collect();
        next += ids.len() as u32;
        blocks.extend(ids.iter().map(|(own, id)| (*id, own.0)));
        let named = whole.as_ref().zip(clip);
        if let Some(((h, m), (s, n))) = named.and_then(|(w, c)| Some((w, find(&w.1, c)?))) {
            let rig = Rig::new(h, &bytes, &p);
            let motion = nif::motion::clip(h, &bytes, m, s.block);
            if n > 1 {
                let name = nif::text::label(s.name.as_deref().unwrap_or_default());
                p.warnings.push(format!(
                    "{n} clips have the name {name}: the first is shown"
                ));
            }
            p.warnings.extend(motion.left_out.iter().cloned());
            p.warnings.extend(rig.notes.iter().cloned());
            let looks = p.shapes.iter().filter_map(|shape| {
                let of = |prop| clip_tracks_in(m, h, &bytes, s.block, prop);
                let tracks = tracks(m, shape.id, of);
                (!tracks.is_empty()).then(|| (ids[&shape.id], shape.material.clone(), tracks))
            });
            moves.push(Moves {
                looks: looks.collect(),
                rig,
                by: By::Clip(motion),
                ids: ids.clone(),
            });
        } else if let Some(posed) = posed {
            let rig = whole.as_ref().map(|(h, m)| (h, m, Rig::new(h, &bytes, &p)));
            let on = rig.map(|(h, m, rig)| {
                let own_tree =
                    posed.leaves_own_trees() && super::bones::project(h, &bytes, m).is_some();
                let on = posed.follow(h, &bytes, &rig.graph, rig.bones(), own_tree);
                (on, own_tree, rig)
            });
            match on.filter(|((nodes, _), ..)| !nodes.is_empty()) {
                Some(((nodes, notes), own_tree, rig)) => {
                    p.warnings.extend(notes);
                    p.warnings.extend(rig.notes.iter().cloned());
                    if own_tree {
                        p.warnings.push(
                            "it has an animation of its own, so its bones hang as the mesh has them, as in the game"
                                .into(),
                        );
                    }
                    moves.push(Moves {
                        looks: vec![],
                        rig,
                        by: By::Pose(posed.clone(), nodes, own_tree),
                        ids: ids.clone(),
                    });
                }
                None => p.warnings.push(format!(
                    "it has none of the bones of {} and stays as it is",
                    posed.skeleton
                )),
            }
        } else if let Some(name) = clip {
            let own = whole.iter().flat_map(|(_, m)| &m.sequences);
            for n in own.filter_map(|s| s.name.as_deref()) {
                let n = nif::text::label(n).into_owned();
                if !clips.contains(&n) {
                    clips.push(n);
                }
            }
            p.warnings
                .push(format!("it has no clip {name} and stays as it is"));
        }
        for id in p.shapes.iter_mut().map(|s| &mut s.id) {
            *id = ids[id];
        }
        for id in p.effects.iter_mut().map(|e| &mut e.id) {
            *id = ids[id];
        }
        for id in p.collision.iter_mut().map(|c| &mut c.id) {
            *id = ids[id];
        }
        model.head_part &= nif::path::is_facegen(&f.game_path());
        model.shapes.extend(p.shapes);
        model.effects.extend(p.effects);
        model.collision.extend(p.collision);
        model.warnings.extend(p.warnings.into_iter().map(&why));
        model.errors.extend(p.errors.into_iter().map(&why));
    }
    let lost = hide.iter().zip(&found).find(|x| !x.1);
    if let Some((asked, _)) = lost.filter(|_| all_hidden_here) {
        let first = names[..names.len().min(10)].join(", ");
        return Err(format!("no shape {asked} to hide; there are {first}"));
    }
    if only && model.collision.is_empty() {
        let why = model.errors.first().cloned();
        return Err(why.unwrap_or("no collision to draw".into()));
    }
    if let Some(name) = clip.filter(|_| moves.is_empty()) {
        return Err(match clips.is_empty() {
            true => format!("no clip {name}: it has no clips"),
            false => {
                let first = clips[..clips.len().min(10)].join(", ");
                format!("no clip {name}; there are {first}")
            }
        });
    }
    if let Some(posed) = posed.filter(|_| moves.is_empty()) {
        return Err(format!("none of the bones of {} is in it", posed.skeleton));
    }
    Ok(Model {
        parsed: model,
        moves,
        blocks,
    })
}

/// Takes the shapes of `hide` out of `p`, and what was told of one that couldn't be read; true when it had any.
/// `found` gets the names of `hide` it had, `names` what it has.
fn leave_out(
    p: &mut ParsedNif,
    hide: &[String],
    found: &mut [bool],
    names: &mut Vec<String>,
) -> bool {
    let mut any = false;
    let mut asked = |name: &str, id: ShapeId| {
        let short = nif::text::label(name).into_owned();
        if !names.contains(&short) {
            names.push(short);
        }
        let mut out = false;
        for (h, found) in hide.iter().zip(found.iter_mut()) {
            if super::means(h, Some(name), id.0) {
                (*found, out) = (true, true);
            }
        }
        any |= out;
        out
    };
    p.shapes.retain(|s| !asked(&s.name, s.id));
    p.effects.retain(|e| !asked(&e.name, e.id));
    let mut gone = vec![];
    p.skipped.retain(|(id, why)| {
        // Its text begins with the shape's name.
        let name = why.split(": ").next().unwrap_or_default();
        let out = asked(name, *id);
        if out {
            gone.push(why.clone());
        }
        !out
    });
    // A warning may say more behind it.
    let told = |w: &String| gone.iter().any(|why| w.starts_with(why.as_str()));
    p.errors.retain(|w| !told(w));
    p.warnings.retain(|w| !told(w));
    any
}

/// Takes out what a switch node doesn't show: the game doesn't either. `parse` keeps it, for the 3D view. True when
/// there was some.
fn not_switched_on(p: &mut ParsedNif, h: &Header, b: &[u8]) -> bool {
    let g = nif::graph::read_graph(h, b);
    let mut gone = vec![];
    let mut off = |name: &str, id: ShapeId| {
        let off = nif::graph::switched_off(&g, h, b, id.0);
        if off {
            gone.push(name.to_string());
        }
        off
    };
    p.shapes.retain(|s| !off(&s.name, s.id));
    p.effects.retain(|e| !off(&e.name, e.id));
    if !gone.is_empty() {
        let names = super::pose::listed(&gone);
        p.warnings.push(format!(
            "not drawn, a switch node above them shows other parts: {names}"
        ));
    }
    !gone.is_empty()
}

/// The first of `hide` that none of `files` has. None too when one of them can't be read: it may have it.
fn no_file_has<'a>(files: &[Input], hide: &'a [String]) -> Option<&'a String> {
    let mut left: Vec<&String> = hide.iter().collect();
    for f in files {
        if left.is_empty() {
            break;
        }
        let scan = f
            .read()
            .and_then(|b| guarded(|| nif::scan::scan(&b).map_err(|e| e.to_string())));
        let Ok(scan) = scan else { return None };
        for row in &scan.shapes {
            let name = row.head.name.clone();
            let name = name.unwrap_or_else(|| format!("block {}", row.block).into());
            left.retain(|h| !super::means(h, Some(&name), row.block));
        }
    }
    left.first().copied()
}

/// How many moments of a clip the camera is set up for.
const SWEEP: usize = 17;

/// The spheres around the shapes that draw with the collision asked for, and around those named `look_at`, wherever the clip takes them. `None` for
/// a sphere without a shape.
fn sweep<'a>(
    model: &Model,
    drawn: &HashSet<ShapeId>,
    at: &[Option<f32>],
    look_at: Option<&'a str>,
) -> Result<[Option<Sphere>; 2], String> {
    let mut all: Vec<Place> = vec![];
    for m in &model.moves {
        let [start, stop] = m.range();
        let step = |i: usize| start + (stop - start) * i as f32 / (SWEEP - 1) as f32;
        let times = (0..SWEEP).map(step).chain(at.iter().flatten().copied());
        all.extend(times.filter(|t| t.is_finite()).flat_map(|t| m.places(t)));
    }
    let moved: HashSet<ShapeId> = all.iter().map(|p| p.id).collect();
    let p = &model.parsed;
    let lit = p.shapes.iter().map(|s| (s.id, &s.name, &s.mesh, s.world));
    let fx = p.effects.iter().map(|e| (e.id, &e.name, &e.mesh, e.world));
    let lit = lit.filter(|s| drawn.contains(&s.0));
    // As in the 3D view, effects count when there is nothing else.
    let parts: Vec<_> = match drawn.is_empty() {
        true => fx.collect(),
        false => lit.collect(),
    };
    let still = parts.iter().map(|s| (s.0, s.3));
    let still = still.chain(p.collision.iter().map(|c| (c.id, c.world)));
    all.extend(
        still
            .filter(|s| !moved.contains(&s.0))
            .map(|(id, world)| Place {
                id,
                world,
                hidden: false,
                bones: None,
            }),
    );
    let mesh: HashMap<ShapeId, _> = parts.iter().map(|s| (s.0, (s.1, s.2))).collect();
    let (all, mesh) = (&all, &mesh);
    let of = |name: Option<&'a str>| {
        let shown = all.iter().filter(|p| !p.hidden).filter_map(move |p| {
            let (own, mesh) = mesh.get(&p.id)?;
            name.is_none_or(|n| model.means(n, p.id, own))
                .then_some((*mesh, p))
        });
        shown.flat_map(|(m, p)| points(m, &p.world, p.bones.as_ref().map(|b| &b[..])))
    };
    let body: HashMap<ShapeId, &Body> = p.collision.iter().map(|c| (c.id, &*c.body)).collect();
    let bodies = all
        .iter()
        .filter_map(|p| Some(corners(body.get(&p.id)?, &p.world)));
    let bodies = bodies.flatten();
    if !in_reach(of(None)) || !in_reach(bodies.clone()) {
        return Err("the clip moves it too far away to draw".into());
    }
    let sphere = |s: Option<(Sphere, f32)>| s.map(|s| s.0);
    let whole = [sphere(around(of(None))), sphere(around(bodies))];
    let whole = whole.into_iter().flatten().reduce(both);
    Ok([whole, look_at.and_then(|n| sphere(around(of(Some(n)))))])
}

/// What is true of every picture of one model.
struct Loaded {
    model: Sphere,
    framed: Sphere,
    missing: Vec<String>,
    problems: Vec<String>,
    notes: Vec<String>,
    moves: Vec<Moves>,
}

impl Loaded {
    /// Puts the model as the clip has it at `at`, or at its start, and gives that time. What fails goes to `problems`.
    fn pose(
        &self,
        r: &mut Renderer,
        at: Option<f32>,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
        problems: &mut Vec<String>,
    ) -> Result<Option<f32>, String> {
        let Some(first) = self.moves.first() else {
            return Ok(None);
        };
        let start = Some(first.range()[0]).filter(|t| t.is_finite());
        let t = at.or(start).unwrap_or(0.0);
        let places: Vec<Place> = self.moves.iter().flat_map(|m| m.places(t)).collect();
        r.set_places(&places);
        for (id, still, tracks) in self.moves.iter().flat_map(|m| &m.looks) {
            r.set_material(*id, apply_anim(still, tracks, t), textures)?;
        }
        failed(r, problems);
        Ok(Some(t))
    }
}

/// Adds the shapes that couldn't be drawn, unless `problems` tells of them already.
fn failed(r: &Renderer, problems: &mut Vec<String>) {
    for s in r.shapes() {
        if let ShapeStatus::Failed { error, .. } = &s.status {
            if !problems.iter().any(|p| p.contains(error)) {
                problems.push(format!("{}: {error}", nif::text::label(&s.name)));
            }
        }
    }
}

fn load(
    stage: &mut Stage,
    files: &[Input],
    textures: &Sources,
    req: &RenderRequest,
    plan: &Plan,
    posed: Option<&Rc<Posed>>,
    all_hidden_here: bool,
) -> Result<Loaded, String> {
    let clip = req.clip.as_deref();
    let effects = !req.no_effects;
    let hide = &req.hide;
    let whole = read(
        files,
        effects,
        plan.collision,
        clip,
        posed,
        hide,
        all_hidden_here,
    )?;
    let unread = RefCell::new(vec![]);
    let rep = stage
        .r
        .load_parsed_sync(&whole.parsed, &textures.of(files, &unread));
    let mut problems = rep.errors;
    problems.extend(rep.compile_errors);
    problems.extend(unread.into_inner());
    let mut notes = posed.map(|p| p.notes.clone()).unwrap_or_default();
    notes.extend(rep.warnings);
    notes.extend(stage.r.take_late_warnings());
    failed(&stage.r, &mut problems);
    let why = problems.iter().chain(&notes).next().cloned();
    let missing = rep.missing_textures;
    if !missing.is_empty() {
        let n = counted(missing.len(), "texture", "textures");
        let mut text = format!("{n} not found; a missing colour is drawn magenta");
        if !textures.any() && files.iter().any(|f| f.packed.is_some()) {
            text.push_str("; --mo2 or --data names the load order to look in");
        }
        match req.allow_missing {
            true => notes.push(text),
            false => problems.push(text),
        }
    }
    if stage.r.gpu().warp {
        notes.push("drawn by Windows' software renderer, without a graphics card".into());
    }
    let model = stage.r.bounds().filter(|_| rep.shapes + rep.collision > 0);
    let model = [model, stage.r.collision_bounds()];
    let model = model.into_iter().flatten().reduce(both);
    let model = model.ok_or_else(|| match why {
        Some(why) => format!("no shape could be drawn: {why}"),
        None => "no shape could be drawn".into(),
    })?;
    let framed = match &req.look_at {
        None => model,
        Some(asked) => {
            let is = |id, name: &str| whole.means(asked, id, name);
            stage.r.bounds_of(is).ok_or_else(|| {
                let names: Vec<String> = stage
                    .r
                    .shapes()
                    .iter()
                    .filter(|s| s.status == ShapeStatus::Drawing)
                    .map(|s| s.name.to_string())
                    .collect();
                let first = names[..names.len().min(10)].join(", ");
                format!("no shape {asked} to look at; there are {first}")
            })?
        }
    };
    let [model, framed] = match whole.moves.is_empty() {
        true => [model, framed],
        false => {
            let all = stage.r.shapes().into_iter();
            let drawn = all.filter(|s| s.status == ShapeStatus::Drawing);
            let drawn = drawn.map(|s| s.id).collect();
            let look_at = req.look_at.as_deref();
            let [all, named] = sweep(&whole, &drawn, &plan.at, look_at)?;
            let model = all.unwrap_or(model);
            [model, named.unwrap_or(model)]
        }
    };
    Ok(Loaded {
        moves: whole.moves,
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

/// `<name>_<view>.png` beside where the file itself would go, or `<name>_<view>_<clip>.png`,
/// with `_<time>` behind it when times were asked for.
fn picture_of(f: &Input, v: &View, clip: Option<&str>, at: Option<f32>) -> PathBuf {
    let mut name = OsString::from(f.rel.file_stem().unwrap_or_default());
    name.push(format!("_{}", v.name));
    if let Some(clip) = clip {
        let refused = |c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c);
        name.push(format!("_{}", clip.replace(refused, "_")));
    }
    if let Some(t) = at {
        name.push(format!("_{t}"));
    }
    name.push(".png");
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
    let textures = Sources::new(&req.lookup)?;
    let (files, unread) = collect(inputs, recursive, &textures)?;
    let posed = req.pose.as_deref().zip(req.skeleton.as_deref());
    let posed = posed.map(|(clip, tree)| Posed::load([clip, tree], &plan.at, &textures));
    let posed = posed.transpose()?.map(Rc::new);
    let moved_by = req.pose.as_deref().and_then(Path::file_stem);
    let moved_by = moved_by.map(|n| n.to_string_lossy().into_owned());
    let moved_by = moved_by.as_deref().or(req.clip.as_deref());
    let out = real_output(&to.out, inputs)?;
    let jobs: Vec<&[Input]> = match req.together {
        // A folder that can't be read may hold a part of the model.
        true if !unread.is_empty() || files.is_empty() => vec![],
        true => vec![&files],
        false => files.chunks(1).collect(),
    };
    let pictures: Vec<Input> = jobs
        .iter()
        .flat_map(|job| plan.pictures().map(|(v, at)| (&job[0], v, at)))
        .map(|(f, v, at)| Input {
            rel: picture_of(f, v, moved_by, at),
            ..f.clone()
        })
        .collect();
    no_clash(&to.out, &out, &pictures, &files, &textures)?;
    let one_model = jobs.len() <= 1;
    // A folder that can't be read may have a file with the name.
    let ask_all = !one_model && unread.is_empty();
    if let Some(asked) = no_file_has(&files, &req.hide).filter(|_| ask_all) {
        return usage(format!("no file has a shape {asked} to hide"));
    }

    let mut tally = Tally::default();
    for r in unread {
        tally.count(&r);
        row(r);
    }
    let mut stage: Option<Stage> = None;
    for (job, pictures) in jobs.iter().zip(pictures.chunks(plan.pictures().count())) {
        if cancel.is_cancelled() {
            tally.0.cancelled = true;
            break;
        }
        let mut job = Job {
            files: job,
            pictures,
            plan: &plan,
            textures: &textures,
            posed: posed.as_ref(),
            one_model,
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
    /// One per view and time.
    pictures: &'a [Input],
    plan: &'a Plan,
    textures: &'a Sources,
    posed: Option<&'a Rc<Posed>>,
    /// The run draws nothing else.
    one_model: bool,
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
        for ((v, at), picture) in self.plan.pictures().zip(self.pictures) {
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
                camera: None,
                at,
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
                    None => {
                        let (req, plan) = (self.req, self.plan);
                        let (posed, one) = (self.posed, self.one_model);
                        let new = load(stage, self.files, self.textures, req, plan, posed, one)?;
                        loaded.insert(new)
                    }
                };
                r.problems.clone_from(&l.problems);
                // Its texture lines were told by the load.
                let told = RefCell::new(vec![]);
                let of = self.textures.of(self.files, &told);
                r.at = l.pose(&mut stage.r, at, &of, &mut r.problems)?;
                let (w, h) = self.plan.size;
                let scene = self.plan.scene(v, l.model, l.framed);
                let seen = View3d::new(&scene.camera, None, w, h);
                let [x, y, z, _] = seen.view[2];
                r.camera = Some(PictureCamera {
                    position: seen.eye,
                    direction: [x, y, z],
                    fov_y: FOV_Y,
                });
                let px = stage.r.render(&scene, w, h)?;
                r.state = write(self.to, &dest, looked, &png(&px, (w, h))?, false)?;
                r.adapter = Some(stage.r.gpu().adapter.clone());
                r.missing_textures.clone_from(&l.missing);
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
