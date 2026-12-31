//! Input discovery: turns the files and folders given on the command line into `InputFile`s,
//! each with its game-relative path and the DDS path it will be written to.
use crate::codes::{Code, Warning};
use crate::presets::ReadAs;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component, Path, PathBuf};

pub const IMAGE_EXTS: [&str; 14] = [
    "png", "tga", "tif", "tiff", "exr", "hdr", "bmp", "jpg", "jpeg", "webp", "psd", "psb", "kra",
    "ora",
];

/// Whether a file with the lower-case extension `ext` is an input: an image or a DDS.
pub fn is_input_ext(ext: &str) -> bool {
    ext == "dds" || IMAGE_EXTS.contains(&ext)
}

/// Folder the engine writes provenance to; never treated as input.
const SDC_DIR: &str = "_sdc";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InputKind {
    Image,
    Dds,
    /// A packed or derived image borrows the path of a source, even when their names coincide.
    #[serde(rename = "image")]
    Virtual,
}

impl InputKind {
    /// Packed and derived images use the same policy as source images.
    /// Only named-file overrides distinguish their borrowed paths.
    pub fn is_image(self) -> bool {
        matches!(self, Self::Image | Self::Virtual)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InputFile {
    /// The file as given (or found under a given folder).
    pub path: PathBuf,
    /// Path relative to the folder it was found in (just the file name for an explicit file).
    pub rel: PathBuf,
    /// Lower-case, '/'-separated path from the first `textures` component at or below the input root, else the last
    /// one above it, else `rel`.
    pub game_path: String,
    /// `<output_root>/<rel>` with a `.dds` extension.
    pub output: PathBuf,
    pub kind: InputKind,
    /// F3b: the `rel` found on disk when an `[inputs]` alias renamed it (`rel` then holds the alias). Keys
    /// (`[files]`, set edits, output paths) stay on the real file through it (`overrides::project_rel`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub real_rel: Option<PathBuf>,
}

fn ext_lower(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn game_path(abs: &Path, rel: &Path) -> String {
    let comps: Vec<String> = abs
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    // Trace-debug #24 (Note BQ8): the first `textures` below the input root, as `nif::path::canon_texture` keeps a
    // nested one; else the last anywhere (none lies below, so it is the root itself or above it; owner, 2026-10-16).
    let root = comps.len().saturating_sub(rel.components().count() + 1);
    let below = comps[(root + 1).min(comps.len())..]
        .iter()
        .position(|c| c == "textures")
        .map(|i| root + 1 + i);
    match below.or_else(|| comps.iter().rposition(|c| c == "textures")) {
        Some(i) => comps[i..].join("/"),
        None => rel
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase(),
    }
}

fn is_textures(c: Component) -> bool {
    c.as_os_str().eq_ignore_ascii_case("textures")
}

/// Note HQ1: the folders of the input `root`'s own path that go between the export folder and the outputs, so the
/// export mirrors game paths: from the last `textures` in it down to `root`, each named as its parent folder lists
/// it (case from disk). Empty when the path has no `textures` (HQ2). When `export` holds `root`, only the part below
/// `export` (HQ3, HQ5: a DDS lands beside its source). Also empty when `root` holds a `textures` folder itself or in
/// a sub-folder (a `textures` folder of mod folders, Note BQ8): game paths start there, and `rel` already has it (HQ8).
/// Note HS4: an `export` strictly inside `root` is ignored in that check, with every folder in it, so its own `textures`
/// folder (made by the first run) does not flip the output root. So is each folder of `own`
/// (`BatchRequest::own_exports`), and a folder that holds nothing but these (Note SK).
// shortcut: HS4 compares these folders as written, so one reached through a junction or `..` is not recognised;
// upgrade to canonical paths if that shows up.
pub fn root_prefix(root: &Path, export: &Path, own: &[PathBuf]) -> PathBuf {
    match layout(root, export, own) {
        (prefix, None) => prefix,
        (_, Some(_)) => PathBuf::new(),
    }
}

/// Note TI2: even an empty nested folder can suppress a prefix on a non-recursive walk.
pub(crate) fn mixed_layout(
    inputs: &[PathBuf],
    export: &Path,
    own: &[PathBuf],
    files: &[InputFile],
) -> Option<Warning> {
    inputs.iter().filter(|p| p.is_dir()).find_map(|root| {
        let (prefix, nested) = layout(root, export, own);
        let nested = nested?;
        let outside = files.iter().any(|f| {
            f.path.strip_prefix(root).is_ok_and(|rel| rel == f.rel && !rel.components().any(is_textures))
        });
        outside.then(|| Warning::new(
            Code::InNestedTextures,
            format!(
                "Found a nested textures folder at {}. Files outside nested textures folders are written without {}\\.",
                nested.display(), prefix.display()
            ),
        ))
    })
}

/// The prefix relative to the export and the nested folder that suppresses it, if any.
fn layout(root: &Path, export: &Path, own: &[PathBuf]) -> (PathBuf, Option<PathBuf>) {
    let root = crate::overrides::absolute_or_same(root);
    let comps: Vec<Component> = root.components().collect();
    let Some(i) = comps.iter().rposition(|&c| is_textures(c)) else {
        return (PathBuf::new(), None);
    };
    let start = depth_below(export, &root).map_or(i, |n| i.max(comps.len().saturating_sub(n)));
    if start == comps.len() {
        return (PathBuf::new(), None);
    }
    let dirs = |p: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect()
    };
    let named = |p: &Path| {
        p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("textures"))
    };
    // Note HS4: such a folder and what is in it are ours, not source layout.
    let outs: Vec<PathBuf> = std::iter::once(export)
        .chain(own.iter().map(PathBuf::as_path))
        .map(crate::overrides::absolute_or_same)
        .filter(|out| !is_under(&root, out))
        .collect();
    let ours = |p: &Path| only_ours(p, &outs);
    let nested = dirs(&root)
        .into_iter()
        .filter(|d| !ours(d))
        .find_map(|dir| {
            if named(&dir) {
                return Some(dir);
            }
            dirs(&dir).into_iter().find(|g| named(g) && !ours(g))
        });
    let mut at: PathBuf = comps[..start].iter().collect();
    let mut prefix = PathBuf::new();
    for c in &comps[start..] {
        let name = std::fs::read_dir(&at)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name())
            .find(|n| n.eq_ignore_ascii_case(c.as_os_str()))
            .unwrap_or_else(|| c.as_os_str().to_os_string());
        at.push(c);
        prefix.push(name);
    }
    (prefix, nested)
}

