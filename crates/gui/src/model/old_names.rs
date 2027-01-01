//! Notes RF and SZ: the old files of the project's exports, as the Files tab lists them after an export: copied to a new
//! name (Note RE), or still recorded beside a file of the same source that lies elsewhere now. Nothing moves or deletes
//! one. No egui types.
use super::bottom::BottomTab;
use super::history::exact_key;
use super::{pbr_export, sets, txst_map, xpmf_json, AppModel};
use crate::sets_doc::HashTable;
use engine::config::{Subtype, Target};
use engine::events::EventKind;
use engine::manifest::Manifest;
use engine::publish::{fold_key, observe, path_key, Observation};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// One row, its texts built once.
#[derive(Debug, Clone)]
pub struct OldRow {
    /// `path_key` of `path`.
    pub key: String,
    pub path: PathBuf,
    /// `path` below the export folder.
    pub shown: String,
    /// `now head_m.dds · with body_m.json · 1.4 MiB`.
    pub now: String,
    /// The accessible name of its button, unique per row.
    pub button: String,
}

/// By `path_key`: an old file, and the new names it was last copied to; false: a later export wrote that name anew, so
/// what is copied from it is no copy of the old file.
// shortcut: the key joins two names that differ only in a sigma, so one of them has no row; compare the files' identity
// if that is ever reported.
type Copies = BTreeMap<String, (PathBuf, BTreeMap<PathBuf, bool>)>;

/// The folders the copies were made for: another project, export folder or folder of the export forgets them.
#[derive(Default, PartialEq)]
struct Place {
    root: Option<PathBuf>,
    export: PathBuf,
    output: PathBuf,
    also: Arc<[PathBuf]>,
}

impl Place {
    fn of(m: &AppModel) -> Place {
        let memo = m.output_memo();
        Place {
            root: m.root.clone(),
            export: m.export_root(),
            output: memo.path.clone(),
            also: memo.also.clone(),
        }
    }
}

/// What an ended export says of its files.
#[derive(Default)]
struct Export {
    /// Each file written, and the one it was copied from.
    done: Vec<(String, Option<String>)>,
    /// What the project writes, in the Vanilla and CM folders too: no old names, whatever was copied from them.
    current: Vec<PathBuf>,
    /// The outputs written or found current, and those the export had and did not.
    established: Vec<String>,
    unestablished: Vec<String>,
}

impl Export {
    fn join(&self, copies: &mut Copies) {
        let mut found = Copies::new();
        let mut wrote = HashSet::new();
        for (output, old) in &self.done {
            wrote.insert(path_key(Path::new(output)));
            if let Some(old) = old.as_ref().map(PathBuf::from) {
                let copy = found.entry(path_key(&old));
                let copy = copy.or_insert_with(|| (old, BTreeMap::new()));
                copy.1.insert(output.into(), true);
            }
        }
        for (_, new) in copies.values_mut() {
            // A new name that was itself copied on is an old name too now.
            let on = |(n, same): (PathBuf, bool)| {
                let key = path_key(&n);
                match found.get(&key).filter(|_| same) {
                    Some((_, next)) => next.clone(),
                    None => BTreeMap::from([(n, same && !wrote.contains(&key))]),
                }
            };
            *new = std::mem::take(new).into_iter().flat_map(on).collect();
        }
        copies.extend(found);
        for key in wrote
            .into_iter()
            .chain(self.current.iter().map(|p| path_key(p)))
        {
            copies.remove(&key);
        }
    }
}

/// The hash of a file by its size and date, so that a look reads an old file once. Looks share it, so one that a newer
/// look replaced has not hashed for nothing.
type Hashes = Arc<Mutex<HashMap<PathBuf, (u64, Option<SystemTime>, String)>>>;

/// The bool: whether a later look can find an old file, which takes a copy, two records of one source and type in one
/// folder, or a manifest this look could not read.
type Answer = (Arc<Copies>, Vec<OldRow>, bool, InUse);

