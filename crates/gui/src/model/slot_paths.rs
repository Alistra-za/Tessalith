//! Notes RG6, RL5: a slot path that no output of the project is written to, while the project writes one file of that
//! name somewhere else. The set editor offers that file; Problems, Review and the export go by what the last scan and a
//! look on disk have at the path.
use super::cs_pbr::{Stamp, Supply};
use super::export_scope::ExportScope;
use super::pbr_export::{held_entries, writes_entry};
use super::sets::{member_output_key, output_roots, projected_slot, views};
use super::txst_map::slot_path_key;
use super::{cached, AppModel};
use crate::sets_doc::slot_path_mark;
use crate::settings::MeshesSettings;
use engine::manifest::{Manifest, ManifestEntry};
use engine::publish::same_file;
use modscan::mo2::{loose_origins, Instance, OriginKind};
use modscan::store::Store;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
#[cfg(feature = "test-hooks")]
use std::sync::Condvar;
use std::sync::{Arc, Mutex, OnceLock};

/// What is at a slot's path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathState {
    /// The look on disk has not answered yet.
    Looking,
    /// A file, in the export.
    Ours,
    /// Nothing that was found, but no scan of a whole game says so, or a folder could not be read.
    Unchecked,
    /// Nothing, by the scan and on disk. Holds what the scan says, as a row starts its second sentence.
    Missing(String),
}

/// The one file of the project with the name a slot's path ends in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathHint {
    /// The item that writes it, its file name, and the game path it is written to.
    pub item: String,
    pub name: String,
    pub now: String,
    /// The path the slot has.
    pub stored: String,
    pub state: PathState,
}

impl PathHint {
    /// What Problems and Review say of game slot `n`; `None` when there is nothing to say.
    pub fn problem(&self, n: u8) -> Option<String> {
        let PathHint {
            name, now, stored, ..
        } = self;
        const SKIPS: &str = "PGPatcher skips a mesh when one texture is missing";
        let what = match &self.state {
            PathState::Looking | PathState::Ours => return None,
            PathState::Unchecked => {
                format!("Slot {n} names {stored}, which wasn't checked against the other mods. {SKIPS}.")
            }
            PathState::Missing(scan) => {
                format!("Slot {n}: no file at {stored}. {scan}, and {SKIPS}.")
            }
        };
        Some(format!("{what} This project writes {name} at {now}."))
    }
}

/// The hints by set id and game slot.
pub type PathHints = BTreeMap<String, BTreeMap<u8, PathHint>>;

/// A game path to look for on disk (canonical), and the folder the scan's one loose copy was in.
type Wanted = BTreeSet<(String, Option<PathBuf>)>;

/// What the rows say of the slot paths an export of the whole project writes and nobody could look up, each with its set.
/// It is no question, because no answer would come of asking.
pub(super) fn unchecked(m: &AppModel) -> Vec<String> {
    let (views, hints) = (views(m), path_hints(m));
    let answered = |mark| m.sets_doc.as_ref().is_some_and(|d| d.is_intended(&mark));
    let mut out = vec![];
    for v in views.iter() {
        let Some(of_set) = hints.get(&v.id) else {
            continue;
        };
        if !m.view_in_run(v) || !writes_entry(m, v) {
            continue;
        }
        let open = of_set.iter().filter(|(n, h)| {
            h.state == PathState::Unchecked && !answered(slot_path_mark(&v.id, **n, &h.stored))
        });
        let says = open.filter_map(|(n, h)| h.problem(*n));
        out.extend(says.map(|text| format!("{}: {text}", v.id)));
    }
    out
}

/// What `answers_due` waits for, as a message to the user names it.
pub(super) fn looked_for(m: &AppModel, scope: Option<&ExportScope>) -> String {
    let b = built(m);
    let mut due = due(m, &b, &b.asks, scope);
    let first = due.next();
    match (first, due.count()) {
        (Some((set, n)), 0) => format!("the file in slot {n} of {set}"),
        (_, more) => format!("the files of {} slot paths", more + 1),
    }
}

