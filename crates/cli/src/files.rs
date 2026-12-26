//! Shared by the commands that write images (`uv`, `dilate`, `png`): the files a PATTERN names, the output folder below
//! `--out`, and the PNG bytes.
use crate::uv::glob;
use engine::dds::absolute_or_same;
use engine::publish::path_key;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// A folder a walk could not list to its end.
pub struct Unlisted {
    pub dir: PathBuf,
    pub error: std::io::Error,
    /// Whether the walk wanted what lies in the folders below it too.
    deep: bool,
}

pub type Unread = Vec<Unlisted>;

/// The folder of `unread` that would have given the walk `dest`, a file that is there, so `dest` may be an input it did
/// not see. `counts` is asked for the file and that folder, both resolved.
pub fn unseen_in<'a>(
    unread: &'a Unread,
    dest: &Path,
    counts: &dyn Fn(&Path, &Path) -> bool,
) -> Option<&'a Path> {
    // The nearest folder that is there, resolved, and the rest: a share can be gone for a moment.
    let real = |p: &Path| {
        let full = absolute_or_same(p);
        let found = full.ancestors().find_map(|a| {
            let rest = full.strip_prefix(a).ok()?;
            Some(std::fs::canonicalize(a).ok()?.join(rest))
        });
        PathBuf::from(path_key(&found.unwrap_or(full)))
    };
    if unread.is_empty() || !dest.exists() {
        return None;
    }
    let at = real(dest);
    unread
        .iter()
        .map(|u| (real(&u.dir), u))
        .find_map(|(dir, u)| {
            let below = if u.deep {
                at.starts_with(&dir)
            } else {
                at == dir || at.parent() == Some(&*dir)
            };
            (below && counts(&at, &dir)).then_some(&*u.dir)
        })
}

/// Test seam: what the walks list on this thread, and a folder whose listing fails after some entries.
#[cfg(test)]
pub mod hook {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    thread_local! {
        pub static LISTED: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
        pub static CUT: RefCell<Option<(PathBuf, usize)>> = const { RefCell::new(None) };
    }

    pub fn cut(dir: &Path, got: usize) -> std::io::Result<()> {
        CUT.with_borrow(|c| match c {
            Some((d, n)) if d == dir && *n == got => Err(std::io::Error::other("cut")),
            _ => Ok(()),
        })
    }
}

/// What `dir` holds, as far as its listing goes. One that fails puts the folder into `unread`.
fn entries(dir: &Path, deep: bool, unread: &mut Unread) -> Vec<std::fs::DirEntry> {
    #[cfg(test)]
    hook::LISTED.with_borrow_mut(|l| l.push(dir.to_path_buf()));
    let mut got = vec![];
    let listed = std::fs::read_dir(dir).and_then(|listing| {
        // Ends at the first error: the next call can give the same one, without end.
        for e in listing {
            #[cfg(test)]
            hook::cut(dir, got.len())?;
            got.push(e?);
        }
        #[cfg(test)]
        hook::cut(dir, got.len())?;
        Ok(())
    });
    if let Err(error) = listed {
        unread.push(Unlisted {
            dir: dir.to_path_buf(),
            error,
            deep,
        });
    }
    got
}

/// The files in `dir` (and below it with `recursive`) that `wanted` takes.
fn files_in(
    dir: &Path,
    recursive: bool,
    wanted: &dyn Fn(&Path) -> bool,
    out: &mut BTreeSet<PathBuf>,
    unread: &mut Unread,
) {
    for e in entries(dir, recursive, unread) {
        let p = e.path();
        if p.is_dir() {
            if recursive {
                files_in(&p, true, wanted, out, unread);
            }
        } else if wanted(&p) {
            out.insert(p);
        }
    }
}

