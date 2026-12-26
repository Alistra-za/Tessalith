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
use modscan::store::Store;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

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
    let asks = built(m).asks;
    let mut of_run = (asks.iter()).filter(|(_, key)| m.in_run_of(key, scope));
    let first = of_run.next();
    match (first, of_run.count()) {
        (Some(((set, n), _)), 0) => format!("the file in slot {n} of {set}"),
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
}

/// The set id and game slot of each path an export has to have an answer about, and the key its set runs under. Not one
/// the user marked as intended, nor one no scan speaks of, which asks nothing whatever is on disk, nor one of an entry
/// that is left out anyway.
type Asks = BTreeMap<(String, u8), String>;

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
    !b.asks.is_empty()
        && !m.slot_look.answers(m, &b.wanted)
        && b.asks.values().any(|key| m.in_run_of(key, scope))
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
    let (mut wanted, mut asks) = (Wanted::new(), Asks::new());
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
        if scan.is_some() && writes_entry(m, v) && open() && !held(v) {
            asks.insert((v.id.clone(), n), m.run_key(v).into_owned());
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

/// What a look found at a game path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// A file, in a folder of another mod.
    Theirs,
    /// A file, in the export.
    Ours,
    Nothing,
    /// No file, but a folder could not be read.
    Unsure,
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

/// What a look is asked, and all its answer counts for (Note RL11).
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
    /// The last answer. The rows show it until the next one is there, so they don't flicker; whether it still counts is
    /// `answers`.
    found: BTreeMap<String, Found>,
    /// Counts the changes of `found`: part of the hints' key.
    pub(super) rev: u64,
    /// What `found` answers.
    answered: Option<Request>,
    /// The hints, the MO2 settings, the plan and the export `answered` was last found to be for, so an unchanged frame
    /// builds no `Request`. The rest of one is in the hints' key.
    seen: Option<(Arc<Wanted>, MeshesSettings, u64, u64)>,
    /// The one look that runs. It is never stopped, and one that hangs on a drive starts no second.
    out: Option<(Request, Receiver<Answer>)>,
    #[cfg(feature = "test-hooks")]
    started: u64,
}

type Answer = BTreeMap<String, Found>;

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

    /// `found` is the answer to what the model would ask now.
    fn answers(&self, m: &AppModel, wanted: &Arc<Wanted>) -> bool {
        // The places last: a frame asks this while a look is out, and they are paths built anew.
        let now = |a: &Request| {
            (a.generation, a.exports) == (m.generation, m.export.revision)
                && a.wanted == *wanted
                && a.places == Places::of(m)
        };
        self.seen(m, wanted) || self.answered.as_ref().is_some_and(now)
    }
}

impl AppModel {
    /// Takes in what a look found, and starts the next one after a change of the paths, the plan, the scan, the export or
    /// the MO2 instance. An answer to anything but the present request is dropped. True when a row or a gate may have
    /// changed.
    pub(super) fn poll_slot_look(&mut self) -> bool {
        if self.root.is_none() {
            // A folder that was closed has no paths; what still runs for it is let go.
            let rev = self.slot_look.rev + u64::from(self.slot_look.answered.is_some());
            self.slot_look = SlotLook {
                rev,
                ..Default::default()
            };
            return false;
        }
        // The plan that lands and the export that ends ask again.
        if self.full_plan_pending() || self.export.running.is_some() {
            return false;
        }
        let wanted = built(self).wanted;
        if self.slot_look.out.is_none() && self.slot_look.seen(self, &wanted) {
            return false;
        }
        #[cfg(feature = "test-hooks")]
        if self.slot_look.out.is_some() && self.hold_slot_look {
            return false;
        }
        let now = Request::of(self, &wanted);
        let mut changed = false;
        let x = &mut self.slot_look;
        if (x.answered.take_if(|a| a.places != now.places)).is_some() && !x.found.is_empty() {
            x.found.clear();
            x.rev += 1;
            changed = true;
        }
        if let Some((asked, rx)) = &x.out {
            let found = match rx.try_recv() {
                Err(TryRecvError::Empty) => return changed,
                Ok(found) => found,
                Err(TryRecvError::Disconnected) => {
                    let unsure = |(norm, _): &(String, _)| (norm.clone(), Found::Unsure);
                    asked.wanted.iter().map(unsure).collect()
                }
            };
            let counts = *asked == now;
            x.out = None;
            changed = true;
            if counts {
                x.rev += u64::from(x.found != found);
                (x.found, x.answered) = (found, Some(now.clone()));
            }
        }
        if x.answered.as_ref() != Some(&now) && !wanted.is_empty() {
            let (tx, rx) = channel();
            let asked = now.clone();
            std::thread::spawn(move || tx.send(asked.places.look(&asked.wanted)));
            x.out = Some((now, rx));
            #[cfg(feature = "test-hooks")]
            {
                x.started += 1;
            }
            return changed;
        }
        x.answered = Some(now);
        // The hints of this answer, or the frame would compare a whole `Request` for each of its gates.
        let wanted = built(self).wanted;
        let mo2 = self.settings.meshes.clone();
        self.slot_look.seen = Some((wanted, mo2, self.generation, self.export.revision));
        changed
    }

