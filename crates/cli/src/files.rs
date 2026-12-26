//! Shared by the commands that write images (`uv`, `dilate`, `png`): the files a PATTERN names, the output folder below
//! `--out`, and the PNG bytes.
use crate::uv::glob;
use engine::dds::absolute_or_same;
use engine::publish::path_key;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// A folder a walk could not list to its end, or an entry it could not look at, which may be a folder.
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
    // One that can't be looked up counts as there.
    if unread.is_empty() || matches!(dest.try_exists(), Ok(false)) {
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

/// What a walk finds at a path.
enum At {
    Folder,
    File,
    /// Nothing, or a link to nothing.
    Missing,
    /// It can't be looked at. The walk has put it into `unread`.
    Unread,
}

/// One walk over what a PATTERN names.
struct Walk<'a> {
    root: PathBuf,
    recursive: bool,
    /// Whether to look into a folder, asked with it and `root`.
    enter: &'a dyn Fn(&Path, &Path) -> bool,
    wanted: &'a dyn Fn(&Path) -> bool,
    /// The folders listed, resolved, each with the number of pattern parts still to match in it: a link to one of them
    /// (back to a folder above it, say) is no second folder.
    listed: HashSet<(PathBuf, usize)>,
    /// Where each `..` led, with the same number: a folder for every match of the `*` before it, but one path.
    climbed: HashSet<(PathBuf, usize)>,
    found: BTreeSet<PathBuf>,
    unread: Unread,
}

impl Walk<'_> {
    /// What `dir` holds, as far as its listing goes. One that fails puts the folder into `unread`. Nothing for a folder
    /// listed before with as many parts `left`.
    fn entries(&mut self, dir: &Path, left: usize, deep: bool) -> Vec<std::fs::DirEntry> {
        // Asked first: a folder not entered by this path may be entered by another.
        if !(self.enter)(dir, &self.root) {
            return vec![];
        }
        let real = std::fs::canonicalize(dir).unwrap_or_else(|_| absolute_or_same(dir));
        if !self.listed.insert((real, left)) {
            return vec![];
        }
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
            self.unread.push(Unlisted {
                dir: dir.to_path_buf(),
                error,
                deep,
            });
        }
        got
    }

    fn look(&mut self, p: &Path, deep: bool) -> At {
        use std::io::ErrorKind::{InvalidFilename, NotADirectory, NotFound};
        match std::fs::metadata(p) {
            Ok(m) if m.is_dir() => At::Folder,
            Ok(_) => At::File,
            Err(e) if matches!(e.kind(), NotFound | NotADirectory | InvalidFilename) => At::Missing,
            Err(error) => {
                self.unread.push(Unlisted {
                    dir: p.to_path_buf(),
                    error,
                    deep,
                });
                At::Unread
            }
        }
    }

    /// Takes the wanted files in `dir` (and below it with `recursive`).
    fn files_in(&mut self, dir: &Path) {
        for e in self.entries(dir, 0, self.recursive) {
            let p = e.path();
            let wanted = (self.wanted)(&p);
            if !wanted && !self.recursive {
                continue;
            }
            match self.look(&p, self.recursive) {
                At::Folder if self.recursive => self.files_in(&p),
                // A link to nothing with a wanted name is named by the read that fails.
                At::File | At::Missing if wanted => {
                    self.found.insert(p);
                }
                _ => {}
            }
        }
    }

    /// Follows `rest` (path components, some with `*` or `?`) below `base`, and takes the wanted files it names and those
    /// in the folders it names.
    fn follow(&mut self, base: PathBuf, rest: &[std::ffi::OsString]) {
        let at = self.look(&base, true);
        let Some((first, tail)) = rest.split_first() else {
            match at {
                At::Folder => self.files_in(&base),
                At::File if (self.wanted)(&base) => {
                    self.found.insert(base);
                }
                _ => {}
            }
            return;
        };
        // A wildcard matches plain files too. They are no folders that can't be read, and Windows would take the parent of
        // one for the folder it lies in.
        if !matches!(at, At::Folder) {
            return;
        }
        let name = first.to_string_lossy().to_ascii_lowercase();
        if !name.contains(['*', '?']) {
            let p = base.join(first);
            if name != ".." || self.climbed.insert((absolute_or_same(&p), tail.len())) {
                self.follow(p, tail);
            }
            return;
        }
        for e in self.entries(&base, rest.len(), true) {
            if glob(&name, &e.file_name().to_string_lossy().to_ascii_lowercase()) {
                self.follow(e.path(), tail);
            }
        }
    }
}

/// Whether a path component holds a `*` or `?`. The `?` of a `\\?\` prefix is none.
fn is_wild(c: &std::path::Component) -> bool {
    matches!(c, std::path::Component::Normal(n) if n.to_string_lossy().contains(['*', '?']))
}

/// Whether a `..` follows the first `*` or `?` of a PATTERN. Read from the text: Windows resolves a `..` against the
/// wildcard before it, so asked for the path it may name a file.
pub fn climbs(pat: &str) -> bool {
    let mut rest = Path::new(pat).components().skip_while(|c| !is_wild(c));
    rest.any(|c| matches!(c, std::path::Component::ParentDir))
}

/// The files a PATTERN (a file, a folder, or a glob on disk) names that `wanted` takes, and the pattern's root: the
/// file or folder itself, or the folders of a glob before its first `*` or `?`. `enter` is asked, with a folder and the
/// root, whether to look into it. The folders that could not be listed to their end come last.
pub fn expand(
    pat: &str,
    recursive: bool,
    enter: &dyn Fn(&Path, &Path) -> bool,
    wanted: &dyn Fn(&Path) -> bool,
) -> (PathBuf, BTreeSet<PathBuf>, Unread) {
    let comps: Vec<_> = Path::new(pat).components().collect();
    let k = comps.iter().position(is_wild).unwrap_or(comps.len());
    let root: PathBuf = match k {
        k if k == comps.len() => PathBuf::from(pat),
        0 => PathBuf::from("."),
        k => comps[..k].iter().collect(),
    };
    let rest: Vec<_> = comps[k..]
        .iter()
        .map(|c| c.as_os_str().to_owned())
        .collect();
    let mut walk = Walk {
        root: root.clone(),
        recursive,
        enter,
        wanted,
        listed: HashSet::new(),
        climbed: HashSet::new(),
        found: BTreeSet::new(),
        unread: vec![],
    };
    walk.follow(root, &rest);
    (walk.root, walk.found, walk.unread)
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
