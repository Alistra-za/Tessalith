//! `sdc png`: the picture in a DDS as a PNG, or as an EXR for a float format, to check a DDS by eye (Note RK).
use crate::args::{ChannelsArg, PngArgs};
use crate::dilate::{encode_start, folder_at, kept_at, write_output};
use crate::files::{below, climbs, encode_png, expand, resolve, stem_of};
use crate::not_written::{Claims, OVERWRITE_HINT};
use engine::api::EngineError;
use engine::dds::{absolute_or_same, read_dds, DdsPixelFormat};
use engine::dds_report::format_name;
use engine::decode::{decode_level, decode_level_rgba, Decoded};
use engine::publish::{self, NotWritten};
use image::{DynamicImage, ExtendedColorType, ImageBuffer, ImageFormat};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The channels a format stores, by the lane `decode_level` gives each (grey in R).
fn stored(f: DdsPixelFormat) -> &'static str {
    use DdsPixelFormat::*;
    match f {
        Bc4 | R8 | R16 => "r",
        Bc5 | Rg8 => "rg",
        Rgb8 | Bgrx8 | Bc6hUf16 | Bc6hSf16 => "rgb",
        La8 => "ra",
        Bc1 { .. } | Bc2 { .. } | Bc3 { .. } | Bc7 { .. } | Rgba8 { .. } | Bgra8 { .. } => "rgba",
        Rgba16f | Rgba32f => "rgba",
    }
}

enum Texels {
    Codes(Vec<[u8; 4]>),
    L16(Vec<[u8; 2]>),
    Rgb(Vec<[f32; 3]>),
    Rgba(Vec<[f32; 4]>),
}

/// One decoded level; a cubemap's is the strip of its six faces.
struct Picture {
    w: u32,
    h: u32,
    format: String,
    channels: &'static str,
    px: Texels,
}

/// Images of one size side by side, left to right.
fn strip<T: Copy>(mut faces: Vec<Vec<T>>, w: usize) -> Vec<T> {
    if faces.len() == 1 {
        return faces.remove(0);
    }
    let mut out = Vec::with_capacity(faces.iter().map(Vec::len).sum());
    for at in (0..faces[0].len()).step_by(w) {
        for f in &faces {
            out.extend_from_slice(&f[at..at + w]);
        }
    }
    out
}

/// Level `mip` of the DDS at `src`. Nothing is allocated by a size the header claims before `read_dds` has checked it
/// against the file's length.
fn decode(src: &Path, mip: usize, clip: bool) -> Result<Picture, String> {
    let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
    let f = read_dds(&bytes).map_err(|e| e.to_string())?;
    drop(bytes);
    if f.dx10.is_some_and(|d| d.array_size > 1) {
        return Err("a texture array: sdc png reads single pictures and single cubemaps".into());
    }
    if f.is_cubemap && f.width != f.height {
        return Err(format!(
            "cube faces are {}x{}, not square",
            f.width, f.height
        ));
    }
    // The header's own count can claim more levels than the size allows.
    let n = f.levels.len();
    let Some(&(w, h, _)) = f.levels.get(mip) else {
        let s = if n == 1 { "" } else { "s" };
        return Err(format!(
            "no mip {mip}: it has {n} mip level{s}, and the first is 0"
        ));
    };
    // `surfaces` is face-major: each face's whole chain, +X -X +Y -Y +Z -Z.
    let faces: Vec<&[u8]> = (f.surfaces().into_iter().skip(mip).step_by(n))
        .map(|(_, _, r)| &f.data[r])
        .collect();
    let wide = u32::try_from(faces.len())
        .ok()
        .and_then(|k| w.checked_mul(k))
        .ok_or("its six faces are too wide for one picture")?;
    let mut channels = stored(f.format);
    let line = w as usize;
    let mut px = if f.format == DdsPixelFormat::R16 {
        // DDS is little endian. The PNG encoder takes native-endian samples.
        let samples = faces
            .iter()
            .map(|d| {
                d.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&b| u16::from_le_bytes(b).to_ne_bytes())
                    .collect()
            })
            .collect();
        Texels::L16(strip(samples, line))
    } else if matches!(f.format, DdsPixelFormat::Rgba16f | DdsPixelFormat::Rgba32f) {
        let faces: Result<Vec<_>, _> = (faces.iter())
            .map(|d| decode_level_rgba(f.format, w, h, d))
            .collect();
        Texels::Rgba(strip(faces.map_err(|e| e.to_string())?, line))
    } else {
        let (mut codes, mut rgb) = (vec![], vec![]);
        for d in &faces {
            match decode_level(f.format, w, h, d).map_err(|e| e.to_string())? {
                Decoded::Ldr(v) => codes.push(v),
                Decoded::Hdr(v) => rgb.push(v),
            }
        }
        if rgb.is_empty() {
            Texels::Codes(strip(codes, line))
        } else {
            Texels::Rgb(strip(rgb, line))
        }
    };
    if clip {
        // NaN clamps to NaN, which casts to 0.
        let code = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        px = match px {
            Texels::Rgb(v) => Texels::Codes(
                v.iter()
                    .map(|p| [code(p[0]), code(p[1]), code(p[2]), 255])
                    .collect(),
            ),
            Texels::Rgba(v) => Texels::Codes(v.iter().map(|p| p.map(code)).collect()),
            codes => codes,
        };
    }
    if let (DdsPixelFormat::Bc1 { .. }, Texels::Codes(v)) = (f.format, &px) {
        if v.iter().all(|p| p[3] == 255) {
            channels = "rgb";
        }
    }
    Ok(Picture {
        w: wide,
        h,
        format: format_name(f.format).0,
        channels,
        px,
    })
}

