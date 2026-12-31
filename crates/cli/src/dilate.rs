//! `sdc dilate`: fills the texels outside a `_matid` or `_uvmask` mask by push-pull, keeping the masked texels as
//! they are (Note IB).
use crate::args::{DilateArgs, DilateKind};
use crate::files::{self, encode_png};
use crate::not_written::{existing, same_output, Claims, OVERWRITE_HINT};
use engine::api::EngineError;
use engine::config::{Category, Subtype, Target};
use engine::presets::{AlphaContent, PresetRegistry};
use engine::publish::{self, Claim, NotWritten, Observation, Outcome};
use engine::suggest::{suggest, SuggestContext};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

/// How an input's texels are filled.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// Colour in sRGB: decoded, filled in linear light, encoded.
    Srgb,
    /// A normal map: filled as stored, the filled texels renormalised.
    Normal,
    /// Filled as stored.
    Data,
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

fn is_image(p: &Path) -> bool {
    p.extension().is_some_and(|e| {
        ["png", "tga", "tif", "tiff"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

/// The input images a PATTERN names: a file, a folder, or a glob on disk; skipped names removed.
/// Returns them and the folders that could not be listed to their end and may hold an input.
fn expand(pat: &str, recursive: bool) -> (BTreeSet<PathBuf>, files::Unread) {
    let (mut found, unread) = expand_except(pat, recursive, &["dilated"], &is_image);
    found.retain(|p| {
        let stem = p.file_stem().unwrap_or_default().to_string_lossy();
        !stem.rsplit_once('_').is_some_and(|(_, suffix)| {
            suffix.eq_ignore_ascii_case("matid") || suffix.eq_ignore_ascii_case("uvmask")
        })
    });
    (found, unread)
}

/// Skip default output folders even when a glob names a file inside one.
pub fn expand_except(
    pat: &str,
    recursive: bool,
    folders: &[&str],
    wanted: &dyn Fn(&Path) -> bool,
) -> (BTreeSet<PathBuf>, files::Unread) {
    let enter = |dir: &Path, root: &Path| !in_output(&dir.join("_"), root, folders);
    let (root, mut found, mut unread) = files::expand(pat, recursive, &enter, wanted);
    found.retain(|p| !in_output(p, &root, folders));
    unread.retain(|(dir, _)| enter(dir, &root));
    (found, unread)
}

/// The mask beside `src`: `<base>_matid.(png|tga|tif|tiff)`, then `<base>_uvmask.png`, for the stem minus its texture
/// suffix as the engine reads it, then for the full stem.
fn find_mask(src: &Path) -> Option<PathBuf> {
    let stem = src.file_stem()?.to_string_lossy().into_owned();
    let dir = src.parent().unwrap_or(Path::new("."));
    let mut bases = vec![engine::group::base_of(&stem)];
    if bases[0] != stem {
        bases.push(stem);
    }
    bases.iter().find_map(|b| {
        ["png", "tga", "tif", "tiff"]
            .iter()
            .map(|e| format!("{b}_matid.{e}"))
            .chain([format!("{b}_uvmask.png")])
            .map(|n| dir.join(n))
            .find(|p| p.is_file())
    })
}

/// The fill kind of a file stem, and what to call it in the output. `--kind` decides for every input (Note NS21);
/// otherwise a stem with no known suffix is read as a lone file, a colour map, and one the engine gives no sub-type is
/// filled as stored.
fn kind_of(stem: &str, reg: &PresetRegistry, forced: Option<DilateKind>) -> (Kind, String) {
    if let Some(k) = forced {
        let kind = match k {
            DilateKind::Colour => Kind::Srgb,
            DilateKind::Normal => Kind::Normal,
            DilateKind::Data => Kind::Data,
        };
        return (kind, "kind from --kind".into());
    }
    let suffix = engine::group::split_vocab(stem)
        .and_then(|(_, v)| v.canonical())
        .or_else(|| engine::group::split_suffix(stem).1);
    let set = BTreeSet::new();
    let sug = suggest(&SuggestContext {
        target: Target::Vanilla,
        suffix: suffix.as_deref(),
        game_path: stem,
        set_suffixes: &set,
        alpha: AlphaContent::None,
        is_float: false,
        advanced_skin: false,
        may_wait: false,
    });
    let Some(st) = sug.first().map(|s| s.subtype) else {
        return (Kind::Data, "no type from the name, filled as stored".into());
    };
    let kind = if st.category() == Category::Normal
        && !matches!(st, Subtype::CoatNormal | Subtype::SkinWet)
    {
        Kind::Normal
    } else if reg.base_profile(Target::Vanilla, st).color.content
        == engine::config::ColorContent::Srgb
    {
        Kind::Srgb
    } else {
        Kind::Data
    };
    (kind, st.id().to_owned())
}

/// Where a mask texel counts: `_uvmask` images at 255, any other mask where R, G or B is above 0.
fn valid_of(mask: &engine::image::Rgba32F, uv: bool) -> Vec<bool> {
    mask.px
        .iter()
        .map(|p| {
            if uv {
                p[0] >= 1.0
            } else {
                p[..3].iter().any(|&v| v > 0.0)
            }
        })
        .collect()
}

/// The PNG colour type of `channels` samples of `depth` bits.
fn png_type(channels: u8, depth: u8) -> Result<image::ExtendedColorType, String> {
    use image::ExtendedColorType as E;
    Ok(match (channels, depth) {
        (1, 8) => E::L8,
        (2, 8) => E::La8,
        (3, 8) => E::Rgb8,
        (4, 8) => E::Rgba8,
        (1, 16) => E::L16,
        (2, 16) => E::La16,
        (3, 16) => E::Rgb16,
        (4, 16) => E::Rgba16,
        _ => {
            return Err(format!(
                "{channels} channels at {depth} bits is not handled"
            ))
        }
    })
}

/// One output per input, in a flat --out or a folder beside the input.
pub struct Copies<'a> {
    pub out: Option<&'a Path>,
    pub folder: &'static str,
    pub extension: &'static str,
    pub overwrite: bool,
}

impl Copies<'_> {
    fn dest_of(&self, src: &Path, stem: &str) -> PathBuf {
        let name = format!("{stem}.{}", self.extension);
        match self.out {
            Some(o) => o.join(name),
            None => src
                .parent()
                .unwrap_or(Path::new("."))
                .join(self.folder)
                .join(name),
        }
    }
}

/// The images to process, from every spelling in the order the patterns named them, each with its real path (`None`
/// where it can't be found) and its output. A real file is processed once, under its first such spelling (as RK5). Its
/// place among the others, which decides who writes a shared output, is that spelling's in sorted order, or that of an
/// earlier dropped one that leads to the same output (Note SF1).
fn order(spellings: Vec<(PathBuf, Option<PathBuf>, PathBuf)>) -> Vec<PathBuf> {
    // (place, spelling, output)
    let mut images: Vec<(PathBuf, PathBuf, PathBuf)> = vec![];
    let mut real_at = HashMap::new();
    for (spelling, real, dest) in spellings {
        match real.map(|real| *real_at.entry(real).or_insert(images.len())) {
            Some(at) if at < images.len() => {
                let (place, _, first) = &mut images[at];
                if spelling < *place && same_output(first, &dest) {
                    *place = spelling;
                }
            }
            _ => images.push((spelling.clone(), spelling, dest)),
        }
    }
    images.sort();
    images
        .into_iter()
        .map(|(_, spelling, _)| spelling)
        .collect()
}

/// A folder at the output is a write failure (spec C4, FS-C3), not a file to retry with `--overwrite`.
pub fn folder_at(dest: &Path) -> Result<(), (i32, String)> {
    if dest.is_dir() {
        return Err((
            3,
            format!("{}: {} is a folder", dest.display(), dest.display()),
        ));
    }
    Ok(())
}

/// What `dest` holds that `src` must not write over, looked at before the encode: `Ok(Some)` is a file kept without
/// `--overwrite`, `Err((code, message))` what `--overwrite` would not change. `inputs` are the run's images and masks, canonicalized;
/// `unread` is the first folder or file the run could not read: any file that is there may then be an input it did not see
/// (Note RX3).
pub fn kept_at(
    src: &Path,
    dest: &Path,
    overwrite: bool,
    inputs: &HashSet<PathBuf>,
    unread: Option<&Path>,
) -> Result<Option<NotWritten>, (i32, String)> {
    folder_at(dest)?;
    // Note HS10: no output replaces any input of the run (or the explicit mask), `--overwrite` or not. Before the
    // exists check, so such an output is never offered `--overwrite` (Note NW6).
    // One that can't be looked up counts as there.
    let there = !matches!(dest.try_exists(), Ok(false));
    let real = files::resolve(dest);
    if real.as_ref().is_ok_and(|d| inputs.contains(d)) {
        return Err((
            1,
            format!(
                "{}: the output {} would replace an input of this run",
                src.display(),
                dest.display()
            ),
        ));
    }
    if let Some(dir) = unread.filter(|_| there) {
        return Err((
            1,
            format!(
                "{}: the output {} is there already and may be an input of this run, since {dir} could not be read: \
                 fix the access to {dir} and run again",
                src.display(),
                dest.display(),
                dir = dir.display()
            ),
        ));
    }
    if let (true, Err(e)) = (there, real) {
        return Err((
            1,
            format!(
                "{}: the output {} is there already and may be an input of this run, since its real path can't be \
                 found ({e})",
                src.display(),
                dest.display()
            ),
        ));
    }
    Ok((dest.exists() && !overwrite).then(|| existing(dest)))
}

/// Publish an encoded image at `dest` (spec C4). `first` is what `dest` held before the encode. A file that appeared
/// since is kept (`AppearedDuringExport`); under `--overwrite` any file seen in `first` is replaced, unless it changed
/// since. With `no_clobber` any file found there is kept, whatever `first` saw. `Ok(None)` means written.
pub fn write_output(
    dest: &Path,
    bytes: &[u8],
    overwrite: bool,
    no_clobber: bool,
    first: Observation,
) -> Result<Option<NotWritten>, String> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let claim = Claim {
        any: overwrite,
        no_clobber,
        ..Claim::default()
    };
    match publish::publish(dest, bytes, &claim, Some(first)) {
        Ok(Outcome::Done { .. }) => Ok(None),
        Ok(Outcome::NotWritten(nw)) => Ok(Some(nw)),
        // `publish` names the path in its errors.
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
thread_local! {
    static ENCODE_START: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Test seam: run `f` in `process` (and `sdc png`'s `write`) after the destination was observed and before the image is
/// encoded.
#[cfg(test)]
#[must_use = "the hook is removed when this guard drops"]
pub struct EncodeHook;

#[cfg(test)]
impl Drop for EncodeHook {
    fn drop(&mut self) {
        ENCODE_START.with(|h| *h.borrow_mut() = None);
    }
}

#[cfg(test)]
pub fn on_encode_start(f: impl Fn() + 'static) -> EncodeHook {
    ENCODE_START.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    EncodeHook
}

#[cfg(test)]
thread_local! {
    /// Whole-image pixel copies `process` made on this thread.
    static PIXEL_COPIES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub fn encode_start() {
    #[cfg(test)]
    ENCODE_START.with(|h| {
        if let Some(f) = &*h.borrow() {
            f();
        }
    });
}

/// The outcome of editing one image. A preview reserves its output just as a write would.
pub enum Edit {
    Write(Vec<u8>, String),
    Preview(String),
}

fn process(
    src: &Path,
    stem: &str,
    dest: &Path,
    mask: Option<&Path>,
    a: &DilateArgs,
    reg: &PresetRegistry,
) -> Result<Edit, (i32, String)> {
    let skip = |m: String| (1, format!("{}: {m}", src.display()));
    let (img, info) = engine::load::load_image(src).map_err(|e| (1, e.to_string()))?;
    if info.is_float || !matches!(info.bit_depth, 8 | 16) {
        // shortcut: float images (a 32-bit TIFF) are refused, add them when a float push-pull is wanted.
        let what = if info.is_float {
            format!("a {}-bit float image", info.bit_depth)
        } else {
            format!("a {}-bit image", info.bit_depth)
        };
        return Err(skip(format!(
            "{what} is refused: dilate reads 8- and 16-bit images"
        )));
    }
    let mask_path = mask.ok_or_else(|| {
        skip(format!(
            "no mask: put {stem}_matid.png (or the base's _matid or _uvmask) beside it, or pass --mask"
        ))
    })?;
    let (mask, _) = engine::load::load_image(mask_path).map_err(|e| (1, e.to_string()))?;
    if (mask.width, mask.height) != (img.width, img.height) {
        return Err(skip(format!(
            "the mask {} is {}x{}, the image {}x{}",
            mask_path.display(),
            mask.width,
            mask.height,
            img.width,
            img.height
        )));
    }
    let uv = mask_path.file_stem().is_some_and(|s| {
        s.to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("_uvmask")
    });
    let valid = valid_of(&mask, uv);
    encode_start();
    let (kind, what) = kind_of(stem, reg, a.kind);

    // The colour map's valid texels must come back as decoded, not through the linear round trip; the others are
    // never written by the fill, so work holds them.
    let orig = (kind == Kind::Srgb).then(|| {
        #[cfg(test)]
        PIXEL_COPIES.with(|n| n.set(n.get() + 1));
        img.px.clone()
    });
    let mut work = img;
    if kind == Kind::Srgb {
        for p in &mut work.px {
            for c in &mut p[..3] {
                *c = engine::ops::srgb_to_linear(*c);
            }
        }
    }
    if !engine::dilate::push_pull_fill(&mut work, &valid) {
        return Err(skip(format!(
            "the mask {} marks no texel",
            mask_path.display()
        )));
    }
    let max = if info.bit_depth == 16 {
        65535.0f32
    } else {
        255.0
    };
    let valid_px = orig.as_deref().unwrap_or(&work.px);
    let code = |v: f32| (v * max).round().clamp(0.0, max) as u16;
    let mut codes = Vec::with_capacity(work.px.len() * info.channels as usize);
    for (i, ok) in valid.iter().enumerate() {
        // masked texels keep their decoded sample (k / max, exact to the code); only filled ones are re-encoded
        let mut p = if *ok { valid_px[i] } else { work.px[i] };
        if !ok {
            match kind {
                Kind::Srgb => {
                    for c in &mut p[..3] {
                        *c = engine::ops::linear_to_srgb(*c);
                    }
                }
                Kind::Normal if info.channels >= 3 => {
                    let n = [p[0] * 2.0 - 1.0, p[1] * 2.0 - 1.0, p[2] * 2.0 - 1.0];
                    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    let n = if len > 1e-6 {
                        n.map(|v| v / len)
                    } else {
                        [0.0, 0.0, 1.0]
                    };
                    for (c, v) in p.iter_mut().zip(n) {
                        *c = v * 0.5 + 0.5;
                    }
                }
                _ => {}
            }
        }
        match info.channels {
            1 => codes.push(code(p[0])),
            2 => codes.extend([code(p[0]), code(p[3])]),
            3 => codes.extend([code(p[0]), code(p[1]), code(p[2])]),
            _ => codes.extend(p.map(code)),
        }
    }
    let samples: Vec<u8> = if info.bit_depth == 8 {
        codes.iter().map(|&c| c as u8).collect()
    } else {
        codes.iter().flat_map(|c| c.to_ne_bytes()).collect()
    };
    let bytes = png_type(info.channels, info.bit_depth)
        .and_then(|ct| encode_png(&samples, work.width, work.height, ct))
        .map_err(|e| (3, format!("{}: {e}", dest.display())))?;
    let filled = valid.iter().filter(|v| !**v).count();
    let used = match kind {
        Kind::Srgb => "colour",
        // Below three channels nothing was renormalised (Note NS21).
        Kind::Normal if info.channels >= 3 => "normal",
        _ => "data",
    };
    Ok(Edit::Write(
        bytes,
        format!(
            "wrote {}: {what}, filled as {used}, mask {}, filled {filled} of {} texels",
            dest.display(),
            mask_path.display(),
            valid.len()
        ),
    ))
}

/// Exit codes: 0 every input written; 1 some input wrote nothing (a folder that cannot be listed, a name that is not
/// valid Unicode, no mask, size mismatch, float, an output that would replace an input, exists without `--overwrite` or
/// changed while it was encoded); 2 a usage error, including patterns that match no image; 3 a write failed. Files kept
/// are listed after the run.
pub fn run(a: DilateArgs) -> Result<i32, EngineError> {
    let (code, kept) = collect(a)?;
    crate::not_written::print(&kept, OVERWRITE_HINT);
    Ok(code)
}

fn collect(a: DilateArgs) -> Result<(i32, Vec<NotWritten>), EngineError> {
    let copies = Copies {
        out: a.out.as_deref(),
        folder: "dilated",
        extension: "png",
        overwrite: a.overwrite,
    };
    let (sources, mut batch) = discover(
        copies,
        &a.patterns,
        a.recursive,
        expand,
        "image",
        "give image files, folders or globs; _matid and _uvmask images and the dilated \
         folder are never inputs",
    )?;
    let reg = PresetRegistry::builtin().map_err(|e| EngineError::Fatal(e.to_string()))?;
    // Each image's mask is picked before the first write, and protected as an input is (Note SF4).
    let images: Vec<(PathBuf, Option<PathBuf>)> = sources
        .into_iter()
        .map(|src| {
            let mask = a.mask.clone().or_else(|| find_mask(&src));
            (src, mask)
        })
        .collect();
    let mut asked = HashSet::new();
    for m in images.iter().filter_map(|(_, mask)| mask.as_ref()) {
        if !asked.insert(m) {
            continue;
        }
        match files::resolve(m) {
            Ok(real) => {
                batch.inputs.insert(real);
            }
            Err(e) => {
                let line = format!("{}: {e}", m.display());
                err!("{line}");
                batch.reported.insert(line);
                batch.code = 1;
                batch.unread.get_or_insert(m.clone());
            }
        }
    }
    for (src, mask) in images {
        batch.one(&src, |stem, dest| {
            process(&src, stem, dest, mask.as_deref(), &a, &reg)
        });
    }
    Ok(batch.finish())
}

/// The run's input protection and output claims. Pixel buffers live for one edit.
pub struct Batch<'a> {
    copies: Copies<'a>,
    inputs: HashSet<PathBuf>,
    unread: Option<PathBuf>,
    reported: HashSet<String>,
    claims: Claims,
    kept: Vec<NotWritten>,
    code: i32,
}

/// Resolve every input before the first write, including aliases of later inputs.
pub fn discover<'a>(
    copies: Copies<'a>,
    patterns: &[String],
    recursive: bool,
    expand: impl Fn(&str, bool) -> (BTreeSet<PathBuf>, files::Unread),
    what: &str,
    hint: &str,
) -> Result<(Vec<PathBuf>, Batch<'a>), EngineError> {
    let mut found = vec![];
    let mut spelled = HashSet::new();
    let mut missed = false;
    let mut unread = None;
    for p in patterns {
        let (files, unlisted) = expand(p, recursive);
        for (dir, error) in unlisted {
            err!("{}: {error}", dir.display());
            missed = true;
            unread.get_or_insert(dir);
        }
        if files.is_empty() {
            err!("{p}: no {what} matches");
            missed = true;
        }
        for f in files {
            if !spelled.insert(f.clone()) {
                continue;
            }
            let real = match files::resolve(&f) {
                Ok(real) => Some(real),
                Err(e) => {
                    err!("{}: {e}", f.display());
                    missed = true;
                    unread.get_or_insert(f.clone());
                    None
                }
            };
            // A name that is not Unicode writes nothing, so its lossy stem only places it.
            let stem = f.file_stem().unwrap_or_default().to_string_lossy();
            let dest = copies.dest_of(&f, &stem);
            found.push((f, real, dest));
        }
    }
    if found.is_empty() {
        return Err(EngineError::Usage(format!(
            "no {what} matches {}: {hint}",
            patterns.join(" ")
        )));
    }
    let inputs: HashSet<PathBuf> = found
        .iter()
        .filter_map(|(_, real, _)| real.clone())
        .collect();
    Ok((
        order(found),
        Batch {
            copies,
            inputs,
            unread,
            reported: HashSet::new(),
            claims: Claims::default(),
            kept: vec![],
            code: i32::from(missed),
        },
    ))
}

impl Batch<'_> {
    pub fn error(&mut self, code: i32, message: String) {
        if !self.reported.contains(&message) {
            err!("{message}");
        }
        self.code = self.code.max(code);
    }

    pub fn one(
        &mut self,
        src: &Path,
        edit: impl FnOnce(&str, &Path) -> Result<Edit, (i32, String)>,
    ) {
        if let Err((code, message)) = self.try_one(src, edit) {
            self.error(code, message);
        }
    }

    fn try_one(
        &mut self,
        src: &Path,
        edit: impl FnOnce(&str, &Path) -> Result<Edit, (i32, String)>,
    ) -> Result<(), (i32, String)> {
        let stem = files::stem_of(src).map_err(|e| (1, e))?;
        let dest = self.copies.dest_of(src, stem);
        // Before the claims, which would list the folder as a file kept.
        folder_at(&dest)?;
        if self.claims.skip(src, &dest, &mut self.kept) {
            self.code = self.code.max(1);
            return Ok(());
        }
        let overwrite = self.copies.overwrite;
        // Dilate needs neither the image nor its mask for a kept output (Note SF2).
        if let Some(nw) = kept_at(src, &dest, overwrite, &self.inputs, self.unread.as_deref())? {
            self.keep(src, nw);
            return Ok(());
        }
        let first = publish::observe(&dest);
        let line = match edit(stem, &dest)? {
            Edit::Preview(line) => line,
            Edit::Write(bytes, line) => {
                if let Some(nw) =
                    write_output(&dest, &bytes, overwrite, self.unread.is_some(), first)
                        .map_err(|e| (3, e))?
                {
                    self.keep(src, nw);
                    return Ok(());
                }
                line
            }
        };
        self.claims.wrote(&dest, src);
        out!("{line}");
        Ok(())
    }

    fn keep(&mut self, src: &Path, nw: NotWritten) {
        self.claims.kept(&nw.path, src, &nw);
        self.kept.push(nw);
        self.code = self.code.max(1);
    }

    pub fn finish(self) -> (i32, Vec<NotWritten>) {
        (self.code, self.kept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::publish::NotWrittenReason;

    /// `<root>/foo_p.png` (4x4, 8-bit gray) with its `foo_matid.png` (left half valid), and the args to dilate it.
    fn foo_run(root: &Path, overwrite: bool) -> DilateArgs {
        image::GrayImage::from_fn(4, 4, |_, _| image::Luma([90]))
            .save(root.join("foo_p.png"))
            .unwrap();
        image::GrayImage::from_fn(4, 4, |x, _| image::Luma([if x < 2 { 255 } else { 0 }]))
            .save(root.join("foo_matid.png"))
            .unwrap();
        DilateArgs {
            patterns: vec![root.join("foo_p.png").to_string_lossy().into_owned()],
            recursive: false,
            mask: None,
            out: Some(root.join("out")),
            overwrite,
            kind: None,
        }
    }

    /// Only a colour map (sRGB, converted to linear before the fill) keeps a copy of the decoded pixels, to give its
    /// valid texels back exactly; a data or normal map reads them from the filled image, which never writes them.
    #[test]
    fn only_a_colour_map_copies_the_image() {
        for (name, copies) in [("foo_p.png", 0), ("foo_n.png", 0), ("foo_d.png", 1)] {
            let d = tempfile::tempdir().unwrap();
            let mut a = foo_run(d.path(), false);
            std::fs::rename(d.path().join("foo_p.png"), d.path().join(name)).unwrap();
            a.patterns = vec![d.path().join(name).to_string_lossy().into_owned()];
            PIXEL_COPIES.with(|n| n.set(0));
            assert_eq!(run(a).unwrap(), 0, "{name}");
            assert_eq!(PIXEL_COPIES.with(std::cell::Cell::get), copies, "{name}");
            assert!(d.path().join("out").join(name).exists(), "{name} written");
        }
    }

    /// Catches `exists()` then `write_atomic` for a new output: the file that appeared while encoding is replaced.
    #[test]
    fn an_output_that_appears_while_encoding_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("foo_p.png");
        let q = dest.clone();
        let _h = publish::on_before_swap(&dest, move || std::fs::write(&q, b"late").unwrap());
        let r = write_output(&dest, b"png", false, false, Observation::Absent).unwrap();
        assert_eq!(r.unwrap().reason, NotWrittenReason::AppearedDuringExport);
        assert_eq!(std::fs::read(&dest).unwrap(), b"late");
    }

    /// Catches a command that observes the destination after encoding (a helper given `first` cannot show it):
    /// `--overwrite` would then replace a file that changed since the command began.
    #[test]
    fn an_overwrite_target_changed_while_encoding_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("out").join("foo_p.png");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"old").unwrap();
        let q = dest.clone();
        let _h = on_encode_start(move || std::fs::write(&q, b"new").unwrap());
        assert_eq!(run(foo_run(d.path(), true)).unwrap(), 1);
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
    }

    /// Catches a folder at the output taken for a file to retry with `--overwrite` (exit 1, a listed row): it is a
    /// write failure, exit 3, and nothing is listed.
    #[test]
    fn a_folder_at_the_output_is_a_write_error_not_a_listed_file() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("out").join("foo_p.png");
        std::fs::create_dir_all(&dest).unwrap();
        let (code, kept) = collect(foo_run(d.path(), false)).unwrap();
        assert_eq!(code, 3);
        assert!(kept.is_empty(), "{kept:?}");
        assert!(dest.is_dir());
    }

    /// FS-C25. Catches a refusal keyed by the exact path: the alias `rock.png` would be judged again.
    #[test]
    fn a_refusal_protects_every_case_alias_of_its_path() {
        let (rock, lower) = (Path::new("out/Rock.png"), Path::new("out/rock.png"));
        let nw = NotWritten {
            path: rock.to_path_buf(),
            reason: NotWrittenReason::AppearedDuringExport,
            disk_sha256: None,
            staged_left: None,
        };
        let mut c = Claims::default();
        c.kept(rock, Path::new("a.png"), &nw);
        let (src, held) = c.kept_by(lower).unwrap();
        assert_eq!(src, &PathBuf::from("a.png"));
        assert_eq!(held.reason, NotWrittenReason::AppearedDuringExport);
        assert!(c.kept_by(Path::new("out/other.png")).is_none());
        // The engine's key: Unicode case and either separator.
        c.kept(Path::new("out/\u{c9}.png"), Path::new("e.png"), &nw);
        assert!(c.kept_by(Path::new("out\\\u{e9}.png")).is_some());
        let mut w = Claims::default();
        w.wrote(rock, Path::new("a.png"));
        assert_eq!(
            w.written_by(lower).map(|(src, _)| src),
            Some(&PathBuf::from("a.png"))
        );
    }

    /// FS-C25. Catches an alias judged on its own: with `--overwrite`, `b/rock.png` observes the foreign `Rock.png`
    /// that appeared during the first encode and replaces it.
    #[test]
    fn an_alias_of_a_refused_output_is_listed_and_never_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("probe.txt"), b"x").unwrap();
        if !out.join("PROBE.TXT").exists() {
            eprintln!("skipped: the temp folder is case-sensitive");
            return;
        }
        let mut patterns = vec![];
        for (sub, name) in [("a", "Rock"), ("b", "rock")] {
            let dir = d.path().join(sub);
            std::fs::create_dir_all(&dir).unwrap();
            let args = foo_run(&dir, true);
            std::fs::rename(dir.join("foo_p.png"), dir.join(format!("{name}.png"))).unwrap();
            std::fs::rename(
                dir.join("foo_matid.png"),
                dir.join(format!("{name}_matid.png")),
            )
            .unwrap();
            drop(args);
            patterns.push(
                dir.join(format!("{name}.png"))
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        let foreign = out.join("Rock.png");
        let q = foreign.clone();
        let _h = on_encode_start(move || std::fs::write(&q, b"foreign").unwrap());
        let (code, kept) = collect(DilateArgs {
            patterns,
            recursive: false,
            mask: None,
            out: Some(out.clone()),
            overwrite: true,
            kind: None,
        })
        .unwrap();
        assert_eq!(code, 1);
        assert_eq!(std::fs::read(&foreign).unwrap(), b"foreign");
        let rows: Vec<_> = kept.iter().map(|k| k.path.clone()).collect();
        assert_eq!(rows, [out.join("Rock.png"), out.join("rock.png")]);
        assert_eq!(kept[1].reason, NotWrittenReason::AppearedDuringExport);
    }

    /// For each `(folder, name, ext)`: `<root>/<folder>/<name>.<ext>` (4x4, 8-bit gray) with `<name>_matid.png`
    /// (left half valid) beside it.
    fn inputs(root: &Path, files: &[(&str, &str, &str)]) {
        for (sub, name, ext) in files {
            let dir = root.join(sub);
            std::fs::create_dir_all(&dir).unwrap();
            image::GrayImage::from_fn(4, 4, |_, _| image::Luma([90]))
                .save(dir.join(format!("{name}.{ext}")))
                .unwrap();
            image::GrayImage::from_fn(4, 4, |x, _| image::Luma([if x < 2 { 255 } else { 0 }]))
                .save(dir.join(format!("{name}_matid.png")))
                .unwrap();
        }
    }

    /// Runs `patterns` with `--overwrite` while a foreign file appears at `foreign` during the first encode, and
    /// checks it survives and that both inputs' outputs are listed, the second as covered by the first refusal.
    fn alias_kept(patterns: Vec<String>, out: Option<PathBuf>, foreign: &Path, second: &Path) {
        let q = foreign.to_path_buf();
        let _h = on_encode_start(move || std::fs::write(&q, b"foreign").unwrap());
        let (code, kept) = collect(DilateArgs {
            patterns,
            recursive: false,
            mask: None,
            out,
            overwrite: true,
            kind: None,
        })
        .unwrap();
        assert_eq!(std::fs::read(foreign).unwrap(), b"foreign");
        assert_eq!(code, 1);
        let rows: Vec<_> = kept.iter().map(|k| (k.path.clone(), &k.reason)).collect();
        let appeared = &NotWrittenReason::AppearedDuringExport;
        assert_eq!(
            rows,
            [
                (foreign.to_path_buf(), appeared),
                (second.to_path_buf(), appeared)
            ]
        );
    }

    /// Catches a key that folds ASCII only: `é.png` is `É.png` on NTFS, so the second input would observe the
    /// foreign `É.png` and replace it under `--overwrite`.
    #[test]
    fn a_refusal_protects_a_unicode_case_alias() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("\u{c9}.txt"), b"x").unwrap();
        if !out.join("\u{e9}.txt").exists() {
            eprintln!("skipped: the temp folder does not fold Unicode case");
            return;
        }
        inputs(d.path(), &[("a", "\u{c9}", "png"), ("b", "\u{e9}", "png")]);
        let patterns = [("a", "\u{c9}"), ("b", "\u{e9}")]
            .iter()
            .map(|(sub, n)| {
                let p = d.path().join(sub).join(format!("{n}.png"));
                p.to_string_lossy().into_owned()
            })
            .collect();
        alias_kept(
            patterns,
            Some(out.clone()),
            &out.join("\u{c9}.png"),
            &out.join("\u{e9}.png"),
        );
    }

    /// FS-C28: `σ` and `ς` both upcase to `Σ`, so they share a claim. Catches a key that lowercases Unicode, which
    /// keeps them apart: where the folder folds them the second input replaces the foreign `σ.png` under
    /// `--overwrite`, and where it does not the second is written with no row. Either way the claim lists both.
    #[test]
    fn a_refusal_protects_a_final_sigma_alias() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        inputs(
            d.path(),
            &[("a", "\u{3c3}", "png"), ("b", "\u{3c2}", "png")],
        );
        let patterns = [("a", "\u{3c3}"), ("b", "\u{3c2}")]
            .iter()
            .map(|(sub, n)| {
                let p = d.path().join(sub).join(format!("{n}.png"));
                p.to_string_lossy().into_owned()
            })
            .collect();
        alias_kept(
            patterns,
            Some(out.clone()),
            &out.join("\u{3c3}.png"),
            &out.join("\u{3c2}.png"),
        );
    }

    /// FS-C28. Catches Unicode lowercasing, which joins `İ` (U+0130) with `i` + U+0307: NTFS keeps them as two
    /// names, so neither's claim covers the other.
    #[test]
    fn a_claim_keeps_a_dotted_capital_i_apart_from_i_with_a_dot() {
        let (dotted, combining) = (Path::new("out/\u{130}.png"), Path::new("out/i\u{307}.png"));
        let nw = NotWritten {
            path: dotted.to_path_buf(),
            reason: NotWrittenReason::AppearedDuringExport,
            disk_sha256: None,
            staged_left: None,
        };
        let mut c = Claims::default();
        c.kept(dotted, Path::new("a.png"), &nw);
        c.wrote(dotted, Path::new("a.png"));
        assert!(c.kept_by(combining).is_none());
        assert!(c.written_by(combining).is_none());
        assert!(c.kept_by(dotted).is_some() && c.written_by(dotted).is_some());
    }

    /// T910 review: on a case-sensitive folder `Rock.png` and `rock.png` are two files with one claim key. The first
    /// input writes `Rock.png`; the second is skipped for that claim, and a foreign `rock.png` at its own exact path is
    /// still listed and kept. Catches the written-claim branch skipping before the refusal is recorded.
    #[cfg(windows)]
    #[test]
    fn a_foreign_file_at_a_skipped_aliass_own_path_is_listed() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let _ = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&out)
            .arg("enable")
            .output();
        let foreign = out.join("rock.png");
        std::fs::File::create_new(&foreign)
            .and_then(|mut f| f.write_all(b"foreign"))
            .unwrap();
        // fsutil can refuse with exit code zero, so an exclusive create proves the folder holds two names.
        if let Err(e) = std::fs::File::create_new(out.join("Rock.png")) {
            eprintln!("skipped: case-sensitive folders unavailable ({e})");
            return;
        }
        std::fs::remove_file(out.join("Rock.png")).unwrap();
        inputs(d.path(), &[("a", "Rock", "png"), ("b", "rock", "png")]);
        let patterns = [("a", "Rock"), ("b", "rock")]
            .iter()
            .map(|(sub, n)| {
                let p = d.path().join(sub).join(format!("{n}.png"));
                p.to_string_lossy().into_owned()
            })
            .collect();
        let (code, kept) = collect(DilateArgs {
            patterns,
            recursive: false,
            mask: None,
            out: Some(out.clone()),
            overwrite: false,
            kind: None,
        })
        .unwrap();
        assert_eq!(code, 1);
        assert!(std::fs::read(out.join("Rock.png"))
            .unwrap()
            .starts_with(b"\x89PNG"));
        assert_eq!(std::fs::read(&foreign).unwrap(), b"foreign");
        let rows: Vec<_> = kept.iter().map(|k| (k.path.clone(), &k.reason)).collect();
        assert_eq!(rows, [(foreign, &NotWrittenReason::Unrecorded)]);
    }

    /// Control for the test above: on a case-insensitive folder `rock.png` is the `Rock.png` the first input wrote, so
    /// the skipped alias lists nothing. Catches listing every alias of a written path whose name exists.
    #[test]
    fn an_alias_of_the_file_just_written_is_not_listed() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("probe.txt"), b"x").unwrap();
        if !out.join("PROBE.TXT").exists() {
            eprintln!("skipped: the temp folder is case-sensitive");
            return;
        }
        inputs(d.path(), &[("a", "Rock", "png"), ("b", "rock", "png")]);
        let patterns = [("a", "Rock"), ("b", "rock")]
            .iter()
            .map(|(sub, n)| {
                let p = d.path().join(sub).join(format!("{n}.png"));
                p.to_string_lossy().into_owned()
            })
            .collect();
        let (code, kept) = collect(DilateArgs {
            patterns,
            recursive: false,
            mask: None,
            out: Some(out.clone()),
            overwrite: false,
            kind: None,
        })
        .unwrap();
        assert_eq!(code, 1, "the alias wrote nothing");
        assert!(kept.is_empty(), "{kept:?}");
        assert!(std::fs::read(out.join("Rock.png"))
            .unwrap()
            .starts_with(b"\x89PNG"));
    }

    /// Runs `files` (made by `inputs`, in this order) into `out` without `--overwrite`, with `between` run during the
    /// second input's encode, after the first input's output was written.
    fn run_with_between(
        root: &Path,
        out: &Path,
        files: &[(&str, &str, &str)],
        between: impl Fn() + 'static,
    ) -> (i32, Vec<NotWritten>) {
        inputs(root, files);
        let patterns = files
            .iter()
            .map(|(sub, n, ext)| {
                let p = root.join(sub).join(format!("{n}.{ext}"));
                p.to_string_lossy().into_owned()
            })
            .collect();
        let calls = std::cell::Cell::new(0);
        let _h = on_encode_start(move || {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                between();
            }
        });
        collect(DilateArgs {
            patterns,
            recursive: false,
            mask: None,
            out: Some(out.to_path_buf()),
            overwrite: false,
            kind: None,
        })
        .unwrap()
    }

    /// FS-C34 (T11 r1 review): the written claim is the file written, by identity. `a/foo.png` writes `out/foo.png`;
    /// during the next input's encode another program replaces that file with its own; `c/foo.png` goes to the same
    /// path and is skipped for the claim, and the replacement is listed and kept. Catches a claim that trusts the path
    /// (or whatever file the path names now): the foreign file would be skipped with no row.
    #[test]
    fn a_file_put_in_place_of_a_written_output_is_listed() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let dest = out.join("foo.png");
        let q = dest.clone();
        let files = [
            ("a", "foo", "png"),
            ("b", "bar", "png"),
            ("c", "foo", "png"),
        ];
        let (code, kept) = run_with_between(d.path(), &out, &files, move || {
            // Written beside it, then renamed over it, so the new file never reuses the old one's id (an inode a
            // delete freed can come back at once on some file systems).
            let tmp = q.with_file_name("foreign.tmp");
            std::fs::write(&tmp, b"foreign").unwrap();
            std::fs::rename(&tmp, &q).unwrap();
        });
        assert_eq!(code, 1);
        assert_eq!(std::fs::read(&dest).unwrap(), b"foreign");
        let rows: Vec<_> = kept.iter().map(|k| (k.path.clone(), &k.reason)).collect();
        assert_eq!(rows, [(dest, &NotWrittenReason::Unrecorded)]);
    }

    #[cfg(windows)]
    fn file_link(target: &Path, link: &Path) -> std::io::Result<()> {
        std::os::windows::fs::symlink_file(target, link)
    }

    #[cfg(not(windows))]
    fn file_link(target: &Path, link: &Path) -> std::io::Result<()> {
        std::os::unix::fs::symlink(target, link)
    }

    /// FS-C34 (T11 r1 review): a link is not the file it points at. `a/σ.png` writes `out/σ.png`; during the next
    /// input's encode a symbolic link `out/ς.png` to it appears (`σ` and `ς` share a claim key, FS-C28, but are two
    /// names on a volume that does not fold them); `c/ς.png` is skipped for the claim, and the link is listed and kept.
    /// Catches an identity check that follows links.
    #[test]
    fn a_link_to_a_written_output_is_listed() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let probe = out.join("\u{3c3}.txt");
        std::fs::write(&probe, b"x").unwrap();
        if out.join("\u{3c2}.txt").exists() {
            eprintln!("skipped: the temp folder folds the two sigmas into one name");
            return;
        }
        if let Err(e) = file_link(&probe, &out.join("probe link.txt")) {
            assert!(
                cfg!(windows) && e.raw_os_error() == Some(1314),
                "cannot create symbolic link: {e}"
            );
            eprintln!("skipped: missing privilege to create a symbolic link ({e})");
            return;
        }
        let (written, link) = (out.join("\u{3c3}.png"), out.join("\u{3c2}.png"));
        let (t, l) = (written.clone(), link.clone());
        let files = [
            ("a", "\u{3c3}", "png"),
            ("b", "bar", "png"),
            ("c", "\u{3c2}", "png"),
        ];
        let (code, kept) = run_with_between(d.path(), &out, &files, move || {
            file_link(&t, &l).unwrap();
        });
        assert_eq!(code, 1);
        assert!(link.is_symlink(), "the link is kept");
        let rows: Vec<_> = kept.iter().map(|k| (k.path.clone(), &k.reason)).collect();
        assert_eq!(rows, [(link, &NotWrittenReason::Unrecorded)]);
    }

    /// Catches a key that keeps the separators as spelled: `set/a/Rock.png` and `set\a\Rock.tga` both go to
    /// `set\a\dilated\Rock.png`, so the second input would replace the foreign file the first one refused.
    #[cfg(windows)]
    #[test]
    fn a_refusal_protects_a_separator_alias() {
        let d = tempfile::tempdir().unwrap();
        inputs(
            d.path(),
            &[("set/a", "Rock", "png"), ("set/a", "Rock", "tga")],
        );
        let root = d.path().display();
        let patterns = vec![
            format!("{root}/set/a/Rock.png"),
            format!("{root}\\set\\a\\Rock.tga"),
        ];
        let dest = d
            .path()
            .join("set")
            .join("a")
            .join("dilated")
            .join("Rock.png");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        alias_kept(patterns, None, &dest, &dest);
    }

    /// `way` is a junction to `a`. The first input writes `a/dilated/rock.png`; while the next one is encoded that
    /// folder is moved away. Catches a claim that resolves only a parent that is still there: `way/rock.tga` would
    /// make the folder again and write its own picture there.
    #[test]
    fn a_claim_outlives_the_removal_of_its_folder() {
        let d = tempfile::tempdir().unwrap();
        let files = [
            ("a", "rock", "png"),
            ("a", "rock", "tga"),
            ("b", "bar", "png"),
        ];
        inputs(d.path(), &files);
        let (a, way) = (d.path().join("a"), d.path().join("way"));
        junction(&way, &a);
        let (from, to) = (a.join("dilated"), d.path().join("moved"));
        let calls = std::cell::Cell::new(0);
        let (f, t) = (from.clone(), to.clone());
        let _h = on_encode_start(move || {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                std::fs::rename(&f, &t).unwrap();
            }
        });
        let patterns = [
            a.join("rock.png"),
            d.path().join("b").join("bar.png"),
            way.join("rock.tga"),
        ]
        .map(|p| p.to_string_lossy().into_owned());
        let (code, kept) = collect(DilateArgs {
            patterns: patterns.into(),
            recursive: false,
            mask: None,
            out: None,
            overwrite: true,
            kind: None,
        })
        .unwrap();
        assert!(to.join("rock.png").exists(), "guard: the folder was moved");
        assert_eq!((code, kept.len()), (1, 0), "{kept:?}");
        assert!(!from.exists(), "the second input wrote nothing");
    }

    /// `σ` and `ς` share a claim. Judged by the claim first, the folder at `ς.png` is listed as a file to overwrite
    /// (exit 1).
    #[test]
    fn a_folder_at_the_output_is_exit_3_though_its_claim_is_held() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let theirs = out.join("\u{3c3}.png");
        std::fs::write(&theirs, b"theirs").unwrap();
        if std::fs::create_dir(out.join("\u{3c2}.png")).is_err() {
            eprintln!("skipped: the temp folder folds the two sigmas into one name");
            return;
        }
        let files = [("a", "\u{3c3}", "png"), ("b", "\u{3c2}", "png")];
        let (code, kept) = run_with_between(d.path(), &out, &files, || {});
        assert_eq!(code, 3);
        let rows: Vec<_> = kept.iter().map(|k| k.path.clone()).collect();
        assert_eq!(rows, [theirs]);
    }

    /// HS10: the folder that can't be listed could be the way to any file that is there: `out` itself, a folder it holds a
    /// junction to, or an unrelated one. Catches a guard that compares paths, and one that keeps new files out too.
    #[test]
    fn nothing_there_is_replaced_once_a_folder_cannot_be_read() {
        for (unread, out) in [("out", "out"), ("tex", "tex/maps"), ("tex", "out")] {
            let d = tempfile::tempdir().unwrap();
            let rock = [("src", "rock", "tga"), ("src", "new", "tga")];
            inputs(d.path(), &rock);
            let [unread, out] =
                [unread, out].map(|p| d.path().join(p).components().collect::<PathBuf>());
            std::fs::create_dir_all(d.path().join("tex")).unwrap();
            std::fs::create_dir_all(d.path().join("library")).unwrap();
            if out.ends_with("maps") {
                junction(&out, &d.path().join("library"));
            }
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(out.join("rock.png"), b"theirs").unwrap();
            files::hook::CUT.with_borrow_mut(|c| *c = Some((unread.clone(), 0)));
            let named = [d.path().join("src"), unread];
            let (code, kept) = collect(DilateArgs {
                patterns: named.map(|p| p.to_string_lossy().into_owned()).into(),
                recursive: true,
                mask: None,
                out: Some(out.clone()),
                overwrite: true,
                kind: None,
            })
            .unwrap();
            assert_eq!((code, kept.len()), (1, 0), "{out:?}: {kept:?}");
            assert_eq!(
                std::fs::read(out.join("rock.png")).unwrap(),
                b"theirs",
                "{out:?}"
            );
            assert!(out.join("new.png").is_file(), "{out:?}");
        }
    }

    /// `in` is cut after `only.png`, which nothing else names. Catches a listing that drops what it gave once it fails.
    #[test]
    fn what_a_folder_gave_before_its_listing_failed_is_written() {
        let d = tempfile::tempdir().unwrap();
        inputs(d.path(), &[("src", "rock", "tga"), ("in", "only", "png")]);
        let (at, out) = (d.path().join("in"), d.path().join("out"));
        let mask = d.path().join("src").join("rock_matid.png");
        std::fs::remove_file(at.join("only_matid.png")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("rock.png"), b"theirs").unwrap();
        files::hook::CUT.with_borrow_mut(|c| *c = Some((at.clone(), 1)));
        let named = [d.path().join("src"), at];
        let (code, _) = collect(DilateArgs {
            patterns: named.map(|p| p.to_string_lossy().into_owned()).into(),
            recursive: false,
            mask: Some(mask),
            out: Some(out.clone()),
            overwrite: true,
            kind: None,
        })
        .unwrap();
        assert_eq!(code, 1);
        assert!(out.join("only.png").is_file());
        assert_eq!(std::fs::read(out.join("rock.png")).unwrap(), b"theirs");
    }

    /// `out\rock.png` is an input or the mask, and can't be resolved when the inputs are gathered, but can be when
    /// `rock.tga` is written to it. Catches a run that forgets such an input.
    #[test]
    fn an_input_or_mask_that_cannot_be_resolved_stops_replacing() {
        for as_mask in [false, true] {
            let d = tempfile::tempdir().unwrap();
            inputs(d.path(), &[("src", "rock", "tga"), ("out", "rock", "png")]);
            let (src, out) = (d.path().join("src"), d.path().join("out"));
            let theirs = out.join("rock.png");
            image::GrayImage::from_fn(4, 4, |x, _| image::Luma([x as u8 * 60 + 1]))
                .save(&theirs)
                .unwrap();
            let before = std::fs::read(&theirs).unwrap();
            files::hook::gone(&theirs, 1);
            let mut named = vec![src.join("rock.tga")];
            let mut mask = src.join("rock_matid.png");
            match as_mask {
                true => mask = theirs.clone(),
                false => named.push(theirs.clone()),
            }
            let (code, _) = collect(DilateArgs {
                patterns: named.iter().map(|p| p.to_string_lossy().into()).collect(),
                recursive: false,
                mask: Some(mask),
                out: Some(out),
                overwrite: true,
                kind: None,
            })
            .unwrap();
            assert!(std::fs::read(&theirs).unwrap() == before, "mask {as_mask}");
            assert_eq!(code, 1, "mask {as_mask}");
        }
    }

    /// The mask the command finds by itself can't be resolved, so what is there may be it (RX3).
    #[test]
    fn a_found_mask_that_cannot_be_resolved_stops_replacing() {
        let d = tempfile::tempdir().unwrap();
        let a = foo_run(d.path(), true);
        let dest = d.path().join("out").join("foo_p.png");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"theirs").unwrap();
        files::hook::gone(&d.path().join("foo_matid.png"), 1);
        let (code, _) = collect(a).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"theirs");
        assert_eq!(code, 1);
    }

    /// The spellings, their real paths and their outputs in `o`, by name.
    fn ordered(spellings: &[(&str, &str, &str)]) -> Vec<String> {
        let spellings = spellings.iter().map(|(spelling, real, output)| {
            let output = Path::new("o").join(output);
            (PathBuf::from(spelling), Some(PathBuf::from(real)), output)
        });
        let got = order(spellings.collect());
        got.iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    }

    /// Note SF1. A spelling that is dropped moves its image forward only where it led to the same output.
    #[test]
    fn the_order_of_the_images() {
        let plain = [
            ("b.png", "1", "b"),
            ("c.png", "2", "c"),
            ("a.png", "3", "a"),
        ];
        assert_eq!(ordered(&plain), ["a.png", "b.png", "c.png"]);
        // `a` is a junction to `z`: `a/rock.png` had the output before it was dropped.
        let junction = [
            ("z/rock.png", "z", "rock"),
            ("b/rock.png", "b", "rock"),
            ("a/rock.png", "z", "rock"),
        ];
        assert_eq!(ordered(&junction), ["z/rock.png", "b/rock.png"]);
        // `a/leaf.png` is a link to `z/rock.png`: it never competed for `o/rock`.
        let link = [
            ("b/rock.png", "b", "rock"),
            ("z/rock.png", "z", "rock"),
            ("a/leaf.png", "z", "leaf"),
        ];
        assert_eq!(ordered(&link), ["b/rock.png", "z/rock.png"]);
    }

    /// Catches a guard that takes an output it can't resolve for no input.
    #[test]
    fn an_output_that_cannot_be_resolved_is_not_replaced() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("out").join("foo_p.png");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"theirs").unwrap();
        files::hook::gone(&dest, 1);
        let (code, _) = collect(foo_run(d.path(), true)).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"theirs");
        assert_eq!(code, 1);
    }

    /// The file turns up after the look whether it is there. Catches `--overwrite` reaching the write of a run that could
    /// not read a folder.
    #[test]
    fn a_file_that_turns_up_once_a_folder_cannot_be_read_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let mut a = foo_run(d.path(), true);
        let (dest, tex) = (d.path().join("out").join("foo_p.png"), d.path().join("tex"));
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&tex).unwrap();
        a.patterns.push(tex.to_string_lossy().into_owned());
        files::hook::CUT.set(Some((tex, 0)));
        files::hook::turns_up(&dest);
        let (code, kept) = collect(a).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"theirs");
        assert_eq!((code, kept.len()), (1, 1));
    }

    /// Only a file that is surely not there is new. A name this long can't be looked up, which is an error of its own.
    #[test]
    fn a_file_that_cannot_be_looked_up_counts_as_there_once_a_folder_cannot_be_read() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("rock.png"), b"theirs").unwrap();
        let guards = |name: &str| {
            let dest = d.path().join(name);
            kept_at(
                Path::new("a.png"),
                &dest,
                true,
                &HashSet::new(),
                Some(d.path()),
            )
            .is_err()
        };
        assert!(guards("rock.png"));
        assert!(!guards("new.png"));
        assert!(guards(&"a".repeat(300)));
    }

    /// What `pattern` finds below `root`, and the number of folder listings it took.
    fn found_by(root: &Path, pattern: &str, recursive: bool) -> (BTreeSet<PathBuf>, usize) {
        files::hook::LISTED.with_borrow_mut(Vec::clear);
        let (found, _) = expand(&root.join(pattern).to_string_lossy(), recursive);
        (found, files::hook::LISTED.with_borrow(Vec::len))
    }

    fn junction(link: &Path, target: &Path) {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output();
        assert!(
            made.as_ref().is_ok_and(|o| o.status.success()),
            "mklink /J failed: {made:?}"
        );
    }

    /// Catches a walk that lists a folder once for each folder the `*` before a `..` matches.
    #[test]
    fn a_folder_is_listed_once_however_many_ways_lead_to_it() {
        let d = tempfile::tempdir().unwrap();
        let tex = d.path().join("tex");
        for sub in ["a", "b", "c"] {
            std::fs::create_dir_all(tex.join(sub)).unwrap();
        }
        inputs(&tex, &[("maps", "rock", "png")]);
        for (pattern, listings) in [
            // `tex` and `maps`.
            ("*/../maps", 2),
            // `tex` once for each `*`, and `maps`.
            ("*/../*/../maps", 3),
            // `tex` twice, then the four folders in it.
            ("*/../*/rock.png", 2),
            ("*/../*", 6),
        ] {
            let (found, listed) = found_by(&tex, pattern, false);
            assert_eq!((found.len(), listed), (1, listings), "{pattern}: {found:?}");
        }
    }

    /// A junction back to a folder above it, and one beside its target. Catches a walk that goes round until the path is
    /// too long; with two such junctions it would not end.
    #[test]
    fn a_junction_to_a_folder_of_the_walk_is_not_walked_again() {
        for (link, target) in [("maps/loop", ""), ("way", "maps")] {
            let d = tempfile::tempdir().unwrap();
            let tex = d.path().join("tex");
            inputs(&tex, &[("maps", "rock", "png")]);
            let [link, target] =
                [link, target].map(|p| tex.join(p).components().collect::<PathBuf>());
            junction(&link, &target);
            let (found, listed) = found_by(&tex, "", true);
            assert_eq!((found.len(), listed), (1, 2), "{found:?}");
        }
    }

    /// `A\shared` and `B\shared` are one folder, but Windows takes the `..` from the path as spelled, so they lead to two
    /// images. Catches a walk that follows only the first, and then replaces the other image.
    #[test]
    fn two_junctions_to_one_folder_lead_to_two_parents() {
        let d = tempfile::tempdir().unwrap();
        let tex = d.path().join("tex");
        std::fs::create_dir_all(d.path().join("library").join("child")).unwrap();
        inputs(&tex, &[("A", "rock", "png"), ("B", "rock", "png")]);
        let theirs = tex.join("B").join("rock.png");
        image::GrayImage::from_fn(4, 4, |_, _| image::Luma([200]))
            .save(&theirs)
            .unwrap();
        let before = std::fs::read(&theirs).unwrap();
        for sub in ["A", "B"] {
            junction(&tex.join(sub).join("shared"), &d.path().join("library"));
        }
        let pattern = tex.join("*/shared/*/../../rock.png");
        let (code, _) = collect(DilateArgs {
            patterns: vec![pattern.to_string_lossy().into_owned()],
            recursive: false,
            mask: None,
            out: Some(tex.join("B")),
            overwrite: true,
            kind: None,
        })
        .unwrap();
        assert_eq!(code, 1);
        assert!(
            std::fs::read(&theirs).unwrap() == before,
            "B's image was replaced"
        );
    }

    /// Two junctions back to the pattern's own folder. A `..` pattern ends because each `*` takes one of its parts: `tex`,
    /// `maps` and the two links are listed for the three `*`, then `tex` and `maps` once for `--recursive`.
    #[test]
    fn a_pattern_with_parent_folders_ends_at_junction_loops() {
        let d = tempfile::tempdir().unwrap();
        let tex = d.path().join("tex");
        inputs(&tex, &[("maps", "rock", "png")]);
        for link in ["loop", "back"] {
            junction(&tex.join("maps").join(link), &tex);
        }
        let (found, listed) = found_by(&tex, "*/*/*/../../..", true);
        assert_eq!((found.len(), listed), (1, 6), "{found:?}");
    }

    /// The `dilated` folder comes first among those the `*` matches, and first of the two ways to it. Catches a walk that
    /// counts a folder as seen by the way that does not count, and then leaves the other out.
    #[test]
    fn a_dilated_folder_on_the_way_hides_no_input() {
        let d = tempfile::tempdir().unwrap();
        let tex = d.path().join("tex");
        std::fs::create_dir_all(tex.join("foo")).unwrap();
        inputs(&tex, &[("", "rock", "png"), ("dilated", "done", "png")]);
        let (found, _) = found_by(&tex, "*/../rock.png", false);
        assert_eq!(found.len(), 1, "{found:?}");
        junction(&tex.join("way"), &tex.join("dilated"));
        for (pattern, recursive) in [("", true), ("*", false), ("*/*.png", false)] {
            let (found, _) = found_by(&tex, pattern, recursive);
            assert!(
                found.contains(&tex.join("way").join("done.png")),
                "{pattern}: {found:?}"
            );
        }
    }

    /// An `--overwrite` over an unchanged file still replaces it, so the guard above is not a command that never
    /// writes.
    #[test]
    fn an_overwrite_target_that_did_not_change_is_replaced() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("out").join("foo_p.png");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"old").unwrap();
        assert_eq!(run(foo_run(d.path(), true)).unwrap(), 0);
        assert!(std::fs::read(&dest).unwrap().starts_with(b"\x89PNG"));
    }
}