/// `ViewCache::path_hints`' value.
#[derive(Clone, Default)]
pub(super) struct Built {
    hints: Arc<PathHints>,
    /// The one file for each path, whatever is at the path: what **Use {path}** goes by. Their `state` says nothing.
    offers: Arc<PathHints>,
    /// What the hints need a look for.
    wanted: Arc<Wanted>,
    asks: Arc<Asks>,
    /// `asks` with the paths `unchecked` may have a note about.
    told: Arc<Asks>,
}

/// The set id and game slot of each path an export has to have an answer about, and its set's run key and the path. Not one
/// the user marked as intended, nor one no scan speaks of, which asks nothing whatever is on disk, nor one of an entry
/// that is left out anyway.
type Asks = BTreeMap<(String, u8), (String, String)>;

fn built(m: &AppModel) -> Built {
    let inner = super::bottom::problems_inner(m);
    cached(
        m,
        |c| {
            let (k, h) = c.path_hints.as_ref()?;
            (*k == inner).then(|| h.clone())
        },
        |c, h| c.path_hints = Some((inner, h)),
        || build(m),
    )
}

/// The hints of the current plan, scan, export and look (built with `problems`, so an unchanged frame builds nothing).
pub fn path_hints(m: &AppModel) -> Arc<PathHints> {
    built(m).hints
}

/// Whether an export has to have an answer about the path in game slot `n` of set `id` (`Built::asks`).
pub(super) fn asks(m: &AppModel, id: &str, n: u8) -> bool {
    built(m).asks.contains_key(&(id.to_string(), n))
}

/// Why an export waits for `answers_due`.
pub(crate) const LOOKING: &str = "Looking for the files of the slot paths";

/// Note RL11: an export of `scope` (`None`: the whole project) has to wait for the look on disk, because one of its own
/// slot paths needs an answer and there is none for the plan, the exports' record, the places and the paths as they are.
pub(super) fn answers_due(m: &AppModel, scope: Option<&ExportScope>) -> bool {
    let b = built(m);
    let due = due(m, &b, &b.asks, scope).next().is_some();
    due
}

/// Note RL11: `sdc export` has to wait for the look on disk, for a question or for a note.
pub(super) fn look_due(m: &AppModel) -> bool {
    let b = built(m);
    let due = due(m, &b, &b.told, None).next().is_some();
    due
}

/// The set and game slot of each path among `paths` that has no answer and is of an export of `scope`.
fn due<'a>(
    m: &'a AppModel,
    b: &'a Built,
    paths: &'a Asks,
    scope: Option<&'a ExportScope>,
) -> impl Iterator<Item = &'a (String, u8)> {
    let look = &m.slot_look;
    let asked = paths.is_empty() || look.is_asked(m, &b.wanted);
    let settled = asked && look.left.is_empty();
    let open = move |norm: &String| !asked || look.left.contains(norm);
    (paths.iter())
        .take_while(move |_| !settled)
        .filter(move |(_, (key, norm))| open(norm) && m.in_run_of(key, scope))
        .map(|(at, _)| at)
}

