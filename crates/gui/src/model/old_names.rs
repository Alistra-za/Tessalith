//! Note RF: the old files the exports of this session copied to new names (Note RE), as the Files tab lists them. Nothing
//! here says whether a file is still needed, and nothing moves or deletes one. No egui types.
use super::bottom::BottomTab;
use super::AppModel;
use crate::sets_doc::HashTable;
use engine::events::EventKind;
use engine::publish::{fold_key, observe, path_key, Observation};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

/// One row, its texts built once.
#[derive(Debug, Clone)]
pub struct OldRow {
    pub path: PathBuf,
    /// `path` below the export folder.
    pub shown: String,
    /// `now head_m.dds · with body_m.json · 1.4 MiB`.
    pub now: String,
    /// The accessible name of its button, unique per row.
    pub button: String,
}

/// By `path_key`: an old file, and the new names it was last copied to.
// shortcut: the key joins two names that differ only in σ and ς, so one of them has no row; compare the files' identity
// if that is ever reported.
type Copies = BTreeMap<String, (PathBuf, BTreeSet<PathBuf>)>;

#[derive(Default)]
pub struct OldNames {
    copies: Arc<Copies>,
    /// The project, export and output folders the copies were made for.
    place: [PathBuf; 3],
    pub rows: Vec<OldRow>,
    /// The item and document revisions and whether the Files tab shows, as the last poll saw them; `None` asks for a look.
    seen: Option<(u64, u64, bool)>,
    look: Option<Receiver<Vec<OldRow>>>,
}

fn place(m: &AppModel) -> [PathBuf; 3] {
    let export = m.export_root();
    let output = m.output_root_in(&export);
    [m.root.clone().unwrap_or_default(), export, output]
}

/// What a look reads beside the disk.
struct Look {
    copies: Arc<Copies>,
    export: PathBuf,
    /// Every path the current plan reads or writes.
    // shortcut: the window's plan has no paths of the Vanilla and CM folders, so an old file there that the project will
    // write again stays listed until that export; ask the engine for them if it gets a plan of those folders.
    planned: Vec<PathBuf>,
    /// The hashes recorded for the JSON files that stand beside one texture.
    records: Vec<BTreeMap<String, String>>,
}

impl Look {
    fn rows(self) -> Vec<OldRow> {
        let planned: HashSet<String> = self.planned.iter().map(|p| path_key(p)).collect();
        let records = self.records.into_iter().flatten();
        let records: HashSet<(String, String)> =
            records.map(|(k, sha)| (fold_key(&k), sha)).collect();
        let shown = |p: &Path| {
            let below = p.strip_prefix(&self.export).unwrap_or(p);
            below.display().to_string()
        };
        let row = |(key, (old, new)): (&String, &(PathBuf, BTreeSet<PathBuf>))| {
            let disk = std::fs::metadata(old).ok().filter(|d| d.is_file())?;
            if planned.contains(key) {
                return None;
            }
            let name = |p: &Path| p.file_name().unwrap_or_default().display().to_string();
            let new = new.iter().map(|n| match n.parent() == old.parent() {
                true => name(n),
                false => shown(n),
            });
            let mut now = vec![format!("now {}", new.collect::<Vec<_>>().join(" and "))];
            let jsons = ["json", "csskin.json"].map(|e| old.with_extension(e));
            let ours = jsons.iter().filter(|p| match observe(p) {
                Observation::Present { sha256 } => records.contains(&(path_key(p), sha256)),
                _ => false,
            });
            let ours: Vec<String> = ours.map(|p| name(p)).collect();
            if !ours.is_empty() {
                now.push(format!("with {}", ours.join(" and ")));
            }
            now.push(super::out_size::human(disk.len()));
            let shown = shown(old);
            Some(OldRow {
                path: old.clone(),
                button: format!("Show in Explorer: {shown}"),
                shown,
                now: now.join(" · "),
            })
        };
        self.copies.iter().filter_map(row).collect()
    }
}

impl AppModel {
    /// An export starts: copies made for other folders are forgotten.
    pub(super) fn old_names_for_export(&mut self) {
        let place = place(self);
        if self.old_names.place != place {
            self.old_names = OldNames {
                place,
                ..Default::default()
            };
        }
    }

