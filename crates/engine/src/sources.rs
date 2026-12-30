//! Note PX53: no run writes to a DDS file it found as a source, whichever way the folder of the output leads there.
use crate::publish::{observe, path_key, Observation};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The DDS files discovery found, by where they are on the disk. Every output is a `.dds`, so no other source can be one.
#[derive(Debug, Default)]
pub struct Sources {
    files: HashMap<String, Source>,
    /// A manual export has no in-place exemption, even with permission to replace foreign files.
    pub(crate) manual: bool,
    /// Each output folder as it resolves; `None` for one that isn't there. Asked once per run.
    folders: Mutex<HashMap<PathBuf, Option<PathBuf>>>,
}

#[derive(Debug)]
struct Source {
    path: PathBuf,
    encoded: bool,
}

/// `None`: there is no such folder. One that can't be resolved for another reason (some RAM disks answer no such question)
/// counts as spelled.
fn real(folder: &Path) -> Option<PathBuf> {
    match std::fs::canonicalize(folder) {
        Ok(real) => Some(real),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(crate::dds::absolute_or_same(folder)),
    }
}

impl Sources {
    /// Of the DDS sources, each with whether the run encodes it.
    pub fn new<'a>(sources: impl IntoIterator<Item = (&'a Path, bool)>) -> Self {
        let (mut files, mut folders) = (HashMap::<_, Source>::new(), HashMap::new());
        for (path, encoded) in sources {
            let mut add = |at: PathBuf| {
                let new = || Source {
                    path: path.to_path_buf(),
                    encoded,
                };
                let source = files.entry(path_key(&at)).or_insert_with(new);
                source.encoded |= encoded;
            };
            let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
                continue;
            };
            let folder = folders.entry(folder).or_insert_with(|| real(folder));
            add(folder
                .as_deref()
                .map_or_else(|| path.into(), |f| f.join(name)));
            if path.is_symlink() {
                std::fs::canonicalize(path).into_iter().for_each(add);
            }
        }
        Sources {
            files,
            ..Self::default()
        }
    }

    /// Before a run: a folder can have changed since the plan.
    pub fn look_again(&self) {
        let mut folders = self.folders.lock().unwrap_or_else(PoisonError::into_inner);
        folders.clear();
    }

    /// Why nothing may be written to `output`: it is a source, by whatever name. `ours`: Tessalith's record of `output` is
    /// of bytes with this hash. An earlier output that lies among the sources is found as one, and only its record tells.
    ///
    /// A source that is not encoded, at an output spelled as the source is, is a conversion in place (Note BC), whose
    /// files go by the overwrite answer.
    pub fn refuses(&self, output: &Path, ours: impl FnOnce(&str) -> bool) -> Option<String> {
        if self.files.is_empty() {
            return None;
        }
        let at = {
            let mut folders = self.folders.lock().unwrap_or_else(PoisonError::into_inner);
            let folder = output.parent()?;
            let known = match folders.get(folder) {
                Some(known) => known,
                None => folders.entry(folder.into()).or_insert_with(|| real(folder)),
            };
            known.as_ref()?.join(output.file_name()?)
        };
        let source = self.files.get(&path_key(&at))?;
        if !source.encoded {
            let in_place = path_key(output) == path_key(&source.path);
            let earlier =
                || matches!(observe(output), Observation::Present { sha256 } if ours(&sha256));
            if (!self.manual && in_place) || earlier() {
                return None;
            }
        }
        Some(format!(
            "would overwrite the source {}: choose another output folder, or remove the link that leads there",
            source.path.display()
        ))
    }
}