/// Whether **Use {path}** still means what `offer` said of slot `n` of `set` when its row was drawn: the slot has that
/// path, and that file is the one of its name. Nothing is read from disk, for this runs in the window: a file that came
/// back at the path meanwhile makes the link to one's own texture no less right.
pub(super) fn still_offered(m: &AppModel, set: &str, n: u8, offer: &PathHint) -> bool {
    let now = built(m).offers;
    let now = now.get(set).and_then(|s| s.get(&n));
    now.is_some_and(|h| {
        PathHint {
            state: offer.state.clone(),
            ..h.clone()
        } == *offer
    })
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn build(m: &AppModel) -> Built {
    let views = views(m);
    let (mut hints, mut offers) = (PathHints::new(), PathHints::new());
    let (mut wanted, mut asks, mut told) = (Wanted::new(), Asks::new(), Asks::new());
    let held = std::cell::OnceCell::new();
    let answered = |mark| m.sets_doc.as_ref().is_some_and(|d| d.is_intended(&mark));
    let mut texts = (views.iter())
        .flat_map(|v| v.linked.iter().map(move |(n, l)| (v, *n, l)))
        .filter(|(_, _, l)| l.item.is_none() && l.broken.is_none())
        .peekable();
    if texts.peek().is_none() {
        return Built::default();
    }
    let roots = output_roots(m);
    // By folded file name: the output, or `None` when two items write that name.
    let mut by_name: HashMap<String, Option<(&str, String)>> = HashMap::new();
    for v in views.iter() {
        for it in v.members.iter().filter_map(|k| m.item(k)) {
            let Some(p) = projected_slot(m, &roots, it, member_output_key(v, it).as_ref()) else {
                continue;
            };
            by_name
                .entry(file_name(&p).to_ascii_lowercase())
                .and_modify(|e| {
                    if e.as_ref().is_some_and(|(k, _)| *k != it.key) {
                        *e = None;
                    }
                })
                .or_insert_with(|| Some((&it.key, p)));
        }
    }
    for (v, n, l) in texts {
        let one = by_name.get(&file_name(&l.path).to_ascii_lowercase());
        let Some(Some((item, now))) = one else {
            continue;
        };
        let offer = PathHint {
            item: item.to_string(),
            name: file_name(now).to_string(),
            now: now.clone(),
            stored: l.path.clone(),
            state: PathState::Looking,
        };
        let of_set = offers.entry(v.id.clone()).or_default();
        of_set.insert(n, offer.clone());
        let norm = slot_path_key(&l.path).replace('\\', "/");
        let (scan, folder) = match m.scan_supply(&norm) {
            Supply::Unknown => (None, None),
            Supply::Nothing => (Some(format!("{} knows none", scan_of(m))), None),
            Supply::Loose(folder) => {
                let gone = format!("The one {} had is gone", scan_of(m).replacen('T', "t", 1));
                (Some(gone), Some(folder))
            }
            Supply::Other => continue,
        };
        let open = || !answered(slot_path_mark(&v.id, n, &l.path));
        let held = |v| held.get_or_init(|| held_entries(m))(v);
        if writes_entry(m, v) && open() {
            let at = (v.id.clone(), n);
            let path = (m.run_key(v).into_owned(), norm.clone());
            if scan.is_some() && !held(v) {
                asks.insert(at.clone(), path.clone());
            }
            told.insert(at, path);
        }
        let found = m.slot_look.found.get(&norm).copied();
        wanted.insert((norm, folder));
        let state = match found {
            None => PathState::Looking,
            Some(Found::Theirs) => continue,
            Some(Found::Ours) => PathState::Ours,
            Some(Found::Nothing) => scan.map_or(PathState::Unchecked, PathState::Missing),
            Some(Found::Unsure) => PathState::Unchecked,
        };
        let hint = PathHint { state, ..offer };
        hints.entry(v.id.clone()).or_default().insert(n, hint);
    }
    Built {
        hints: Arc::new(hints),
        offers: Arc::new(offers),
        wanted: Arc::new(wanted),
        asks: Arc::new(asks),
        told: Arc::new(told),
    }
}

/// `The scan of {date}`.
// shortcut: the date of the database file, which a scan made beside an open reader of it leaves as it was; ask the
// database once a scan writes its own time there (NIF team).
fn scan_of(m: &AppModel) -> String {
    let at = m.scan_stamp.and_then(|(at, ..)| at);
    let at = at.and_then(vfs::fmt::local_date_time);
    let day = at.as_deref().and_then(|t| t.split(' ').next());
    day.map_or("The last scan".into(), |d| format!("The scan of {d}"))
}

/// What a look found at a game path. The greatest of the answers counts: a file settles a path, whatever else can't be
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Found {
    Nothing,
    /// No file, but a folder could not be read.
    Unsure,
    /// A file, in the export.
    Ours,
    /// A file, in a folder of another mod.
    Theirs,
}

/// The places a look goes by; another scan, folder or MO2 instance makes what it found void.
#[derive(Clone, PartialEq)]
struct Places {
    /// The scan database, unless a scan is writing it.
    scan: Option<(PathBuf, Stamp)>,
    /// The output folders: one without an Also export, else two.
    roots: Vec<PathBuf>,
    /// The plan's folder between an output folder and the exports' record.
    prefix: PathBuf,
    mo2: MeshesSettings,
}

impl Places {
    fn of(m: &AppModel) -> Self {
        let scan = m.scan_db.clone().filter(|_| !m.scan_store_unsettled);
        Places {
            scan: scan.map(|db| (db, m.scan_stamp)),
            roots: once_each(output_roots(m)),
            prefix: m.plan_prefix(),
            mo2: m.settings.meshes.clone(),
        }
    }
}

/// What a look is asked, and all its answers count for (Note RL11).
#[derive(Clone, PartialEq)]
struct Request {
    wanted: Arc<Wanted>,
    generation: u64,
    exports: u64,
    places: Places,
}

impl Request {
    fn of(m: &AppModel, wanted: &Arc<Wanted>) -> Self {
        Request {
            wanted: wanted.clone(),
            generation: m.generation,
            exports: m.export.revision,
            places: Places::of(m),
        }
    }
}

/// What is on disk at the slot paths the hints are about.
#[derive(Default)]
pub(super) struct SlotLook {
    /// The last answers. The rows show them until the next ones are there, so they don't flicker; whether one still
    /// counts is `is_asked` and `left`.
    found: BTreeMap<String, Found>,
    /// Counts the changes of `found`: part of the hints' key.
    pub(super) rev: u64,
    /// The last request.
    asked: Option<Request>,
    /// The paths of `asked` that have no answer yet.
    left: BTreeSet<String>,
    /// The hints, the MO2 settings, the plan and the export `asked` was last found to be for, so an unchanged frame
    /// builds no `Request`. The rest of one is in the hints' key.
    seen: Option<(Arc<Wanted>, MeshesSettings, u64, u64)>,
    /// The answers to `asked`, until its look is through. A look that a newer one replaced has no receiver.
    out: Option<Receiver<(String, Found)>>,
    lanes: Lanes,
    started: u64,
}

impl SlotLook {
    pub(super) fn out(&self) -> bool {
        self.out.is_some()
    }

    fn seen(&self, m: &AppModel, wanted: &Arc<Wanted>) -> bool {
        self.seen.as_ref().is_some_and(|(w, mo2, plan, exports)| {
            Arc::ptr_eq(w, wanted)
                && (*plan, *exports) == (m.generation, m.export.revision)
                && *mo2 == m.settings.meshes
        })
    }

    /// `asked` is what the model would ask now.
    fn is_asked(&self, m: &AppModel, wanted: &Arc<Wanted>) -> bool {
        // The places last: they are paths built anew.
        let now = |a: &Request| {
            (a.generation, a.exports) == (m.generation, m.export.revision)
                && a.wanted == *wanted
                && a.places == Places::of(m)
        };
        self.seen(m, wanted) || self.asked.as_ref().is_some_and(now)
    }

    /// Starts the look for `now` and voids every answer so far: also of a path that is asked again after another one took
    /// its place. True when the rows lose one.
    fn ask(&mut self, now: Request) -> bool {
        let moved = self.asked.as_ref().is_none_or(|a| a.places != now.places);
        let lost = moved && !self.found.is_empty();
        if lost {
            self.found.clear();
            self.rev += 1;
        }
        self.left = now.wanted.iter().map(|(norm, _)| norm.clone()).collect();
        self.found.retain(|norm, _| self.left.contains(norm));
        self.out = (!self.left.is_empty()).then(|| {
            self.started += 1;
            let (lanes, turn) = (self.lanes.clone(), self.started);
            let run: Run = Arc::new(move |lane, job| lanes.run(lane, turn, job));
            Look::start(now.places.clone(), &now.wanted, &run)
        });
        self.asked = Some(now);
        lost
    }

    /// Takes in the answers that came. True when there was one, or the look is through.
    fn take(&mut self) -> bool {
        let Some(rx) = &self.out else {
            return false;
        };
        let (mut came, mut new) = (false, false);
        let mut put = |norm: String, what| {
            came = true;
            self.left.remove(&norm);
            new |= self.found.insert(norm, what) != Some(what);
        };
        loop {
            match rx.try_recv() {
                Ok((norm, what)) => put(norm, what),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.out = None;
                    came = true;
                    break;
                }
            }
        }
        self.rev += u64::from(new);
        came
    }
}

