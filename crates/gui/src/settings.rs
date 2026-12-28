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
    /// Note RA7: Preview is on. A set shows on its mesh, a texture as its picture beside the settings.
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

/// How many project folders `recent` holds.
const RECENT_FOLDERS: usize = 10;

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

/// `[archives]`: the Create tab's leave-out and still-pack boxes (owner, 2026-12-01), one entry per non-blank line, and the
/// archives the Browse tab opened last. Files picked by hand are never kept here.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchivesSettings {
    pub exclude: Vec<String>,
    pub exclude_except: Vec<String>,
    /// Most recent first, at most [`RECENT_ARCHIVES`]. Always written, even empty, so the merge sees the key on every
    /// side.
    pub recent: Vec<PathBuf>,
}

/// How many archives the Archives page remembers (Note IN14).
pub const RECENT_ARCHIVES: usize = 5;

impl ArchivesSettings {
    pub fn push_recent(&mut self, p: PathBuf) {
        self.recent.retain(|r| r != &p);
        self.recent.insert(0, p);
        self.recent.truncate(RECENT_ARCHIVES);
    }

    /// Each archive once, first place kept.
    fn dedupe_recent(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.recent.retain(|p| seen.insert(p.clone()));
    }

    /// Each archive once, at most [`RECENT_ARCHIVES`].
    fn normalize_recent(&mut self) {
        self.dedupe_recent();
        self.recent.truncate(RECENT_ARCHIVES);
    }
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
                    Ok(mut s) => {
                        // Here and not in `parse`, which the merge's read of the file shares.
                        s.recent.truncate(RECENT_FOLDERS);
                        // No look at the archives: a load comes before the first frame, and an offline share takes
                        // minutes to answer (`AppModel::drop_gone_archives`, Note IN14).
                        s.archives.normalize_recent();
                        (s, None, Some(engine::publish::sha256_hex(&bytes)))
                    }
                    Err(e) => failed(&e),
                },
            },
        }
    }

    /// What the file can hold. TOML holds Unicode only: a path that is not (a lone surrogate in a folder name) is left
    /// out rather than failing every save (trace #31), and the merge converts this form too, so it never falls back to
    /// the window's whole copy because of a path. The archive list keeps each archive once and is not cut: the merge
    /// cuts only the list it chooses.
    fn representable(&self) -> GuiSettings {
        let mut s = self.clone();
        let ok = |p: &PathBuf| p.to_str().is_some();
        s.recent.retain(ok);
        s.archives.recent.retain(ok);
        s.archives.dedupe_recent();
        for p in [
            &mut s.export_folder,
            &mut s.last_export_folder,
            &mut s.meshes.instance,
            &mut s.meshes.folder,
            &mut s.layout.hdri_file,
        ] {
            *p = p.take().filter(ok);
        }
        s
    }

    /// [`Self::representable`] with the recent folders and archives cut to their own limits (Note NW7).
    fn publishable(&self) -> GuiSettings {
        let mut s = self.representable();
        s.recent.truncate(RECENT_FOLDERS);
        s.archives.normalize_recent();
        s
    }

    /// Write the file: a temporary file, then a move bound to one read of it (spec C12), so a file changed since that
    /// read is not replaced and the save fails. A regular file that cannot be read or parsed (the user's hand edit
    /// that `load` reported) is kept as `gui.toml.bad` first, so the first save does not destroy it. Returns the
    /// `.bad` path when a broken file was kept.
    pub fn save(&self, path: &Path) -> std::io::Result<Option<PathBuf>> {
        let (kept, outcome) = self.write_over(path, &read_disk(path)?)?;
        match outcome {
            Outcome::Done { .. } => Ok(kept),
            Outcome::NotWritten(nw) => Err(also_kept(refused(&nw, None), kept.as_deref())),
        }
    }

    /// Publish these settings over what one read of `path` found (`disk`): an absent file no-clobber, a parsed one
    /// bound to its hash. A regular file that could not be read or parsed is moved to `gui.toml.bad` first (BR8) and the
    /// settings published no-clobber; its `.bad` path is returned with the outcome.
    fn write_over(&self, path: &Path, disk: &Disk) -> std::io::Result<(Option<PathBuf>, Outcome)> {
        self.write_over_by(path, disk, engine::publish::publish)
    }

    fn write_over_by(
        &self,
        path: &Path,
        disk: &Disk,
        publish: impl FnOnce(&Path, &[u8], &Claim, Option<Observation>) -> std::io::Result<Outcome>,
    ) -> std::io::Result<(Option<PathBuf>, Outcome)> {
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
        let text = toml::to_string_pretty(&self.publishable()).map_err(std::io::Error::other)?;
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
        let outcome = publish(path, text.as_bytes(), &claim, Some(first))
            .map_err(|e| also_kept(e, kept.as_deref()))?;
        Ok((kept, outcome))
    }

    /// [`Self::save`] that keeps hand edits made while the app runs (audit 2026-10-15 item 15). `base` is what was
    /// last loaded or written, with the hash of the file's bytes then. The file is read once: when its
    /// hash is not `base`'s (or `base` has none), every field the app has not changed since `base` takes the file's
    /// value. A file that is gone or does not parse is not merged. The write is bound to that read (spec C12); when it
    /// is refused because the file changed meanwhile, the file is read and merged once more, and a second refusal
    /// fails the save. These settings and `base` change only after a write (FS-C98); the result names what was left
    /// beside the file. For a save an archive open triggers, `promote`, the archive just opened, is the first of
    /// `[archives].recent` after a merge too, even when the file's own list had dropped it (Note IN14).
    pub fn save_merged_promoting(
        &mut self,
        path: &Path,
        base: &mut Option<MergeBase>,
        promote: Option<&Path>,
    ) -> std::io::Result<Saved> {
        self.merge_and_publish(path, base, promote, |s, disk| s.write_over(path, disk))
    }

    /// [`Self::save_merged_promoting`] whose candidate `finish` completes before it is published: on every attempt, the retry's
    /// too, `finish` gets the freshly merged candidate, and its `Err` ends the save with nothing written (`Ok(Err)`)
    /// and these settings and `base` as they were. Create's save puts the boxes the user edited over it there and
    /// checks the rules as Create will (tC6-r1 I1, m1; Note IQ7).
    pub fn save_merged_finishing<E>(
        &mut self,
        path: &Path,
        base: &mut Option<MergeBase>,
        finish: impl FnMut(&mut GuiSettings) -> Result<(), E>,
    ) -> std::io::Result<Result<Saved, (E, Saved)>> {
        self.merge_finish_publish(path, base, None, finish, |s, disk| s.write_over(path, disk))
    }

    /// [`Self::save_merged_promoting`] with its publication step `publish` passed in (unit tests stand in a refusal
    /// there).
    fn merge_and_publish(
        &mut self,
        path: &Path,
        base: &mut Option<MergeBase>,
        promote: Option<&Path>,
        publish: impl FnMut(&GuiSettings, &Disk) -> std::io::Result<(Option<PathBuf>, Outcome)>,
    ) -> std::io::Result<Saved> {
        let done = |_: &mut GuiSettings| Ok::<(), std::convert::Infallible>(());
        self.merge_finish_publish(path, base, promote, done, publish)
            .map(|saved| saved.unwrap_or_else(|(never, _)| match never {}))
    }

    /// [`Self::merge_and_publish`] with the candidate step of [`Self::save_merged_finishing`].
    fn merge_finish_publish<E>(
        &mut self,
        path: &Path,
        base: &mut Option<MergeBase>,
        promote: Option<&Path>,
        mut finish: impl FnMut(&mut GuiSettings) -> Result<(), E>,
        mut publish: impl FnMut(&GuiSettings, &Disk) -> std::io::Result<(Option<PathBuf>, Outcome)>,
    ) -> std::io::Result<Result<Saved, (E, Saved)>> {
        // Each read merges into the app's own settings, never into an earlier merge, whose file values would then
        // look like the app's edits. FS-C98: the candidate stays local; the app's settings and `base` change together,
        // only once it is published, so a failed save changes nothing in memory.
        let mut kept = None;
        // FS-C100: a refused first attempt's temporary file left in place is still reported after the retry.
        let mut staged_left = None;
        let mut retried = false;
        loop {
            let disk = read_disk(path).map_err(|e| also_kept(e, kept.as_deref()))?;
            let mut candidate = match (base.as_ref(), &disk) {
                (
                    Some((b, seen)),
                    Disk::Text {
                        sha256,
                        settings: Some(on_disk),
                    },
                ) if seen.as_ref() != Some(sha256) => {
                    merge(b, self, on_disk, promote).unwrap_or_else(|| self.clone())
                }
                // An unchanged hash does not mean an unchanged history: an earlier open's write may have failed after
                // its push, so the open's archive still goes onto the file's own list.
                (
                    _,
                    Disk::Text {
                        settings: Some(on_disk),
                        ..
                    },
                ) if promote.is_some() => {
                    let mut c = self.clone();
                    c.archives.recent = promote
                        .map_or_else(Vec::new, |p| promoted_recent(&on_disk.archives.recent, p));
                    c
                }
                _ => self.clone(),
            };
            // Before `publish`, which may already move an unreadable file aside (BR8).
            if let Err(e) = finish(&mut candidate) {
                return Ok(Err((e, Saved { kept, staged_left })));
            }
            let (moved, outcome) =
                publish(&candidate, &disk).map_err(|e| also_kept(e, kept.as_deref()))?;
            kept = kept.or(moved);
            match outcome {
                Outcome::Done { sha256, .. } => {
                    *self = candidate.clone();
                    *base = Some((candidate, Some(sha256)));
                    return Ok(Ok(Saved { kept, staged_left }));
                }
                Outcome::NotWritten(nw) if retried => {
                    let e = refused(&nw, staged_left.as_deref());
                    return Err(also_kept(e, kept.as_deref()));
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
        self.recent.truncate(RECENT_FOLDERS);
    }
}

/// The `[archives].recent` list a merge builds from the `base` the app loaded, the app's own list (`mine`) and the
/// file's (`disk`), each possibly absent (an absent list is empty).
fn merge_archives_recent(
    mine: Option<&toml::Value>,
    base: Option<&toml::Value>,
    disk: Option<&toml::Value>,
) -> Vec<toml::Value> {
    let items = |v: Option<&toml::Value>| -> Vec<toml::Value> {
        v.and_then(toml::Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let (mine, base, disk) = (items(mine), items(base), items(disk));
    let mut out: Vec<toml::Value> = Vec::with_capacity(RECENT_ARCHIVES);
    let mut add = |x: &toml::Value| {
        if !out.contains(x) {
            out.push(x.clone());
        }
    };
    mine.iter().filter(|x| !base.contains(x)).for_each(&mut add);
    disk.iter().filter(|x| !base.contains(x)).for_each(&mut add);
    mine.iter()
        .filter(|x| base.contains(x) && disk.contains(x))
        .for_each(&mut add);
    out.truncate(RECENT_ARCHIVES);
    out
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

/// What [`GuiSettings::save_merged_promoting`] merges against: the settings last loaded or written and the hash of the file's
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

/// `e` with where the unreadable file went, when the save moved one aside and then failed.
fn also_kept(e: std::io::Error, kept: Option<&Path>) -> std::io::Error {
    let Some(kept) = kept else { return e };
    let kept = kept.display();
    std::io::Error::new(
        e.kind(),
        format!("{e}; the gui.toml that could not be read was kept as {kept}"),
    )
}

/// What a temporary file left in place says: never deleted by name, as the drive cannot show it is still Tessalith's.
fn left_note(left: &Path) -> String {
    format!(
        "its temporary file {} was left there, as this drive cannot show it is still Tessalith's",
        left.display()
    )
}

/// Field by field (tables recursed): `mine` where it differs from `base`, else `disk`. The exception is the set lists
/// (`group_collapsed`, each `problems_hidden` entry): the file's entries plus what `mine` added to `base` minus what it
/// removed. `None` when a side does not serialise or the result does not deserialise. `promote`, the archive a save is
/// for, leads `[archives].recent`.
fn merge(
    base: &GuiSettings,
    mine: &GuiSettings,
    disk: &GuiSettings,
    promote: Option<&Path>,
) -> Option<GuiSettings> {
    /// `path` names the table being merged, from the root.
    fn table(
        t: &toml::Table,
        base: &toml::Table,
        disk: &toml::Table,
        path: &[&str],
    ) -> toml::Table {
        let mut out = disk.clone();
        let keys: std::collections::BTreeSet<&String> = t.keys().chain(base.keys()).collect();
        for k in keys {
            match (t.get(k), base.get(k), disk.get(k)) {
                (a, b, _) if a == b => {}
                // Before the folders' arm, which would otherwise take this list: its own order and its own limit.
                (a, b, d) if path == ["archives"] && k == "recent" => {
                    out.insert(
                        k.clone(),
                        toml::Value::Array(merge_archives_recent(a, b, d)),
                    );
                }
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
                    let nested: Vec<&str> = path.iter().copied().chain([k.as_str()]).collect();
                    out.insert(k.clone(), toml::Value::Table(table(a, b, d, &nested)));
                }
                (Some(toml::Value::Table(a)), None, Some(toml::Value::Table(d))) => {
                    let nested: Vec<&str> = path.iter().copied().chain([k.as_str()]).collect();
                    out.insert(
                        k.clone(),
                        toml::Value::Table(table(a, &toml::Table::new(), d, &nested)),
                    );
                }
                // The Problems hide table: per project, so a window that un-hid the last kind still merges (Note NW7).
                (a, b, d) if path.is_empty() && k == "problems_hidden" => {
                    fn tab<'a>(
                        v: Option<&'a toml::Value>,
                        none: &'a toml::Table,
                    ) -> &'a toml::Table {
                        v.and_then(toml::Value::as_table).unwrap_or(none)
                    }
                    let none = toml::Table::new();
                    let hidden = table(
                        tab(a, &none),
                        tab(b, &none),
                        tab(d, &none),
                        &["problems_hidden"],
                    );
                    out.insert(k.clone(), toml::Value::Table(hidden));
                }
                // A set: the file's entries, plus what this window added, minus what it removed (Note NW7).
                (a, b, d)
                    if (path.is_empty() && k == "group_collapsed")
                        || path == ["problems_hidden"] =>
                {
                    let items = |v: Option<&toml::Value>| {
                        v.and_then(toml::Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                    };
                    let (a, b, d) = (items(a), items(b), items(d));
                    let mut list: Vec<toml::Value> = d
                        .into_iter()
                        .filter(|x| a.contains(x) || !b.contains(x))
                        .collect();
                    for x in a.iter().filter(|x| !b.contains(x)) {
                        if !list.contains(x) {
                            list.push(x.clone());
                        }
                    }
                    if list.is_empty() {
                        out.remove(k);
                    } else {
                        out.insert(k.clone(), toml::Value::Array(list));
                    }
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
    let v = |s: &GuiSettings| toml::Table::try_from(s.representable()).ok();
    let mut merged: GuiSettings = table(&v(mine)?, &v(base)?, &v(disk)?, &[])
        .try_into()
        .ok()?;
    merged.archives.normalize_recent();
    merged.recent.truncate(RECENT_FOLDERS);
    if let Some(p) = promote {
        // An open's save puts the archive on the file's latest list; the windows' three-way rule is for other saves.
        merged.archives.recent = promoted_recent(&disk.archives.recent, p);
    }
    Some(merged)
}

/// `[layout]` after a live capture when a save has merged other windows' values in since the capture before it: the
/// parts `mine` changed from `base` (the earlier capture) win, every other part keeps `disk`'s (the merged settings).
pub fn merge_layout(
    base: &LayoutSettings,
    mine: &LayoutSettings,
    disk: &LayoutSettings,
) -> LayoutSettings {
    let wrap = |layout: &LayoutSettings| GuiSettings {
        layout: layout.clone(),
        ..GuiSettings::default()
    };
    merge(&wrap(base), &wrap(mine), &wrap(disk), None).map_or_else(|| mine.clone(), |m| m.layout)
}

/// `latest` (the file's archive list) with `p` first: each archive once, only paths the file can hold, five at most.
fn promoted_recent(latest: &[PathBuf], p: &Path) -> Vec<PathBuf> {
    let mut a = ArchivesSettings {
        recent: latest
            .iter()
            .filter(|r| r.to_str().is_some())
            .cloned()
            .collect(),
        ..ArchivesSettings::default()
    };
    a.dedupe_recent();
    a.push_recent(p.to_path_buf());
    a.recent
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
            .merge_and_publish(&p, &mut base, None, |s, disk| {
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

    /// Note IQ7: Create's candidate step runs on the retry's candidate too. Another window writes a still-pack rule
    /// Create refuses between the first read and its publish, which is refused; the retry's merge brings that rule in
    /// and the step stops the save. Catches a step run on the first candidate only, which publishes the retry.
    #[test]
    fn the_create_step_checks_the_retrys_candidate_too() {
        use crate::model::archives::{create_rules_over, CreateRuleEdits};
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("gui.toml");
        GuiSettings::default().save(&p).unwrap();
        let (loaded, _, hash) = GuiSettings::load_hashed(&p);
        let mut base = Some((loaded, hash));
        let mut theirs = GuiSettings::default();
        theirs.archives.exclude_except = vec!["a**b".into()];
        let edits = CreateRuleEdits {
            exclude: Some(vec!["*.psd".into()]),
            exclude_except: None,
        };
        let mut s = GuiSettings::default();
        let (mut first, mut checked) = (true, 0);
        let out = s
            .merge_finish_publish(
                &p,
                &mut base,
                None,
                |c| {
                    checked += 1;
                    create_rules_over(&mut c.archives, &edits)
                },
                |c, disk| {
                    if std::mem::take(&mut first) {
                        theirs.save(&p)?;
                        let refused = NotWritten {
                            path: p.clone(),
                            reason: NotWrittenReason::ChangedDuringExport,
                            disk_sha256: None,
                            staged_left: None,
                        };
                        return Ok((None, Outcome::NotWritten(refused)));
                    }
                    c.write_over(&p, disk)
                },
            )
            .unwrap();
        assert!(!first, "the stand-in refusal ran");
        assert_eq!(checked, 2);
        assert!(
            out.as_ref().is_err_and(|(e, _)| e.contains("\"a**b\"")),
            "{out:?}"
        );
        let file = GuiSettings::load(&p).0.archives;
        assert_eq!(file, theirs.archives, "the retry published");
        assert!(
            s.archives.exclude.is_empty(),
            "the window's settings took the edit"
        );
    }

    /// L205: what the refused first attempt left beside gui.toml is still told when the retry stops on a bad rule.
    #[test]
    fn a_rule_refused_on_the_retry_still_reports_what_the_first_attempt_left() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("gui.toml");
        GuiSettings::default().save(&p).unwrap();
        let (left, kept) = (
            d.path().join(".sdc-left.tmp"),
            d.path().join("gui.toml.bad"),
        );
        let mut s = GuiSettings::default();
        let mut base = None;
        let mut checks = 0;
        let out = s
            .merge_finish_publish(
                &p,
                &mut base,
                None,
                |_| {
                    checks += 1;
                    if checks > 1 {
                        Err("a bad rule")
                    } else {
                        Ok(())
                    }
                },
                |_, _| {
                    let refused = NotWritten {
                        path: p.clone(),
                        reason: NotWrittenReason::ChangedDuringExport,
                        disk_sha256: None,
                        staged_left: Some(left.clone()),
                    };
                    Ok((Some(kept.clone()), Outcome::NotWritten(refused)))
                },
            )
            .unwrap();
        let (why, saved) = out.expect_err("the retry's rule is refused");
        assert_eq!(why, "a bad rule");
        assert_eq!(
            saved,
            Saved {
                kept: Some(kept),
                staged_left: Some(left)
            }
        );
    }

    /// The broken file is already gone from gui.toml when the write of the new one fails: the error says where it is.
    #[test]
    fn a_write_that_fails_after_the_broken_file_is_moved_still_names_it() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("gui.toml");
        std::fs::write(&p, "not toml [").unwrap();
        let disk = read_disk(&p).unwrap();
        let err = GuiSettings::default()
            .write_over_by(&p, &disk, |_, _, _, _| {
                Err(std::io::Error::other("disk full"))
            })
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("disk full") && err.contains("gui.toml.bad"),
            "{err}"
        );
    }

    /// The same when the save is refused twice: the first attempt moved the broken file.
    #[test]
    fn a_second_refusal_still_names_the_moved_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("gui.toml");
        GuiSettings::default().save(&p).unwrap();
        let kept = d.path().join("gui.toml.bad");
        let mut base = None;
        let err = GuiSettings::default()
            .merge_and_publish(&p, &mut base, None, |_, _| {
                let refused = NotWritten {
                    path: p.clone(),
                    reason: NotWrittenReason::ChangedDuringExport,
                    disk_sha256: None,
                    staged_left: None,
                };
                Ok((Some(kept.clone()), Outcome::NotWritten(refused)))
            })
            .unwrap_err()
            .to_string();
        assert!(err.contains("gui.toml.bad"), "{err}");
    }

    /// Note IQ7: when the competing write is a rule Create takes, the retry succeeds and publishes this window's
    /// explicit edit over the merge. Catches a retry that revalidates but drops the edit (the file would hold `[]`).
    #[test]
    fn a_valid_competing_write_lets_the_retry_publish_the_edit() {
        use crate::model::archives::{create_rules_over, CreateRuleEdits};
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("gui.toml");
        GuiSettings::default().save(&p).unwrap();
        let (loaded, _, hash) = GuiSettings::load_hashed(&p);
        let mut base = Some((loaded, hash));
        let mut theirs = GuiSettings::default();
        theirs.archives.exclude = vec!["*.tga".into()];
        let edits = CreateRuleEdits {
            exclude: Some(vec!["*.psd".into()]),
            exclude_except: None,
        };
        let mut s = GuiSettings::default();
        let mut first = true;
        let out = s
            .merge_finish_publish(
                &p,
                &mut base,
                None,
                |c| create_rules_over(&mut c.archives, &edits),
                |c, disk| {
                    if std::mem::take(&mut first) {
                        theirs.save(&p)?;
                        let refused = NotWritten {
                            path: p.clone(),
                            reason: NotWrittenReason::ChangedDuringExport,
                            disk_sha256: None,
                            staged_left: None,
                        };
                        return Ok((None, Outcome::NotWritten(refused)));
                    }
                    c.write_over(&p, disk)
                },
            )
            .unwrap();
        assert!(!first, "the stand-in refusal ran");
        assert!(out.is_ok(), "{out:?}");
        assert_eq!(GuiSettings::load(&p).0.archives.exclude, ["*.psd"]);
        assert_eq!(s.archives.exclude, ["*.psd"]);
    }

    fn list(names: &[&str]) -> toml::Value {
        toml::Value::Array(names.iter().map(|n| toml::Value::from(*n)).collect())
    }

    fn names(v: Vec<toml::Value>) -> Vec<String> {
        v.iter().map(|x| x.as_str().unwrap().to_string()).collect()
    }

    fn with_recent(names: &[&str]) -> GuiSettings {
        let mut s = GuiSettings::default();
        s.archives.recent = names.iter().map(PathBuf::from).collect();
        s
    }

    fn merged(base: &[&str], mine: &[&str], disk: &[&str], promote: Option<&str>) -> Vec<String> {
        let promote = promote.map(PathBuf::from);
        let s = merge(
            &with_recent(base),
            &with_recent(mine),
            &with_recent(disk),
            promote.as_deref(),
        )
        .unwrap();
        s.archives
            .recent
            .iter()
            .map(|p| p.to_str().unwrap().to_string())
            .collect()
    }

    /// Note IN14: this window's new archives, the other window's new ones, then this window's remaining ones the file
    /// still holds; an absent list is empty; five at most. Catches a merge that keeps the file's list only, or
    /// appends the other window's entries last.
    #[test]
    fn archives_recent_merge_order() {
        let order = |m, b, d| names(merge_archives_recent(m, b, d));
        let (a, b, ab) = (list(&["a"]), list(&["b"]), list(&["a", "b"]));
        assert_eq!(order(Some(&a), None, None), ["a"], "base and disk absent");
        assert_eq!(order(Some(&b), None, Some(&a)), ["b", "a"], "base absent");
        assert_eq!(
            order(Some(&a), Some(&ab), None),
            Vec::<String>::new(),
            "disk absent"
        );
        assert_eq!(order(None, None, Some(&b)), ["b"], "mine absent");
        assert_eq!(
            order(Some(&ab), Some(&a), Some(&a)),
            ["b", "a"],
            "only new entries"
        );
        let base = list(&["1", "2", "3", "4", "5"]);
        let moved = list(&["3", "1", "2", "4", "5"]);
        assert_eq!(
            order(Some(&moved), Some(&base), Some(&base)),
            ["3", "1", "2", "4", "5"]
        );
        assert_eq!(
            merged(
                &["1", "2", "3", "4", "5"],
                &["b", "1", "2", "3", "4"],
                &["a", "1", "2", "3", "4"],
                None
            ),
            ["b", "a", "1", "2", "3"]
        );
        assert_eq!(
            merged(
                &["1", "2", "3", "4", "5"],
                &["1", "2", "3", "4", "5"],
                &["a", "1", "2", "3", "4"],
                None
            ),
            ["a", "1", "2", "3", "4"],
            "nothing of this window's changed"
        );
    }

    /// Note IN14: the archive a save is for goes first even when this window's order never changed, and when the
    /// file's list had dropped it.
    #[test]
    fn a_promoted_archive_leads_the_merged_list() {
        let (full, a) = (["1", "2", "3", "4", "5"], ["a", "1", "2", "3", "4"]);
        assert_eq!(
            merged(&full, &["5", "1", "2", "3", "4"], &a, Some("5")),
            ["5", "a", "1", "2", "3"],
            "reopened after the file dropped it"
        );
        assert_eq!(
            merged(&full, &full, &a, Some("1")),
            ["1", "a", "2", "3", "4"],
            "already first in this window"
        );
        assert_eq!(
            merged(&full, &["b", "1", "2", "3", "4"], &a, Some("b")),
            ["b", "a", "1", "2", "3"]
        );
    }

    /// T16-R2-03: the file's list is cut after the merge chooses, not before it reads it.
    #[test]
    fn the_merge_reads_the_whole_file_list_before_it_cuts() {
        assert_eq!(
            merged(
                &["1", "2", "3", "4", "5"],
                &["x", "1", "2", "3", "4"],
                &["1", "2", "3", "4", "5", "a"],
                None
            ),
            ["x", "a", "1", "2", "3"]
        );
    }

    fn file_recent(p: &Path) -> Vec<PathBuf> {
        toml::from_str::<GuiSettings>(&std::fs::read_to_string(p).unwrap())
            .unwrap()
            .archives
            .recent
    }

    /// T16-R2-02: an open's archive goes onto the file's own list even when the file is as this window last saw it.
    /// Catches a save that publishes the window's list when the hash is unchanged.
    #[test]
    fn an_open_after_a_failed_save_leads_the_files_own_list() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("gui.toml");
        let mut s = with_recent(&["a"]);
        s.save(&p).unwrap();
        let (loaded, _, hash) = GuiSettings::load_hashed(&p);
        let mut base = Some((loaded, hash));
        s.archives.push_recent(PathBuf::from("x"));
        let failed = s.merge_and_publish(&p, &mut base, Some(Path::new("x")), |_, _| {
            Err(std::io::Error::other("write refused"))
        });
        assert!(failed.is_err());
        assert_eq!(file_recent(&p), [PathBuf::from("a")], "premise");
        s.archives.push_recent(PathBuf::from("y"));
        s.save_merged_promoting(&p, &mut base, Some(Path::new("y")))
            .unwrap();
        assert_eq!(file_recent(&p), [PathBuf::from("y"), PathBuf::from("a")]);
    }

    /// T16-R2-01: a save with a path the file cannot hold never falls back to the window's whole copy.
    #[test]
    fn a_non_unicode_hdri_path_is_left_out_not_fatal() {
        use std::os::windows::ffi::OsStringExt;
        let wide = [0x61u16, 0xD800, 0x62];
        let bad = PathBuf::from(std::ffi::OsString::from_wide(&wide));
        assert!(bad.to_str().is_none(), "premise");
        let mut s = GuiSettings::default();
        s.layout.hdri_file = Some(bad);
        let kept = s.publishable();
        assert_eq!(kept.layout.hdri_file, None);
        assert!(toml::to_string_pretty(&kept).is_ok());
    }

    /// Note IN14: the project folders' `recent` keeps its own rule and its ten.
    #[test]
    fn the_folders_recent_arm_is_not_the_archives_arm() {
        let ten: Vec<PathBuf> = (1..=10).map(|i| PathBuf::from(format!("f{i}"))).collect();
        let mut mine = GuiSettings {
            recent: ten.clone(),
            ..GuiSettings::default()
        };
        let base = mine.clone();
        mine.push_recent(PathBuf::from("f11"));
        let mut disk = base.clone();
        disk.archives.recent = vec![PathBuf::from("x")];
        let s = merge(&base, &mine, &disk, None).unwrap();
        assert_eq!(s.recent.len(), 10);
        assert_eq!(s.recent[0], PathBuf::from("f11"));
        assert_eq!(s.archives.recent, [PathBuf::from("x")]);
    }

    fn slots(pairs: &[(&str, u8)]) -> GuiSettings {
        GuiSettings {
            match_slots: pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            ..GuiSettings::default()
        }
    }

    fn set(items: &[&str]) -> std::collections::BTreeSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn hidden(key: &str, kinds: &[&str]) -> GuiSettings {
        let mut s = GuiSettings::default();
        s.problems_hidden.insert(key.into(), set(kinds));
        s
    }

    fn collapsed(groups: &[&str]) -> GuiSettings {
        GuiSettings {
            group_collapsed: set(groups),
            ..GuiSettings::default()
        }
    }

    /// Note NW7: a table this window never had (absent in `base`) still holds the other window's entries on disk.
    /// Catches a merge that takes this window's whole table, which drops P, "b" and the group "b".
    #[test]
    fn a_table_new_to_this_window_keeps_the_files_entries() {
        let base = GuiSettings::default();
        let m = merge(&base, &slots(&[("Q", 2)]), &slots(&[("P", 1)]), None).unwrap();
        assert_eq!(m.match_slots, slots(&[("P", 1), ("Q", 2)]).match_slots);

        let m = merge(&base, &hidden("a", &["x"]), &hidden("b", &["y"]), None).unwrap();
        assert_eq!(m.problems_hidden["a"], set(&["x"]));
        assert_eq!(m.problems_hidden["b"], set(&["y"]));

        let m = merge(
            &base,
            &collapsed(&["a", "z"]),
            &collapsed(&["b", "z"]),
            None,
        )
        .unwrap();
        assert_eq!(m.group_collapsed, set(&["a", "b", "z"]));

        let m = merge(
            &base,
            &hidden("a", &["x", "z"]),
            &hidden("a", &["y", "z"]),
            None,
        )
        .unwrap();
        assert_eq!(m.problems_hidden["a"], set(&["x", "y", "z"]));
    }

    /// Note NW7 (C1): a saved un-collapse stays when a window that still held the group saves, and the other
    /// window's entries survive, in both save orders. Catches a merge that restores the removed entry from the stale
    /// window, or drops the other window's entry along with it.
    #[test]
    fn a_removed_set_entry_stays_removed_and_unrelated_entries_stay() {
        let base = collapsed(&["A"]);
        let (removed, added) = (collapsed(&[]), collapsed(&["A", "B"]));
        // The window that removed A saves second: the file already holds B from the other.
        let m = merge(&base, &removed, &collapsed(&["A", "B"]), None).unwrap();
        assert_eq!(m.group_collapsed, set(&["B"]));
        // The window that added B saves second: the file already lost A.
        let m = merge(&base, &added, &collapsed(&[]), None).unwrap();
        assert_eq!(m.group_collapsed, set(&["B"]));

        let base = hidden("p", &["A"]);
        let (removed, added) = (hidden("p", &[]), hidden("p", &["A", "B"]));
        let m = merge(&base, &removed, &hidden("p", &["A", "B"]), None).unwrap();
        assert_eq!(m.problems_hidden.get("p"), Some(&set(&["B"])));
        let m = merge(&base, &added, &hidden("p", &[]), None).unwrap();
        assert_eq!(m.problems_hidden["p"], set(&["B"]));
        // The last kind un-hidden in this window (the table gone) with the file holding another project's.
        let mut theirs = hidden("p", &["A"]);
        theirs.problems_hidden.insert("q".into(), set(&["y"]));
        let m = merge(&base, &GuiSettings::default(), &theirs, None).unwrap();
        assert!(!m.problems_hidden.contains_key("p") || m.problems_hidden["p"].is_empty());
        assert_eq!(m.problems_hidden["q"], set(&["y"]));
    }

    /// Note NW7: both windows add the same key to a table neither started with: this window's value wins, every
    /// other key of both stays. Catches a merge that lets the file's value win for the shared key.
    #[test]
    fn the_same_key_in_a_new_table_takes_this_windows_value() {
        let mine = slots(&[("P", 2), ("Q", 3)]);
        let disk = slots(&[("P", 1), ("R", 4)]);
        let m = merge(&GuiSettings::default(), &mine, &disk, None).unwrap();
        assert_eq!(
            m.match_slots,
            slots(&[("P", 2), ("Q", 3), ("R", 4)]).match_slots
        );
    }

    /// Note NW7: a table all three hold still merges per key (guard; a rewrite that always takes `mine` fails it).
    #[test]
    fn a_table_in_all_three_still_merges_per_key() {
        let m = merge(
            &slots(&[("P", 1)]),
            &slots(&[("P", 1), ("Q", 2)]),
            &slots(&[("P", 1), ("R", 3)]),
            None,
        )
        .unwrap();
        assert_eq!(
            m.match_slots,
            slots(&[("P", 1), ("Q", 2), ("R", 3)]).match_slots
        );
    }

    /// Note NW7 (I1): an over-long Recent in the file is cut on a save that never touched it. Catches the equality
    /// guard keeping the file's list whole.
    #[test]
    fn an_oversized_recent_in_the_file_is_capped_on_any_save() {
        let eleven: Vec<PathBuf> = (1..=11).map(|i| PathBuf::from(format!("f{i}"))).collect();
        let disk = GuiSettings {
            recent: eleven,
            ..GuiSettings::default()
        };
        let mine = GuiSettings {
            live_encode: true,
            ..disk.clone()
        };
        let s = merge(&disk, &mine, &disk, None).unwrap();
        assert!(s.live_encode);
        assert_eq!(s.recent.len(), RECENT_FOLDERS);
        assert_eq!(s.recent[0], PathBuf::from("f1"));
    }

    /// Note NW7: the other window's newest folder is the one the cap cuts. Catches a merge that leaves 11.
    #[test]
    fn recent_folders_stay_within_ten_after_a_merge() {
        let ten: Vec<PathBuf> = (1..=10).map(|i| PathBuf::from(format!("f{i}"))).collect();
        let base = GuiSettings {
            recent: ten,
            ..GuiSettings::default()
        };
        let (mut mine, mut disk) = (base.clone(), base.clone());
        mine.push_recent(PathBuf::from("X"));
        disk.push_recent(PathBuf::from("Y"));
        let s = merge(&base, &mine, &disk, None).unwrap();
        assert_eq!(s.recent.len(), RECENT_FOLDERS);
        assert_eq!(s.recent[0], PathBuf::from("X"));
        assert!(!s.recent.contains(&PathBuf::from("Y")));
    }
}
