//! Note HL: the target mod, a mod folder the modder is working on. Tessalith only reads it: its plugins, the texture
//! paths its meshes name and the texture files it holds. The folder is a `[project] target_mod` setting of
//! `sdc-project.toml` (GUI-only). Nothing is ever written into it.
use super::known_paths::{strip_dds, TxstRecord};
use super::AppModel;
use crate::worker::{spawn_guarded, WorkerMsg};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Shown where records are wanted but the target mod's plugins are not in the MO2 scan.
pub const RECORDS_NOT_IN_SCAN: &str = "Records come from the MO2 scan; this mod isn't in it";
/// Shown instead when the target mod holds no plugin at all (a plain texture folder).
pub const RECORDS_NO_PLUGIN: &str = "Records come from the MO2 scan; this folder has no plugin";
/// Refused: the target mod and the export folder, or a folder an Also export writes (Note PX), are one folder, or one
/// holds the other.
pub const TARGET_IS_EXPORT: &str =
    "The target mod can't be the export folder or a folder Also export writes, sit inside one or hold one";

/// Note SJ: the guard of a running export holds the target of its start.
const TARGET_HELD: &str = "The target mod can't change while an export runs";

/// Everything read from the target mod. Paths are lower case, use `/` and start `textures/`; a slot path ends
/// `.dds`, a `base` doesn't (the form of `TxstMap.slots`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetMod {
    pub root: PathBuf,
    /// The root-level `.esp`, `.esm` and `.esl` names, lower case.
    pub plugins: BTreeSet<String>,
    pub meshes: Vec<MeshPath>,
    /// Slot path (any slot of any shape; folded as the files are, so also outside ASCII) to the number of the target's
    /// nifs that name it (NW10).
    pub uses: BTreeMap<String, u32>,
    pub files: Vec<FileBase>,
    /// Every texture file of the mod, also one whose suffix names no slot (`_flow`).
    pub textures: BTreeSet<String>,
    /// One line per file that could not be read; the rest is still listed.
    pub problems: Vec<String>,
    /// Why the folder itself could not be listed: its plugins are unknown then.
    pub unread: Option<String>,
}

impl TargetMod {
    /// Why the records wanted from this mod are not there.
    pub fn no_records_text(&self) -> String {
        if let Some(e) = &self.unread {
            format!("Records come from the MO2 scan; this folder can't be read: {e}")
        } else if self.plugins.is_empty() {
            RECORDS_NO_PLUGIN.into()
        } else {
            RECORDS_NOT_IN_SCAN.into()
        }
    }
}

/// One distinct slot-1 path of the target's meshes, with the other slots of the first shape that names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshPath {
    /// Slot 1 without `.dds`.
    pub base: String,
    /// 1-based slot to path.
    pub slots: BTreeMap<u8, String>,
    /// How many meshes name this slot-1 path.
    pub meshes: u32,
}

/// The texture files of the target that share a base name, by the slot their suffix names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileBase {
    pub base: String,
    /// One file for each slot, the one with the shortest name (`_n` before `_msn`).
    pub slots: BTreeMap<u8, String>,
    /// The others, with their slots.
    pub more: Vec<(u8, String)>,
}

impl FileBase {
    /// The file for a set's own map in slot `n` that is named `name`: the one with the same ending, else one whose ending
    /// means the same.
    pub(super) fn like(&self, n: u8, name: &str) -> Option<&String> {
        let more = self.more.iter().filter(|(of, _)| *of == n);
        let of_slot = self.slots.get(&n).into_iter().chain(more.map(|(_, p)| p));
        let find = |of: fn(&str) -> Option<String>| of_slot.clone().find(|p| of(p) == of(name));
        find(ending).or_else(|| find(meaning))
    }
}

/// The suffix of the texture `path`.
fn ending(path: &str) -> Option<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    engine::group::split_suffix(strip_dds(name)).1
}

/// `ending`, where `_crn` is the coat normal `_cnr` under another name.
fn meaning(path: &str) -> Option<String> {
    ending(path).map(|s| if s == "crn" { "cnr".into() } else { s })
}

