//! The `Not written` section (spec C7): the files a run kept because they are not Tessalith's, on stderr.
use crate::args::OnExistingArg;
use engine::publish::{path_key, NotWritten, NotWrittenReason};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// `Not written (N):`, one `  <path>: <reason>` line per file sorted by path, then `hint`. Nothing for an empty list.
pub fn print(list: &[NotWritten], hint: &str) {
    if list.is_empty() {
        return;
    }
    let mut sorted: Vec<&NotWritten> = list.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    err!("Not written ({}):", sorted.len());
    for nw in sorted {
        // `NotWritten`'s own text: the path, the reason's Display text, and a staged file left in place.
        err!("  {nw}");
    }
    err!("{hint}");
}

/// The last line of the section for `uv`, `dilate` and `cubemap-marker`, whose one flag replaces what they kept.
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

/// Which input holds each output path of a `dilate` or `uv` run, under the engine's `publish::path_key` (absolute,
/// `/` for `\`, case folded conservatively: it may join names a disk keeps apart; FS-C28 amended): two inputs must not
/// write one file on a case-insensitive disk, and a refusal protects every case or separator alias of its destination
/// for the rest of the run (FS-C25). These claims only block: where the fold over-matches, a distinct file is left
/// unwritten and listed, never lost.
#[derive(Default)]
pub struct Claims {
    /// Key → the input that wrote it and the path it wrote.
    written: HashMap<String, (PathBuf, PathBuf)>,
    kept: HashMap<String, (PathBuf, NotWritten)>,
}

impl Claims {
    /// The input that wrote `dest` or an alias of it, and the path it wrote.
    pub fn written_by(&self, dest: &Path) -> Option<&(PathBuf, PathBuf)> {
        self.written.get(&path_key(dest))
    }

    /// The input whose refusal covers `dest` or an alias of it, and that refusal.
    pub fn kept_by(&self, dest: &Path) -> Option<&(PathBuf, NotWritten)> {
        self.kept.get(&path_key(dest))
    }

    pub fn wrote(&mut self, dest: &Path, src: &Path) {
        self.written
            .insert(path_key(dest), (src.to_path_buf(), dest.to_path_buf()));
    }

    pub fn kept(&mut self, dest: &Path, src: &Path, nw: &NotWritten) {
        self.kept
            .entry(path_key(dest))
            .or_insert_with(|| (src.to_path_buf(), nw.clone()));
    }

    /// Whether input `src` must not write `dest` because an earlier input holds it. An alias of a refused path gets
    /// that refusal's row (FS-C25). An alias of a written path is skipped, and a file at its own exact path that is not
    /// the one written (a case-sensitive folder) is listed as kept.
    pub fn skip(&self, src: &Path, dest: &Path, kept: &mut Vec<NotWritten>) -> bool {
        if let Some((first, nw)) = self.kept_by(dest) {
            err!(
                "{}: the output {} is also {}'s, whose refusal covers it",
                src.display(),
                dest.display(),
                first.display()
            );
            kept.push(NotWritten {
                path: dest.to_path_buf(),
                staged_left: None,
                ..nw.clone()
            });
            return true;
        }
        let Some((first, wrote)) = self.written_by(dest) else {
            return false;
        };
        err!(
            "{}: the output {} is also {}'s, kept for that one",
            src.display(),
            dest.display(),
            first.display()
        );
        let own = match std::fs::symlink_metadata(dest) {
            Ok(_) => !engine::publish::same_file(dest, wrote).unwrap_or(false),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        };
        if own {
            kept.push(existing(dest));
        }
        true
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
