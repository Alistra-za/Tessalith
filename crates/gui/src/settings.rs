//! GUI-only settings (M3a spec §5.5): `%APPDATA%\sdc\gui.toml`. Never part of `sdc.toml`.
use engine::publish::{Claim, Observation, Outcome};
use serde::{Deserialize, Serialize};
mod layout;
pub use layout::*;

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiSettings {
    pub export_folder: Option<PathBuf>,
    /// The last folder accepted in an export dialog, shared by all projects.
    pub last_export_folder: Option<PathBuf>,
    /// Most recent first, at most 10.
    pub recent: Vec<PathBuf>,
    /// Live preview encoding; off on a fresh install (M3a spec §6.3).
    pub live_encode: bool,
    /// Note LG: exports decode and check each DDS again (BatchRequest::validate); off on a fresh install and in a
    /// gui.toml without the key.
    pub validate_exports: bool,
    /// The Textures and Sets columns: shown at all (the header's checkboxes), and collapsed to a strip (the
    /// arrows on each column).
    pub textures_hidden: bool,
    pub sets_hidden: bool,
    pub textures_collapsed: bool,
    pub sets_collapsed: bool,
    /// A set shows its 3D preview instead of its slot cards (the set editor's 2D | 3D switch).
    pub set_view_3d: bool,
    /// The 3D view's settings window (TruePBR settings…) is open (AG132).
    pub set_settings_open: bool,
    /// Note HV2: the most the analysis disk cache may hold, in MB; unset means [`ANALYSIS_CACHE_MB`]. Read at start.
    pub analysis_cache_mb: Option<u32>,
    /// The Meshes view's source (plan A Task 12), `[meshes]` in the file.
    pub meshes: MeshesSettings,
    /// The Archives view's Create tab (Note IL4), `[archives]` in the file.
    pub archives: ArchivesSettings,
    /// The window and arrangement the app comes back to, `[layout]` in the file (DECISIONS AG3).
    #[serde(deserialize_with = "layout::lenient")]
    pub layout: LayoutSettings,
    /// The artist checks' switches (DECISIONS Note CL), `[checks]` in the file.
    pub checks: ChecksSettings,
    /// Note FC12 (DO4–DO6): the Match selector a user chose, by project root and set id (`model::input_name::match_key`).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub match_slots: std::collections::BTreeMap<String, u8>,
    /// Note HC4: the kinds of Problems row a user hid, by project root (lower case, `/`): code names.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub problems_hidden: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// Note HF4: the set groups a user collapsed, by project root and group name (`model::input_name::match_key`). A
    /// group that is open is not stored.
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub group_collapsed: std::collections::BTreeSet<String>,
    /// The texture panel's groups, open or closed, by `PanelGroup::id`; a group not listed takes its default. Always
    /// written, even empty, so the `[texture_groups]` table merges per key (`merge`) and a hand edit survives a save.
    pub texture_groups: std::collections::BTreeMap<String, bool>,
}

/// The analysis disk cache's limit when `analysis_cache_mb` is unset (Note HV2), in MB.
pub const ANALYSIS_CACHE_MB: u32 = 500;

/// `[checks]`: one switch per artist check; an off check's results are hidden everywhere. All on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChecksSettings {
    pub low_detail: bool,
    pub green: bool,
    pub parallax: bool,
}

impl Default for ChecksSettings {
    fn default() -> Self {
        ChecksSettings {
            low_detail: true,
            green: true,
            parallax: true,
        }
    }
}

/// `[meshes]`: the MO2 instance and profile the Meshes view scans, or the folder chosen instead.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MeshesSettings {
    pub instance: Option<PathBuf>,
    pub profile: Option<String>,
    pub folder: Option<PathBuf>,
}

/// `[archives]`: the Create tab's Exclude and Except boxes (owner, 2026-12-01), one entry per non-blank line. Files
/// picked by hand are never kept here.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchivesSettings {
    pub exclude: Vec<String>,
    pub exclude_except: Vec<String>,
}

/// `%APPDATA%\sdc\gui.toml`.
pub fn settings_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("sdc").join("gui.toml"))
}

impl GuiSettings {
    /// Defaults when the file is missing; defaults and the error text when it cannot be read or parsed.
    pub fn load(path: &Path) -> (GuiSettings, Option<String>) {
        let (s, error, _) = GuiSettings::load_hashed(path);
        (s, error)
    }

