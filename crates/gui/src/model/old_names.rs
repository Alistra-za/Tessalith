//! Note RF: the old files the exports of this session copied to new names (Note RE), as the Files tab lists them. Nothing
//! here says whether a file is still needed, and nothing moves or deletes one. No egui types.
use super::bottom::BottomTab;
use super::history::exact_key;
use super::{pbr_export, sets, AppModel};
use crate::sets_doc::HashTable;
use engine::config::Target;
use engine::events::{EngineEvent, EventKind};
use engine::publish::{observe, path_key, Observation};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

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

type Answer = (Arc<Copies>, Vec<OldRow>);

#[derive(Default)]
pub struct OldNames {
    copies: Arc<Copies>,
    /// The exports `copies` doesn't hold yet, oldest first: the next answer brings them in.
    exports: Vec<Arc<Export>>,
    place: Place,
    /// `planned` of the plan that shows.
    pub(super) planned: Arc<HashSet<String>>,
    pub rows: Vec<OldRow>,
    /// The item and document revisions and whether the Files tab shows, as the last poll saw them; `None` asks for a look.
    seen: Option<(u64, u64, bool)>,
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
        sources.chain([&j.input, &j.output])
    });
    let skipped = plan.skipped.iter().flat_map(|s| [&s.path, &s.output]);
    let failed = plan.failed.iter().flat_map(|f| [&f.path, &f.output]);
    let paths = jobs.chain(skipped).chain(failed);
    let paths = paths.chain(plan.helpers.iter().map(|h| &h.path));
    Arc::new(paths.map(|p| path_key(p)).collect())
}

/// What a look reads beside the disk.
struct Look {
    copies: Arc<Copies>,
    exports: Vec<Arc<Export>>,
    export: PathBuf,
    planned: Arc<HashSet<String>>,
    borrowed: HashSet<String>,
}

impl Look {
    /// `recorded`: whether a hash is the one recorded for a JSON file of that exact path.
    fn answer(self, recorded: Option<impl Fn(&str, &str) -> bool>) -> Answer {
        let mut copies = self.copies;
        for e in &self.exports {
            e.join(Arc::make_mut(&mut copies));
        }
        let shown = |p: &Path| {
            let below = p.strip_prefix(&self.export).unwrap_or(p);
            below.display().to_string()
        };
        let row = |(key, (old, new)): (&String, &(PathBuf, BTreeMap<PathBuf, bool>))| {
            if self.planned.contains(key) || self.borrowed.contains(key) {
                return None;
            }
            let disk = std::fs::metadata(old).ok().filter(|d| d.is_file())?;
            let name = |p: &Path| p.file_name().unwrap_or_default().display().to_string();
            let new = new.keys().map(|n| match n.parent() == old.parent() {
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
            Some(OldRow {
                key: key.clone(),
                path: old.clone(),
                button: format!("Show in Explorer: {shown}"),
                shown,
                now: now.join(" · "),
            })
        };
        let rows = copies.iter().filter_map(row).collect();
        (copies, rows)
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

    /// An export ended, on whichever way: the files it copied from old names join those known.
    pub(super) fn old_names_exported(&mut self) {
        let copied = |e: &EngineEvent| {
            let kind = &e.kind;
            matches!(kind, EventKind::FileDone { copied_from, .. } if copied_from.is_some())
        };
        let nothing = !self.has_old_names() && !self.export.events.iter().any(copied);
        // The export wrote where it started, not where the project points now.
        if nothing || self.old_names.place != Place::of(self) {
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
        self.old_names.exports.push(Arc::new(export));
        // They may name what this export wrote again, which the window's plan doesn't know in the Vanilla and CM folders.
        self.old_names.rows.clear();
        self.recheck_old_names();
    }

    fn has_old_names(&self) -> bool {
        !self.old_names.copies.is_empty() || !self.old_names.exports.is_empty()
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
        let now = Some((self.item_content_rev, self.project_revision(), shown));
        if std::mem::replace(&mut self.old_names.seen, now) != now {
            return self.look_at_old_names(shown);
        }
        let x = &mut self.old_names;
        match x.look.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return false,
            Some(Ok((copies, rows))) => {
                x.exports.clear();
                (x.copies, x.rows) = (copies, rows);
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
        let borrowed: HashSet<String> = match self.target {
            Target::Cs => HashSet::new(),
            _ => (sets::views(self).iter())
                .flat_map(|v| pbr_export::borrowed_copies(self, v))
                .map(|(_, copy, _)| path_key(&copy))
                .collect(),
        };
        let tables = [
            HashTable::ComplexMaterial,
            HashTable::Hair,
            HashTable::CsSkin,
        ];
        let doc = self.sets_doc.as_ref();
        let recorded = doc.map(|d| d.shared_shas(tables));
        let x = &mut self.old_names;
        let before = x.rows.len();
        x.rows
            .retain(|r| !x.planned.contains(&r.key) && !borrowed.contains(&r.key));
        x.look = None;
        if shown || !x.exports.is_empty() {
            let look = Look {
                copies: x.copies.clone(),
                exports: x.exports.clone(),
                export: place.export,
                planned: x.planned.clone(),
                borrowed,
            };
            let (tx, rx) = channel();
            std::thread::spawn(move || tx.send(look.answer(recorded)));
            x.look = Some(rx);
        }
        x.rows.len() != before
    }
}