/// The 1-based lighting slot a file suffix (as `engine::group::split_suffix` returns it) belongs to.
pub fn suffix_slot(suffix: Option<&str>) -> Option<u8> {
    Some(match suffix {
        None | Some("d") => 1,
        Some("n" | "msn") => 2,
        Some("g" | "sk") => 3,
        Some("p") => 4,
        Some("e") => 5,
        Some("m" | "em" | "envmask" | "rmaos" | "rfaos") => 6,
        Some("cnr" | "crn" | "f" | "i") => 7,
        Some("s" | "b" | "bl") => 8,
        Some(_) => return None,
    })
}

/// One entry of a folder listing: its path, and its type if it can be read.
type Listed = std::io::Result<(PathBuf, std::io::Result<std::fs::FileType>)>;

/// Read `root` once. Pure: no egui, no writes.
// shortcut: loose files only; a BSA-packed target lists records only. Upgrade by reading the scan's origin rows when owners hit it.
pub fn read(root: &Path) -> TargetMod {
    read_listing(root, |dir| {
        std::fs::read_dir(dir).map(|d| d.map(|e| e.map(|e| (e.path(), e.file_type()))))
    })
}

fn read_listing<I: Iterator<Item = Listed>>(
    root: &Path,
    list: impl Fn(&Path) -> std::io::Result<I>,
) -> TargetMod {
    let mut t = TargetMod {
        root: root.to_path_buf(),
        ..Default::default()
    };
    let mut meshes: BTreeMap<String, MeshPath> = BTreeMap::new();
    let mut files: BTreeMap<String, Vec<(u8, String)>> = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        // Only the root's own listing says which plugins the folder has.
        let mut fail = |e: std::io::Error| {
            if dir == root {
                t.unread = Some(e.to_string());
            }
            t.problems.push(format!("{}: {e}", dir.display()));
        };
        let entries = match list(&dir) {
            Ok(e) => e,
            Err(e) => {
                fail(e);
                continue;
            }
        };
        let mut found = vec![];
        for entry in entries {
            match entry.and_then(|(path, kind)| Ok((path, kind?))) {
                Ok(e) => found.push(e),
                Err(e) => fail(e),
            }
        }
        for (path, kind) in found {
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let rel = rel.to_string_lossy().replace('\\', "/").to_lowercase();
            if !rel.contains('/') {
                if [".esp", ".esm", ".esl"].iter().any(|e| rel.ends_with(e)) {
                    t.plugins.insert(rel);
                }
            } else if rel.starts_with("meshes/") && rel.ends_with(".nif") {
                read_nif(&path, &rel, &mut meshes, &mut t.uses, &mut t.problems);
            } else if rel.starts_with("textures/") && rel.ends_with(".dds") {
                let (dir, name) = rel.rsplit_once('/').unwrap_or(("", &rel));
                let stem = name.strip_suffix(".dds").unwrap_or(name);
                let (stem, suffix) = engine::group::split_suffix(stem);
                if let Some(slot) = suffix_slot(suffix.as_deref()) {
                    let base = format!("{dir}/{stem}");
                    files.entry(base).or_default().push((slot, rel.clone()));
                }
                t.textures.insert(rel);
            }
        }
    }
    t.meshes = meshes.into_values().collect();
    let base = |(base, mut all): (String, Vec<(u8, String)>)| {
        // Of two names of one length the later one.
        all.sort_by(|(_, a), (_, b)| a.len().cmp(&b.len()).then_with(|| b.cmp(a)));
        let (mut slots, mut more) = (BTreeMap::new(), vec![]);
        for (n, p) in all {
            match slots.entry(n) {
                Entry::Vacant(e) => drop(e.insert(p)),
                Entry::Occupied(_) => more.push((n, p)),
            }
        }
        FileBase { base, slots, more }
    };
    t.files = files.into_iter().map(base).collect();
    t
}

