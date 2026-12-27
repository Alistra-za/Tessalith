//! Shared by the commands that write images (`uv`, `dilate`, `png`): the files a PATTERN names, the output folder below
//! `--out`, and the PNG bytes.
use crate::uv::glob;
use engine::dds::absolute_or_same;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// The folders a walk could not list to their end and the entries it could not look at, which may be folders.
pub type Unread = Vec<(PathBuf, std::io::Error)>;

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
    /// The folders listed, each with the number of pattern parts still to match in it. Resolved, so a link to one of them
    /// (back to a folder above it, say) is no second folder; as spelled while a `..` follows, which Windows takes from the
    /// spelling. Each `*` uses up a part, so that ends too.
    listed: HashSet<(PathBuf, usize)>,
    /// Where each `..` led, with the same number: a folder for every match of the `*` before it, but one path.
    climbed: HashSet<(PathBuf, usize)>,
    found: BTreeSet<PathBuf>,
    unread: Unread,
}

impl Walk<'_> {
    /// What `dir` holds, as far as its listing goes. One that fails puts the folder into `unread`. Nothing for a folder
    /// listed before with the same `rest` of the pattern to match.
    fn entries(&mut self, dir: &Path, rest: &[std::ffi::OsString]) -> Vec<std::fs::DirEntry> {
        // Asked first: a folder not entered by this path may be entered by another.
        if !(self.enter)(dir, &self.root) {
            return vec![];
        }
        let spelled = absolute_or_same(dir);
        let key = match rest.iter().any(|part| part == "..") {
            true => spelled,
            false => std::fs::canonicalize(dir).unwrap_or(spelled),
        };
        if !self.listed.insert((key, rest.len())) {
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
            self.unread.push((dir.to_path_buf(), error));
        }
        got
    }

    fn look(&mut self, p: &Path) -> At {
        use std::io::ErrorKind::{InvalidFilename, NotADirectory, NotFound};
        match std::fs::metadata(p) {
            Ok(m) if m.is_dir() => At::Folder,
            Ok(_) => At::File,
            Err(e) if matches!(e.kind(), NotFound | NotADirectory | InvalidFilename) => At::Missing,
            Err(error) => {
                self.unread.push((p.to_path_buf(), error));
                At::Unread
            }
        }
    }

    /// Takes the wanted files in `dir` (and below it with `recursive`).
    fn files_in(&mut self, dir: &Path) {
        for e in self.entries(dir, &[]) {
            let p = e.path();
            let wanted = (self.wanted)(&p);
            if !wanted && !self.recursive {
                continue;
            }
            match self.look(&p) {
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
        let at = self.look(&base);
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
        for e in self.entries(&base, rest) {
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

/// `p` as the file it is, whatever its spelling: how an output is told to be an input.
pub fn resolve(p: &Path) -> std::io::Result<PathBuf> {
    #[cfg(test)]
    hook::resolving(p)?;
    std::fs::canonicalize(p)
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

/// Test seam: what the walks list on this thread, a folder whose listing fails after some entries, and what happens as a
/// path is resolved.
#[cfg(test)]
pub mod hook {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    thread_local! {
        pub static LISTED: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
        pub static CUT: RefCell<Option<(PathBuf, usize)>> = const { RefCell::new(None) };
        pub static RESOLVING: RefCell<Option<Box<Resolving>>> = const { RefCell::new(None) };
    }

    type Resolving = dyn FnMut(&Path) -> std::io::Result<()>;

    pub fn resolving(p: &Path) -> std::io::Result<()> {
        RESOLVING.with_borrow_mut(|r| r.as_mut().map_or(Ok(()), |f| f(p)))
    }

    /// `path` can't be resolved the first `times`: a share that is gone for a while.
    pub fn gone(path: &Path, mut times: u32) {
        let path = path.to_path_buf();
        RESOLVING.set(Some(Box::new(move |p| {
            if p != path || times == 0 {
                return Ok(());
            }
            times -= 1;
            Err(std::io::Error::other("gone"))
        })));
    }

    /// Another program writes `path` as it is resolved, just after the look whether it is there.
    pub fn turns_up(path: &Path) {
        let path = path.to_path_buf();
        RESOLVING.set(Some(Box::new(move |p| match p == path {
            true => std::fs::write(p, b"theirs"),
            false => Ok(()),
        })));
    }

    pub fn cut(dir: &Path, got: usize) -> std::io::Result<()> {
        CUT.with_borrow(|c| match c {
            Some((d, n)) if d == dir && *n == got => Err(std::io::Error::other("cut")),
            _ => Ok(()),
        })
    }
}