type Job = Box<dyn FnOnce() + Send>;
/// Runs a job at a place on disk, its lane.
type Run = Arc<dyn Fn(PathBuf, Job) + Send + Sync>;

/// The jobs that wait for a lane's thread, each with the number of its look.
type Waiting = Vec<(u64, Job)>;

/// One thread for each lane with work, so a disk that hangs holds up what is asked of it alone (Note RL11).
#[derive(Clone, Default)]
struct Lanes(Arc<Mutex<HashMap<PathBuf, Waiting>>>);

impl Lanes {
    /// Runs `job` of look `turn` after the job that runs in `lane` now. What older looks still wait for there is dropped.
    fn run(&self, lane: PathBuf, turn: u64, job: Job) {
        let mut all = self.0.lock().unwrap();
        if let Some(waiting) = all.get_mut(&lane) {
            waiting.retain(|(of, _)| *of >= turn);
            waiting.push((turn, job));
            return;
        }
        all.insert(lane.clone(), vec![]);
        let lanes = self.clone();
        std::thread::spawn(move || {
            let mut next = Some(job);
            while let Some(job) = next {
                job();
                next = lanes.next(&lane);
            }
        });
    }

    fn next(&self, lane: &Path) -> Option<Job> {
        let mut all = self.0.lock().unwrap();
        let waiting = all.get_mut(lane)?;
        if waiting.is_empty() {
            all.remove(lane);
            return None;
        }
        Some(waiting.remove(0).1)
    }
}