    /// An export ended, on whichever way: the files it copied from old names join those known.
    pub(super) fn old_names_exported(&mut self) {
        let mut found = Copies::new();
        // What the project writes, in the Vanilla and CM folders too: no old names, whatever was copied from them.
        let files = self.export.files.iter();
        let mut current: Vec<&Path> = files.map(|f| f.path.as_path()).collect();
        for e in &self.export.events {
            match &e.kind {
                // A skipped source is only discovered.
                EventKind::FileDiscovered { output } => current.push(Path::new(output)),
                EventKind::FilePlanned { job } => current.push(&job.output),
                EventKind::FileDone {
                    output,
                    copied_from,
                    ..
                } => {
                    current.push(Path::new(output));
                    let Some(old) = copied_from.as_ref().map(PathBuf::from) else {
                        continue;
                    };
                    let copy = found.entry(path_key(&old));
                    let copy = copy.or_insert_with(|| (old, BTreeSet::new()));
                    copy.1.insert(output.into());
                }
                _ => {}
            }
        }
        // The export wrote where it started, not where the project points now.
        let nothing = found.is_empty() && self.old_names.copies.is_empty();
        if nothing || self.old_names.place != place(self) {
            return;
        }
        let mut copies = Copies::clone(&self.old_names.copies);
        for (_, new) in copies.values_mut() {
            // A new name that was itself copied on is an old name too now.
            let on = |n: PathBuf| match found.get(&path_key(&n)) {
                Some((_, next)) => next.clone(),
                None => BTreeSet::from([n]),
            };
            *new = std::mem::take(new).into_iter().flat_map(on).collect();
        }
        copies.extend(found);
        for p in current {
            copies.remove(&path_key(p));
        }
        if copies.is_empty() {
            self.old_names.rows.clear();
            self.old_names.look = None;
        }
        self.old_names.copies = Arc::new(copies);
        self.recheck_old_names();
    }

    /// The next poll looks at the disk again.
    pub fn recheck_old_names(&mut self) {
        self.old_names.seen = None;
    }

    /// A look is out or due, so the window keeps polling.
    pub(super) fn old_names_looking(&self) -> bool {
        let x = &self.old_names;
        x.look.is_some() || (x.seen.is_none() && !x.copies.is_empty())
    }

    /// Takes in what a look found, and starts the next one when the plan, the project or the tab changed. True when the
    /// rows changed.
    pub(super) fn poll_old_names(&mut self) -> bool {
        if self.old_names.copies.is_empty() {
            return false;
        }
        let landed = self.old_names.look.as_ref().map(Receiver::try_recv);
        let changed = matches!(landed, Some(Ok(_)));
        match landed {
            None | Some(Err(TryRecvError::Empty)) => {}
            Some(rows) => {
                self.old_names.look = None;
                self.old_names.rows = rows.unwrap_or_default();
            }
        }
        // A closed Review shows Files.
        let files = match self.bottom.tab {
            BottomTab::Files => true,
            BottomTab::Review => self.review.is_none(),
            _ => false,
        };
        let shown = self.bottom.open && files;
        let now = Some((self.item_content_rev, self.project_revision(), shown));
        if std::mem::replace(&mut self.old_names.seen, now) == now {
            return changed;
        }
        let place = place(self);
        if self.old_names.place != place {
            // Kept as the folders the running export was started for.
            let place = std::mem::take(&mut self.old_names.place);
            self.old_names = OldNames {
                place,
                ..Default::default()
            };
            return true;
        }
        if shown {
            self.look_at_old_names(place);
        }
        changed
    }

    fn look_at_old_names(&mut self, [_, export, _]: [PathBuf; 3]) {
        let root = self.sets_root();
        let paths = self.items.iter().flat_map(|i| {
            let output = i.job.as_ref().map(|j| j.output.clone());
            // A skipped source has no job, and its place in the export.
            let place = (!i.job_key.is_empty()).then(|| root.join(&i.job_key));
            [Some(i.input.clone()), output, place]
        });
        let tables = [
            HashTable::ComplexMaterial,
            HashTable::Hair,
            HashTable::CsSkin,
        ];
        let doc = self.sets_doc.iter();
        let look = Look {
            copies: self.old_names.copies.clone(),
            export,
            planned: paths.flatten().collect(),
            records: doc
                .flat_map(|d| tables.map(|t| d.recorded_shas(t)))
                .collect(),
        };
        let (tx, rx) = channel();
        std::thread::spawn(move || tx.send(look.rows()));
        self.old_names.look = Some(rx);
    }
}
