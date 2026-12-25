//! Shared by the commands that write images (`uv`, `dilate`, `png`): the files a PATTERN names, the output folder below
//! `--out`, and the PNG bytes.
use crate::uv::glob;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The files in `dir` (and below it with `recursive`) that `wanted` takes.
fn files_in(
    dir: &Path,
    recursive: bool,
    wanted: &dyn Fn(&Path) -> bool,
    out: &mut BTreeSet<PathBuf>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if recursive {
                files_in(&p, true, wanted, out);
            }
        } else if wanted(&p) {
            out.insert(p);
        }
    }
}

/// Walks `rest` (path components, some with `*` or `?`) below `base`.
fn walk(base: PathBuf, rest: &[std::ffi::OsString], out: &mut Vec<PathBuf>) {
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
            walk(p, tail, out);
        }
        return;
    }
    let Ok(rd) = std::fs::read_dir(&base) else {
        return;
    };
    for e in rd.flatten() {
        if glob(&name, &e.file_name().to_string_lossy().to_ascii_lowercase()) {
            walk(e.path(), tail, out);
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
/// file or folder itself, or the folders of a glob before its first `*` or `?`.
pub fn expand(
    pat: &str,
    recursive: bool,
    wanted: &dyn Fn(&Path) -> bool,
) -> (PathBuf, BTreeSet<PathBuf>) {
    let path = Path::new(pat);
    if path.exists() {
        let hits = vec![path.to_path_buf()];
        return (path.to_path_buf(), files_of(hits, recursive, wanted));
    }
    expand_glob(pat, recursive, wanted)
}

/// `expand` for a pattern read as a glob, whatever the whole text names on disk.
pub fn expand_glob(
    pat: &str,
    recursive: bool,
    wanted: &dyn Fn(&Path) -> bool,
) -> (PathBuf, BTreeSet<PathBuf>) {
    let comps: Vec<_> = Path::new(pat).components().collect();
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
    let mut hits = vec![];
    walk(base.clone(), &rest, &mut hits);
    (base, files_of(hits, recursive, wanted))
}

/// The files among `hits`, and those in its folders, that `wanted` takes.
fn files_of(
    hits: Vec<PathBuf>,
    recursive: bool,
    wanted: &dyn Fn(&Path) -> bool,
) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    for h in hits {
        if h.is_dir() {
            files_in(&h, recursive, wanted, &mut found);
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