/// Whether `dir` is one of `outs` or lies in one, or is a folder on the way to them that holds nothing else.
fn only_ours(dir: &Path, outs: &[PathBuf]) -> bool {
    if outs.iter().any(|out| is_under(dir, out)) {
        return true;
    }
    let all_ours = |mut entries: std::fs::ReadDir| {
        entries.all(|e| {
            e.is_ok_and(|e| e.file_type().is_ok_and(|t| t.is_dir()) && only_ours(&e.path(), outs))
        })
    };
    outs.iter().any(|out| is_under(out, dir)) && std::fs::read_dir(dir).is_ok_and(all_ours)
}

/// Note HQ3, HQ5: whether `export` is `root` or an ancestor of it.
pub fn holds(export: &Path, root: &Path) -> bool {
    depth_below(export, root).is_some()
}

/// How many folders `root` lies below `export` when `export` holds it. Resolved paths when both exist, so a junction
/// or `..` cannot hide it; else absolute ones (an export folder not made yet holds nothing that exists).
fn depth_below(export: &Path, root: &Path) -> Option<usize> {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let (r, e) = match (real(root), real(export)) {
        (Some(r), Some(e)) => (r, e),
        _ => (
            crate::overrides::absolute_or_same(root),
            crate::overrides::absolute_or_same(export),
        ),
    };
    is_under(&r, &e).then(|| r.components().count() - e.components().count())
}

/// Note HQ1: the output root a request with input `root` and export folder `export` plans with:
/// `export/<root_prefix>`. Set ids, `rel` and the manifest are relative to it.
pub fn effective_output_root(root: &Path, export: &Path, own: &[PathBuf]) -> PathBuf {
    export.join(root_prefix(root, export, own))
}