    /// Tests: how many looks on disk were started.
    #[cfg(feature = "test-hooks")]
    pub fn slot_looks(&self) -> u64 {
        self.slot_look.started
    }
}

impl Places {
    fn look(&self, wanted: &Wanted) -> Answer {
        let mods = recorded_folders(&self.prefix, &self.roots);
        let (others, complete) = self.others();
        let complete = complete && mods.is_ok();
        let mods = mods.unwrap_or_default();
        let found = wanted.iter().map(|(norm, folder)| {
            let export = export_files(&self.roots, &mods, norm);
            let theirs = folder.iter().chain(&others).map(|f| f.join(norm));
            let theirs = once_each(theirs.filter(|p| !export.contains(p)));
            let mut complete = complete;
            let mut there = |p: PathBuf| {
                let found = file_at(&p);
                complete &= found.is_some();
                found == Some(true)
            };
            let what = if theirs.into_iter().any(&mut there) {
                Found::Theirs
            } else if export.into_iter().any(&mut there) {
                Found::Ours
            } else if complete {
                Found::Nothing
            } else {
                Found::Unsure
            };
            (norm.clone(), what)
        });
        found.collect()
    }

    /// The folders the game may read a loose file from: those of the scan's mods, and those the MO2 instance has by now.
    /// And whether that is all of them: not when one of the lists, a listed mod's folder, or the folder above one (a
    /// drive that isn't there) can't be read. A file in one of the others counts all the same.
    fn others(&self) -> (Vec<PathBuf>, bool) {
        let (mut all, mut complete) = (vec![], true);
        if let Some((db, _)) = self.scan.as_ref().filter(|(db, _)| db.is_file()) {
            let scanned = Store::open_read_only(db).and_then(|s| s.enabled_scan_roots());
            complete &= scanned.is_ok();
            let scanned = scanned.unwrap_or_default().into_iter();
            all.extend(scanned.map(|(_, r)| PathBuf::from(r)));
        }
        if let Some(root) = &self.mo2.instance {
            let mo2 = modscan::mo2::Instance::load(root, self.mo2.profile.as_deref());
            let now = mo2.and_then(|i| Ok((modscan::mo2::loose_origins(&i)?, i)));
            complete &= now.is_ok();
            if let Ok(((origins, missing), inst)) = now {
                all.extend(origins.into_iter().map(|o| o.root));
                // A folder it could not ask about is among those it calls missing.
                let known = |name: &String| file_at(&inst.mods.join(name)).is_some();
                complete &= missing.iter().all(known);
            }
        }
        let all = once_each(all);
        let above: BTreeSet<&Path> = all.iter().filter_map(|f| f.parent()).collect();
        complete &= above.iter().all(|f| f.is_dir());
        (all, complete)
    }
}

/// `paths` without repeats. Two are one only when spelled alike: a folder may keep names apart that `publish::path_key`
/// joins, and a file in the second would be missed.
fn once_each(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let new = |p: &PathBuf| seen.insert(p.clone());
    paths.into_iter().filter(new).collect()
}

/// Whether a file is at `path`; `None` when the system can't say, which proves nothing.
fn file_at(path: &Path) -> Option<bool> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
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
        assert_eq!(places.look(&wanted), [(path, Found::Nothing)].into());
        assert_eq!(hot_calls(Hot::SlotFileStats) - before, 5);
    }
}