    /// [`Self::load`] with the hash of the bytes the settings were parsed from (`None` when none were), which the
    /// merging save starts from (FS-C97).
    pub fn load_hashed(path: &Path) -> (GuiSettings, Option<String>, Option<String>) {
        let failed = |e: &dyn std::fmt::Display| {
            (
                GuiSettings::default(),
                Some(format!("{}: {e}", path.display())),
                None,
            )
        };
        match std::fs::read(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                (GuiSettings::default(), None, None)
            }
            Err(e) => failed(&e),
            Ok(bytes) => match std::str::from_utf8(&bytes) {
                Err(e) => failed(&e),
                Ok(text) => match parse(text) {
                    Ok(s) => (s, None, Some(engine::publish::sha256_hex(&bytes))),
                    Err(e) => failed(&e),
                },
            },
        }
    }

    /// Write the file: a temporary file, then a move bound to one read of it (spec C12), so a file changed since that
    /// read is not replaced and the save fails. A regular file that cannot be read or parsed (the user's hand edit
    /// that `load` reported) is kept as `gui.toml.bad` first, so the first save does not destroy it. Returns the
    /// `.bad` path when a broken file was kept.
    pub fn save(&self, path: &Path) -> std::io::Result<Option<PathBuf>> {
        let (kept, outcome) = self.write_over(path, &read_disk(path)?)?;
        match outcome {
            Outcome::Done { .. } => Ok(kept),
            Outcome::NotWritten(nw) => Err(refused(&nw, None)),
        }
    }

    /// Publish these settings over what one read of `path` found (`disk`): an absent file no-clobber, a parsed one
    /// bound to its hash. A regular file that could not be read or parsed is moved to `gui.toml.bad` first (BR8) and the
    /// settings published no-clobber; its `.bad` path is returned with the outcome.
    fn write_over(&self, path: &Path, disk: &Disk) -> std::io::Result<(Option<PathBuf>, Outcome)> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let (kept, approved) = match disk {
            Disk::Absent => (None, None),
            Disk::Text {
                sha256,
                settings: Some(_),
            } => (None, Some(sha256)),
            // #45: BR8 also keeps regular files with unreadable bytes or invalid UTF-8.
            Disk::Unreadable | Disk::Text { settings: None, .. } => {
                let kept = path.with_extension("toml.bad");
                check_settings_entry(path)?;
                // Review M3: `rename` replaces an earlier `.bad` only once the move succeeds; a locked file keeps it.
                std::fs::rename(path, &kept)?;
                (Some(kept), None)
            }
        };
        // TOML holds Unicode only: a path that is not (a lone surrogate in a folder name) is left out of the file
        // rather than failing every save (trace #31).
        let mut s = self.clone();
        let ok = |p: &PathBuf| p.to_str().is_some();
        s.recent.retain(ok);
        for p in [
            &mut s.export_folder,
            &mut s.last_export_folder,
            &mut s.meshes.instance,
            &mut s.meshes.folder,
        ] {
            *p = p.take().filter(ok);
        }
        let text = toml::to_string_pretty(&s).map_err(std::io::Error::other)?;
        let claim = Claim {
            approved_sha256: approved.map(String::as_str),
            ..Claim::default()
        };
        let first = match approved {
            Some(sha256) => Observation::Present {
                sha256: sha256.clone(),
            },
            None => Observation::Absent,
        };
        // shortcut: FS-T1 R1 - a write to gui.toml after publish's re-check and before its move is replaced (spec
        // §3.7 R1); Windows has no replace-if-unchanged.
        let outcome = engine::publish::publish(path, text.as_bytes(), &claim, Some(first))?;
        Ok((kept, outcome))
    }

    /// [`Self::save`] that keeps hand edits made while the app runs (audit 2026-10-15 item 15). `base` is what was
    /// last loaded or written, with the hash of the file's bytes then. The file is read once: when its
    /// hash is not `base`'s (or `base` has none), every field the app has not changed since `base` takes the file's
    /// value. A file that is gone or does not parse is not merged. The write is bound to that read (spec C12); when it
    /// is refused because the file changed meanwhile, the file is read and merged once more, and a second refusal
    /// fails the save. These settings and `base` change only after a write (FS-C98); the result names what was left
    /// beside the file.
    pub fn save_merged(
        &mut self,
        path: &Path,
        base: &mut Option<MergeBase>,
    ) -> std::io::Result<Saved> {
        self.merge_and_publish(path, base, |s, disk| s.write_over(path, disk))
    }

    /// [`Self::save_merged`] with its publication step `publish` passed in (unit tests stand in a refusal there).
    fn merge_and_publish(
        &mut self,
        path: &Path,
        base: &mut Option<MergeBase>,
        mut publish: impl FnMut(&GuiSettings, &Disk) -> std::io::Result<(Option<PathBuf>, Outcome)>,
    ) -> std::io::Result<Saved> {
        // Each read merges into the app's own settings, never into an earlier merge, whose file values would then
        // look like the app's edits. FS-C98: the candidate stays local; the app's settings and `base` change together,
        // only once it is published, so a failed save changes nothing in memory.
        let mut kept = None;
        // FS-C100: a refused first attempt's temporary file left in place is still reported after the retry.
        let mut staged_left = None;
        let mut retried = false;
        loop {
            let disk = read_disk(path)?;
            let candidate = match (base.as_ref(), &disk) {
                (
                    Some((b, seen)),
                    Disk::Text {
                        sha256,
                        settings: Some(on_disk),
                    },
                ) if seen.as_ref() != Some(sha256) => {
                    merge(b, self, on_disk).unwrap_or_else(|| self.clone())
                }
                _ => self.clone(),
            };
            let (moved, outcome) = publish(&candidate, &disk)?;
            kept = kept.or(moved);
            match outcome {
                Outcome::Done { sha256, .. } => {
                    *self = candidate.clone();
                    *base = Some((candidate, Some(sha256)));
                    return Ok(Saved { kept, staged_left });
                }
                Outcome::NotWritten(nw) if retried => {
                    return Err(refused(&nw, staged_left.as_deref()))
                }
                Outcome::NotWritten(nw) => {
                    staged_left = nw.staged_left;
                    retried = true;
                }
            }
        }
    }

    /// The analysis disk cache's limit in bytes (Note HV2). A MB here is 1024 x 1024 bytes.
    pub fn analysis_cache_bytes(&self) -> u64 {
        u64::from(self.analysis_cache_mb.unwrap_or(ANALYSIS_CACHE_MB)) * 1024 * 1024
    }
    pub fn push_recent(&mut self, p: PathBuf) {
        self.recent.retain(|r| r != &p);
        self.recent.insert(0, p);
        self.recent.truncate(10);
    }
}