/// One look on disk. It sends a path's file when it finds one, and with its last job it is dropped and sends the rest: the
/// paths with no file.
struct Look {
    places: Places,
    paths: Vec<String>,
    found: Mutex<BTreeMap<String, Found>>,
    /// `recorded_folders`, `None` when a record can't be read.
    recorded: OnceLock<Option<Vec<PathBuf>>>,
    to: Sender<(String, Found)>,
}

impl Drop for Look {
    fn drop(&mut self) {
        let found = std::mem::take(self.found.get_mut().unwrap());
        for (norm, what) in found.into_iter().filter(|(_, what)| *what < Found::Ours) {
            // Nobody listens to an old look.
            let _ = self.to.send((norm, what));
        }
    }
}

impl Look {
    fn start(places: Places, wanted: &Wanted, run: &Run) -> Receiver<(String, Found)> {
        let (to, rx) = channel();
        let paths: Vec<String> = wanted.iter().map(|(norm, _)| norm.clone()).collect();
        let look = Arc::new(Look {
            found: Mutex::new(paths.iter().map(|p| (p.clone(), Found::Nothing)).collect()),
            paths,
            recorded: OnceLock::new(),
            to,
            places,
        });
        if let Some(export) = look.places.roots.first() {
            run(export.clone(), look.job(|look| look.in_export()));
        }
        let named: Vec<PathBuf> = wanted.iter().filter_map(|(_, f)| f.clone()).collect();
        let db = look.places.scan.as_ref().map(|(db, _)| db.clone());
        let next = run.clone();
        run(
            db.unwrap_or_default(),
            look.job(move |look| look.in_scanned(named, &next)),
        );
        rx
    }

    /// `f` as a job; one that panics leaves the paths unchecked.
    fn job(self: &Arc<Self>, f: impl FnOnce(&Arc<Self>) + Send + 'static) -> Job {
        let look = self.clone();
        Box::new(move || {
            let f = std::panic::AssertUnwindSafe(|| f(&look));
            if std::panic::catch_unwind(f).is_err() {
                look.incomplete();
            }
        })
    }

    fn tell(&self, norm: &str, what: Found) {
        let mut found = self.found.lock().unwrap();
        let Some(was) = found.get_mut(norm).filter(|was| **was < what) else {
            return;
        };
        *was = what;
        if what >= Found::Ours {
            let _ = self.to.send((norm.to_string(), what));
        }
    }

    /// A place that may have any of the paths can't be read.
    fn incomplete(&self) {
        for norm in &self.paths {
            self.tell(norm, Found::Unsure);
        }
    }