/// Walks `rest` (path components, some with `*` or `?`) below `base`.
fn walk(base: PathBuf, rest: &[std::ffi::OsString], out: &mut Vec<PathBuf>, unread: &mut Unread) {
    let Some((first, tail)) = rest.split_first() else {
        if base.exists() {
            out.push(base);
        }
        return;
    };
    let name = first.to_string_lossy().to_ascii_lowercase();
    if !name.contains(['*', '?']) {
        let p = base.join(first);
        if p.exists() {
            walk(p, tail, out, unread);
        }
        return;
    }
    // A wildcard before this one matches plain files too, and they are no folders that can't be read.
    if !base.is_dir() {
        return;
    }
    for e in entries(&base, true, unread) {
        if glob(&name, &e.file_name().to_string_lossy().to_ascii_lowercase()) {
            walk(e.path(), tail, out, unread);
        }
    }
}

/// Whether a path component holds a `*` or `?`. The `?` of a `\\?\` prefix is none.
fn is_wild(c: &std::path::Component) -> bool {
    matches!(c, std::path::Component::Normal(n) if n.to_string_lossy().contains(['*', '?']))
}

/// Whether a PATTERN is a glob, and whether a `..` follows its first `*` or `?`. Read from the text: Windows resolves a
/// `..` against the wildcard before it, so asked for the path it may name a file.
pub fn glob_shape(pat: &str) -> (bool, bool) {
    let mut rest = Path::new(pat).components().skip_while(|c| !is_wild(c));
    let glob = rest.next().is_some();
    (
        glob,
        rest.any(|c| matches!(c, std::path::Component::ParentDir)),
    )
}

/// The files a PATTERN (a file, a folder, or a glob on disk) names that `wanted` takes, and the pattern's root: the
/// file or folder itself, or the folders of a glob before its first `*` or `?`. The folders that could not be listed to
/// their end come last.
pub fn expand(
    pat: &str,
    recursive: bool,
    wanted: &dyn Fn(&Path) -> bool,
) -> (PathBuf, BTreeSet<PathBuf>, Unread) {
    let path = Path::new(pat);
    let (mut hits, mut unread) = (vec![], vec![]);
    // The text decides, not the disk: see `glob_shape`.
    if !glob_shape(pat).0 {
        if path.exists() {
            hits.push(path.to_path_buf());
        }
        let found = files_of(hits, recursive, wanted, &mut unread);
        return (path.to_path_buf(), found, unread);
    }
    let comps: Vec<_> = path.components().collect();
    let k = comps.iter().position(is_wild).unwrap_or(comps.len());
    let base: PathBuf = comps[..k].iter().collect();
    let base = if base.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        base
    };
    let rest: Vec<_> = comps[k..]
        .iter()
        .map(|c| c.as_os_str().to_owned())
        .collect();
    walk(base.clone(), &rest, &mut hits, &mut unread);
    let found = files_of(hits, recursive, wanted, &mut unread);
    (base, found, unread)
}

/// The files among `hits`, and those in its folders, that `wanted` takes.
fn files_of(
    hits: Vec<PathBuf>,
    recursive: bool,
    wanted: &dyn Fn(&Path) -> bool,
    unread: &mut Unread,
) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    for h in hits {
        if h.is_dir() {
            files_in(&h, recursive, wanted, &mut found, unread);
        } else if wanted(&h) {
            found.insert(h);
        }
    }
    found
}

/// The stem that names the output of `src`. One that is not valid Unicode is refused: its lossy text could be another
/// file's name.
pub fn stem_of(src: &Path) -> Result<&str, String> {
    src.file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| {
            format!(
                "{}: its name is not valid Unicode, so no image can be named after it: rename it",
                src.display()
            )
        })
}

/// `root` with the folders `parts` below it. One that is there as a link (symlink or junction) is refused: the publish
/// step checks only the destination entry, so it would follow the link out of `root` (Note NW6).
pub fn below(
    root: &Path,
    parts: impl IntoIterator<Item = impl AsRef<Path>>,
) -> Result<PathBuf, String> {
    let mut dir = root.to_path_buf();
    for part in parts {
        dir.push(part);
        if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a link", dir.display()));
        }
    }
    Ok(dir)
}

/// A PNG of `bytes` (samples in native byte order), with no gamma or profile chunk.
pub fn encode_png(
    bytes: &[u8],
    w: u32,
    h: u32,
    ct: image::ExtendedColorType,
) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let mut out = vec![];
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(bytes, w, h, ct)
        .map_err(|e| e.to_string())?;
    Ok(out)
}