/// `exported` and `established`.
type InUse = (Arc<HashSet<String>>, Arc<HashSet<String>>);

#[derive(Default)]
pub struct OldNames {
    copies: Arc<Copies>,
    /// The exports `copies` doesn't hold yet, oldest first: the next answer brings them in.
    exports: Vec<Arc<Export>>,
    /// `path_key` of what the last export planned, wrote or found: with `planned`, the files that are in use. Empty until
    /// an export of these folders ended, and only then is there anything to list.
    exported: Arc<HashSet<String>>,
    /// The files an export of these folders wrote or found current, and no later one refused or failed: only such a file
    /// says another one is old.
    established: Arc<HashSet<String>>,
    hashes: Hashes,
    /// Counts the looks: an older one stops.
    turn: Arc<AtomicU64>,
    /// A change came while a look was out: its answer is dropped, and one more look follows.
    again: bool,
    place: Place,
    /// `planned` of the plan that shows.
    pub(super) planned: Arc<HashSet<String>>,
    pub rows: Vec<OldRow>,
    /// The item and document revisions, whether the Files tab shows and whether a plan has landed, as the last poll saw
    /// them; `None` asks for a look.
    seen: Option<(u64, u64, bool, bool)>,
    look: Option<Receiver<Answer>>,
}

impl OldNames {
    fn forget(&mut self, place: Place) {
        *self = OldNames {
            place,
            planned: std::mem::take(&mut self.planned),
            ..Default::default()
        };
    }
}

/// `path_key` of every path `plan` reads or writes, and of the places in the export of the sources it skips.
// shortcut: the window's plan has no paths of the Vanilla and CM folders, so an old file there that the project will
// write again stays listed until that export; ask the engine for them if it gets a plan of those folders.
pub(crate) fn planned(plan: &engine::api::Plan) -> Arc<HashSet<String>> {
    let jobs = plan.jobs.iter().flat_map(|j| {
        let sources = j
            .pack
            .iter()
            .flat_map(|p| p.sources.iter().map(|s| &s.path));
        sources.filter(|s| **s != j.input).chain([&j.output])
    });
    let skipped = plan.skipped.iter().flat_map(|s| [&s.path, &s.output]);
    let failed = plan.failed.iter().flat_map(|f| [&f.path, &f.output]);
    let paths = jobs.chain(skipped).chain(failed);
    let paths = paths.chain(plan.helpers.iter().map(|h| &h.path));
    let mut planned: HashSet<String> = paths.map(|p| path_key(p)).collect();
    let mut seen = HashSet::new();
    for j in &plan.jobs {
        let input = path_key(&j.input);
        let of = shared(j.profile.subtype, &input);
        planned.insert(input);
        if let Some(twice) = seen.replace(of) {
            planned.insert(twice);
        }
    }
    Arc::new(planned)
}

/// In `planned`, beside the paths: a source that more than one file of this type is made from. Which of them a file
/// elsewhere came before can't be told.
fn shared(subtype: Subtype, source: &str) -> String {
    format!("\u{1}{}\u{1}{source}", subtype.id())
}

/// What follows the last `textures` folder, `/`-separated, lower case (SZ2).
fn game_tail(path: &str) -> String {
    let path = path.replace('\\', "/").to_lowercase();
    let at = match path.rfind("/textures/") {
        Some(i) => i + "/textures/".len(),
        None if path.starts_with("textures/") => "textures/".len(),
        None => 0,
    };
    path[at..].to_string()
}

// shortcut: meshes, plugins and the project folder are not read; ask for those if a file in use is ever listed.
/// PGPatcher names a set's textures by the stem (`armor\iron`), with `pbr\` left out or put in front: whether one of
/// `names` is the stem of `tail`, a `game_tail`; a file without a known suffix is its own stem.
fn named_by_stem(tail: &str, names: &HashSet<String>) -> bool {
    let file = tail.rsplit_once('.').map_or(tail, |(file, _)| file);
    let (stem, _) = engine::group::split_suffix(file);
    let bare = stem.strip_prefix("pbr/").unwrap_or(&stem);
    names.contains(bare) || names.contains(&format!("pbr/{bare}"))
}