    fn recorded(&self) -> &[PathBuf] {
        let read = || recorded_folders(&self.places.prefix, &self.places.roots).ok();
        self.recorded.get_or_init(read).as_deref().unwrap_or(&[])
    }

    fn in_export(&self) {
        let recorded = self.recorded();
        if self.recorded.get() == Some(&None) {
            self.incomplete();
        }
        for norm in &self.paths {
            for p in export_files(&self.places.roots, recorded, norm) {
                match file_at(&p) {
                    Some(true) => self.tell(norm, Found::Ours),
                    Some(false) => {}
                    None => self.tell(norm, Found::Unsure),
                }
            }
        }
    }

    /// The folders of the scan's mods, with those it `named` for a path, then those the MO2 instance has by now.
    fn in_scanned(self: &Arc<Self>, named: Vec<PathBuf>, run: &Run) {
        let mut all = named;
        let scan = self.places.scan.as_ref();
        if let Some((db, _)) = scan.filter(|(db, _)| db.is_file()) {
            match Store::open_read_only(db).and_then(|s| s.enabled_scan_roots()) {
                Ok(scanned) => all.extend(scanned.into_iter().map(|(_, r)| PathBuf::from(r))),
                Err(_) => self.incomplete(),
            }
        }
        let all = once_each(all);
        self.in_mods(all.clone(), run);
        if let Some(root) = &self.places.mo2.instance {
            let next = run.clone();
            run(
                root.clone(),
                self.job(move |look| look.in_instance(all, &next)),
            );
        }
    }

    /// The folders the MO2 instance has now that are not among the `scanned`.
    fn in_instance(self: &Arc<Self>, scanned: Vec<PathBuf>, run: &Run) {
        let mo2 = &self.places.mo2;
        let Some(root) = &mo2.instance else {
            return;
        };
        on_disk(root);
        let Ok(inst) = Instance::load(root, mo2.profile.as_deref()) else {
            return self.incomplete();
        };
        let own = [&inst.game_data, &inst.overwrite].map(PathBuf::clone);
        let new = own.into_iter().filter(|f| !scanned.contains(f));
        self.in_mods(once_each(new), run);
        // In a lane of its own: listing the mods asks the disk about each one.
        let next = run.clone();
        run(
            inst.mods.clone(),
            self.job(move |look| look.in_enabled(&inst, &scanned, &next)),
        );
    }

    /// The folders of the instance's enabled mods that are not among the `scanned`.
    fn in_enabled(self: &Arc<Self>, inst: &Instance, scanned: &[PathBuf], run: &Run) {
        on_disk(&inst.mods);
        let Ok((origins, missing)) = loose_origins(inst) else {
            return self.incomplete();
        };
        // A folder it could not ask about is among those it calls missing.
        let known = |name: &String| file_at(&inst.mods.join(name)).is_some();
        if !missing.iter().all(known) {
            self.incomplete();
        }
        let mods = origins.into_iter().filter(|o| o.kind == OriginKind::Mod);
        let new = mods.map(|o| o.root).filter(|f| !scanned.contains(f));
        self.in_mods(once_each(new), run);
    }

    /// `folders`, which the game may read a loose file from, in a lane for each folder above them.
    fn in_mods(self: &Arc<Self>, folders: Vec<PathBuf>, run: &Run) {
        let mut by_parent: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for f in folders {
            let above = f.parent().unwrap_or(&f).to_path_buf();
            by_parent.entry(above).or_default().push(f);
        }
        for (above, folders) in by_parent {
            let lane = above.clone();
            run(lane, self.job(move |look| look.below(&above, &folders)));
        }
    }

    /// The mods `folders` below `above`: that one can be a drive that isn't there.
    fn below(&self, above: &Path, folders: &[PathBuf]) {
        on_disk(above);
        if !above.is_dir() {
            self.incomplete();
        }
        for norm in &self.paths {
            for p in folders.iter().map(|f| f.join(norm)) {
                match file_at(&p) {
                    Some(true) if self.is_ours(&p, norm) => self.tell(norm, Found::Ours),
                    Some(true) => {
                        self.tell(norm, Found::Theirs);
                        break;
                    }
                    Some(false) => {}
                    None => self.tell(norm, Found::Unsure),
                }
            }
        }
    }