fn read_nif(
    path: &Path,
    rel: &str,
    out: &mut BTreeMap<String, MeshPath>,
    uses: &mut BTreeMap<String, u32>,
    problems: &mut Vec<String>,
) {
    let scan = match std::fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|b| nif::scan::scan(&b).map_err(|e| e.to_string()))
    {
        Ok(s) => s,
        Err(e) => {
            problems.push(format!("{rel}: {e}"));
            return;
        }
    };
    let mut seen = BTreeSet::new();
    for shape in &scan.shapes {
        let nif::scan::Shader::Lighting(_, slots) = &shape.shader else {
            continue;
        };
        let Some(first) = slots.first().filter(|s| !s.norm.is_empty()) else {
            continue;
        };
        let base = strip_dds(&first.norm).to_string();
        let m = out.entry(base.clone()).or_insert_with(|| MeshPath {
            base: base.clone(),
            slots: slots
                .iter()
                .enumerate()
                .filter(|(_, s)| !s.norm.is_empty())
                .map(|(i, s)| (i as u8 + 1, s.norm.clone()))
                .collect(),
            meshes: 0,
        });
        if seen.insert(base) {
            m.meshes += 1;
        }
    }
    for p in named_paths(&scan) {
        *uses.entry(p).or_default() += 1;
    }
}

/// The slot paths (lower case) a nif names in any slot of any shape, each once (NW10).
pub fn named_paths(scan: &nif::scan::NifScan) -> BTreeSet<String> {
    scan.shapes
        .iter()
        .filter_map(|s| match &s.shader {
            nif::scan::Shader::Lighting(_, slots) => Some(slots),
            _ => None,
        })
        .flat_map(|slots| slots.iter())
        .filter(|s| !s.norm.is_empty())
        .map(|s| s.norm.to_lowercase())
        .collect()
}

/// Whether two folders are the same or one holds the other. A folder that doesn't exist yet is placed under its
/// nearest existing parent, and the comparison ignores case (Windows).
pub fn overlaps(a: &Path, b: &Path) -> bool {
    overlaps_resolved(&canon(a), &canon(b))
}

/// `overlaps` of two paths that are resolved already: no look at the disk.
pub(super) fn overlaps_resolved(a: &Path, b: &Path) -> bool {
    let low = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let (a, b) = (low(a), low(b));
    a.starts_with(&b) || b.starts_with(&a)
}

fn canon(p: &Path) -> PathBuf {
    // The overlap check walks on past any failed read, as it always has.
    let (full, _) = nearest_existing(p, |_| true);
    PathBuf::from(full.to_string_lossy().to_lowercase())
}

/// Ruling 3c-40: where an export destination resolves on disk, for comparing a click with its landing: the canonical
/// path of its nearest existing ancestor plus the components that do not exist yet (`overlaps`' walk, without its
/// case fold), so a missing folder under a retargeted junction is another destination. `None` when a read failed for
/// another reason than "not found", or nothing on the path resolved: an indeterminate read, which equals nothing.
pub(super) fn resolve_destination(p: &Path) -> Option<PathBuf> {
    let (full, sure) = nearest_existing(p, |_| true);
    sure.then_some(full)
}

/// A job can create a dangling link's target during export. Only append a component when the entry itself is absent.
pub(super) fn resolve_review_directory(p: &Path) -> Option<PathBuf> {
    let (full, sure) = nearest_existing(p, |part| {
        part.symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    });
    sure.then_some(full)
}

/// `p` as the canonical path of its nearest existing ancestor plus the missing components below it, and whether every
/// failed read was an accepted missing component and an ancestor resolved.
fn nearest_existing(p: &Path, missing: impl Fn(&Path) -> bool) -> (PathBuf, bool) {
    let (abs, mut sure) = match std::path::absolute(p) {
        Ok(a) => (a, true),
        Err(_) => (p.to_path_buf(), false),
    };
    let mut tail = vec![];
    let mut cur = abs.as_path();
    let base = loop {
        match cur.canonicalize() {
            Ok(c) => break c,
            Err(e) => sure = sure && e.kind() == std::io::ErrorKind::NotFound && missing(cur),
        }
        match (cur.file_name(), cur.parent()) {
            (Some(n), Some(par)) => {
                tail.push(n);
                cur = par;
            }
            _ => {
                sure = false;
                break cur.to_path_buf();
            }
        }
    };
    (base.iter().chain(tail.into_iter().rev()).collect(), sure)
}