/// Only the general JSON search includes stems. A profile or an explicit slot names a single file.
#[derive(Default)]
struct Names {
    general: HashSet<String>,
    profiles: HashSet<String>,
    slots: HashSet<String>,
}

impl Names {
    fn contains(&self, root: &Path, file: &Path) -> bool {
        if !self.general.is_empty() && file.iter().any(|c| c.eq_ignore_ascii_case("textures")) {
            let tail = game_tail(&file.to_string_lossy());
            if self.general.contains(&tail) || named_by_stem(&tail, &self.general) {
                return true;
            }
        }
        if self.profiles.is_empty() && self.slots.is_empty() {
            return false;
        }
        let Some(rel) = xpmf_json::data_rel(root, file) else {
            return false;
        };
        if !self.profiles.is_empty() && self.profiles.contains(&xpmf_json::output_key(&rel)) {
            return true;
        }
        // Only a slot string gets an implied textures prefix, never the output (3b-F6).
        if self.slots.is_empty() {
            return false;
        }
        let mut game = txst_map::game_rel(&rel).replace('/', "\\");
        game.make_ascii_lowercase();
        if !game.starts_with("textures\\") {
            // The output folder can be the game's `textures` folder or lie in it.
            let mut whole = file.to_string_lossy().replace('/', "\\");
            whole.make_ascii_lowercase();
            let Some(at) = whole.rfind("\\textures\\") else {
                return false;
            };
            game = whole.split_off(at + 1);
        }
        self.slots.contains(&game)
    }
}

/// Every string and key, with its field name for explicit PGPatcher slots.
fn strings_of(value: &serde_json::Value, field: &str, add: &mut impl FnMut(&str, &str)) {
    use serde_json::Value;
    match value {
        Value::String(s) => add(field, s),
        Value::Array(all) => all.iter().for_each(|v| strings_of(v, "", add)),
        Value::Object(all) => {
            for (key, v) in all {
                add("", key);
                strings_of(v, key, add);
            }
        }
        _ => {}
    }
}

/// Every string of the JSON files below `folders`. A file that doesn't parse is cut at its quotes: it
/// still names what it names. False: a folder or a file could not be read, so what it names isn't known.
fn named_in_json(folders: &[PathBuf], names: &mut Names, stale: impl Fn() -> bool) -> bool {
    let mut all = true;
    let xpmf = format!("/{}", fold_key(xpmf_json::FOLDER));
    let missing = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let mut left: Vec<PathBuf> = folders.to_vec();
    let mut seen = HashSet::new();
    while let Some(dir) = left.pop() {
        if stale() {
            return false;
        }
        let key = path_key(&dir);
        let profile = key.ends_with(&xpmf);
        if !seen.insert(key) {
            continue;
        }
        let pgp = dir.iter().any(|c| c.eq_ignore_ascii_case("PBRNIFPatcher"));
        let mut add = |field: &str, s: &str| {
            if profile {
                names.profiles.insert(xpmf_json::texture_key(s, '/'));
            } else if pgp && sets::SLOT_KEYS.contains(&field) {
                names.slots.insert(txst_map::slot_path_key(s));
            } else {
                names.general.insert(game_tail(s));
            }
        };
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                all &= missing(&e);
                continue;
            }
        };
        for e in entries {
            if stale() {
                return false;
            }
            let Ok((Ok(kind), path)) = e.map(|e| (e.file_type(), e.path())) else {
                all = false;
                continue;
            };
            let json = path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json"));
            let sdc = path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("_sdc"));
            if kind.is_dir() && !sdc {
                left.push(path);
            } else if kind.is_file() && json {
                let bytes = match std::fs::read(&path) {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        all &= missing(&e);
                        continue;
                    }
                };
                let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
                if let Ok(value) = serde_json::from_slice(json) {
                    strings_of(&value, "", &mut add);
                    continue;
                }
                let text = String::from_utf8_lossy(&bytes).replace("\\\\", "/");
                let text = text.replace("\\/", "/");
                text.split('"').for_each(|s| add("", s));
            }
        }
    }
    all
}

