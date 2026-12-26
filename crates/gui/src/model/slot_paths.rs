//! Notes RG6, RL5: a slot path that no output of the project is written to, while the project writes one file of that
//! name somewhere else. The set editor offers that file; Problems, Review and the export go by what the last scan and a
//! look on disk have at the path.
use super::cs_pbr::{Stamp, Supply};
use super::sets::{member_output_key, output_roots, projected_slot, views};
use super::txst_map::slot_path_key;
use super::{cached, AppModel};
use crate::settings::MeshesSettings;
use engine::manifest::Manifest;
use engine::publish::path_key;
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
            PathState::Missing(scan) => format!("No file at {stored}. {scan}, and {SKIPS}."),
        };
        Some(format!("{what} This project writes {name} at {now}."))
    }
}

/// The hints by set id and game slot.
pub type PathHints = BTreeMap<String, BTreeMap<u8, PathHint>>;

/// A game path to look for on disk (canonical), and the folder the scan's one loose copy was in.
type Wanted = BTreeSet<(String, Option<PathBuf>)>;

/// `ViewCache::path_hints`' value: the hints, and what they need a look for.
pub(super) type Built = (Arc<PathHints>, Arc<Wanted>);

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
    built(m).0
}

/// A look is out, so nobody knows yet whether a slot path needs an answer.
pub(super) fn looking(m: &AppModel) -> bool {
    let hints = path_hints(m);
    let mut all = hints.values().flat_map(BTreeMap::values);
    all.any(|h| h.state == PathState::Looking)
}

/// Whether what `offer` said of slot `n` of `set` when its row was drawn is still so. A row about a missing file is
/// checked in the export, and where the scan had its one loose copy: a few files, at a click. What does not hold any more
/// is looked for anew.
pub(super) fn still_offered(m: &mut AppModel, set: &str, n: u8, offer: &PathHint) -> bool {
    let (hints, wanted) = built(m);
    let now = hints.get(set).and_then(|s| s.get(&n));
    let holds = now.is_some_and(|h| {
        PathHint {
            state: offer.state.clone(),
            ..h.clone()
        } == *offer
    });
    if !holds {
        return false;
    }
    let norm = slot_path_key(&offer.stored).replace('\\', "/");
    let export = export_files(&output_roots(m), &m.slot_look.mods, &norm);
    let scanned = (wanted.iter())
        .filter(|(at, _)| *at == norm)
        .filter_map(|(_, folder)| Some(folder.as_ref()?.join(&norm)));
    let back = offer.problem(n).is_some()
        && (export.into_iter().chain(scanned)).any(|p| file_at(&p) == Some(true));
    if back {
        m.slot_look.forget();
    }
    !back
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn build(m: &AppModel) -> Built {
    let views = views(m);
    let (mut out, mut wanted) = (PathHints::new(), Wanted::new());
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
        let state = match m.slot_look.found.get(&norm) {
            None => PathState::Looking,
            Some(Found::Theirs) => {
                wanted.insert((norm, folder));
                continue;
            }
            Some(Found::Ours) => PathState::Ours,
            Some(Found::Nothing) => scan.map_or(PathState::Unchecked, PathState::Missing),
            Some(Found::Unsure) => PathState::Unchecked,
        };
        wanted.insert((norm, folder));
        let hint = PathHint {
            item: item.to_string(),
            name: file_name(now).to_string(),
            now: now.clone(),
            stored: l.path.clone(),
            state,
        };
        out.entry(v.id.clone()).or_default().insert(n, hint);
    }
    (Arc::new(out), Arc::new(wanted))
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
    roots: [PathBuf; 2],
    /// The plan's folder between an output folder and the exports' record.
    prefix: PathBuf,
    mo2: MeshesSettings,
}

/// What is on disk at the slot paths the hints are about.
#[derive(Default)]
pub(super) struct SlotLook {
    found: BTreeMap<String, Found>,
    /// The mod folders in the export that an export wrote to.
    mods: Vec<PathBuf>,
    /// Counts the changes of `found`: part of the hints' key.
    pub(super) rev: u64,
    places: Option<Places>,
    /// The paths, the plan and the export the last look was for.
    asked: Option<(Arc<Wanted>, u64, u64)>,
    /// The hints and the MO2 settings the last poll saw.
    seen: Option<(Arc<Wanted>, MeshesSettings)>,
    out: Option<Receiver<Answer>>,
}

type Answer = (BTreeMap<String, Found>, Vec<PathBuf>);

impl SlotLook {
    fn forget(&mut self) {
        *self = SlotLook {
            rev: self.rev + 1,
            ..Default::default()
        };
    }

    pub(super) fn out(&self) -> bool {
        self.out.is_some()
    }
}

