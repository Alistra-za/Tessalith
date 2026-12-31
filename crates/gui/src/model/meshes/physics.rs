//! Hair and cloth in motion in the Meshes view's 3D frame (Note QF): what its controls hold, and the thread that finds
//! and reads the files and runs the physics. The thread owns all of it, because neither Bullet's world nor the file
//! finder may leave the thread that made it. It ends when `Physics` is dropped.
use super::nif_edit::next_key;
use super::{MeshesModel, ScanTarget};
use crate::model::picker::{Picker, PickerKind, PickerPurpose, PickerSpec};
use crate::model::viewport3d::{read_file, Content, FileSource, MeshSpec, V3State};
use crate::nif_cmd::worn::Worn;
use crate::nif_cmd::Lookup;
use eframe::egui;
use nif::graph::{mul, world, Mat3x4};
use nif::header::Header;
use nif::motion::Pose;
use nif::net::read_net;
use render3d::places::Rig;
use render3d::{ParsedNif, Place};
use smp_sim::build::build_with;
use smp_sim::drive::{seen, wind, Act, Motion, Player};
use smp_sim::pattern::shared;
use smp_sim::system::Solver;
use smp_sim::tree::Tree;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// Steps a second, whatever the window draws: other lengths give other swings.
const FPS: f32 = 60.0;
/// A slow frame gets no more than these; the rest of its time is dropped.
const MOST_STEPS: u32 = 4;
pub const OLD_CPU: &str = "Physics needs a processor with AVX2 and FMA";
const PATTERNS: &str = "SKSE\\Plugins\\hdtSkinnedMeshConfigs\\patterns";

/// The files that physics needs besides the mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Physics,
    Skeleton,
    Pose,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Physics, Role::Skeleton, Role::Pose];

    pub fn label(self) -> &'static str {
        match self {
            Role::Physics => "Physics file",
            Role::Skeleton => "Skeleton",
            Role::Pose => "Rest pose",
        }
    }

    fn kind(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Role::Physics => ("SMP physics", &["xml"]),
            Role::Skeleton => ("Skeleton", &["nif"]),
            Role::Pose => ("Havok skeleton", &["hkx"]),
        }
    }

    /// Where the game has it; the mesh itself names the physics file.
    fn game(self, male: bool) -> Option<&'static str> {
        let folder = match (self, male) {
            (Role::Physics, _) => return None,
            (Role::Skeleton, false) => "character assets female\\skeleton_female.nif",
            (Role::Pose, false) => "character assets female\\skeleton_female.hkx",
            (Role::Skeleton, true) => "character assets\\skeleton.nif",
            (Role::Pose, true) => "character assets\\skeleton.hkx",
        };
        Some(folder)
    }
}

/// What stays when another mesh is picked, but for the files.
#[derive(Debug, Clone)]
pub struct Setup {
    pub male: bool,
    pub motion: Motion,
    /// As a weather has it, 0 to 1. It blows from ahead of the actor who starts.
    pub wind: f32,
    /// By `Role`: chosen by hand, in place of what the game loads. Closing the physics gives them up.
    picks: [Option<PathBuf>; 3],
}

impl Default for Setup {
    fn default() -> Setup {
        Setup {
            male: false,
            // The view stands in front, where a swing straight back is hardly seen.
            motion: Motion::Turn,
            wind: 0.0,
            picks: [None, None, None],
        }
    }
}

enum Ask {
    /// So many frames on. This and `Restart` get `Places` each.
    Steps(u32),
    Restart(Motion),
    Wind(f32),
}

enum Told {
    File(Role, PathBuf),
    Ready {
        nif: Arc<ParsedNif>,
        notes: Vec<String>,
    },
    Places(Vec<Place>),
    /// The thread is at its end: with an error, or because nobody asks any more.
    Over(Result<(), String>),
}

/// The open controls and the run they steer.
pub struct Physics {
    mesh: Arc<MeshSpec>,
    /// The content that stands in the view for `mesh`, since `Told::Ready`.
    key: Option<u64>,
    asks: Sender<Ask>,
    told: Receiver<Told>,
    /// Answers that are on their way. The first places come unasked.
    waiting: u32,
    /// Time that was drawn and not yet asked for, in seconds.
    due: f32,
    /// The view hasn't taken them yet.
    places: Option<Vec<Place>>,
    pub playing: bool,
    /// By `Role`, where each was found.
    pub files: [Option<PathBuf>; 3],
    pub notes: Vec<String>,
    pub error: Option<String>,
    pub picker: Picker,
}

impl Physics {
    /// There is something to play.
    pub fn ready(&self) -> bool {
        self.key.is_some() && self.error.is_none()
    }