/// Component-wise prefix test that ignores case, as NTFS does.
fn is_under(path: &Path, root: &Path) -> bool {
    let lower = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    lower(path).starts_with(&lower(root))
}

fn make(path: PathBuf, rel: PathBuf, output_root: &Path) -> InputFile {
    let kind = if ext_lower(&path) == "dds" {
        InputKind::Dds
    } else {
        InputKind::Image
    };
    let abs = std::path::absolute(&path).unwrap_or_else(|_| path.clone());
    let game_path = game_path(&abs, &rel);
    let output = output_root.join(&rel).with_extension("dds");
    InputFile {
        path,
        rel,
        game_path,
        output,
        kind,
        real_rel: None,
    }
}

impl InputFile {
    /// The file as discovery made it, before any `[inputs]` alias, canonical name or output path.
    pub(crate) fn as_found(&self, output_root: &Path) -> InputFile {
        let rel = self.real_rel.as_ref().unwrap_or(&self.rel);
        make(self.path.clone(), rel.clone(), output_root)
    }
}

/// Finds inputs. Folders are walked one level deep unless `recursive`; `_sdc` folders and
/// anything under an `output_root` strictly inside the folder are skipped (an output root equal to the folder, in
/// place, or above it skips nothing: Note BC), and unknown extensions inside folders are ignored.
/// Explicit file inputs are always included. The result is sorted by `rel`.
pub fn discover(
    inputs: &[PathBuf],
    output_root: &Path,
    recursive: bool,
) -> std::io::Result<Vec<InputFile>> {
    discover_reporting(inputs, output_root, recursive, None).map(|(f, _)| f)
}

/// `discover`, plus each folder entry it could not read (walkdir's message, which names the path). `skip`, when
/// `Some`, is the folder skipped in place of `output_root` (Track A: the Also export location holding all three
/// output folders, Note CN); outputs are still built from `output_root`.
pub fn discover_reporting(
    inputs: &[PathBuf],
    output_root: &Path,
    recursive: bool,
    skip: Option<&Path>,
) -> std::io::Result<(Vec<InputFile>, Vec<String>)> {
    let found = find(inputs, output_root, recursive, skip, &[])?;
    let unread = found.unread.into_iter().map(|(_, text)| text).collect();
    Ok((found.files, unread))
}

/// What the inputs of a request hold (`Engine::find_inputs`).
#[derive(Default)]
pub struct Found {
    pub files: Vec<InputFile>,
    /// Output folders actually left out, keyed by resolved path.
    pub(crate) outputs: BTreeMap<PathBuf, PathBuf>,
    /// Each entry that could not be read, once per walk that met it: its absolute path and discovery's text.
    pub(crate) unread: Vec<(PathBuf, String)>,
}

impl Found {
    /// The text of each entry that could not be read, once: overlapping inputs meet one under two spellings.
    pub fn unreadable(&self) -> Vec<String> {
        (self.unreadable_entries().into_iter())
            .map(|(_, text)| text)
            .collect()
    }

    /// [`Found::unreadable`], each with its absolute path.
    pub(crate) fn unreadable_entries(&self) -> Vec<(PathBuf, String)> {
        let mut seen = BTreeSet::new();
        (self.unread.iter())
            .filter(|(path, _)| seen.insert(path))
            .cloned()
            .collect()
    }
}