/// Whether `path` lies below `top` by names alone: a link or junction on the way can make it a source under another
/// spelling (RF2).
fn reached_plainly(top: &Path, path: &Path) -> bool {
    let Ok(below) = path.strip_prefix(top) else {
        return false;
    };
    let mut at = top.to_path_buf();
    below.components().all(|c| {
        at.push(c);
        matches!(c, Component::Normal(_))
            && std::fs::symlink_metadata(&at).is_ok_and(|m| !m.file_type().is_symlink())
    })
}

/// What the manifest of an output folder says of one file.
struct Record {
    /// In `Look::folders`.
    folder: usize,
    path: PathBuf,
    sha256: String,
    source: String,
    subtype: Option<Subtype>,
}

/// What a look reads beside the disk.
#[cfg_attr(test, derive(Default))]
struct Look {
    copies: Arc<Copies>,
    exports: Vec<Arc<Export>>,
    export: PathBuf,
    planned: Arc<HashSet<String>>,
    borrowed: HashSet<String>,
    exported: Arc<HashSet<String>>,
    established: Arc<HashSet<String>>,
    /// The output folders, the plan's first.
    folders: Vec<PathBuf>,
    /// Where a manifest can lie below one of them: the folder itself, and with the `textures` part of the project's path
    /// (Note SK5 changed which).
    prefixes: Vec<PathBuf>,
    /// The paths typed into slots, as `slot_path_key`.
    slots: HashSet<String>,
    hashes: Hashes,
    /// OldNames::turn, and its value for this look.
    turn: (Arc<AtomicU64>, u64),
    #[cfg(test)]
    supersede_on_hash: bool,
}

impl Look {
    fn stale(&self) -> bool {
        self.turn.0.load(Ordering::Relaxed) != self.turn.1
    }

    /// The hash of the file at `path`, read again only when its size or date changed.
    fn hashed(&self, path: &Path) -> Option<(std::fs::Metadata, String)> {
        let disk = std::fs::metadata(path).ok().filter(|d| d.is_file())?;
        let stamp = (disk.len(), disk.modified().ok());
        let kept = self.hashes.lock().unwrap().get(path).cloned();
        let sha = match kept {
            Some((len, date, sha)) if (len, date) == stamp => sha,
            _ => match observe(path) {
                Observation::Present { sha256 } => sha256,
                _ => return None,
            },
        };
        let entry = (stamp.0, stamp.1, sha.clone());
        self.hashes
            .lock()
            .unwrap()
            .insert(path.to_path_buf(), entry);
        #[cfg(test)]
        if self.supersede_on_hash {
            self.turn.0.fetch_add(1, Ordering::Relaxed);
        }
        Some((disk, sha))
    }

    /// The files the manifests of the output folders say Tessalith wrote, by `path_key`. A record can name any path
    /// (Note PX24), so only one below its folder counts.
    // shortcut: each requested look rereads manifests and walks JSON when there are candidates.
    // Only the Old names list waits, on a worker that yields to a newer request. Cache by stamp
    // if opening Files on a large export leaves that list waiting after the other rows appear.
    /// The bool: every manifest was read.
    fn records(&self) -> (BTreeMap<String, Record>, bool) {
        let (mut records, mut all) = (BTreeMap::new(), true);
        for (folder, top) in self.folders.iter().enumerate() {
            for at in self.prefixes.iter().map(|p| top.join(p)) {
                if self.stale() {
                    break;
                }
                let written = Manifest::at(&at).read().unwrap_or_else(|_| {
                    all = false;
                    Default::default()
                });
                for e in written.into_values() {
                    let path = at.join(&e.output);
                    let below = path.strip_prefix(top).is_ok_and(|below| {
                        below
                            .components()
                            .all(|c| matches!(c, Component::Normal(_)))
                    });
                    let (Some(sha256), true) = (e.output_sha256.clone(), below) else {
                        continue;
                    };
                    let source = e.raw.get("source").and_then(|s| s.as_str());
                    let record = Record {
                        folder,
                        sha256,
                        source: path_key(Path::new(source.unwrap_or_default())),
                        subtype: e.subtype(),
                        path: path.clone(),
                    };
                    records.insert(path_key(&path), record);
                }
            }
        }
        (records, all)
    }