    /// Something will change without a click.
    pub fn busy(&self) -> bool {
        self.playing || self.waiting > 0 || self.places.is_some()
    }

    pub fn play(&mut self) {
        self.playing = true;
        self.due = 0.0;
    }

    /// From the beginning, playing or paused as before.
    pub fn restart(&mut self, setup: &Setup) {
        if self.asks.send(Ask::Restart(setup.motion)).is_ok() {
            self.waiting += 1;
            self.due = 0.0;
        }
    }

    pub fn set_wind(&mut self, setup: &Setup) {
        // An error here comes as `Told::Over` too.
        let _ = self.asks.send(Ask::Wind(setup.wind));
    }

    /// `male`: whose skeleton is worn now.
    pub fn pick(&self, ctx: &egui::Context, role: Role, male: bool) {
        let start = self.files[role as usize].as_deref();
        let start = start.and_then(|p| Some(p.parent()?.to_path_buf()));
        let spec = PickerSpec {
            title: Some(role.label()),
            kind: PickerKind::File {
                filter: role.kind(),
            },
            start: None,
            // Looked at off the window's thread: the drive may be gone.
            start_candidates: start.into_iter().collect(),
        };
        self.picker
            .request(ctx, PickerPurpose::Physics(role, male), None, spec);
    }
}

impl MeshesModel {
    /// Reads what the shown mesh needs and holds it still at the start of its motion.
    pub fn open_physics(&mut self) {
        self.physics_setup.picks = [None, None, None];
        self.run_physics(None);
    }

    /// The other actor's skeleton has another place, so files chosen for this one don't count there.
    pub fn set_physics_actor(&mut self, male: bool) {
        self.physics_setup.male = male;
        let file = self.physics_file();
        self.physics_setup.picks = [None, None, None];
        self.run_physics(file);
    }

    /// The physics file that was chosen by hand.
    fn physics_file(&self) -> Option<PathBuf> {
        self.physics_setup.picks[Role::Physics as usize].clone()
    }

    fn run_physics(&mut self, file: Option<PathBuf>) {
        // The same one, or the answer of a dialog that is open now would reach nobody.
        let picker = self.physics.as_ref().map(|p| p.picker.clone());
        self.close_physics();
        self.physics_setup.picks[Role::Physics as usize] = file;
        let Some(Content::Mesh(mesh)) = self.v3.content() else {
            return;
        };
        let job = Job {
            mesh: mesh.clone(),
            // Not `target`: that may be chosen since, and the mesh is of the scan.
            lookup: match &self.scanned {
                Some(ScanTarget::Mo2 { root, profile }) => Lookup {
                    mo2: Some(root.clone()),
                    profile: Some(profile.clone()),
                    ..Lookup::default()
                },
                Some(ScanTarget::Folder(f)) => Lookup {
                    data: vec![f.clone()],
                    ..Lookup::default()
                },
                None => Lookup::default(),
            },
            setup: self.physics_setup.clone(),
        };
        let mesh = job.mesh.clone();
        let (asks, asked) = channel();
        let (tell, told) = channel();
        let to = tell.clone();
        crate::model::set_preview::spawn(
            tell,
            move || Told::Over(run(&job, &asked, &to)),
            |why| Told::Over(Err(why)),
        );
        self.physics = Some(Physics {
            mesh,
            key: None,
            asks,
            told,
            waiting: 1,
            due: 0.0,
            places: None,
            playing: false,
            files: [None, None, None],
            notes: vec![],
            error: None,
            picker: picker.unwrap_or_else(Picker::shared),
        });
    }

    /// Puts the mesh back as it was shown before.
    pub fn close_physics(&mut self) {
        let Some(p) = self.physics.take() else {
            return;
        };
        if p.key.is_some() && self.shows(&p) {
            self.v3.set_content(Some(Content::Mesh(p.mesh)), true);
            self.v3
                .read_profiles(self.store_path.as_deref(), &self.shapes);
        }
    }

    /// The mesh that stands in motion in the view, as it was picked.
    pub(super) fn moving_mesh(&self) -> Option<&MeshSpec> {
        let p = self.physics.as_ref().filter(|p| self.shows(p))?;
        Some(&p.mesh)
    }

    /// Ends the physics of a mesh that the view has no more. Also for a frame that draws no 3D view.
    pub fn end_stale_physics(&mut self) {
        if self.physics.as_ref().is_some_and(|p| !self.shows(p)) {
            self.physics = None;
        }
    }

    /// Whether the view still has what `p` runs for. Another mesh, the other side or Edit put something else there.
    fn shows(&self, p: &Physics) -> bool {
        match self.v3.content() {
            Some(Content::Mesh(m)) => p.key.is_none() && Arc::ptr_eq(m, &p.mesh),
            Some(Content::Parsed { key, .. }) => p.key == Some(*key),
            _ => false,
        }
    }

