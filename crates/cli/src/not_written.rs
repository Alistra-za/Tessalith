//! The `Not written` section (spec C7): the files a run kept because they are not Tessalith's, on stderr.
use crate::args::OnExistingArg;
use engine::publish::{entry_identity, path_key, EntryId, NotWritten, NotWrittenReason};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The whole section, on stderr.
pub fn print(list: &[NotWritten], hint: &str) {
    err_raw!("{}", section(list, hint, usize::MAX).0);
}

/// `Not written (N):`, one `  <path>: <reason>` line per file sorted by path, then `hint`. Empty for an empty list. Past
/// `max` files the rest is `  and <n> more`. With it, the paths it names.
pub fn section<'a>(list: &'a [NotWritten], hint: &str, max: usize) -> (String, Vec<&'a Path>) {
    if list.is_empty() {
        return (String::new(), vec![]);
    }
    let mut shown: Vec<&NotWritten> = list.iter().collect();
    shown.sort_by(|a, b| a.path.cmp(&b.path));
    shown.truncate(max);
    let mut t = format!("Not written ({}):\n", list.len());
    for nw in &shown {
        // `NotWritten`'s own text: the path, the reason's Display text, and a staged file left in place.
        let _ = writeln!(t, "  {nw}");
    }
    if list.len() > max {
        let _ = writeln!(t, "  and {} more", list.len() - max);
    }
    let _ = writeln!(t, "{hint}");
    (t, shown.iter().map(|nw| &*nw.path).collect())
}

/// The last line of the section for `uv`, `dilate`, `png` and `cubemap-marker`, whose one flag replaces what they kept.
pub const OVERWRITE_HINT: &str = "run again with --overwrite";

/// A file a command left alone because it was already there and the command was not told to replace it (its early
/// check, before any work). Nothing shows the file is Tessalith's, so it is `Unrecorded`.
pub fn existing(path: &Path) -> NotWritten {
    NotWritten {
        path: path.to_path_buf(),
        reason: NotWrittenReason::Unrecorded,
        disk_sha256: None,
        staged_left: None,
    }
}

/// Which input holds each output path of a `dilate`, `uv` or `png` run, under the engine's `publish::path_key` (absolute,
/// `/` for `\`, case folded conservatively: it may join names a disk keeps apart; FS-C28 amended): two inputs must not
/// write one file on a case-insensitive disk, and a refusal protects every case or separator alias of its destination
/// for the rest of the run (FS-C25). Each path is held under its text and under the file it resolves to, since a
/// junction or a short name (`LONGAR~1`) gives one file two paths (Note RK6). These claims only block: where the fold
/// over-matches, a distinct file is left unwritten and listed, never lost.
#[derive(Default)]
pub struct Claims {
    /// Key → the input that wrote it and the identity of the file it wrote (FS-C34), when it could be read.
    written: HashMap<String, (PathBuf, Option<EntryId>)>,
    kept: HashMap<String, (PathBuf, NotWritten)>,
}

/// Whether two output paths are one to the claims.
pub fn same_output(a: &Path, b: &Path) -> bool {
    let a: Vec<String> = keys(a).collect();
    keys(b).any(|key| a.contains(&key))
}

/// The keys of an output path: its text, and with the links and short names on the way resolved, as far as its folders
/// are there (one can go while the run writes). A link at `dest` itself is not followed, because a write there never
/// reaches its target.
pub(crate) fn keys(dest: &Path) -> impl Iterator<Item = String> {
    let there = std::fs::symlink_metadata(dest).is_ok_and(|m| !m.file_type().is_symlink());
    let resolved = if there {
        std::fs::canonicalize(dest).ok()
    } else {
        std::path::absolute(dest).ok().and_then(|full| {
            full.ancestors().skip(1).find_map(|d| {
                let real = std::fs::canonicalize(d).ok()?;
                Some(real.join(full.strip_prefix(d).ok()?))
            })
        })
    };
    [Some(path_key(dest)), resolved.map(|p| path_key(&p))]
        .into_iter()
        .flatten()
}

impl Claims {
    /// The input that wrote `dest` or an alias of it, and the identity of the file it wrote.
    pub fn written_by(&self, dest: &Path) -> Option<&(PathBuf, Option<EntryId>)> {
        keys(dest).find_map(|k| self.written.get(&k))
    }

    /// The input whose refusal covers `dest` or an alias of it, and that refusal.
    pub fn kept_by(&self, dest: &Path) -> Option<&(PathBuf, NotWritten)> {
        keys(dest).find_map(|k| self.kept.get(&k))
    }

    /// `src` just wrote `dest`. FS-C34: the claim keeps the identity of the file there now, read without following a
    /// link; one that cannot be read claims no file, so every later file at an alias is listed.
    pub fn wrote(&mut self, dest: &Path, src: &Path) {
        // shortcut: the identity is read right after the write returns, not from the write's own handle; a file put
        // there in between is taken for the one written (upgrade if a writer here returns its handle).
        // shortcut: FS-C37 R8 - the claim keeps a file id, not an open handle; if the file is deleted and the volume
        // gives its id to a new file at an alias, that file passes as the one written (spec 3.7 R8; FS-T1 best effort).
        let id = entry_identity(dest).ok();
        for k in keys(dest) {
            self.written.insert(k, (src.to_path_buf(), id));
        }
    }