    /// The old files by `path_key`, each with what it is now: those the copies know, and those whose record has the source
    /// and type of a file in use.
    fn old_files<'a>(
        &self,
        copies: &'a Copies,
        records: &'a BTreeMap<String, Record>,
    ) -> BTreeMap<&'a str, (&'a Path, Vec<&'a Path>)> {
        let live = |k: &str| self.planned.contains(k) || self.exported.contains(k);
        let mut used: HashMap<(usize, &str, Subtype), Vec<&Path>> = HashMap::new();
        for (key, r) in records {
            // A refused or failed destination, or one that isn't the recorded file, says of no file that it is old.
            let ours = live(key) && self.established.contains(key);
            if let Some(subtype) = r.subtype.filter(|_| ours) {
                let of = (r.folder, r.source.as_str(), subtype);
                used.entry(of).or_default().push(&r.path);
            }
        }
        let mut old = BTreeMap::new();
        // Without two records of one source and type, or a copy, there is nothing to hash or to read.
        for (key, r) in records {
            if self.stale() {
                break;
            }
            let Some(subtype) = r.subtype.filter(|_| !live(key)) else {
                continue;
            };
            if self.planned.contains(&shared(subtype, &r.source)) {
                continue;
            }
            let new = used.get(&(r.folder, r.source.as_str(), subtype));
            let is_ours = |n: &&Path| {
                let recorded = records.get(&path_key(n)).map(|r| r.sha256.as_str());
                self.hashed(n)
                    .is_some_and(|(_, sha)| recorded == Some(sha.as_str()))
            };
            // The plan knows every path of its own folder alone, so elsewhere only a file of the same name is one that
            // moved.
            let new: Vec<&Path> = (new.into_iter().flatten().copied())
                .filter(|n| r.folder == 0 || n.file_name() == r.path.file_name())
                .take_while(|_| !self.stale())
                .filter(is_ours)
                .collect();
            if !new.is_empty() {
                old.insert(key.as_str(), (r.path.as_path(), new));
            }
        }
        for (key, (path, new)) in copies {
            if records.contains_key(key) {
                let new = new.keys().map(PathBuf::as_path).collect();
                old.insert(key.as_str(), (path.as_path(), new));
            }
        }
        old.retain(|key, _| !self.planned.contains(*key) && !self.borrowed.contains(*key));
        old
    }

    /// `recorded`: whether a hash is the one recorded for a JSON file of that exact path.
    fn answer(mut self, recorded: Option<impl Fn(&str, &str) -> bool>) -> Answer {
        let mut copies = std::mem::take(&mut self.copies);
        for e in &self.exports {
            e.join(Arc::make_mut(&mut copies));
        }
        // The newest export that wrote or found anything.
        let written = |e: &&Arc<Export>| !e.done.is_empty() || !e.current.is_empty();
        if let Some(e) = self.exports.iter().rev().find(written) {
            let done = e.done.iter().map(|(output, _)| Path::new(output));
            let all = done.chain(e.current.iter().map(PathBuf::as_path));
            self.exported = Arc::new(all.map(path_key).collect());
        }
        // An export of some sets says nothing of the others' files.
        let established = Arc::make_mut(&mut self.established);
        let key = |o: &String| path_key(Path::new(o));
        for e in &self.exports {
            established.extend(e.established.iter().map(key));
            for gone in e.unestablished.iter().map(key) {
                established.remove(&gone);
            }
        }
        let (records, all) = self.records();
        let mut of = HashSet::new();
        let mut hope = !all
            || !copies.is_empty()
            || !(records.values()).all(|r| {
                r.subtype
                    .is_none_or(|s| of.insert((r.folder, r.source.as_str(), s)))
            });
        let mut old = self.old_files(&copies, &records);
        // A manifest that wasn't read may hold what says a row is wrong.
        if !all {
            old.clear();
        }
        let mut named = Names {
            slots: std::mem::take(&mut self.slots),
            ..Default::default()
        };
        if !old.is_empty() && !self.stale() {
            let mut folders = self.folders.clone();
            folders.push(self.export.clone());
            // A file that may be named is not offered; the next look reads again.
            if !named_in_json(&folders, &mut named, || self.stale()) {
                old.clear();
                hope = true;
            }
        }
        let shown = |p: &Path| {
            let below = p.strip_prefix(&self.export).unwrap_or(p);
            below.display().to_string().replace('\\', "/")
        };
        let mut rows = vec![];
        for (key, (old, new)) in old {
            if self.stale() {
                break;
            }
            let record = &records[key];
            let root = &self.folders[record.folder];
            if named.contains(root, old) || !reached_plainly(root, old) {
                continue;
            }
            let Some((disk, _)) = self.hashed(old).filter(|(_, sha)| *sha == record.sha256) else {
                continue;
            };
            let name = |p: &Path| p.file_name().unwrap_or_default().display().to_string();
            let new = new.iter().map(|n| match n.parent() == old.parent() {
                true => name(n),
                false => shown(n),
            });
            let mut now = vec![format!("now {}", new.collect::<Vec<_>>().join(" and "))];
            let jsons = ["json", "csskin.json"].map(|e| old.with_extension(e));
            let ours = jsons.iter().filter(|p| match (observe(p), exact_key(p)) {
                (Observation::Present { sha256 }, Some(k)) => {
                    recorded.as_ref().is_some_and(|r| r(&k, &sha256))
                }
                _ => false,
            });
            let ours: Vec<String> = ours.map(|p| name(p)).collect();
            if !ours.is_empty() {
                now.push(format!("with {}", ours.join(" and ")));
            }
            now.push(super::out_size::human(disk.len()));
            let shown = shown(old);
            rows.push(OldRow {
                key: key.to_string(),
                path: old.to_path_buf(),
                button: format!("Show in Explorer: {shown}"),
                shown,
                now: now.join(" · "),
            });
        }
        (copies, rows, hope, (self.exported, self.established))
    }
}