    /// One drawn frame, `dt` after the one before. Call it right before the view is drawn, so that it shows the places
    /// that came in.
    pub fn tick_physics(&mut self, dt: f32) {
        self.end_stale_physics();
        let Some(mut p) = self.physics.take() else {
            return;
        };
        for picked in p.picker.take() {
            let (PickerPurpose::Physics(role, male), Some(path)) = (picked.purpose, picked.path)
            else {
                continue;
            };
            // The other actor's bones, asked for before the switch.
            if role != Role::Physics && male != self.physics_setup.male {
                continue;
            }
            self.physics = Some(p);
            self.physics_setup.picks[role as usize] = Some(path);
            return self.run_physics(self.physics_file());
        }
        while let Ok(told) = p.told.try_recv() {
            match told {
                Told::File(role, path) => p.files[role as usize] = Some(path),
                Told::Ready { nif, notes } => {
                    let key = next_key();
                    let textures = Arc::new(p.mesh.textures.clone());
                    let content = Content::Parsed { key, nif, textures };
                    self.v3.set_content(Some(content), true);
                    self.v3
                        .read_profiles(self.store_path.as_deref(), &self.shapes);
                    p.key = Some(key);
                    p.notes = notes;
                }
                Told::Places(places) => {
                    p.waiting -= 1;
                    p.places = Some(places);
                }
                Told::Over(end) => {
                    p.waiting = 0;
                    p.playing = false;
                    p.error = end.err().or(p.error);
                }
            }
        }
        // Nothing is drawn until the view gets new content, and it says so itself.
        if matches!(self.v3.state, V3State::Error(_)) {
            p.playing = false;
            p.places = None;
        }
        // Nobody sees what passes before the view has loaded.
        if p.playing && self.v3.has_loaded() {
            p.due += dt;
            let steps = ((p.due * FPS) as u32).min(MOST_STEPS);
            // One request at a time: a slow simulation runs slowly and nothing piles up.
            if p.waiting == 0 && steps > 0 && p.asks.send(Ask::Steps(steps)).is_ok() {
                p.waiting = 1;
                p.due = (p.due - steps as f32 / FPS).min(1.0 / FPS);
            }
        }
        // False until the view has loaded what `Ready` brought.
        if let Some(places) = &p.places {
            if self.v3.set_places(places.clone()) {
                p.places = None;
            }
        }
        self.physics = Some(p);
    }
}

struct Job {
    mesh: Arc<MeshSpec>,
    lookup: Lookup,
    setup: Setup,
}

/// Nobody listens any more.
struct Gone;

/// With sides of this length.
fn sized(m: &Mat3x4, size: f32) -> Mat3x4 {
    let long = |k: usize| m.iter().map(|row| row[k] * row[k]).sum::<f32>().sqrt();
    let by: [f32; 3] = std::array::from_fn(|k| size / long(k).max(f32::MIN_POSITIVE));
    m.map(|[x, y, z, at]| [x * by[0], y * by[1], z * by[2], at])
}