fn pick<T: Copy, const N: usize>(px: &[[T; N]], lanes: &[usize]) -> Vec<T> {
    let mut out = Vec::with_capacity(px.len() * lanes.len());
    for p in px {
        out.extend(lanes.iter().map(|&l| p[l]));
    }
    out
}

fn encode_exr(v: Vec<f32>, w: u32, h: u32, channels: usize) -> Result<Vec<u8>, String> {
    let img = if channels == 3 {
        ImageBuffer::from_raw(w, h, v).map(DynamicImage::ImageRgb32F)
    } else {
        ImageBuffer::from_raw(w, h, v).map(DynamicImage::ImageRgba32F)
    };
    let mut out = std::io::Cursor::new(vec![]);
    img.ok_or("the picture is too large")?
        .write_to(&mut out, ImageFormat::OpenExr)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// The file's bytes: the whole picture, or `channel` of it as grey (an EXR has it in R, G and B).
fn encode(pic: &Picture, channel: Option<char>) -> Result<Vec<u8>, String> {
    let lane = channel.and_then(|c| "rgba".find(c));
    // BC5 and RG8 get a third channel, blue 0; A8L8 has its grey in all three.
    let whole: &[usize] = match pic.channels {
        "r" => &[0],
        "rg" | "rgb" => &[0, 1, 2],
        _ => &[0, 1, 2, 3],
    };
    let copies = if matches!(pic.px, Texels::Codes(_) | Texels::L16(_)) {
        1
    } else {
        3
    };
    let lanes = lane.map_or(whole.to_vec(), |l| vec![l; copies]);
    match &pic.px {
        Texels::L16(px) => encode_png(px.as_flattened(), pic.w, pic.h, ExtendedColorType::L16),
        Texels::Codes(px) => {
            let ct = match lanes.len() {
                1 => ExtendedColorType::L8,
                3 => ExtendedColorType::Rgb8,
                _ => ExtendedColorType::Rgba8,
            };
            encode_png(&pick(px, &lanes), pic.w, pic.h, ct)
        }
        Texels::Rgb(px) => encode_exr(pick(px, &lanes), pic.w, pic.h, lanes.len()),
        Texels::Rgba(px) => encode_exr(pick(px, &lanes), pic.w, pic.h, lanes.len()),
    }
}

/// Where the image `name` of `src` goes: `--out` with the folders `src` has below its pattern's `root`, or a `png`
/// folder beside `src`. A part like `..` (from a glob) and a link below the chosen folder are refused.
fn dest_of(src: &Path, root: &Path, out: Option<&Path>, name: &str) -> Result<PathBuf, String> {
    let (base, parts) = match out {
        // A pattern that names the file itself is its root, so nothing is left to mirror.
        Some(o) => (
            o,
            src.strip_prefix(root)
                .ok()
                .and_then(Path::parent)
                .unwrap_or(Path::new("")),
        ),
        None => (src.parent().unwrap_or(Path::new("")), Path::new("png")),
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

/// The project whose next export would read an image in `dir`: the nearest folder at or above it with `sdc.toml`. An
/// export folder (`_sdc\manifest.jsonl`) without one that comes first ends the search, since an export skips its own
/// output. Looked at as spelled and with links resolved, because an export follows links.
fn project_of(dir: &Path) -> Option<PathBuf> {
    let spelled = absolute_or_same(dir);
    let resolved = std::fs::canonicalize(&spelled).ok();
    [Some(spelled), resolved].iter().flatten().find_map(|d| {
        for at in d.ancestors() {
            if at.join("sdc.toml").exists() {
                return Some(at.to_path_buf());
            }
            if at.join("_sdc").join("manifest.jsonl").exists() {
                return None;
            }
        }
        None
    })
}

/// One output file. `Ok(Some)` is a file kept; `Err((code, message))` as `kept_at`'s.
fn write(
    src: &Path,
    dest: &Path,
    pic: &Picture,
    channel: Option<char>,
    overwrite: bool,
    inputs: &HashSet<PathBuf>,
    unread: Option<&Path>,
) -> Result<Option<NotWritten>, (i32, String)> {
    if let Some(nw) = kept_at(src, dest, overwrite, inputs, unread)? {
        return Ok(Some(nw));
    }
    // Looked at once, before the encode: what `write_output` judges the file against (spec C4).
    let first = publish::observe(dest);
    encode_start();
    let bytes = encode(pic, channel).map_err(|e| (3, format!("{}: {e}", dest.display())))?;
    write_output(dest, &bytes, overwrite, unread.is_some(), first).map_err(|e| (3, e))
}

/// Exit codes: 0 every image written; 1 some image was not (a pattern without a DDS, a folder that cannot be listed, a
/// DDS that cannot be read or lacks the level, one in a project without `--out`, an unsafe output path, an output
/// another input holds, that is an input or that is there already); 2 a usage error, including patterns that match no
/// DDS at all; 3 a write failed. Files kept are listed after the run.
pub fn run(a: PngArgs) -> Result<i32, EngineError> {
    let (code, kept) = collect(&a)?;
    crate::not_written::print(&kept, OVERWRITE_HINT);
    Ok(code)
}

fn collect(a: &PngArgs) -> Result<(i32, Vec<NotWritten>), EngineError> {
    let is_dds = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds"));
    // Each real file once, by the spelling and with the root of the first pattern that names it: a second root would
    // give it a second output.
    let mut found: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
    let mut inputs: HashSet<PathBuf> = HashSet::new();
    let (mut code, mut refused) = (0, false);
    let mut unread = None;
    for p in &a.patterns {
        if climbs(p) {
            err!("{p}: a .. after the first * or ? is refused, since it leaves the folders kept below --out");
            code = 1;
            refused = true;
            continue;
        }
        let (root, files, unlisted) = expand(p, a.recursive, &|_, _| true, &is_dds);
        for (dir, error) in unlisted {
            err!("{}: {error}", dir.display());
            code = 1;
            unread.get_or_insert(dir);
        }
        if files.is_empty() {
            err!("{p}: no DDS file matches");
            code = 1;
        }
        for f in files {
            let real = resolve(&f).unwrap_or_else(|e| {
                err!("{}: {e}", f.display());
                code = 1;
                unread.get_or_insert(f.clone());
                f.clone()
            });
            if inputs.insert(real) {
                found.insert(f, root.clone());
            }
        }
    }
    if found.is_empty() && !refused {
        return Err(EngineError::Usage(format!(
            "no DDS file matches {}: give DDS files, folders or globs; a folder needs --recursive for what is below it",
            a.patterns.join(" ")
        )));
    }
    let mut kept = vec![];
    let mut claims = Claims::default();
    let mut warned = false;
    for (src, root) in &found {
        let stem = match stem_of(src) {
            Ok(s) => s,
            Err(e) => {
                err!("{e}");
                code = code.max(1);
                continue;
            }
        };
        if a.out.is_none() {
            if let Some(project) = project_of(src.parent().unwrap_or(Path::new(""))) {
                err!(
                    "{}: the next export would read a png folder here as textures ({} is above it): give --out with a \
                     folder outside the project",
                    src.display(),
                    project.join("sdc.toml").display()
                );
                code = code.max(1);
                continue;
            }
        }
        let pic = match decode(src, a.mip, a.clip) {
            Ok(p) => p,
            Err(e) => {
                err!("{}: {e}", src.display());
                code = code.max(1);
                continue;
            }
        };
        let level = match a.mip {
            0 => String::new(),
            n => format!(".mip{n}"),
        };
        let ext = match pic.px {
            Texels::Codes(_) | Texels::L16(_) => "png",
            Texels::Rgb(_) | Texels::Rgba(_) => "exr",
        };
        let outputs: Vec<Option<char>> = match a.channels {
            Some(ChannelsArg::Split) => pic.channels.chars().map(Some).collect(),
            None => vec![None],
        };
        for channel in outputs {
            let part = channel.map_or(String::new(), |c| format!(".{c}"));
            let name = format!("{stem}{level}{part}.{ext}");
            let dest = match dest_of(src, root, a.out.as_deref(), &name) {
                Ok(d) => d,
                Err(e) => {
                    err!("{}: {e}", src.display());
                    code = code.max(1);
                    continue;
                }
            };
            // Before the claims, which would list the folder as a file kept.
            if let Err((c, m)) = folder_at(&dest) {
                err!("{m}");
                code = code.max(c);
                continue;
            }
            if claims.skip(src, &dest, &mut kept) {
                code = code.max(1);
                continue;
            }
            match write(
                src,
                &dest,
                &pic,
                channel,
                a.overwrite,
                &inputs,
                unread.as_deref(),
            ) {
                Ok(None) => {
                    claims.wrote(&dest, src);
                    out!(
                        "wrote {}: {}, mip {}, {}x{}, channels {}",
                        dest.display(),
                        pic.format,
                        a.mip,
                        pic.w,
                        pic.h,
                        channel.map_or(pic.channels.to_string(), String::from)
                    );
                    // Asked after the write, when the folder is there and its links can be resolved.
                    if a.out.is_some() && !warned {
                        if let Some(project) = dest.parent().and_then(project_of) {
                            err!(
                                "{} lies in a project ({}): its next export reads the images there as textures",
                                dest.display(),
                                project.join("sdc.toml").display()
                            );
                            warned = true;
                        }
                    }
                }
                Ok(Some(nw)) => {
                    claims.kept(&dest, src, &nw);
                    kept.push(nw);
                    code = code.max(1);
                }
                Err((c, m)) => {
                    err!("{m}");
                    code = code.max(c);
                }
            }
        }
    }
    Ok((code, kept))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dilate::on_encode_start;
    use crate::files::hook;
    use engine::config::Format;
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    use engine::publish::NotWrittenReason;

    /// `<root>/<name>.dds` (2x2 RGBA8) for each name, a folder and a stem, and the args that write them all to
    /// `<root>/out/<stem>.png`.
    fn rocks(root: &Path, files: &[&str], overwrite: bool) -> PngArgs {
        let desc = DdsDesc {
            width: 2,
            height: 2,
            format: Format::Rgba8,
            srgb: false,
            header: ResolvedHeader::Legacy,
        };
        let patterns = files.iter().map(|f| {
            let p = root.join(format!("{f}.dds"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, dds_bytes(&desc, &[(0..16).collect()]).unwrap()).unwrap();
            p.to_string_lossy().into_owned()
        });
        PngArgs {
            patterns: patterns.collect(),
            recursive: false,
            channels: None,
            mip: 0,
            clip: false,
            out: Some(root.join("out")),
            overwrite,
        }
    }

    /// Catches a run that goes on replacing files when it can't tell which file an input is.
    #[test]
    fn an_input_that_cannot_be_resolved_stops_replacing() {
        let d = tempfile::tempdir().unwrap();
        let a = rocks(d.path(), &["a/rock"], true);
        let dest = d.path().join("out").join("rock.png");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"theirs").unwrap();
        hook::gone(Path::new(&a.patterns[0]), 1);
        let (code, _) = collect(&a).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"theirs");
        assert_eq!(code, 1);
    }

    /// The file turns up after the look whether it is there. Catches `--overwrite` reaching the write of a run that could
    /// not read a folder.
    #[test]
    fn a_file_that_turns_up_once_a_folder_cannot_be_read_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let mut a = rocks(d.path(), &["a/rock"], true);
        let (dest, tex) = (d.path().join("out").join("rock.png"), d.path().join("tex"));
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&tex).unwrap();
        a.patterns.push(tex.to_string_lossy().into_owned());
        hook::CUT.set(Some((tex, 0)));
        hook::turns_up(&dest);
        let (code, kept) = collect(&a).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"theirs");
        assert_eq!((code, kept.len()), (1, 1));
    }

    /// Catches a destination observed after the encode: `--overwrite` would then replace a file that changed since.
    #[test]
    fn an_overwrite_target_changed_while_encoding_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let a = rocks(d.path(), &["a/rock"], true);
        let dest = d.path().join("out").join("rock.png");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"old").unwrap();
        let q = dest.clone();
        let hook = on_encode_start(move || std::fs::write(&q, b"new").unwrap());
        let (code, kept) = collect(&a).unwrap();
        assert_eq!((code, kept.len()), (1, 1));
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        drop(hook);
        assert_eq!(collect(&a).unwrap().0, 0, "an unchanged file is replaced");
        assert!(std::fs::read(&dest).unwrap().starts_with(b"\x89PNG"));
    }

    /// The file appears during the first input's encode, and the second input names it in another case. Catches the
    /// second judging it anew: where the disk folds case, `--overwrite` would replace it.
    #[test]
    fn a_file_that_appears_is_kept_from_every_later_input() {
        let d = tempfile::tempdir().unwrap();
        let a = rocks(d.path(), &["a/Rock", "b/rock"], true);
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let (dest, alias) = (out.join("Rock.png"), out.join("rock.png"));
        let q = dest.clone();
        let _hook = on_encode_start(move || std::fs::write(&q, b"theirs").unwrap());
        let (code, kept) = collect(&a).unwrap();
        assert_eq!(code, 1);
        assert_eq!(std::fs::read(&dest).unwrap(), b"theirs");
        let rows: Vec<_> = kept.iter().map(|k| (&k.path, &k.reason)).collect();
        let appeared = &NotWrittenReason::AppearedDuringExport;
        assert_eq!(rows, [(&dest, appeared), (&alias, appeared)]);
    }

    /// `out\LongArmorName` is also `out\LONGAR~1`, a second name of the folder that is no link. Catches claims by the
    /// path's text: `b` would replace the picture `a` wrote, or the file `a` was refused.
    #[test]
    fn a_short_folder_name_reaches_no_file_an_earlier_input_holds() {
        for refused in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let long = d.path().join("out").join("LongArmorName");
            std::fs::create_dir_all(&long).unwrap();
            let short = d.path().join("out").join("LONGAR~1");
            if !short.exists() {
                eprintln!("skipped: the temp folder's drive makes no short names");
                return;
            }
            let files = ["a/LongArmorName/rock", "b/LONGAR~1/rock"];
            let mut a = rocks(d.path(), &files, true);
            a.recursive = true;
            a.patterns = ["a", "b"]
                .map(|n| d.path().join(n).to_string_lossy().into_owned())
                .into();
            let dest = long.join("rock.png");
            let q = dest.clone();
            let hook =
                refused.then(|| on_encode_start(move || std::fs::write(&q, b"theirs").unwrap()));
            let (code, kept) = collect(&a).unwrap();
            drop(hook);
            assert_eq!(code, 1, "refused {refused}");
            let rows: Vec<_> = kept.iter().map(|k| k.path.clone()).collect();
            if refused {
                assert_eq!(rows, [dest.clone(), short.join("rock.png")]);
                assert_eq!(std::fs::read(&dest).unwrap(), b"theirs");
            } else {
                assert!(rows.is_empty(), "{rows:?}");
            }
        }
    }
}