/// VT1. Check keys by name independently of the bounded image search.
pub(crate) fn skipped_sources(
    p: &crate::api::Prepared,
    keys: &mut Vec<String>,
    cancel: &crate::api::CancelToken,
) -> Option<String> {
    let mut lines = vec![];
    let inputs = &p.req.inputs;
    let listed = |f: &Path| {
        let same = |i: &PathBuf| crate::publish::same_file(i, f).unwrap_or(false);
        inputs.len() > 1 && inputs.iter().any(same)
    };
    if let Some(root) = &p.file_scopes.root {
        let inside = |f: PathBuf| f.is_file() && f.ancestors().any(|d| p.outputs.contains_key(d));
        keys.retain(|k| {
            let invalid = |s: &str| matches!(s, "" | "." | "..") || s.eq_ignore_ascii_case(SDC_DIR);
            if cancel.is_cancelled() || k.contains(['\\', ':']) || k.split('/').any(invalid) {
                return true;
            }
            let found = |rel: &str| {
                crate::overrides::path_key_matches(k, rel)
                    && std::fs::canonicalize(root.join(rel)).is_ok_and(inside)
            };
            let mut exts = IMAGE_EXTS.into_iter().chain(["dds"]);
            let hit = match ext_lower(Path::new(k)).as_str() {
                "" => exts.any(|e| found(&format!("{k}.{e}"))),
                ext => is_input_ext(ext) && found(k),
            };
            if hit {
                lines.push(format!("[files] entry '{k}' is in the output folder."));
            }
            !hit
        });
    }
    let deep = !p.files.iter().any(|f| f.kind.is_image());
    let mut queue: VecDeque<_> = p.outputs.values().map(|p| (p.clone(), p)).collect();
    let mut counts = BTreeMap::new();
    let mut left = if deep { 2000 } else { usize::MAX };
    let mut partial = false;
    while let Some((dir, out)) = queue.pop_front() {
        if cancel.is_cancelled() || left == 0 {
            break;
        }
        if listed(&dir) {
            continue;
        }
        let entries = std::fs::read_dir(&dir).inspect_err(|_| partial = true);
        for entry in entries.into_iter().flatten().take(left) {
            if cancel.is_cancelled() {
                return None;
            }
            left -= 1;
            let Ok((path, kind)) = entry.and_then(|e| Ok((e.path(), e.file_type()?))) else {
                partial = true;
                continue;
            };
            if kind.is_dir() && !path.ends_with(SDC_DIR) {
                let png = dir == *out && path.ends_with("png");
                let preview = png && out.join("_sdc/manifest.jsonl").is_file();
                if deep && !preview {
                    queue.push_back((path, out));
                }
                partial |= !deep && !preview;
            } else if kind.is_file() {
                let ext = ext_lower(&path);
                let ext = ext.as_str();
                if IMAGE_EXTS.contains(&ext) && !matches!(ext, "kra" | "ora") && !listed(&path) {
                    if p.req.manual.is_some() {
                        lines.push(format!("Skipped source: {}", path.display()));
                    }
                    let n = counts.entry(out).or_insert(0);
                    *n += 1;
                    if !deep && *n == 5 {
                        partial = true;
                        break;
                    }
                }
            }
        }
    }
    partial |= left == 0;
    let count = if partial { "at least " } else { "" };
    for (out, n) in counts {
        let plural = if n == 1 { "" } else { "s" };
        let folder = out.display();
        lines.push(format!(
            "Skipped {count}{n} source image{plural} in the output folder {folder}. \
             To export these images, choose an output folder without your sources."
        ));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// A folder a walk leaves out.
struct Skipped {
    abs: PathBuf,
    real: PathBuf,
    /// It lies strictly inside the walked folder: in place skips nothing (Note BC, audit #3).
    inside: bool,
    /// A followed link can lead into it (Note CV6, HR3), so resolved paths are compared too.
    linked: bool,
}

/// `own`: `BatchRequest::own_exports`, each skipped as `skip` is.
pub(crate) fn find(
    inputs: &[PathBuf],
    output_root: &Path,
    recursive: bool,
    skip: Option<&Path>,
    own: &[PathBuf],
) -> std::io::Result<Found> {
    visit!(Discoveries, 1);
    let mut found = Found::default();
    let mut outs = vec![std::path::absolute(skip.unwrap_or(output_root))?];
    outs.extend(own.iter().map(|p| crate::overrides::absolute_or_same(p)));
    // Folders whose unreadable children are listed already.
    let mut listed = std::collections::HashSet::new();
    // Note BQ1: a file reached through two inputs is kept once, through the first.
    let mut seen = std::collections::HashSet::new();
    let mut first_sight = |p: &Path| {
        seen.insert(
            std::fs::canonicalize(p)
                .or_else(|_| std::path::absolute(p))
                .unwrap_or_else(|_| p.to_path_buf()),
        )
    };
    for input in inputs {
        if input.is_dir() {
            let in_abs = std::path::absolute(input)?;
            let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            let in_real = real(&in_abs);
            let outs: Vec<Skipped> = outs
                .iter()
                .map(|out| {
                    let to = real(out);
                    Skipped {
                        abs: out.clone(),
                        inside: is_under(out, &in_abs) && !is_under(&in_abs, out),
                        linked: !is_under(&in_real, &to),
                        real: to,
                    }
                })
                .collect();
            let (any_inside, any_linked) =
                (outs.iter().any(|o| o.inside), outs.iter().any(|o| o.linked));
            // `resolve` costs a query of the disk, so a plain file, whose folder was resolved, goes without.
            let skipped = |p: &Path, resolve: bool| {
                let abs = any_inside.then(|| std::path::absolute(p).ok()).flatten();
                let r = (resolve && any_linked).then(|| real(p));
                outs.iter().find(|o| {
                    o.inside && abs.as_ref().is_some_and(|a| is_under(a, &o.abs))
                        || o.linked && r.as_ref().is_some_and(|r| is_under(r, &o.real))
                })
            };
            let max_depth = if recursive { usize::MAX } else { 1 };
            let walker = walkdir::WalkDir::new(input)
                .min_depth(1)
                .follow_links(true) // as vfs loose.rs does; a loop or dead link is an Err below (Note CV)
                .max_depth(max_depth);
            // With links followed, walkdir's open-folder errors carry no path: remember the folder kept at each depth
            // so the unreadable child can be named (see unreadable_children).
            let dirs = std::cell::RefCell::new(vec![input.clone()]);
            let keep = |e: &walkdir::DirEntry| {
                if !e.file_type().is_dir() {
                    return true;
                }
                let mut v = dirs.borrow_mut();
                v.truncate(e.depth());
                v.push(e.path().to_path_buf());
                if e.file_name() == SDC_DIR {
                    return false;
                }
                let skip = skipped(e.path(), true);
                if recursive && skip.is_some_and(|o| o.linked) {
                    found.outputs.insert(real(e.path()), e.path().to_owned());
                }
                skip.is_none()
            };
            for e in walker.into_iter().filter_entry(keep) {
                let e = match e {
                    Ok(e) => e,
                    // Audit 6: an access-denied folder, a dangling junction or a cloud placeholder skips, never aborts.
                    Err(err) => {
                        // An unreadable input folder itself is still fatal.
                        if err.depth() == 0 {
                            return Err(std::io::Error::other(err));
                        }
                        let absolute = crate::overrides::absolute_or_same;
                        // `<path>: <reason>`, the shape the Problems row's Open folder fix parses (Note FM5);
                        // walkdir's own text puts "IO error for operation on" before the path.
                        match err.path() {
                            Some(p) => {
                                let text = match (err.loop_ancestor(), err.io_error()) {
                                    (Some(a), _) => {
                                        format!(
                                            "{}: file system loop to {}",
                                            p.display(),
                                            a.display()
                                        )
                                    }
                                    (None, Some(io)) => format!("{}: {io}", p.display()),
                                    (None, None) => err.to_string(),
                                };
                                found.unread.push((absolute(p), text));
                            }
                            None => {
                                let v = dirs.borrow();
                                let parent = &v[err.depth().saturating_sub(1).min(v.len() - 1)];
                                // Each bad child is an entry with its own path. walkdir fails once for each, so
                                // the first failure lists all of them.
                                if listed.insert(parent.clone()) {
                                    for bad in unreadable_children(parent) {
                                        let text = format!("{}: {err}", bad.display());
                                        found.unread.push((absolute(&bad), text));
                                    }
                                }
                            }
                        }
                        continue;
                    }
                };
                let p = e.path();
                if !e.file_type().is_file() || skipped(p, e.path_is_symlink()).is_some() {
                    continue;
                }
                let ext = ext_lower(p);
                if is_input_ext(&ext) && first_sight(p) {
                    let rel = p
                        .strip_prefix(input)
                        .map_err(std::io::Error::other)?
                        .to_path_buf();
                    found.files.push(make(p.to_path_buf(), rel, output_root));
                }
            }
        } else {
            let name = input
                .file_name()
                .ok_or_else(|| std::io::Error::other("input has no file name"))?;
            if !first_sight(input) {
                continue;
            }
            found
                .files
                .push(make(input.clone(), PathBuf::from(name), output_root));
        }
    }
    found.files.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(found)
}

/// The sub-folders of `parent` that cannot be opened; `parent` itself when none is found (walkdir does not say which one
/// failed once it follows links).
fn unreadable_children(parent: &Path) -> Vec<PathBuf> {
    let bad: Vec<PathBuf> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && std::fs::read_dir(p).is_err())
        .collect();
    if bad.is_empty() {
        vec![parent.to_path_buf()]
    } else {
        bad
    }
}

/// M6 Track F3b: apply the project's `[inputs]` aliases. A file whose project-relative path matches a key (as a
/// `[files]` key does) takes the alias as its `rel`, `game_path` and output, and keeps its real `rel` in
/// `real_rel`; its `path` (what is decoded) is unchanged. Call it right after discovery, before
/// `canonicalise_outputs`. A refused alias leaves the file as it is (IN-ALIAS-INVALID), and so does a second key on a file that already took
/// one (the first valid alias in key order wins); a key that matches no file is IN-ALIAS-STALE.
pub fn apply_read_as(
    files: &mut [InputFile],
    root: &Path,
    output_root: &Path,
    inputs: &BTreeMap<String, ReadAs>,
) -> Vec<Warning> {
    let rels: Vec<Option<String>> = files
        .iter()
        .map(|f| crate::overrides::project_rel(root, f))
        .collect();
    // Every real path is taken, and so is every alias once applied: two files never share a name.
    let mut taken: BTreeSet<String> = rels.iter().flatten().map(|r| r.to_lowercase()).collect();
    let index = crate::overrides::KeyIndex::of(rels.iter().map(Option::as_deref));
    let mut warnings = vec![];
    for (key, read_as) in inputs {
        let hits = index.hits(key);
        if hits.is_empty() {
            warnings.push(
                Warning::new(
                    Code::InAliasStale,
                    format!("[inputs.\"{key}\"] matches no file; the alias is unused"),
                )
                .with_data(serde_json::json!({ "key": key, "as": read_as.path })),
            );
            continue;
        }
        for &i in hits {
            let own = rels[i].as_deref().unwrap_or_default().to_lowercase();
            let applied = if files[i].real_rel.is_some() {
                Err("another [inputs] key already renames this file".to_string())
            } else {
                read_as_target(&files[i], root, output_root, &read_as.path).and_then(|t| {
                    let lower = t.project_rel.to_lowercase();
                    if lower != own && taken.contains(&lower) {
                        Err(format!("{} is already another file's name", t.project_rel))
                    } else {
                        Ok((t, lower))
                    }
                })
            };
            match applied {
                Ok((t, lower)) => {
                    taken.insert(lower);
                    let f = &mut files[i];
                    f.real_rel = Some(std::mem::replace(&mut f.rel, t.rel));
                    f.game_path = t.game_path;
                    f.output = t.output;
                }
                Err(reason) => warnings.push(
                    Warning::new(
                        Code::InAliasInvalid,
                        format!("[inputs.\"{key}\"] ignored: {reason}"),
                    )
                    .with_data(serde_json::json!({
                        "key": key,
                        "as": read_as.path,
                        "reason": reason,
                    })),
                ),
            }
        }
    }
    warnings
}

/// Where an alias puts a file, or why it cannot.
struct ReadAsTarget {
    /// '/'-separated, relative to the project root, with the file's own extension.
    project_rel: String,
    rel: PathBuf,
    game_path: String,
    output: PathBuf,
}

/// Whether the engine refuses `alias` for the file at project-relative path `rel` whatever the other files are named:
/// the part of `read_as_target` that needs no folder. The GUI uses it to find the alias in use (Note NW3).
pub fn read_as_refused(alias: &str, rel: &str) -> bool {
    read_as_name(alias, rel).is_err()
}

/// The name `alias` gives the file at project-relative path `rel`, with the file's own extension, which the alias may leave
/// out; or why it gives none ([`read_as_refused`]).
pub fn read_as_name(alias: &str, rel: &str) -> Result<String, String> {
    let ext = Path::new(rel).extension().unwrap_or_default();
    read_as_path(alias, &ext.to_string_lossy())
}

/// `alias` as a '/'-separated path with the file's own extension `real_ext` and no empty or `.` part, as real paths are
/// spelled, or why it names no place for the file.
fn read_as_path(alias: &str, real_ext: &str) -> Result<String, String> {
    use std::path::Component;
    let alias = alias.trim().replace('\\', "/");
    let as_path = Path::new(&alias);
    if alias.is_empty() || alias.ends_with('/') || as_path.file_stem().is_none() {
        return Err("the alias names no file".into());
    }
    if alias.starts_with('/') || as_path.is_absolute() || alias.contains(':') {
        return Err("an alias is relative to the folder holding sdc.toml".into());
    }
    let mut parts = vec![];
    for c in as_path.components() {
        match c {
            Component::Normal(part) => parts.push(part.to_string_lossy()),
            Component::CurDir => {}
            _ => return Err("an alias cannot leave the folder holding sdc.toml (..)".into()),
        }
    }
    let typed_ext = ext_lower(as_path);
    let alias = parts.join("/");
    if typed_ext == real_ext.to_ascii_lowercase() {
        Ok(alias)
    } else if is_input_ext(&typed_ext) {
        Err(format!(
            "an alias keeps the file's own extension (.{real_ext}, not .{typed_ext})"
        ))
    } else {
        Ok(format!("{alias}.{real_ext}"))
    }
}

fn read_as_target(
    f: &InputFile,
    root: &Path,
    output_root: &Path,
    alias: &str,
) -> Result<ReadAsTarget, String> {
    let real_ext = f.path.extension().unwrap_or_default();
    let with_ext = read_as_path(alias, &real_ext.to_string_lossy())?;
    // The folder the file was found in: its path less the components of its rel.
    let mut found_in = crate::overrides::absolute_or_same(&f.path);
    for _ in f.rel.components() {
        found_in.pop();
    }
    let abs = crate::overrides::absolute_or_same(root).join(&with_ext);
    // Backlog T19: component by component and case-insensitively (Windows paths), keeping the remainder's case.
    let fold = |c: std::path::Component| c.as_os_str().to_string_lossy().to_lowercase();
    let mut under = abs.components();
    for c in found_in.components() {
        if under.next().map(fold) != Some(fold(c)) {
            return Err("the alias is outside the folder the file was found in".into());
        }
    }
    let rel = under.as_path().to_path_buf();
    Ok(ReadAsTarget {
        project_rel: with_ext,
        game_path: game_path(&abs, &rel),
        output: output_root.join(&rel).with_extension("dds"),
        rel,
    })
}

/// Spec §3.7, §4.4: an input whose stem ends in a preset suffix alias or an exporter vocabulary term is
/// written under its Skyrim name: `iron_rmaosultrahigh.png` → `iron_rmaos.dds`, `iron_normalgl.png` →
/// `iron_n.dds`, `iron_basecolor.png` → `iron.dds`. Raw packing inputs keep their name (they are never
/// written on their own). Only `output` changes; `rel` and `game_path` keep the source name, so rule globs
/// match what is on disk. Run before grouping.
pub fn canonicalise_outputs(files: &mut [InputFile], aliases: &BTreeMap<String, String>) {
    use crate::group::{split_suffix_with, vocab_of, VocabRole};
    for f in files {
        let stem = f
            .rel
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let split = split_suffix_with(&stem, aliases);
        let suffixed = || {
            split
                .suffix
                .as_ref()
                .map(|c| format!("{}_{c}.dds", split.base))
        };
        let name = match (&split.alias, vocab_of(&stem)) {
            (Some(_), _) => suffixed(),
            (None, Some(v)) => match v.role {
                VocabRole::PackingInput(_) => None,
                VocabRole::Colour => Some(format!("{}.dds", split.base)),
                VocabRole::Normal(_) | VocabRole::Emissive | VocabRole::CoatColour => suffixed(),
            },
            // Note CO: a generated §6.1 member writes its role's output (`rock_p_generated` → `rock_p.dds`).
            (None, None) if crate::group::is_generated(&stem) => suffixed(),
            (None, None) => None,
        };
        if let Some(n) = name {
            f.output.set_file_name(n);
        }
    }
}