fn run(job: &Job, asked: &Receiver<Ask>, tell: &Sender<Told>) -> Result<(), String> {
    if !smp_sim::runs_here() {
        return Err(OLD_CPU.into());
    }
    let say = |t: Told| tell.send(t).map_err(|_| Gone);
    let on_disk = match &job.mesh.nif {
        FileSource::Loose(p) => p.clone(),
        FileSource::Bsa { archive, norm } => archive.join(norm.replace('/', "\\")),
        other => return Err(format!("{other:?} is no file")),
    };
    let bytes = read_file(&job.mesh.nif)?;
    let worn = Worn::new(&on_disk, &job.lookup)?;
    let read = |role: Role, game: &str| -> Result<(PathBuf, Vec<u8>), String> {
        let (path, bytes) = match &job.setup.picks[role as usize] {
            Some(p) => {
                let read = std::fs::read(p);
                (
                    p.clone(),
                    read.map_err(|e| format!("{}: {e}", p.display()))?,
                )
            }
            None => {
                let hit = worn.find(game)?;
                let hit = hit.ok_or_else(|| format!("{game} isn't found. Choose the file."))?;
                (hit.path, hit.bytes)
            }
        };
        say(Told::File(role, path.clone())).map_err(|_| "nobody listens")?;
        Ok((path, bytes))
    };
    let actor = |role: Role| {
        let game = role.game(job.setup.male).unwrap_or_default();
        read(role, &format!("meshes\\actors\\character\\{game}"))
    };
    let (skeleton, pose) = (actor(Role::Skeleton)?, actor(Role::Pose)?);
    let mut tree = Tree::read(&skeleton.1, Some(&pose.1))
        .map_err(|e| format!("{}, {}: {e}", skeleton.0.display(), pose.0.display()))?;
    let part = tree.merge(&bytes)?;
    let named = part.physics.as_deref();
    if named.is_none() && job.setup.picks[Role::Physics as usize].is_none() {
        return Err("This mesh names no physics file. Choose one.".into());
    }
    let (path, xml) = read(Role::Physics, named.unwrap_or_default())?;
    // A folder that can't be read matters only to a file that uses it.
    let patterns = match xml.windows(8).any(|w| w == b"<pattern") {
        true => shared(&worn.folders(PATTERNS))?,
        false => vec![],
    };
    // It may hold the lists of many archives.
    drop(worn);
    let system = build_with(&tree, &part, &xml, &patterns, 1.0)
        .map_err(|e| format!("{}: {e}", path.display()))?;

    let header = Header::parse(&bytes).map_err(|e| e.to_string())?;
    let parsed = job.mesh.parse(&bytes);
    if parsed.le_mesh {
        return Err("This is an LE mesh now, which the 3D view doesn't show.".into());
    }
    let rig = Rig::new(&header, &bytes, &parsed);
    // The mesh's nodes that the actor has, each with its place in the tree. By name what a skin hangs on, as physics
    // finds it, and what the merge passes over.
    let skins: BTreeSet<u32> = rig.bones().collect();
    let known = |block: &u32| {
        if let Some(at) = part.node(*block).filter(|_| !skins.contains(block)) {
            return Some((*block, at));
        }
        let name = read_net(&header, &bytes, *block as usize).ok()?.name;
        let name = String::from_utf8_lossy(header.string(name)?);
        Some((*block, tree.find(&part, &name)?))
    };
    let mut nodes: Vec<(u32, usize)> = rig.graph.local.keys().filter_map(known).collect();
    nodes.sort_unstable();
    // All is seen from the bone that most joints hang on, so that the camera stays with the actor.
    let ties = |i: usize| system.ties.iter().filter(|t| t.ends().contains(&i)).count();
    let anchor = (0..system.bones.len())
        .filter(|i| system.bones[*i].body.kinematic != 0)
        .max_by_key(|i| ties(*i))
        .map(|i| system.bones[i].node)
        .ok_or("This physics hangs on no bone of the actor.")?;
    // The mesh need not have that one: any other says where the actor stands in it.
    let (block, near) = *nodes
        .iter()
        .find(|n| n.1 == anchor)
        .or(nodes.first())
        .ok_or("This mesh has none of the actor's bones.")?;
    let rest = rig
        .graph
        .local
        .get(&block)
        .ok_or("a node without a place")?;
    // As the actor has it: the mesh may have it in another size, and `seen` leaves a stretch out.
    let size = |node: usize| tree.place(node, 1.0).scale;
    let rest = sized(&world(&rig.graph, block, rest), size(near));

    let notes = system.notes.iter().chain(&rig.notes).cloned().collect();
    let nif = Arc::new(parsed);
    let blows = |strength: f32| wind(strength, 0.0);
    let start = |motion: Motion, strength: f32| {
        let act = Act {
            motion,
            animation: None,
            wind: blows(strength),
        };
        Player::new(&tree, &system, 1.0, &Solver::default(), act, FPS)
    };
    let mut strength = job.setup.wind;
    let mut player = start(job.setup.motion, strength);
    let mut steps = 1;
    let mut base = None;
    if say(Told::Ready { nif, notes }).is_err() {
        return Ok(());
    }
    loop {
        let mut last = None;
        for _ in 0..steps {
            last = Some(player.step()?);
        }
        if let Some(shot) = last {
            // From the first one, before anything has moved.
            let rest = *base.get_or_insert_with(|| match near == anchor {
                true => rest,
                false => {
                    let at = seen(&tree, &system, 1.0, &shot, near)[anchor];
                    sized(&mul(&rest, &at), size(anchor))
                }
            });
            let at = seen(&tree, &system, 1.0, &shot, anchor);
            let mut graph = rig.graph.clone();
            for (block, node) in &nodes {
                // From here it stands by itself, and what hangs on it follows.
                graph.parent.remove(block);
                graph.local.insert(*block, mul(&rest, &at[*node]));
            }
            let hidden = BTreeSet::new();
            let places = rig.places(&Pose { graph, hidden });
            if say(Told::Places(places)).is_err() {
                return Ok(());
            }
        }
        steps = match asked.recv() {
            Err(_) => return Ok(()),
            Ok(Ask::Steps(n)) => n,
            Ok(Ask::Restart(motion)) => {
                player = start(motion, strength);
                1
            }
            Ok(Ask::Wind(to)) => {
                strength = to;
                player.set_wind(blows(strength));
                0
            }
        };
    }
}
