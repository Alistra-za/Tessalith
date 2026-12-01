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

/// `%APPDATA%\sdc\gui.toml`.
pub fn settings_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("sdc").join("gui.toml"))
}

impl GuiSettings {
    /// Defaults when the file is missing; defaults and the error text when it cannot be read or parsed.
    pub fn load(path: &Path) -> (GuiSettings, Option<String>) {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (GuiSettings::default(), None),
            Err(e) => (
                GuiSettings::default(),
                Some(format!("{}: {e}", path.display())),
            ),
            Ok(text) => match parse(&text) {
                Ok(s) => (s, None),
                Err(e) => (
                    GuiSettings::default(),
                    Some(format!("{}: {e}", path.display())),
                ),
            },
        }
    }

    /// Write the file: a temporary file, then a move bound to one read of it (spec C12), so a file changed since that
    /// read is not replaced and the save fails. A file that exists but cannot be read or parsed (the user's hand edit
    /// that `load` reported) is kept as `gui.toml.bad` first, so the first save does not destroy it. Returns the
    /// `.bad` path when a broken file was kept.
    pub fn save(&self, path: &Path) -> std::io::Result<Option<PathBuf>> {
        let (kept, outcome) = self.write_over(path, &read_disk(path))?;
        match outcome {
            Outcome::Done { .. } => Ok(kept),
            Outcome::NotWritten(nw) => Err(refused(&nw)),
        }
    }

    /// Publish these settings over what one read of `path` found (`disk`): an absent file no-clobber, a parsed one
    /// bound to its hash. A file that could not be read or parsed is moved to `gui.toml.bad` first (BR8) and the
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
            // #45: anything `load` could not read (not UTF-8, unparsable) is kept, not only a parse error.
            Disk::Unreadable | Disk::Text { settings: None, .. } => {
                let kept = path.with_extension("toml.bad");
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
    /// last loaded or written, with the file's stamp and the hash of its bytes then. The file is read once: when its
    /// hash is not `base`'s (or `base` has none), every field the app has not changed since `base` takes the file's
    /// value. A file that is gone or does not parse is not merged. The write is bound to that read (spec C12); when it
    /// is refused because the file changed meanwhile, the file is read and merged once more, and a second refusal
    /// fails the save. `base` is updated after a write.
    pub fn save_merged(
        &mut self,
        path: &Path,
        base: &mut Option<MergeBase>,
    ) -> std::io::Result<Option<PathBuf>> {
        // Each read merges into the app's own settings, never into an earlier merge, whose file values would then
        // look like the app's edits.
        let mine = self.clone();
        let mut kept = None;
        let mut retried = false;
        loop {
            let disk = read_disk(path);
            *self = match (base.as_ref(), &disk) {
                (
                    Some((b, _, seen)),
                    Disk::Text {
                        sha256,
                        settings: Some(on_disk),
                    },
                ) if seen.as_ref() != Some(sha256) => {
                    merge(b, &mine, on_disk).unwrap_or_else(|| mine.clone())
                }
                _ => mine.clone(),
            };
            let (moved, outcome) = self.write_over(path, &disk)?;
            kept = kept.or(moved);
            match outcome {
                Outcome::Done { sha256, stamp, .. } => {
                    let stamp = stamp.or_else(|| engine::policy::SourceStamp::of(path));
                    *base = Some((self.clone(), stamp, Some(sha256)));
                    return Ok(kept);
                }
                Outcome::NotWritten(nw) if retried => return Err(refused(&nw)),
                Outcome::NotWritten(_) => retried = true,
            }
        }
    }

    /// What the merging save starts from at launch: `settings`, with the stamp and the hash of `path` when it reads
    /// and parses. #45: neither when it could not be read (locked at launch), so the first save merges it.
    pub fn merge_base(path: &Path, settings: &GuiSettings) -> MergeBase {
        let stamp = engine::policy::SourceStamp::of(path);
        match read_disk(path) {
            Disk::Text {
                sha256,
                settings: Some(_),
            } => (settings.clone(), stamp, Some(sha256)),
            Disk::Absent | Disk::Unreadable | Disk::Text { settings: None, .. } => {
                (settings.clone(), None, None)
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

/// What [`GuiSettings::save_merged`] merges against: the settings last loaded or written, the file's stamp and the
/// hash of its bytes then (spec C12).
pub type MergeBase = (
    GuiSettings,
    Option<engine::policy::SourceStamp>,
    Option<String>,
);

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

fn read_disk(path: &Path) -> Disk {
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Disk::Absent,
        Err(_) => Disk::Unreadable,
        Ok(bytes) => Disk::Text {
            sha256: engine::publish::sha256_hex(&bytes),
            settings: std::str::from_utf8(&bytes)
                .ok()
                .and_then(|t| parse(t).ok())
                .map(Box::new),
        },
    }
}

/// A save `publish` refused; gui.toml stays off the not-written list (P4), so the error says why.
fn refused(nw: &engine::publish::NotWritten) -> std::io::Error {
    std::io::Error::other(crate::project::refusal_text(
        nw,
        "changed on disk while it was being saved",
    ))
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
