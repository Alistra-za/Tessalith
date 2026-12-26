//! Where the commands that change a NIF write it: never over an input, never through a link, and a file that is there
//! already stays unless it may be replaced (Notes KB5, KB6).
use super::files::{linked_below, record_of, resolved, Input};
use super::rows::{SetState, Usage};
use super::sources::Sources;
use crate::ui::header::display_path;
use engine::publish::{link_at, observe, path_key, publish, Claim, Observation, Outcome};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct WriteTo {
    /// The output folder.
    pub out: PathBuf,
    pub dry_run: bool,
    /// Replace files that are at the output already.
    pub overwrite: bool,
    /// Write a file although the change adds an error.
    pub allow_errors: bool,
}

pub(super) fn usage<T>(text: String) -> Result<T, Usage> {
    Err(Usage {
        text,
        ..Usage::default()
    })
}

/// `-o` with its links resolved. Refused: a file, an input folder, and a folder below one, which the next run would
/// take for input.
pub(super) fn real_output(given: &Path, inputs: &[PathBuf]) -> Result<PathBuf, Usage> {
    let shown = given.display();
    if given.as_os_str().is_empty() {
        return usage("name the output folder".into());
    }
    let out = resolved(given).map_err(|e| Usage {
        text: format!("{shown}: {e}"),
        ..Usage::default()
    })?;
    if std::fs::metadata(&out).is_ok_and(|m| !m.is_dir()) {
        return usage(format!("{shown}: the output is a file, not a folder"));
    }
    let key = path_key(&out);
    for input in inputs.iter().filter(|i| i.is_dir()) {
        // An input that can't be resolved can't be read either: `collect` names it.
        let Ok(real) = std::fs::canonicalize(input) else {
            continue;
        };
        let input_key = path_key(&real);
        let below = format!("{}/", input_key.trim_end_matches('/'));
        if key == input_key || key.starts_with(&below) {
            return usage(format!(
                "{shown}: the output is in the input folder {}; choose a folder outside it",
                input.display()
            ));
        }
    }
    Ok(out)
}

/// Refuses two of `files` for one output, and an output that is one of `inputs` or in a mod of the load order that one
/// was found in. Names that differ in case only are one name.
pub(super) fn no_clash(
    given: &Path,
    out: &Path,
    files: &[Input],
    inputs: &[Input],
    sources: &Sources,
) -> Result<(), Usage> {
    let looked_up = inputs.iter().any(|f| f.found);
    if let Some(root) = looked_up.then(|| sources.holds(out)).flatten() {
        return usage(format!(
            "{}: the output is in {}, a part of the load order; choose a folder outside it",
            given.display(),
            root.display()
        ));
    }
    // An input that is a link counts at its own place too.
    let own = |f: &Input| {
        let full = std::path::absolute(&f.path).ok()?;
        Some(resolved(full.parent()?).ok()?.join(full.file_name()?))
    };
    let real = |f: &Input| std::fs::canonicalize(&f.path).ok();
    // No output can lie in an archive.
    let loose = inputs.iter().filter(|f| f.packed.is_none());
    let places = loose.flat_map(|f| [own(f), real(f)]).flatten();
    let inputs: HashSet<String> = places.map(|p| path_key(&p)).collect();
    let mut taken: HashMap<String, &Input> = HashMap::new();
    for f in files {
        let key = path_key(&out.join(&f.rel));
        let to = given.join(&f.rel);
        if inputs.contains(&key) {
            return usage(format!(
                "{}: the output is an input file; choose another output folder",
                to.display()
            ));
        }
        if let Some(first) = taken.insert(key, f) {
            return usage(format!(
                "{} and {} would both be written to {}",
                first.path.display(),
                f.path.display(),
                to.display()
            ));
        }
    }
    Ok(())
}

pub(super) enum Looked {
    Kept(String),
    Free(Observation),
}

/// A resolved path has Windows' `\\?\` prefix, which nobody typed.
fn shown(p: &Path) -> String {
    display_path(&p.display().to_string()).into_owned()
}

/// What is at the output, and whether it stays.
pub(super) fn kept(out: &Path, dest: &Path, overwrite: bool) -> Result<Looked, String> {
    if let Some(link) = linked_below(out, dest) {
        let why = format!("{} is a link; nothing is written through it", shown(&link));
        return Ok(Looked::Kept(why));
    }
    if let Some(record) = record_of(dest) {
        let why = format!(
            "Tessalith exported this NIF from an edit ({}); change it in the GUI",
            shown(&record)
        );
        return Ok(Looked::Kept(why));
    }
    if link_at(dest).is_ok_and(|l| l) {
        return Ok(Looked::Kept(
            "a link is there, which is never replaced".into(),
        ));
    }
    if dest.is_dir() {
        return Err(format!("{} is a folder", shown(dest)));
    }
    Ok(match observe(dest) {
        Observation::Absent => Looked::Free(Observation::Absent),
        Observation::Unreadable(e) => Looked::Kept(format!("what is there can't be read ({e})")),
        seen if overwrite => Looked::Free(seen),
        _ => Looked::Kept("a file is there already; --overwrite replaces it".into()),
    })
}

/// Writes `bytes` to `dest`, or says why not. `kept` is what was there before the edit.
pub(super) fn write(
    to: &WriteTo,
    dest: &Path,
    kept: Looked,
    bytes: &[u8],
    adds_error: bool,
) -> Result<SetState, String> {
    if adds_error && !to.allow_errors {
        let why = "the change adds an error the file didn't have";
        return Ok(SetState::Refused(why.into()));
    }
    let first = match kept {
        Looked::Kept(why) => return Ok(SetState::Kept(why)),
        Looked::Free(first) => first,
    };
    if to.dry_run {
        return Ok(SetState::WouldWrite);
    }
    let claim = Claim {
        any: to.overwrite,
        no_clobber: !to.overwrite,
        ..Claim::default()
    };
    match publish(dest, bytes, &claim, Some(first)) {
        Ok(Outcome::Done { .. }) => Ok(SetState::Written),
        Ok(Outcome::NotWritten(n)) => Ok(SetState::Kept(n.reason.to_string())),
        Err(e) => Err(e.to_string()),
    }
}