impl AppModel {
    pub fn target(&self) -> Option<&Arc<TargetMod>> {
        self.target_mod.as_ref()
    }

    /// The folders a whole-project Also export writes: PBR, Vanilla (a CM tick needs it too, TA30) and, with its own
    /// tick, CM. Empty while no tick is on or outside the cs mode.
    pub(super) fn also_outputs(&self) -> Vec<PathBuf> {
        if self.also_root().is_none() {
            return vec![];
        }
        let mut folders = Vec::from(self.also_folders());
        if !self.also_ticks().1 {
            folders.pop();
        }
        folders
    }

    /// Whether `target` overlaps the export folder or a folder the export writes with an Also tick on (Note PX). The
    /// location itself may hold the target (MO2's `mods`). Without a chosen export folder nothing is written, and the
    /// Also folders are only names under the opened one.
    pub(super) fn export_overlaps(&self, target: &Path) -> bool {
        let Some(export) = self.export_folder_chosen() else {
            return false;
        };
        // Note HF10: an export of some sets writes the PBR folder only.
        let written = if self.also_runs() { 3 } else { 1 };
        overlaps(target, &export)
            || self
                .also_outputs()
                .iter()
                .take(written)
                .any(|f| overlaps(target, f))
    }

    /// Store (or clear) the target mod in `sdc-project.toml`, saved at once like the export folder. `Err` leaves the
    /// file as it was.
    pub fn set_target_mod(&mut self, p: Option<PathBuf>) -> Result<(), &'static str> {
        if self.saves_nothing() {
            return Err(super::export_mode::SAVES_NOTHING);
        }
        if self.export.in_flight() {
            self.status_line = TARGET_HELD.into();
            return Err(TARGET_HELD);
        }
        if let Some(p) = &p {
            // As for the whole project, whatever Review is open.
            if self.with_whole_view(|| self.export_overlaps(p)) {
                return Err(TARGET_IS_EXPORT);
            }
        }
        if self.toml_unusable() {
            return Err("sdc.toml can't be used, so the target mod can't be saved");
        }
        let Some(d) = self.sets_doc.as_mut().filter(|d| !d.read_only()) else {
            return Err("sdc-project.toml is read-only, so the target mod can't be saved");
        };
        let was_dirty = d.defer_record_save();
        d.set_target_mod(p.as_deref());
        if was_dirty {
            self.status_line =
                "Target mod set; it is saved in sdc-project.toml with the next Save".into();
        } else if let Err(e) = d.save(false) {
            self.auto_save_failed(&e);
        }
        self.refresh_target_mod();
        Ok(())
    }

    /// Note SJ: whether reading `sdc-project.toml` again would move the target under a running export; says so if it
    /// would.
    pub(super) fn reload_moves_target(&mut self) -> bool {
        let Some(root) = self.root.as_ref().filter(|_| self.export.in_flight()) else {
            return false;
        };
        let moves = self
            .sets_doc
            .as_ref()
            .is_some_and(|d| crate::sets_doc::SetsDoc::open(root).target_mod() != d.target_mod());
        if moves {
            self.status_line = TARGET_HELD.into();
        }
        moves
    }

    /// A folder chosen in the Map to target… dialog: stored, or the refusal kept for the dialog to show.
    pub fn target_picked(&mut self, path: PathBuf) {
        self.target_pick_error = self.set_target_mod(Some(path)).err();
    }

    /// Read the project's target mod again on a worker (a new target, a new folder, a finished scan). A read of an
    /// older request is dropped when it lands.
    pub(crate) fn refresh_target_mod(&mut self) {
        self.target_mod_gen += 1;
        let gen = self.target_mod_gen;
        let Some(root) = self.sets_doc.as_ref().and_then(|d| d.target_mod()) else {
            // Nothing to read, and nothing changed unless a target was just cleared.
            if self.target_mod.take().is_some() {
                self.evidence_rev += 1;
            }
            self.target_mod_rev += 1;
            return;
        };
        if self.target_mod.as_ref().is_some_and(|t| t.root != root) {
            self.target_mod = None;
        }
        spawn_guarded(self.tx.clone(), "target-mod", move |tx| {
            let target = Arc::new(read(&root));
            let _ = tx.send(WorkerMsg::TargetMod { gen, target });
        });
        // The path is known now; the lists follow when the read lands.
        self.target_mod_rev += 1;
    }

    pub(super) fn target_mod_landed(&mut self, gen: u64, target: Arc<TargetMod>) {
        if gen != self.target_mod_gen {
            return;
        }
        self.target_mod = Some(target);
        self.target_mod_rev += 1;
        self.evidence_rev += 1;
    }

    /// The scan's texture set records: those the target mod's plugins define, or all of them with no target mod.
    pub fn target_records(&self) -> Vec<&TxstRecord> {
        let all = self.known.records.iter();
        match &self.target_mod {
            Some(t) => all
                .filter(|r| t.plugins.contains(&r.plugin.to_lowercase()))
                .collect(),
            // Set but not read yet: no records rather than every record.
            None if self
                .sets_doc
                .as_ref()
                .and_then(|d| d.target_mod())
                .is_some() =>
            {
                vec![]
            }
            None => all.collect(),
        }
    }

    /// How many target nifs and target records name `path` in a slot (`textures/...dds`, in any case). A nif counts once
    /// however many of its shapes or slots name the path (NW10).
    pub fn used_by(&self, path: &str) -> u32 {
        // Not ASCII alone (Note BF1): these are loose files, which Windows finds whatever the case of `\u{c4}`.
        let path = path.to_lowercase();
        let same = |p: &String| {
            p.eq_ignore_ascii_case(&path) || (!p.is_ascii() && p.to_lowercase() == path)
        };
        let has = |s: &BTreeMap<u8, String>| s.values().any(same);
        let meshes = self
            .target_mod
            .as_ref()
            .map_or(0, |t| t.uses.get(&path).copied().unwrap_or(0) as usize);
        let records = self
            .target_records()
            .iter()
            .filter(|r| has(&r.slots))
            .count();
        (meshes + records) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder that can't be read is not said to hold no plugin; one that reads is, whatever one of its meshes does.
    #[test]
    fn a_folder_that_cannot_be_read_is_not_called_one_without_a_plugin() {
        let d = tempfile::tempdir().unwrap();
        let gone = read(&d.path().join("gone")).no_records_text();
        assert!(gone.contains("can't be read"), "{gone}");
        let meshes = d.path().join("meshes");
        std::fs::create_dir_all(&meshes).unwrap();
        std::fs::write(meshes.join("broken.nif"), b"not a nif").unwrap();
        let t = read(d.path());
        assert!(!t.problems.is_empty(), "premise: the nif is not read");
        assert_eq!(t.no_records_text(), RECORDS_NO_PLUGIN);
        std::fs::write(d.path().join("a.esp"), b"").unwrap();
        assert_eq!(read(d.path()).no_records_text(), RECORDS_NOT_IN_SCAN);
    }

    /// An error part way through the root's listing, or an entry without a type, leaves its plugins unknown; a read
    /// that then succeeds says so no longer.
    #[test]
    fn a_root_listing_that_fails_part_way_is_not_called_one_without_a_plugin() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("readme.txt");
        std::fs::write(&file, b"").unwrap();
        let kind = || std::fs::metadata(&file).map(|m| m.file_type());
        let denied = || std::io::Error::other("the drive went away");
        for bad in [Err(denied()), Ok((d.path().join("a.esp"), Err(denied())))] {
            let bad = std::cell::Cell::new(Some(bad));
            let t = read_listing(d.path(), |_| {
                Ok([Ok((file.clone(), kind())), bad.take().unwrap()].into_iter())
            });
            let text = t.no_records_text();
            assert!(
                text.contains("can't be read: the drive went away"),
                "{text}"
            );
        }
        assert_eq!(read(d.path()).no_records_text(), RECORDS_NO_PLUGIN);
    }
}
