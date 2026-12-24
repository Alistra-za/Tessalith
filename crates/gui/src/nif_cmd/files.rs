//! Which files a NIF command works on.
use super::rows::{Row, Usage};
use crate::model::meshes::edit_doc::doc_path;
use engine::publish::{is_reparse_point, link_at};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    pub path: PathBuf,
    /// Its path below the folder that was given; the file name for a file that was named itself.
    pub rel: PathBuf,
}

fn is_nif(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif"))
}

/// The `.nif` files of `inputs` in the order given, a folder's own files before those of the folders below it, each by
/// name; and a [`Row::Failed`] for each folder that couldn't be read. Links to folders are not followed below an input.
pub fn collect(inputs: &[PathBuf], recursive: bool) -> Result<(Vec<Input>, Vec<Row>), Usage> {
    let usage = |text: String| {
        Err(Usage {
            text,
            ..Usage::default()
        })
    };
    if inputs.is_empty() {
        return usage("name a .nif file or a folder".into());
    }
    let (mut files, mut failed) = (vec![], vec![]);
    for input in inputs {
        let shown = input.display();
        match std::fs::metadata(input) {
            Err(e) => return usage(format!("{shown}: {e}")),
            Ok(m) if m.is_dir() => below(input, Path::new(""), recursive, &mut files, &mut failed),
            Ok(_) if !is_nif(input) => return usage(format!("{shown}: not a .nif file")),
            Ok(_) => files.push(Input {
                path: input.clone(),
                rel: input.file_name().map(PathBuf::from).unwrap_or_default(),
            }),
        }
    }
    if files.is_empty() && failed.is_empty() {
        let hint = match recursive {
            true => "",
            false => "; --recursive looks in the folders below too",
        };
        return usage(format!("no .nif file found{hint}"));
    }
    Ok((files, failed))
}

fn below(dir: &Path, rel: &Path, recursive: bool, files: &mut Vec<Input>, failed: &mut Vec<Row>) {
    let entries = std::fs::read_dir(dir).and_then(|d| {
        d.map(|e| e.and_then(|e| Ok((e.file_name(), e.metadata()?))))
            .collect::<Result<Vec<_>, _>>()
    });
    let mut entries = match entries {
        Ok(v) => v,
        Err(e) => {
            return failed.push(Row::Failed {
                path: dir.display().to_string(),
                why: e.to_string(),
            })
        }
    };
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut dirs = vec![];
    // `DirEntry::metadata` doesn't follow a link, so `is_dir` is false for a link to a folder.
    for (name, m) in entries {
        let path = dir.join(&name);
        if m.is_dir() {
            if recursive && !is_reparse_point(&m) {
                dirs.push(name);
            }
        } else if is_nif(&path) && !path.is_dir() {
            let rel = rel.join(&name);
            files.push(Input { path, rel });
        }
    }
    for name in dirs {
        below(&dir.join(&name), &rel.join(&name), recursive, files, failed);
    }
}

/// `p` as an absolute path with the links of its existing part resolved; the rest needn't exist. A link that leads
/// nowhere is an error: nobody can tell what would be written there.
pub(super) fn resolved(p: &Path) -> std::io::Result<PathBuf> {
    let full = std::path::absolute(p)?;
    for a in full.ancestors() {
        if let Ok(real) = std::fs::canonicalize(a) {
            let rest = full.strip_prefix(a).expect("an ancestor is a prefix");
            // `join` with an empty path would add a separator.
            return Ok(match rest.as_os_str().is_empty() {
                true => real,
                false => real.join(rest),
            });
        }
        if link_at(a).is_ok_and(|l| l) {
            let text = format!("the link {} leads nowhere", a.display());
            return Err(std::io::Error::other(text));
        }
    }
    Ok(full)
}

/// The first folder between `out` and `dest` that is a link. `out` itself is resolved already.
pub(super) fn linked_below(out: &Path, dest: &Path) -> Option<PathBuf> {
    let folders = dest.ancestors().skip(1).take_while(|a| *a != out);
    let linked = folders.filter(|a| link_at(a).is_ok_and(|l| l));
    linked.last().map(Path::to_path_buf)
}

/// The record of a NIF edit that Tessalith exported to `dest`, in any folder above it. `dest` is resolved: a record
/// lies in the real export folder.
pub(super) fn record_of(dest: &Path) -> Option<PathBuf> {
    dest.ancestors().skip(1).find_map(|root| {
        let below = dest.strip_prefix(root).ok()?.to_str()?;
        let record = doc_path(root, below).ok()?;
        record.is_file().then_some(record)
    })
}
