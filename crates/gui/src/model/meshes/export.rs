//! Export of a NIF edit into the export folder (spec §8, plan A19, Note CI29): the MO2 placement check, the export outcomes
//! and the per-NIF badges read from the edit documents. No egui types. The export routine is Review's
//! `MeshesModel::export_reviewed_nif_edits`.
use super::edit_doc::{self, EditDoc};
use modscan::store::{ModRow, PathCopy, KIND_BSA, KIND_MOD, KIND_OVERWRITE};
use std::path::{Path, PathBuf};

/// Where the edit mod sits in MO2's priority order, relative to the NIF's other copies (spec §8.2).
#[derive(Debug, Clone, PartialEq)]
pub enum Placement {
    Ok,
    NotEnabled,
    NotScanned,
    /// A source mod with higher priority than the edit mod.
    Below(String),
    /// The winning copy is in MO2's Overwrite, which no mod can be placed below.
    InOverwrite,
    /// PGPatcher output with lower priority than the edit mod.
    AbovePg(String),
    /// The export folder is not a folder directly in the instance's `mods` (Note CI29).
    NotInMo2,
    /// The scanned MO2 instance does not load.
    Unread,
}

impl Placement {
    /// The line for an edit mod named `edit_mod` (the export folder's name).
    pub fn text(&self, edit_mod: &str) -> String {
        match self {
            Placement::Ok => "Placement OK.".into(),
            Placement::NotEnabled => {
                format!("The edit mod is not enabled: enable '{edit_mod}' in MO2.")
            }
            Placement::NotScanned => format!("Rescan to check where '{edit_mod}' sits."),
            Placement::Below(x) => format!(
                "The edit mod loses to {x}. Drag '{edit_mod}' below {x} in MO2."
            ),
            Placement::AbovePg(x) => format!(
                "The edit mod wins over {x}: PGPatcher output will not include your edit until you drag \
                 '{edit_mod}' above {x} in MO2."
            ),
            Placement::InOverwrite => "The edit mod loses to Overwrite: in MO2, move this NIF out of Overwrite or delete \
                 it there.".into(),
            Placement::NotInMo2 => {
                "The export folder is not an MO2 mod here: load order not checked.".into()
            }
            Placement::Unread => {
                "The MO2 instance could not be read: load order not checked.".into()
            }
        }
    }
}

/// The edit mod must beat every non-derived loose copy and lose to every derived one (BSA copies always lose to
/// loose files; the edit mod's own copy is skipped). `NotEnabled` when the edit mod has no row in `mods`; the caller
/// tells it apart from `NotScanned` by the modlist.
pub fn placement(copies: &[PathCopy], mods: &[ModRow], edit_mod_name: &str) -> Placement {
    let Some(edit) = mods
        .iter()
        .find(|m| m.kind == KIND_MOD && m.name.eq_ignore_ascii_case(edit_mod_name))
    else {
        return Placement::NotEnabled;
    };
    let others = || {
        copies
            .iter()
            .filter(|c| c.kind != KIND_BSA && !c.origin.eq_ignore_ascii_case(edit_mod_name))
    };
    // MO2 lists higher priority lower down: drag below the highest source, above the lowest PGPatcher output.
    if let Some(c) = others()
        .filter(|c| !c.derived && c.priority > edit.priority)
        .max_by_key(|c| c.priority)
    {
        return match c.kind {
            KIND_OVERWRITE => Placement::InOverwrite,
            _ => Placement::Below(c.origin.clone()),
        };
    }
    if let Some(c) = others()
        .filter(|c| c.derived && c.priority < edit.priority)
        .min_by_key(|c| c.priority)
    {
        return Placement::AbovePg(c.origin.clone());
    }
    Placement::Ok
}

/// A Review row's answer for a file Tessalith did not write (Note GD2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardChoice {
    Overwrite,
    KeepTheirs,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExportOutcome {
    Written {
        rerun_pgpatcher: bool,
    },
    Blocked(String),
    /// The file on disk at `path` (the export path) is not one Tessalith wrote, and no Overwrite answer is for its
    /// bytes now, or it changed before the write, or the file an Overwrite answer was given for is gone (FS-C79):
    /// nothing written. `disk_sha256` is the hash seen there (None: gone); the app lists it as a `Nif` row of the
    /// not-written list with `reason`, whose Overwrite approves that hash (Note LY).
    Foreign {
        path: PathBuf,
        disk_sha256: Option<String>,
        reason: engine::publish::NotWrittenReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocBadge {
    Pending,
    Exported,
    Conflict,
}

impl DocBadge {
    pub fn of(doc: &EditDoc) -> Option<DocBadge> {
        if doc.has_conflicts() {
            Some(DocBadge::Conflict)
        } else if doc.pending() {
            Some(DocBadge::Pending)
        } else if doc.export.sha256.is_some() {
            Some(DocBadge::Exported)
        } else {
            None
        }
    }

    pub fn chip(self) -> &'static str {
        match self {
            DocBadge::Pending => "Edit pending",
            DocBadge::Exported => "Edited",
            DocBadge::Conflict => "Edit conflict",
        }
    }
}

/// Read the working documents in a project or export folder. Timestamped backups have a different suffix.
pub fn pending_docs(root: &Path, folder: &str) -> Vec<EditDoc> {
    read_docs(root, folder).0
}

/// `pending_docs`, and the data paths (`meshes/x.nif`) of the documents that do not read.
pub fn read_docs(root: &Path, folder: &str) -> (Vec<EditDoc>, Vec<String>) {
    const ENDING: &str = ".sdc-nifedit.toml";
    let (mut out, mut bad) = (vec![], vec![]);
    let top = root.join(folder).join("nif-edits");
    let mut dirs = vec![top.clone()];
    while let Some(d) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        // `file_type` does not follow links: a link or junction (a loop, or a path out of the mod) is skipped.
        for (p, t) in rd
            .flatten()
            .filter_map(|e| Some((e.path(), e.file_type().ok()?)))
        {
            if t.is_dir() {
                dirs.push(p);
            } else if t.is_file() && p.to_string_lossy().ends_with(ENDING) {
                match edit_doc::load(&p) {
                    Ok(doc) => out.extend(doc),
                    Err(_) => {
                        let rel = p.strip_prefix(&top).unwrap_or(&p).to_string_lossy();
                        let path = rel.strip_suffix(ENDING).unwrap_or(&rel);
                        bad.push(path.replace('\\', "/").to_ascii_lowercase());
                    }
                }
            }
        }
    }
    (out, bad)
}

/// `bytes` read back as a NIF (`scan` checks the file length too). Returns the scan, which `scan_patched` turns into
/// the edit's shape cards (Note GP8).
pub fn read_back(bytes: &[u8]) -> Result<nif::scan::NifScan, String> {
    #[cfg(feature = "test-hooks")]
    SCANS.with(|n| n.set(n.get() + 1));
    nif::scan::scan(bytes).map_err(|e| format!("The written file would not read back: {e}"))
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many `read_back` scans this thread made (Note GP8's test: one per change of the patched bytes).
#[cfg(feature = "test-hooks")]
pub fn scan_count() -> usize {
    SCANS.with(std::cell::Cell::get)
}