impl AppModel {
    /// An export starts: copies made for other folders are forgotten.
    pub(super) fn old_names_for_export(&mut self) {
        let place = Place::of(self);
        if self.old_names.place != place {
            self.old_names.forget(place);
        }
    }

    /// An export ended, on whichever way: what it wrote and what it copied join what is known.
    pub(super) fn old_names_exported(&mut self) {
        // The export wrote where it started, not where the project points now. `sdc export` shows no list, so it
        // reads no manifest for one.
        if self.saves_nothing() || self.old_names.place != Place::of(self) {
            return;
        }
        let mut export = Export::default();
        let files = self.export.files.iter();
        export.current.extend(files.map(|f| f.path.clone()));
        for e in &self.export.events {
            match &e.kind {
                // A skipped source is only discovered.
                EventKind::FileDiscovered { output } => export.current.push(output.into()),
                EventKind::FilePlanned { job } => export.current.push(job.output.clone()),
                EventKind::FileDone {
                    output,
                    copied_from,
                    ..
                } => export.done.push((output.clone(), copied_from.clone())),
                _ => {}
            }
        }
        let x = &self.export;
        for r in &x.rows {
            use super::export::RowState::{Copied, Done, UpToDate};
            // `Done` without `passed` is a file that failed validation.
            let of = if r.also { &x.also_outputs } else { &x.outputs };
            let Some(output) = of.get(&r.job_key).cloned() else {
                continue;
            };
            match r.state {
                Done { passed: true } | Copied(_) | UpToDate => export.established.push(output),
                _ => export.unestablished.push(output),
            }
        }
        self.old_names.exports.push(Arc::new(export));
        // They may name what this export wrote again, which the window's plan doesn't know in the Vanilla and CM folders.
        self.old_names.rows.clear();
        self.recheck_old_names();
    }