    /// Whether the file `p` at path `norm` is the export's own (Note RY1): the export folder can be a mod too, under
    /// another spelling, behind a link or as the mod's `textures` folder.
    fn is_ours(&self, p: &Path, norm: &str) -> bool {
        export_files(&self.places.roots, self.recorded(), norm)
            .iter()
            .any(|own| same_file(own, p).unwrap_or(false))
    }
}

impl AppModel {
    /// Takes in what a look found, and starts the next one after a change of the paths, the plan, the scan, the export or
    /// the MO2 instance. What an older look finds is dropped. True when a row or a gate may have changed.
    pub(super) fn poll_slot_look(&mut self) -> bool {
        if self.root.is_none() {
            // A folder that was closed has no paths. A disk that hangs keeps its thread.
            let old = std::mem::take(&mut self.slot_look);
            self.slot_look = SlotLook {
                rev: old.rev + u64::from(old.asked.is_some()),
                lanes: old.lanes,
                started: old.started,
                ..Default::default()
            };
            return false;
        }
        // The plan that lands and the export that ends ask again.
        if self.full_plan_pending() || self.export.running.is_some() {
            return false;
        }
        #[cfg(feature = "test-hooks")]
        if self.slot_look.out.is_some() && self.hold_slot_look {
            return false;
        }
        let wanted = built(self).wanted;
        let seen = self.slot_look.seen(self, &wanted);
        let mut changed = false;
        if !seen {
            let now = Request::of(self, &wanted);
            if self.slot_look.asked.as_ref() != Some(&now) {
                changed = self.slot_look.ask(now);
            }
        }
        let came = self.slot_look.take();
        if came || !seen {
            // The hints of these answers, or the frame would compare a whole `Request` for each of its gates.
            let wanted = built(self).wanted;
            let mo2 = self.settings.meshes.clone();
            self.slot_look.seen = Some((wanted, mo2, self.generation, self.export.revision));
        }
        changed || came
    }

    /// Tests: how many looks on disk were started.
    #[cfg(feature = "test-hooks")]
    pub fn slot_looks(&self) -> u64 {
        self.slot_look.started
    }
}

/// `paths` without repeats. Two are one only when spelled alike: a folder may keep names apart that `publish::path_key`
/// joins, and a file in the second would be missed.
fn once_each(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let new = |p: &PathBuf| seen.insert(p.clone());
    paths.into_iter().filter(new).collect()
}

/// Tests: a disk that hangs. While this is there, a look waits before it asks for anything at or below the folder.
#[cfg(feature = "test-hooks")]
pub struct HungDisk(PathBuf);

/// The folder of each `HungDisk`, and whether a look has come to it.
#[cfg(feature = "test-hooks")]
static HUNG: (Mutex<Vec<(PathBuf, bool)>>, Condvar) = (Mutex::new(vec![]), Condvar::new());

#[cfg(feature = "test-hooks")]
impl HungDisk {
    pub fn at(folder: &Path) -> Self {
        HUNG.0.lock().unwrap().push((folder.into(), false));
        HungDisk(folder.into())
    }

    /// Waits until a look has come to it.
    pub fn reached(&self) {
        let waits = |all: &mut Vec<(PathBuf, bool)>| all.contains(&(self.0.clone(), false));
        let all = HUNG.0.lock().unwrap();
        let limit = std::time::Duration::from_secs(60);
        let (all, late) = HUNG.1.wait_timeout_while(all, limit, waits).unwrap();
        // A panic with the lock held would end the other tests too.
        drop(all);
        assert!(!late.timed_out(), "no look came to {}", self.0.display());
    }
}

#[cfg(feature = "test-hooks")]
impl Drop for HungDisk {
    fn drop(&mut self) {
        HUNG.0.lock().unwrap().retain(|(f, _)| *f != self.0);
        HUNG.1.notify_all();
    }
}