/// The settings in `text`; keys of removed settings (Note FM25) are ignored here and left out of the next save.
fn parse(text: &str) -> Result<GuiSettings, toml::de::Error> {
    let mut s = toml::from_str::<GuiSettings>(text)?;
    s.layout.sanitize();
    Ok(s)
}

/// What a merging save left beside gui.toml that the user should know of.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Saved {
    /// The unreadable file kept as `gui.toml.bad` (BR8).
    pub kept: Option<PathBuf>,
    /// Tessalith's own temporary file that a refused first attempt left in place (FS-C100, FS-C77).
    pub staged_left: Option<PathBuf>,
}

impl Saved {
    /// The warnings to show for this save, if any.
    pub fn notes(&self) -> Vec<String> {
        let mut notes = vec![];
        if let Some(kept) = &self.kept {
            notes.push(format!(
                "gui.toml: it could not be read, so it was kept as {} and a new one was written",
                kept.display()
            ));
        }
        if let Some(left) = &self.staged_left {
            notes.push(format!("gui.toml: {}", left_note(left)));
        }
        notes
    }
}

/// What [`GuiSettings::save_merged`] merges against: the settings last loaded or written and the hash of the file's
/// bytes then (spec C12; `None`: no hash, so the next save merges).
pub type MergeBase = (GuiSettings, Option<String>);

/// What one read of gui.toml found.
enum Disk {
    Absent,
    /// It is there but could not be read (a lock, a permission).
    Unreadable,
    /// Its bytes' hash, and its settings when they are UTF-8 and parse.
    Text {
        sha256: String,
        settings: Option<Box<GuiSettings>>,
    },
}

fn check_settings_entry(path: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !engine::publish::is_reparse_point(&m) => Ok(()),
        Ok(_) => Err(Error::new(
            ErrorKind::InvalidInput,
            format!("{} must be a regular file", path.display()),
        )),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn read_disk(path: &Path) -> std::io::Result<Disk> {
    check_settings_entry(path)?;
    Ok(match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Disk::Absent,
        Err(_) => Disk::Unreadable,
        Ok(bytes) => Disk::Text {
            sha256: engine::publish::sha256_hex(&bytes),
            settings: std::str::from_utf8(&bytes)
                .ok()
                .and_then(|t| parse(t).ok())
                .map(Box::new),
        },
    })
}