    fn has_old_names(&self) -> bool {
        !self.old_names.exported.is_empty() || !self.old_names.exports.is_empty()
    }

    /// The next poll looks at the disk again.
    pub fn recheck_old_names(&mut self) {
        self.old_names.seen = None;
    }

    /// A look is out or due, so the window keeps polling.
    pub(super) fn old_names_looking(&self) -> bool {
        self.old_names.look.is_some() || (self.old_names.seen.is_none() && self.has_old_names())
    }

    /// Starts a look when the plan, the project or the tab changed, else takes in what the last one found. True when the
    /// rows changed.
    pub(super) fn poll_old_names(&mut self) -> bool {
        if !self.has_old_names() {
            return false;
        }
        // A closed Review shows Files.
        let files = match self.bottom.tab {
            BottomTab::Files => true,
            BottomTab::Review => self.review.is_none(),
            _ => false,
        };
        let shown = self.bottom.open && files;
        let landed = self.sets_root.is_some();
        let now = Some((
            self.item_content_rev,
            self.project_revision(),
            shown,
            landed,
        ));
        if std::mem::replace(&mut self.old_names.seen, now) != now {
            return self.look_at_old_names(shown);
        }
        let x = &mut self.old_names;
        match x.look.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return false,
            Some(_) if std::mem::take(&mut x.again) => {
                (x.look, x.seen) = (None, None);
                return false;
            }
            Some(Ok((copies, rows, hope, in_use))) => {
                x.exports.clear();
                (x.copies, x.rows) = (copies, rows);
                (x.exported, x.established) = in_use;
                // Or every change of the project, and every folder answer after an ordinary export, would look again.
                if !hope {
                    x.exported = Default::default();
                }
            }
            Some(Err(TryRecvError::Disconnected)) => x.rows.clear(),
        }
        x.look = None;
        true
    }

    /// The rows the plan of now speaks against go at once, and an answer still out is for an earlier one, so it isn't
    /// taken. True when the rows changed.
    fn look_at_old_names(&mut self, shown: bool) -> bool {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::OldNameChecks);
        let place = Place::of(self);
        if self.old_names.place != place {
            // Kept as the folders the running export was started for.
            let place = std::mem::take(&mut self.old_names.place);
            self.old_names.forget(place);
            return true;
        }
        let views = sets::views(self);
        let slots = (views.iter())
            .flat_map(|v| (1..=sets::LAST_SLOT).filter_map(|n| sets::slot_string(&v.settings, n)))
            .map(txst_map::slot_path_key)
            .collect();
        let borrowed: HashSet<String> = match self.target {
            Target::Cs => HashSet::new(),
            _ => (views.iter())
                .flat_map(|v| pbr_export::borrowed_copies(self, v))
                .map(|(_, copy, _)| path_key(&copy))
                .collect(),
        };
        let tables = [
            HashTable::ComplexMaterial,
            HashTable::Hair,
            HashTable::CsSkin,
        ];
        // Before the plan lands the prefix would be read off the disk here, on the window's thread.
        let landed = self.sets_root.is_some();
        let mut prefixes = vec![PathBuf::new()];
        if landed {
            prefixes.push(self.plan_prefix());
        }
        let from = self.root.as_deref().into_iter().flat_map(Path::components);
        let from: Vec<Component> = from.collect();
        for (i, c) in from.iter().enumerate() {
            if c.as_os_str().eq_ignore_ascii_case("textures") {
                prefixes.push(from[i..].iter().collect());
            }
        }
        prefixes.sort();
        prefixes.dedup_by_key(|p| path_key(p));
        let mut folders = vec![place.output.clone()];
        folders.extend(place.also.iter().filter(|f| **f != place.output).cloned());
        let doc = self.sets_doc.as_ref();
        let recorded = doc.map(|d| d.shared_shas(tables));
        let x = &mut self.old_names;
        let before = x.rows.len();
        x.rows
            .retain(|r| !x.planned.contains(&r.key) && !borrowed.contains(&r.key));
        if x.look.is_some() {
            x.turn.fetch_add(1, Ordering::Relaxed);
            x.again = true;
            return x.rows.len() != before;
        }
        if !landed {
            return x.rows.len() != before;
        }
        if shown || !x.exports.is_empty() {
            let look = Look {
                copies: x.copies.clone(),
                exports: x.exports.clone(),
                export: place.export,
                planned: x.planned.clone(),
                borrowed,
                exported: x.exported.clone(),
                established: x.established.clone(),
                folders,
                prefixes,
                slots,
                hashes: x.hashes.clone(),
                turn: (x.turn.clone(), x.turn.fetch_add(1, Ordering::Relaxed) + 1),
                #[cfg(test)]
                supersede_on_hash: false,
            };
            let (tx, rx) = channel();
            std::thread::spawn(move || tx.send(look.answer(recorded)));
            x.look = Some(rx);
        }
        x.rows.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::super::export::{Row, RowState};
    use super::*;

    #[test]
    fn a_superseded_look_stops_in_the_json_walk() {
        let d = tempfile::tempdir().unwrap();
        for name in ["a", "b", "c"] {
            std::fs::write(
                d.path().join(format!("{name}.json")),
                format!(r#""{name}.dds""#),
            )
            .unwrap();
        }
        let mut names = Names::default();
        let checks = std::cell::Cell::new(0);
        let stale = || {
            checks.set(checks.get() + 1);
            checks.get() > 2
        };
        named_in_json(&[d.path().to_owned()], &mut names, stale);
        assert_eq!(names.general.len(), 1, "{:?}", names.general);
    }

    #[test]
    fn a_superseded_look_hashes_no_more_replacements() {
        let d = tempfile::tempdir().unwrap();
        let mut look = Look::default();
        let mut records = BTreeMap::new();
        for name in ["old", "new", "other"] {
            let path = d.path().join(format!("{name}.dds"));
            std::fs::write(&path, name).unwrap();
            let key = path_key(&path);
            if name != "old" {
                Arc::make_mut(&mut look.established).insert(key.clone());
                Arc::make_mut(&mut look.planned).insert(key.clone());
            }
            records.insert(
                key,
                Record {
                    folder: 0,
                    path,
                    sha256: engine::publish::sha256_hex(name.as_bytes()),
                    source: "one".into(),
                    subtype: Some(Subtype::Diffuse),
                },
            );
        }
        let copies = Copies::new();
        assert_eq!(look.old_files(&copies, &records).len(), 1);
        assert_eq!(look.hashes.lock().unwrap().len(), 2);
        look.hashes.lock().unwrap().clear();
        look.supersede_on_hash = true;
        look.old_files(&copies, &records);
        assert_eq!(look.hashes.lock().unwrap().len(), 1);
        look.hashes.lock().unwrap().clear();
        look.old_files(&copies, &records);
        assert!(look.hashes.lock().unwrap().is_empty());
    }

    /// A file written though it failed validation says of no file that it is old.
    #[test]
    fn a_failed_validation_establishes_nothing() {
        let session = Arc::new(engine::session::Session::new().expect("a session"));
        let mut m = AppModel::new(crate::settings::GuiSettings::default(), None, session);
        m.old_names_for_export();
        for (key, passed) in [("good.dds", true), ("bad.dds", false)] {
            m.export.rows.push(Row {
                job_key: key.into(),
                path: String::new(),
                state: RowState::Done { passed },
                warnings: vec![],
                also: false,
            });
            m.export.outputs.insert(key.into(), key.into());
        }
        m.old_names_exported();
        let export = &m.old_names.exports[0];
        assert_eq!(export.established, ["good.dds"]);
        assert_eq!(export.unestablished, ["bad.dds"]);
    }
}