impl AppModel {
    /// Takes in what a look found, and starts the next one after a change of the paths, the plan, the scan, the export or
    /// the MO2 instance. What the last one found stands until then, unless the places changed. True when a row may have.
    pub(super) fn poll_slot_look(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.slot_look.out {
            let answer = match rx.try_recv() {
                Err(TryRecvError::Empty) => None,
                Ok(answer) => Some(answer),
                Err(TryRecvError::Disconnected) => {
                    let asked = self.slot_look.asked.iter().flat_map(|(w, ..)| w.iter());
                    let unsure = asked.map(|(norm, _)| (norm.clone(), Found::Unsure));
                    Some((unsure.collect(), vec![]))
                }
            };
            if let Some((found, mods)) = answer {
                let x = &mut self.slot_look;
                (x.found, x.mods, x.out) = (found, mods, None);
                x.rev += 1;
                changed = true;
            }
        }
        // The plan that lands and the export that ends ask again.
        if self.root.is_none() || self.full_plan_pending() || self.export.running.is_some() {
            return changed;
        }
        let (_, wanted) = built(self);
        let mo2 = &self.settings.meshes;
        let same = |(w, s): &(Arc<Wanted>, MeshesSettings)| Arc::ptr_eq(w, &wanted) && s == mo2;
        if self.slot_look.seen.as_ref().is_some_and(same) {
            return changed;
        }
        self.slot_look.seen = Some((wanted.clone(), mo2.clone()));
        let scan = self.scan_db.clone().filter(|_| !self.scan_store_unsettled);
        let places = Places {
            scan: scan.map(|db| (db, self.scan_stamp)),
            roots: output_roots(self),
            prefix: self.plan_prefix(),
            mo2: mo2.clone(),
        };
        let asked = (wanted, self.generation, self.export.revision);
        let x = &mut self.slot_look;
        let moved = x.places.as_ref() != Some(&places);
        if !moved && x.asked.as_ref() == Some(&asked) {
            return changed;
        }
        if moved || asked.0.is_empty() {
            changed |= !x.found.is_empty();
            x.rev += u64::from(!x.found.is_empty());
            x.found.clear();
        }
        x.out = None;
        if !asked.0.is_empty() {
            let (tx, rx) = channel();
            let (at, wanted) = (places.clone(), asked.0.clone());
            std::thread::spawn(move || tx.send(at.look(&wanted)));
            x.out = Some(rx);
        }
        (x.places, x.asked) = (Some(places), Some(asked));
        changed
    }
}

impl Places {
    fn look(&self, wanted: &Wanted) -> Answer {
        let mods = recorded_folders(&self.prefix, &self.roots);
        let others = self.others();
        let sure = mods.is_ok() && others.is_ok();
        let (mods, others) = (mods.unwrap_or_default(), others.unwrap_or_default());
        let found = wanted.iter().map(|(norm, folder)| {
            let export = export_files(&self.roots, &mods, norm);
            let own: HashSet<String> = export.iter().map(|p| path_key(p)).collect();
            let theirs = folder.iter().chain(&others).map(|f| f.join(norm));
            let mut theirs = theirs.filter(|p| !own.contains(&path_key(p)));
            let mut sure = sure;
            let mut there = |p: PathBuf| {
                let found = file_at(&p);
                sure &= found.is_some();
                found == Some(true)
            };
            let what = if theirs.any(&mut there) {
                Found::Theirs
            } else if export.into_iter().any(&mut there) {
                Found::Ours
            } else if sure {
                Found::Nothing
            } else {
                Found::Unsure
            };
            (norm.clone(), what)
        });
        (found.collect(), mods)
    }

    /// The folders the game may read a loose file from: those of the scan's mods, and those the MO2 instance has by now.
    /// An error when one of the lists, or the folder that holds a mod's (a drive that isn't there), can't be read.
    fn others(&self) -> Result<Vec<PathBuf>, ()> {
        let mut all: Vec<PathBuf> = vec![];
        if let Some((db, _)) = self.scan.as_ref().filter(|(db, _)| db.is_file()) {
            let scanned = Store::open_read_only(db).and_then(|s| s.enabled_scan_roots());
            all.extend(scanned.map_err(drop)?.into_iter().map(|(_, r)| r.into()));
        }
        if let Some(root) = &self.mo2.instance {
            let mo2 = modscan::mo2::Instance::load(root, self.mo2.profile.as_deref());
            let now = mo2.and_then(|i| modscan::mo2::loose_origins(&i));
            all.extend(now.map_err(drop)?.0.into_iter().map(|o| o.root));
        }
        let mut seen = HashSet::new();
        all.retain(|f| seen.insert(path_key(f)));
        let above: BTreeSet<&Path> = all.iter().filter_map(|f| f.parent()).collect();
        let known = above.iter().all(|f| f.is_dir());
        known.then_some(all).ok_or(())
    }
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
fn export_files(roots: &[PathBuf; 2], mods: &[PathBuf], norm: &str) -> Vec<PathBuf> {
    let inner = norm.strip_prefix("textures/").unwrap_or(norm);
    let under = roots.iter().flat_map(|r| [r.join(norm), r.join(inner)]);
    under.chain(mods.iter().map(|f| f.join(norm))).collect()
}

/// The folders in `roots` that hold the `textures` folder of an exported file, by the exports' own record: a file is
/// written under each `mod_a\textures` its source is under. `prefix` is the plan's folder between an output folder and its
/// record.
fn recorded_folders(prefix: &Path, roots: &[PathBuf; 2]) -> std::io::Result<Vec<PathBuf>> {
    let mut found = BTreeSet::new();
    for root in roots {
        let written = Manifest::at(&root.join(prefix)).read()?;
        for e in written.values() {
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
