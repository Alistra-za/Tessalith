//! Shared by the commands that write images (`uv`, `dilate`, `mip`, `png`): the files a PATTERN names, the output folder below
//! `--out`, and the PNG bytes.
use crate::uv::glob;
use engine::api::EngineError;
use engine::dds::absolute_or_same;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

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
    excluded: &'a [&'a str],
    skip_out: Option<&'a Path>,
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
        if !self.excluded.is_empty() && in_output(&dir.join("_"), &self.root, self.excluded) {
            return vec![];
        }
        let spelled = absolute_or_same(dir);
        let key = match rest.iter().any(|part| part == "..") {
            true => spelled,
            false => std::fs::canonicalize(dir).unwrap_or(spelled),
        };
        if self.skip_out.is_some_and(|out| key.starts_with(out)) {
            return vec![];
        }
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
            // Literal parts bypass entries(). Stop before a link can lead back out.
            if self.skip_out.is_some_and(|out| {
                std::fs::canonicalize(&base).is_ok_and(|dir| dir.starts_with(out))
            }) {
                return;
            }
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

/// A default output folder below the pattern root. A folder above the root does not count.
fn in_output(p: &Path, root: &Path, folders: &[&str]) -> bool {
    let below = p.strip_prefix(root).unwrap_or(p);
    let dir = below.parent().unwrap_or(Path::new(""));
    // Read from the end, a `..` takes away the folder before it: what a glob reaches through `dilated\..` is not in it.
    let mut up = 0;
    dir.components().rev().any(|c| match c {
        Component::ParentDir => {
            up += 1;
            false
        }
        Component::Normal(_) if up > 0 => {
            up -= 1;
            false
        }
        c => folders
            .iter()
            .any(|name| c.as_os_str().eq_ignore_ascii_case(name)),
    })
}

/// For a glob the root ends before the first wildcard, otherwise it is the path given.
pub struct Matches {
    root: PathBuf,
    pub files: BTreeSet<PathBuf>,
    pub unread: Unread,
    skip_out: Option<PathBuf>,
}

/// A junction may put the output below the pattern by name or by target.
/// If the pattern names the output itself, keep the usual input protection.
fn nested_output(root: &Path, out: &Path) -> Option<PathBuf> {
    let target = std::fs::canonicalize(out).ok()?;
    let base = std::fs::canonicalize(root).ok()?;
    let nested =
        target.starts_with(&base) || absolute_or_same(out).starts_with(absolute_or_same(root));
    (nested && !base.starts_with(&target)).then_some(target)
}

pub fn expand(
    pat: &str,
    recursive: bool,
    excluded: &[&str],
    skip_out: Option<&Path>,
    wanted: &dyn Fn(&Path) -> bool,
) -> Matches {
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
    let skip_out = skip_out.and_then(|out| nested_output(&root, out));
    let mut walk = Walk {
        root: root.clone(),
        recursive,
        excluded,
        skip_out: skip_out.as_deref(),
        wanted,
        listed: HashSet::new(),
        climbed: HashSet::new(),
        found: BTreeSet::new(),
        unread: vec![],
    };
    walk.follow(root, &rest);
    let root = &walk.root;
    // Literal parts after a wildcard can reach a file without listing its parent.
    if !excluded.is_empty() {
        walk.found.retain(|p| !in_output(p, root, excluded));
        walk.unread
            .retain(|(dir, _)| !in_output(&dir.join("_"), root, excluded));
    }
    Matches {
        root: walk.root,
        files: walk.found,
        unread: walk.unread,
        skip_out,
    }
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

pub struct DdsInputs {
    /// Each input's first spelling and the pattern root to mirror below --out.
    pub found: BTreeMap<PathBuf, PathBuf>,
    pub inputs: HashSet<PathBuf>,
    pub code: i32,
    pub unread: Option<PathBuf>,
}

/// Resolve all inputs before any output can replace one. DDS-to-DDS commands
/// exclude their own nested output tree so copies cannot feed the next run.
pub fn dds_inputs(
    patterns: &[String],
    recursive: bool,
    excluded: &[&str],
    skip_out: Option<&Path>,
) -> Result<DdsInputs, EngineError> {
    let is_dds = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds"));
    // Each real file once, by the spelling and with the root of the first pattern that names it: a second root would
    // give it a second output.
    let mut found: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
    let mut inputs: HashSet<PathBuf> = HashSet::new();
    let (mut code, mut refused) = (0, false);
    let mut unread = None;
    for p in patterns {
        if climbs(p) {
            err!("{p}: a .. after the first * or ? is refused, since it leaves the folders kept below --out");
            code = 1;
            refused = true;
            continue;
        }
        let matches = expand(p, recursive, excluded, skip_out, &is_dds);
        for (dir, error) in matches.unread {
            err!("{}: {error}", dir.display());
            code = 1;
            unread.get_or_insert(dir);
        }
        let mut matched = false;
        for f in matches.files {
            let real = resolve(&f).unwrap_or_else(|e| {
                err!("{}: {e}", f.display());
                code = 1;
                unread.get_or_insert(f.clone());
                f.clone()
            });
            // A file link or a literal path after a wildcard can bypass the directory walk.
            if matches
                .skip_out
                .as_ref()
                .is_some_and(|out| real.starts_with(out))
            {
                continue;
            }
            matched = true;
            if inputs.insert(real) {
                found.insert(f, matches.root.clone());
            }
        }
        if !matched {
            err!("{p}: no DDS file matches");
            code = 1;
        }
    }
    if found.is_empty() && !refused {
        return Err(EngineError::Usage(format!(
            "no DDS file matches {}: give DDS files, folders or globs; a folder needs --recursive for what is below it",
            patterns.join(" ")
        )));
    }
    Ok(DdsInputs {
        found,
        inputs,
        code,
        unread,
    })
}

/// Where the image `name` of `src` goes: `--out` with the folders `src` has below its pattern's `root`, or a default
/// folder beside `src`. A part like `..` (from a glob) and a link below the chosen folder are refused.
pub fn image_dest(
    src: &Path,
    root: &Path,
    out: Option<&Path>,
    folder: &str,
    name: &str,
) -> Result<PathBuf, String> {
    let (base, parts) = match out {
        // A pattern that names the file itself is its root, so nothing is left to mirror.
        Some(o) => (
            o,
            src.strip_prefix(root)
                .ok()
                .and_then(Path::parent)
                .unwrap_or(Path::new("")),
        ),
        None => (src.parent().unwrap_or(Path::new("")), Path::new(folder)),
    };
    // `safe_rel` wants a folder, and the file may lie in `base` itself.
    let folder: PathBuf = [OsStr::new("out")].into_iter().chain(parts).collect();
    vfs::archive::safe_rel(&folder.to_string_lossy(), name).map_err(|e| {
        format!(
            "the output {} is not a safe path: {e}",
            parts.join(name).display()
        )
    })?;
    Ok(below(base, parts)?.join(name))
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
