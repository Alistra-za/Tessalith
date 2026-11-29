//! The `Not written` section (spec C7): the files a run kept because they are not Tessalith's, on stderr.
use crate::args::OnExistingArg;
use engine::publish::{NotWritten, NotWrittenReason};
use std::path::Path;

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