/// A save `publish` refused; gui.toml stays off the not-written list (P4), so the error says why.
/// `earlier`: a temporary file an earlier refused attempt of the same save left in place (FS-C100).
fn refused(nw: &engine::publish::NotWritten, earlier: Option<&Path>) -> std::io::Error {
    let text = crate::project::refusal_text(nw, "changed on disk while it was being saved");
    std::io::Error::other(match earlier {
        Some(left) => format!("{text}; {}", left_note(left)),
        None => text,
    })
}

/// What a temporary file left in place says: never deleted by name, as the drive cannot show it is still Tessalith's.
fn left_note(left: &Path) -> String {
    format!(
        "its temporary file {} was left there, as this drive cannot show it is still Tessalith's",
        left.display()
    )
}

/// Field by field (tables recursed): `mine` where it differs from `base`, else `disk`. `None` when a side does not
/// serialise or the result does not deserialise.
fn merge(base: &GuiSettings, mine: &GuiSettings, disk: &GuiSettings) -> Option<GuiSettings> {
    fn table(t: &toml::Table, base: &toml::Table, disk: &toml::Table) -> toml::Table {
        let mut out = disk.clone();
        let keys: std::collections::BTreeSet<&String> = t.keys().chain(base.keys()).collect();
        for k in keys {
            match (t.get(k), base.get(k), disk.get(k)) {
                (a, b, _) if a == b => {}
                // Recent folders merge per folder: the file's removals and additions, the app's additions and order.
                (Some(toml::Value::Array(a)), Some(toml::Value::Array(b)), d) if k == "recent" => {
                    let none = vec![];
                    let d = d.and_then(toml::Value::as_array).unwrap_or(&none);
                    let mut list: Vec<toml::Value> = a
                        .iter()
                        .filter(|x| d.contains(x) || !b.contains(x))
                        .cloned()
                        .collect();
                    for x in d {
                        if !b.contains(x) && !list.contains(x) {
                            list.push(x.clone());
                        }
                    }
                    out.insert(k.clone(), toml::Value::Array(list));
                }
                (
                    Some(toml::Value::Table(a)),
                    Some(toml::Value::Table(b)),
                    Some(toml::Value::Table(d)),
                ) => {
                    out.insert(k.clone(), toml::Value::Table(table(a, b, d)));
                }
                (Some(a), _, _) => {
                    out.insert(k.clone(), a.clone());
                }
                (None, _, _) => {
                    out.remove(k);
                }
            }
        }
        out
    }
    let v = |s: &GuiSettings| toml::Table::try_from(s).ok();
    table(&v(mine)?, &v(base)?, &v(disk)?).try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::publish::{NotWritten, NotWrittenReason};

    /// FS-C100: a refused first attempt that left Tessalith's temporary file in place (a drive with only 64-bit file
    /// ids) is still reported when the retry succeeds. The refusal is stood in here; the retry publishes for real.
    /// Catches a retry that drops the first refusal.
    #[test]
    fn a_retry_reports_the_first_refusals_temporary_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("gui.toml");
        GuiSettings::default().save(&p).unwrap();
        let left = d.path().join(".sdc-left.tmp");
        let mut s = GuiSettings {
            live_encode: true,
            ..GuiSettings::default()
        };
        let mut base = None;
        let mut first = true;
        let saved = s
            .merge_and_publish(&p, &mut base, |s, disk| {
                if std::mem::take(&mut first) {
                    let refused = NotWritten {
                        path: p.clone(),
                        reason: NotWrittenReason::ChangedDuringExport,
                        disk_sha256: None,
                        staged_left: Some(left.clone()),
                    };
                    return Ok((None, Outcome::NotWritten(refused)));
                }
                s.write_over(&p, disk)
            })
            .unwrap();
        assert!(!first, "the stand-in refusal ran");
        assert_eq!(saved.staged_left.as_ref(), Some(&left));
        let notes = saved.notes();
        assert!(
            notes
                .iter()
                .any(|n| n.contains(&left.display().to_string())),
            "{notes:?}"
        );
        assert!(GuiSettings::load(&p).0.live_encode, "the retry wrote");
    }
}