/// The seam of `HungDisk`, before each question to a disk that can hang.
fn on_disk(path: &Path) {
    #[cfg(feature = "test-hooks")]
    {
        let mut all = HUNG.0.lock().unwrap();
        while let Some((_, came)) = all.iter_mut().find(|(f, _)| path.starts_with(f)) {
            *came = true;
            HUNG.1.notify_all();
            all = HUNG.1.wait(all).unwrap();
        }
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = path;
}

/// Whether a file is at `path`; `None` when the system can't say, which proves nothing.
fn file_at(path: &Path) -> Option<bool> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    on_disk(path);
    #[cfg(feature = "test-hooks")]
    super::hot(super::Hot::SlotFileStats);
    match std::fs::metadata(path) {
        Ok(at) => Some(at.is_file()),
        Err(e) => matches!(e.kind(), NotFound | NotADirectory).then_some(false),
    }
}

/// Where the export would have the file of game path `norm`: under an output folder, in it when it is itself a `textures`
/// folder, or under one of `mods` (`mod_a\textures\…`).
fn export_files(roots: &[PathBuf], mods: &[PathBuf], norm: &str) -> Vec<PathBuf> {
    let inner = norm.strip_prefix("textures/").unwrap_or(norm);
    let under = roots.iter().flat_map(|r| [r.join(norm), r.join(inner)]);
    once_each(under.chain(mods.iter().map(|f| f.join(norm))))
}

/// The folders in `roots` that hold the `textures` folder of an exported file, by the exports' own record: a file is
/// written under each `mod_a\textures` its source is under. `prefix` is the plan's folder between an output folder and its
/// record. A record with a whole path (Note RL8) names none: it is of a file beside the output root of a project opened
/// inside `textures`, whose files all lie in the export's own `textures`, and the folders above the export can be named so
/// too.
fn recorded_folders(prefix: &Path, roots: &[PathBuf]) -> std::io::Result<Vec<PathBuf>> {
    let mut found = BTreeSet::new();
    for root in roots {
        let written = Manifest::at(&root.join(prefix)).read()?;
        let below = |e: &&ManifestEntry| !Path::new(&e.output).is_absolute();
        for e in written.values().filter(below) {
            let file = prefix.join(&e.output);
            let is_textures = |c: &Component| c.as_os_str().eq_ignore_ascii_case("textures");
            let above = file.components().take_while(|c| !is_textures(c)).count();
            if above > 0 && above < file.components().count() {
                found.insert(root.join(file.components().take(above).collect::<PathBuf>()));
            }
        }
    }
    Ok(found.into_iter().collect())
}

#[cfg(all(test, feature = "test-hooks"))]
mod tests {
    use super::super::{hot_calls, Hot};
    use super::*;

    /// One mod folder that the scan and MO2 both name, and no Also export, so the output folder comes twice: each place
    /// is asked once. Those are the mod, the game's folder, MO2's `overwrite`, and two in the output folder.
    #[test]
    fn a_look_asks_for_a_file_once_in_each_place() {
        let d = tempfile::tempdir().unwrap();
        let inst = d.path().join("mo2");
        for folder in ["Game/Data", "mods/One", "overwrite", "profiles/Default"] {
            std::fs::create_dir_all(inst.join(folder)).unwrap();
        }
        let game = inst
            .join("Game")
            .display()
            .to_string()
            .replace('\\', "\\\\");
        let ini = format!("[General]\ngamePath=@ByteArray({game})\n");
        std::fs::write(inst.join("ModOrganizer.ini"), ini).unwrap();
        std::fs::write(inst.join("profiles/Default/modlist.txt"), "+One\n").unwrap();
        let out = d.path().join("out");
        let places = Places {
            scan: None,
            roots: once_each([out.clone(), out]),
            prefix: PathBuf::new(),
            mo2: MeshesSettings {
                instance: Some(inst.clone()),
                profile: Some("Default".into()),
                folder: None,
            },
        };
        let path = "textures/a.dds".to_string();
        let wanted = [(path.clone(), Some(inst.join("mods/One")))].into();
        let before = hot_calls(Hot::SlotFileStats);
        let at_once: Run = Arc::new(|_, job| job());
        let found: Vec<_> = Look::start(places, &wanted, &at_once).iter().collect();
        assert_eq!(found, [(path, Found::Nothing)]);
        assert_eq!(hot_calls(Hot::SlotFileStats) - before, 5);
    }
}