    pub fn kept(&mut self, dest: &Path, src: &Path, nw: &NotWritten) {
        for k in keys(dest) {
            self.kept
                .entry(k)
                .or_insert_with(|| (src.to_path_buf(), nw.clone()));
        }
    }

    /// Whether input `src` must not write `dest` because an earlier input holds it. An alias of a refused path gets
    /// that refusal's row (FS-C25). An alias of a written path is skipped, and a file at `dest` that is not the one
    /// written (another name on a case-sensitive folder, a file put in its place, a link to it; FS-C34) is listed as
    /// kept.
    pub fn skip(&self, src: &Path, dest: &Path, kept: &mut Vec<NotWritten>) -> bool {
        let Some((message, row)) = self.conflict(src, dest) else {
            return false;
        };
        err!("{message}");
        kept.extend(row);
        true
    }

    /// Leave printing to the caller so concurrent edits can report in input order.
    pub fn conflict(&self, src: &Path, dest: &Path) -> Option<(String, Option<NotWritten>)> {
        if let Some((first, nw)) = self.kept_by(dest) {
            let message = format!(
                "{}: the output {} is also {}'s, whose refusal covers it",
                src.display(),
                dest.display(),
                first.display()
            );
            let row = NotWritten {
                path: dest.to_path_buf(),
                staged_left: None,
                ..nw.clone()
            };
            return Some((message, Some(row)));
        }
        let (first, wrote) = self.written_by(dest)?;
        let message = format!(
            "{}: the output {} is also {}'s, kept for that one",
            src.display(),
            dest.display(),
            first.display()
        );
        // FS-C34: the entry's own identity, never the file a link there points at.
        let own = match entry_identity(dest) {
            Ok(now) => *wrote != Some(now),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        };
        Some((message, own.then(|| existing(dest))))
    }
}

/// How to replace the listed files, by the mode the run had (spec C7). The advice is never a usage error in its mode.
pub fn convert_hint(mode: OnExistingArg) -> &'static str {
    match mode {
        OnExistingArg::IfChanged => "run again with --overwrite-foreign",
        OnExistingArg::Skip => "run again with --on-existing if-changed --overwrite-foreign",
        OnExistingArg::Overwrite => {
            "run again; --on-existing overwrite replaces a file that exists when the run starts"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_short_section_stops_at_twenty() {
        let list: Vec<NotWritten> = (0..23)
            .rev()
            .map(|i| existing(Path::new(&format!("{i:02}.dds"))))
            .collect();
        let short = section(&list, "the hint", 20).0;
        let lines: Vec<&str> = short.lines().collect();
        assert_eq!(lines.len(), 23, "{short}");
        assert_eq!(lines[0], "Not written (23):");
        assert!(lines[1].starts_with("  00.dds: exists"), "{short}");
        assert!(lines[20].starts_with("  19.dds: exists"), "{short}");
        assert_eq!(&lines[21..], ["  and 3 more", "the hint"]);
        let whole = section(&list, "the hint", usize::MAX).0;
        assert_eq!(whole.lines().count(), 25, "{whole}");
        assert!(!whole.contains("more"), "{whole}");
        assert_eq!(section(&[], "the hint", 20).0, "");
    }

    /// `way` is a junction to `real`, so each file has two paths. Catches claims by the path's text, for an output
    /// written and one refused, there or gone since. A link at the output itself claims only its own name.
    #[test]
    fn a_claim_covers_every_route_to_its_file() {
        let d = tempfile::tempdir().unwrap();
        let (real, way) = (d.path().join("real"), d.path().join("way"));
        std::fs::create_dir_all(&real).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&way)
            .arg(&real)
            .output();
        assert!(
            made.as_ref().is_ok_and(|o| o.status.success()),
            "mklink /J failed: {made:?}"
        );
        let src = Path::new("a.dds");
        std::fs::write(real.join("rock.png"), b"x").unwrap();
        let mut c = Claims::default();
        c.wrote(&real.join("rock.png"), src);
        assert!(c.written_by(&way.join("rock.png")).is_some());
        assert!(c.written_by(&way.join("other.png")).is_none());
        for name in ["rock.png", "gone.png"] {
            let mut c = Claims::default();
            c.kept(&way.join(name), src, &existing(&way.join(name)));
            assert!(c.kept_by(&real.join(name)).is_some(), "{name}");
            assert!(c.kept_by(&real.join("other.png")).is_none(), "{name}");
        }
        let mut c = Claims::default();
        c.kept(&way, src, &existing(&way));
        assert!(
            c.kept_by(&real).is_none(),
            "the link's target is not claimed"
        );
    }

    /// Review I5: the advice must not be a usage error in the mode it is given for. Catches one hint for all modes
    /// (`--overwrite-foreign` under `skip` or `overwrite` exits 2).
    #[test]
    fn the_hint_matches_the_mode() {
        let skip = convert_hint(OnExistingArg::Skip);
        assert!(
            skip.contains("--on-existing if-changed --overwrite-foreign"),
            "{skip}"
        );
        let overwrite = convert_hint(OnExistingArg::Overwrite);
        assert!(
            !overwrite.contains("--overwrite-foreign") && !overwrite.is_empty(),
            "{overwrite}"
        );
        let if_changed = convert_hint(OnExistingArg::IfChanged);
        assert!(if_changed.contains("--overwrite-foreign"), "{if_changed}");
        assert!(!if_changed.contains("--on-existing"), "{if_changed}");
    }
}
