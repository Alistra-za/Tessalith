//! `sdc dilate`: push-pull fill outside a mask, masked texels bit-exact (Note IB). Images are generated here.
mod common;

use image::{ExtendedColorType as E, ImageEncoder};
use std::path::{Path, PathBuf};

fn run(args: &[&str]) -> (i32, String, String) {
    let o = common::sdc().arg("dilate").args(args).output().unwrap();
    (
        o.status.code().unwrap(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A PNG from sample codes (`channels` per texel, 8 or 16 bits).
fn write_png(p: &Path, w: u32, h: u32, channels: u8, depth: u8, codes: &[u16]) {
    let ct = match (channels, depth) {
        (1, 8) => E::L8,
        (2, 8) => E::La8,
        (3, 8) => E::Rgb8,
        (4, 8) => E::Rgba8,
        (1, 16) => E::L16,
        (2, 16) => E::La16,
        (3, 16) => E::Rgb16,
        _ => E::Rgba16,
    };
    let bytes: Vec<u8> = if depth == 8 {
        codes.iter().map(|&c| c as u8).collect()
    } else {
        codes.iter().flat_map(|c| c.to_ne_bytes()).collect()
    };
    let mut out = vec![];
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(&bytes, w, h, ct)
        .unwrap();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, out).unwrap();
}

/// (channels, depth, codes) of a PNG.
fn read_png(p: &Path) -> (u8, u8, Vec<u16>) {
    let img = image::open(p).unwrap();
    let ct = img.color();
    let ch = ct.channel_count();
    let depth = (ct.bits_per_pixel() / u16::from(ch)) as u8;
    let bytes = img.into_bytes();
    let codes = if depth == 8 {
        bytes.iter().map(|&b| u16::from(b)).collect()
    } else {
        bytes
            .chunks(2)
            .map(|c| u16::from_ne_bytes([c[0], c[1]]))
            .collect()
    };
    (ch, depth, codes)
}

/// A mask PNG (RGB8): 255 where `on(x, y)`.
fn write_mask(p: &Path, w: u32, h: u32, on: impl Fn(u32, u32) -> bool) {
    let mut c = vec![];
    for y in 0..h {
        for x in 0..w {
            c.extend([if on(x, y) { 255 } else { 0 }; 3]);
        }
    }
    write_png(p, w, h, 3, 8, &c);
}

fn rng(seed: &mut u32) -> u32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed
}

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// A folder that can't be listed until dropped, also when a test fails.
struct Closed(PathBuf);

impl Closed {
    /// `None` where the ACL can't be set or doesn't stop this process.
    fn new(dir: &Path) -> Option<Self> {
        std::fs::create_dir_all(dir).unwrap();
        let closed = Closed(dir.to_path_buf());
        // *S-1-1-0 is Everyone, whatever the system language.
        closed.icacls(&["/deny", "*S-1-1-0:(RD)"]);
        dir.read_dir().is_err().then_some(closed)
    }

    fn icacls(&self, args: &[&str]) {
        let _ = std::process::Command::new("icacls")
            .arg(&self.0)
            .args(args)
            .output();
    }
}

impl Drop for Closed {
    fn drop(&mut self) {
        self.icacls(&["/remove:d", "*S-1-1-0"]);
    }
}

#[test]
fn masked_texels_stay_bit_exact_for_a_data_map() {
    bit_exact("foo_p.png", &[1, 2, 3, 4]);
}

#[test]
fn masked_texels_stay_bit_exact_for_a_colour_map() {
    // sRGB decode then encode is not the identity at 16 bits, so only a never-touched masked texel passes
    bit_exact("foo_d.png", &[1, 2, 3, 4]);
    bit_exact("foo.png", &[3, 4]);
}

#[test]
fn masked_texels_stay_bit_exact_for_a_normal_map() {
    // random codes are not unit vectors, so a renormalised masked texel would change
    bit_exact("foo_n.png", &[3, 4]);
}

/// Masked texels equal the input code for code and every other texel is filled, at 8 and 16 bits.
fn bit_exact(name: &str, chans: &[u8]) {
    const N: u32 = 16;
    for depth in [8u8, 16] {
        for &ch in chans {
            let d = dir();
            let max = if depth == 8 { 255u32 } else { 65535 };
            let on = |x: u32, y: u32| x < 6 && y < 9;
            let mut seed = 0x1234_5678u32 + u32::from(ch) * 7 + u32::from(depth);
            let mut codes = vec![];
            for y in 0..N {
                for x in 0..N {
                    for _ in 0..ch {
                        // a masked texel takes any code but 0 (so 0 means "not filled" outside); the full range
                        // reaches 1 and the top code
                        codes.push(if on(x, y) {
                            (1 + rng(&mut seed) % max) as u16
                        } else {
                            0
                        });
                    }
                }
            }
            codes[0] = max as u16;
            let last = codes.len() - 1;
            codes[last.min(1)] = 1;
            let src = d.path().join(name);
            write_png(&src, N, N, ch, depth, &codes);
            write_mask(&d.path().join("foo_matid.png"), N, N, on);
            let (code, out, err) = run(&[&s(&src)]);
            assert_eq!(code, 0, "{name} {ch}ch {depth}bit: {err}");
            assert!(out.contains("wrote"), "{out}");
            let (c2, d2, got) = read_png(&d.path().join("dilated").join(name));
            assert_eq!((c2, d2), (ch, depth));
            assert_eq!(got.len(), codes.len());
            for t in 0..(N * N) as usize {
                let (x, y) = (t as u32 % N, t as u32 / N);
                let (a, b) = (
                    &codes[t * ch as usize..][..ch as usize],
                    &got[t * ch as usize..][..ch as usize],
                );
                if on(x, y) {
                    assert_eq!(a, b, "{ch}ch {depth}bit texel {x},{y} changed");
                } else {
                    assert!(
                        b.iter().all(|&v| v > 0),
                        "{ch}ch {depth}bit texel {x},{y} not filled: {b:?}"
                    );
                }
            }
        }
    }
}

/// A TGA (8-bit RGB) and a TIFF (16-bit RGB) go through the same path and come out as PNG of the same depth.
#[test]
fn tga_and_tiff_inputs_are_filled_and_masked_texels_kept() {
    let d = dir();
    let on = |x: u32, _: u32| x < 3;
    let mut seed = 99u32;
    for (name, depth) in [("a_p.tga", 8u8), ("b_p.tif", 16)] {
        let max = if depth == 8 { 255u32 } else { 65535 };
        let codes: Vec<u16> = (0..8 * 8 * 3)
            .map(|i| {
                if on(i as u32 / 3 % 8, 0) {
                    (1 + rng(&mut seed) % max) as u16
                } else {
                    0
                }
            })
            .collect();
        let bytes: Vec<u8> = if depth == 8 {
            codes.iter().map(|&c| c as u8).collect()
        } else {
            codes.iter().flat_map(|c| c.to_ne_bytes()).collect()
        };
        let ct = if depth == 8 {
            image::ColorType::Rgb8
        } else {
            image::ColorType::Rgb16
        };
        image::save_buffer(d.path().join(name), &bytes, 8, 8, ct).unwrap();
        let stem = &name[..1];
        write_mask(&d.path().join(format!("{stem}_matid.png")), 8, 8, on);
        let (code, _, err) = run(&[&s(&d.path().join(name))]);
        assert_eq!(code, 0, "{name}: {err}");
        let (ch, dp, got) = read_png(&d.path().join("dilated").join(format!("{stem}_p.png")));
        assert_eq!((ch, dp), (3, depth), "{name}");
        for t in 0..64usize {
            let (a, b) = (&codes[t * 3..][..3], &got[t * 3..][..3]);
            if on(t as u32 % 8, 0) {
                assert_eq!(a, b, "{name} texel {t}");
            } else {
                assert!(b.iter().all(|&v| v > 0), "{name} texel {t} not filled");
            }
        }
    }
}

#[test]
fn the_mask_is_found_by_set_base_then_by_full_stem() {
    let d = dir();
    write_png(&d.path().join("foo_n.png"), 4, 4, 3, 8, &[100; 48]);
    write_mask(&d.path().join("foo_matid.png"), 4, 4, |x, _| x == 0);
    let (code, out, err) = run(&[&s(&d.path().join("foo_n.png"))]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("foo_matid.png"), "{out}");
    // a stem the engine cuts no suffix from names its own mask
    write_png(&d.path().join("rock_x.png"), 4, 4, 3, 8, &[100; 48]);
    write_mask(&d.path().join("rock_x_matid.png"), 4, 4, |x, _| x == 0);
    let (code, out, err) = run(&[&s(&d.path().join("rock_x.png"))]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("rock_x_matid.png"), "{out}");
}

#[test]
fn a_uvmask_counts_only_where_it_is_255() {
    let d = dir();
    let mut codes = vec![0u16; 8 * 8];
    for y in 0..8 {
        for x in 0..8 {
            codes[y * 8 + x] = 200;
        }
    }
    write_png(&d.path().join("foo_p.png"), 8, 8, 1, 8, &codes);
    // 255 on the left 3 columns, 127 (padding) on the next two, 0 beyond
    let m: Vec<u16> = (0..64)
        .map(|i| [255, 255, 255, 127, 127, 0, 0, 0][i % 8])
        .collect();
    write_png(&d.path().join("foo_uvmask.png"), 8, 8, 1, 8, &m);
    let (code, out, err) = run(&[&s(&d.path().join("foo_p.png"))]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("filled 40 of 64"), "{out}");
}

#[test]
fn an_explicit_mask_serves_every_input() {
    let d = dir();
    write_png(&d.path().join("a_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_png(&d.path().join("b_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&d.path().join("m.png"), 4, 4, |x, _| x < 2);
    let (code, out, err) = run(&[
        &s(&d.path().join("*_p.png")),
        "--mask",
        &s(&d.path().join("m.png")),
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.matches("wrote").count(), 2, "{out}");
    assert!(d.path().join("dilated").join("a_p.png").is_file());
    assert!(d.path().join("dilated").join("b_p.png").is_file());
}

#[test]
fn no_mask_skips_the_input_with_a_message() {
    let d = dir();
    write_png(&d.path().join("foo_p.png"), 4, 4, 1, 8, &[90; 16]);
    let (code, out, err) = run(&[&s(&d.path().join("foo_p.png"))]);
    assert_eq!(code, 1);
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("no mask"), "{err}");
    assert!(!d.path().join("dilated").exists());
}

#[test]
fn a_mask_of_another_size_is_an_error_for_that_input() {
    let d = dir();
    write_png(&d.path().join("foo_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&d.path().join("foo_matid.png"), 8, 8, |x, _| x < 2);
    let (code, _, err) = run(&[&s(&d.path().join("foo_p.png"))]);
    assert_eq!(code, 1);
    assert!(err.contains("8x8") && err.contains("4x4"), "{err}");
    assert!(!d.path().join("dilated").exists());
}

#[test]
fn a_colour_map_fills_in_linear_light() {
    let d = dir();
    let mut codes = vec![0u16; 8];
    codes[7] = 255;
    let put = |name: &str| {
        write_png(&d.path().join(name), 8, 1, 1, 8, &codes);
    };
    put("c.png");
    put("c_p.png");
    write_mask(&d.path().join("c_matid.png"), 8, 1, |x, _| x == 0 || x == 7);
    let (code, _, err) = run(&[&s(&d.path().join("c.png")), &s(&d.path().join("c_p.png"))]);
    assert_eq!(code, 0, "{err}");
    let col = read_png(&d.path().join("dilated").join("c.png")).2;
    let dat = read_png(&d.path().join("dilated").join("c_p.png")).2;
    assert!(col.iter().zip(&dat).all(|(c, d)| c >= d), "{col:?} {dat:?}");
    for x in [3usize, 4] {
        assert!(
            col[x] > dat[x] + 20,
            "texel {x}: colour {} data {}",
            col[x],
            dat[x]
        );
    }
}

/// A 8x1 grey image, black at x = 0 and white at x = 7, both masked in; the other texels are filled.
fn ends_image(d: &Path, name: &str) -> PathBuf {
    let mut codes = vec![0u16; 8];
    codes[7] = 255;
    let src = d.join(name);
    write_png(&src, 8, 1, 1, 8, &codes);
    write_mask(&d.join("rock_matid.png"), 8, 1, |x, _| x == 0 || x == 7);
    src
}

/// Note NS21: a name with no known suffix is read as a colour map, as a lone file is everywhere else. Its filled texels
/// are the linear-light mean of the two ends, not the mean of their codes.
#[test]
fn a_lone_name_is_filled_as_colour() {
    // Step 1: the fixture really is a lone name, which `suggest` leaves without a type when it may wait.
    let none = std::collections::BTreeSet::new();
    let suffix = engine::group::split_vocab("rock_face")
        .and_then(|(_, v)| v.canonical())
        .or_else(|| engine::group::split_suffix("rock_face").1);
    let waiting = engine::suggest::suggest(&engine::suggest::SuggestContext {
        target: engine::config::Target::Vanilla,
        suffix: suffix.as_deref(),
        game_path: "rock_face",
        set_suffixes: &none,
        alpha: engine::presets::AlphaContent::None,
        is_float: false,
        advanced_skin: false,
        may_wait: true,
    });
    assert!(waiting.is_empty(), "{waiting:?}");
    let d = dir();
    let src = ends_image(d.path(), "rock_face.png");
    // The as-stored fill of the same pixels, from a name that says data: w * 255 for the weight w of the white end.
    let stored = d.path().join("rock_p.png");
    std::fs::copy(&src, &stored).unwrap();
    let (code, out, err) = run(&[
        &s(&src),
        &s(&stored),
        "--mask",
        &s(&d.path().join("rock_matid.png")),
    ]);
    assert_eq!(code, 0, "{err}");
    let got = read_png(&d.path().join("dilated").join("rock_face.png")).2;
    let data = read_png(&d.path().join("dilated").join("rock_p.png")).2;
    for x in [3usize, 4] {
        // sRGB encode of the linear weight, by the standard formula and not by the engine's function.
        let w = f64::from(data[x]) / 255.0;
        let want = 255.0 * (1.055 * w.powf(1.0 / 2.4) - 0.055);
        assert!(
            (f64::from(got[x]) - want).abs() <= 2.0,
            "texel {x}: got {} want {want:.1} (as stored {})",
            got[x],
            data[x]
        );
        assert!(got[x] > data[x] + 20, "texel {x}: {got:?} {data:?}");
    }
    let line = out.lines().find(|l| l.contains("rock_face.png")).unwrap();
    assert!(line.contains("filled as colour"), "{line}");
}

/// Note NS21: `--kind` decides for every input, and the output line says it did.
#[test]
fn kind_data_overrides_the_name() {
    let d = dir();
    let known = ends_image(d.path(), "rock_d.png");
    let lone = d.path().join("rock_face.png");
    let stored = d.path().join("rock_p.png");
    std::fs::copy(&known, &lone).unwrap();
    std::fs::copy(&known, &stored).unwrap();
    let mask = s(&d.path().join("rock_matid.png"));
    let (code, out, err) = run(&[&s(&known), &s(&lone), "--kind", "data", "--mask", &mask]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(&[&s(&stored), "--mask", &mask]);
    assert_eq!(code, 0, "{err}");
    let data = read_png(&d.path().join("dilated").join("rock_p.png")).2;
    for name in ["rock_d.png", "rock_face.png"] {
        assert_eq!(
            read_png(&d.path().join("dilated").join(name)).2,
            data,
            "{name}"
        );
    }
    assert_eq!(
        out.matches("kind from --kind, filled as data").count(),
        2,
        "{out}"
    );
}

/// Note NS21: a colour fill decodes before it fills. With a mid-grey end (128) beside the white one, a fill that only
/// encodes gives another value; black and white decode to themselves and cannot show it. `--kind colour` fills a data
/// name the same way.
#[test]
fn a_colour_fill_decodes_the_masked_texels_first() {
    let d = dir();
    // The weight of the x = 7 end at each texel, as 0..255 codes.
    let weights = ends_image(d.path(), "rock_p.png");
    let mask = s(&d.path().join("rock_matid.png"));
    let (code, _, err) = run(&[&s(&weights), "--mask", &mask]);
    assert_eq!(code, 0, "{err}");
    let w = read_png(&d.path().join("dilated").join("rock_p.png")).2;
    let mut codes = [0u16; 8];
    (codes[0], codes[7]) = (128, 255);
    let named = d.path().join("rock_face.png");
    let forced = d.path().join("grey_p.png");
    write_png(&named, 8, 1, 1, 8, &codes);
    write_png(&forced, 8, 1, 1, 8, &codes);
    let (code, _, err) = run(&[&s(&named), "--mask", &mask]);
    assert_eq!(code, 0, "{err}");
    let (code, out, err) = run(&[&s(&forced), "--kind", "colour", "--mask", &mask]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("kind from --kind, filled as colour"), "{out}");
    for name in ["rock_face.png", "grey_p.png"] {
        let got = read_png(&d.path().join("dilated").join(name)).2;
        for x in [3usize, 4] {
            let w = f64::from(w[x]) / 255.0;
            // The sRGB decode of code 128 is 0.2159, by the standard formula.
            let linear = (1.0 - w) * 0.2159 + w;
            let want = 255.0 * (1.055 * linear.powf(1.0 / 2.4) - 0.055);
            assert!(
                (f64::from(got[x]) - want).abs() <= 2.0,
                "{name} texel {x}: got {} want {want:.1}",
                got[x]
            );
        }
    }
}

/// Note NS21: the line says what was done. A normal map with one or two channels has no Z to renormalise, so it is
/// filled as stored and the line says data, with `--kind normal` too; three channels are renormalised.
#[test]
fn a_normal_fill_below_three_channels_says_data() {
    for (channels, want) in [
        (1u8, "filled as data"),
        (2, "filled as data"),
        (3, "filled as normal"),
    ] {
        for (name, kind) in [("rock_n.png", None), ("rock_p.png", Some("normal"))] {
            let d = dir();
            let src = d.path().join(name);
            let mut codes = vec![128u16; 8 * usize::from(channels)];
            codes[0] = 230;
            write_png(&src, 8, 1, channels, 8, &codes);
            write_mask(&d.path().join("rock_matid.png"), 8, 1, |x, _| {
                x == 0 || x == 7
            });
            let src = s(&src);
            let mut args = vec![src.as_str()];
            args.extend(kind.iter().flat_map(|k| ["--kind", *k]));
            let (code, out, err) = run(&args);
            assert_eq!(code, 0, "{err}");
            assert!(out.contains(want), "{name}, {channels} channels: {out}");
        }
    }
}

#[test]
fn the_filled_texels_of_a_normal_map_have_unit_length() {
    let d = dir();
    let mut codes = vec![];
    for y in 0..8u32 {
        for x in 0..8u32 {
            // two valid groups with opposite tilts (+-0.6, 0, 0.8); their plain mean has length 0.8
            codes.extend(match (x, y) {
                (0, _) => [204, 128, 230],
                (7, _) => [51, 128, 230],
                _ => [0, 0, 0],
            });
        }
    }
    write_png(&d.path().join("foo_n.png"), 8, 8, 3, 8, &codes);
    write_mask(&d.path().join("foo_matid.png"), 8, 8, |x, _| {
        x == 0 || x == 7
    });
    let (code, out, err) = run(&[&s(&d.path().join("foo_n.png"))]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("normal"), "{out}");
    let got = read_png(&d.path().join("dilated").join("foo_n.png")).2;
    for t in 0..64usize {
        if t % 8 == 0 || t % 8 == 7 {
            continue;
        }
        let n = [0, 1, 2].map(|c| f32::from(got[t * 3 + c]) / 127.5 - 1.0);
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        assert!((len - 1.0).abs() < 0.02, "texel {t}: {n:?} length {len}");
    }
}

#[test]
fn alpha_is_filled_as_data() {
    let d = dir();
    let mut codes = vec![];
    for x in 0..8u32 {
        codes.extend(if x == 0 {
            [10, 20, 30, 200]
        } else {
            [0, 0, 0, 0]
        });
    }
    write_png(&d.path().join("foo_p.png"), 8, 1, 4, 8, &codes);
    write_mask(&d.path().join("foo_matid.png"), 8, 1, |x, _| x == 0);
    assert_eq!(run(&[&s(&d.path().join("foo_p.png"))]).0, 0);
    let got = read_png(&d.path().join("dilated").join("foo_p.png")).2;
    assert!((0..8).all(|t| got[t * 4 + 3] == 200), "{got:?}");
}

#[test]
fn mask_images_and_the_dilated_folder_are_never_inputs() {
    let d = dir();
    write_png(&d.path().join("foo_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&d.path().join("foo_matid.png"), 4, 4, |x, _| x < 2);
    write_png(&d.path().join("foo_uvmask.png"), 4, 4, 1, 8, &[255; 16]);
    write_png(
        &d.path().join("dilated").join("old_p.png"),
        4,
        4,
        1,
        8,
        &[90; 16],
    );
    let (code, out, err) = run(&[&s(d.path()), "--recursive"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.matches("wrote").count(), 1, "{out}");
    let mut names: Vec<_> = std::fs::read_dir(d.path().join("dilated"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["foo_p.png", "old_p.png"]);
    // nothing but a mask or a dilated file: no input at all
    let (code, _, err) = run(&[&s(&d.path().join("foo_matid.png"))]);
    assert_eq!(code, 2, "{err}");
}

/// A folder below the named one that can't be listed is named and is exit 1, and the images beside it are written.
/// Without `--recursive` nothing below is read, and a `dilated` folder is never an input, so neither counts.
#[test]
fn a_folder_that_cannot_be_listed_is_named() {
    for (name, recursive, named) in [
        ("closed", true, true),
        ("closed", false, false),
        ("dilated", true, false),
    ] {
        let d = dir();
        let tex = d.path().join("tex");
        write_png(&tex.join("foo_p.png"), 4, 4, 1, 8, &[90; 16]);
        write_mask(&tex.join("foo_matid.png"), 4, 4, |x, _| x < 2);
        let Some(closed) = Closed::new(&tex.join(name)) else {
            eprintln!("skipped: the folder cannot be denied here");
            return;
        };
        let (tex, out) = (s(&tex), d.path().join("out"));
        let out_arg = s(&out);
        let mut args = vec![tex.as_str(), "--out", &out_arg];
        args.extend(recursive.then_some("--recursive"));
        let (code, _, err) = run(&args);
        let line = format!("{}: ", closed.0.display());
        let lines: Vec<_> = err.lines().map(|l| l.starts_with(&line)).collect();
        assert_eq!(lines, vec![true; usize::from(named)], "{name}: {err}");
        assert_eq!(code, i32::from(named), "{name} {recursive}: {err}");
        let written = out.join("foo_p.png");
        assert!(written.is_file(), "{name}");
        // RX3: once a folder counts as unread, nothing that is there is replaced.
        std::fs::write(&written, b"old").unwrap();
        args.push("--overwrite");
        let (code, _, err) = run(&args);
        assert_eq!(code, i32::from(named), "{name} {recursive}: {err}");
        let advice = format!("fix the access to {} and run again", closed.0.display());
        assert_eq!(err.contains(&advice), named, "{name}: {err}");
        assert_eq!(std::fs::read(&written).unwrap() == b"old", named, "{name}");
    }
}

/// Windows resolves the `..` against the `*` before it, so asked for the whole path the pattern names one file, whose
/// own folder is then its root.
#[test]
fn a_glob_with_a_parent_folder_after_the_star_skips_the_dilated_folder() {
    let d = dir();
    let tex = d.path().join("tex");
    std::fs::create_dir_all(tex.join("armor")).unwrap();
    let done = tex.join("dilated").join("rock_p.png");
    write_png(&done, 4, 4, 1, 8, &[90; 16]);
    write_mask(&done.with_file_name("rock_matid.png"), 4, 4, |x, _| x < 2);
    let up = tex.join("*").join("..");
    let (code, out, err) = run(&[&s(&up.join("dilated").join("rock_p.png"))]);
    assert_eq!((code, out.as_str()), (2, ""), "{err}");
}

/// The `*` matches two folders, so the glob spells the one file twice.
#[test]
fn a_file_a_glob_spells_twice_is_one_input() {
    let d = dir();
    let tex = d.path().join("tex");
    for sub in ["armor", "boots"] {
        std::fs::create_dir_all(tex.join(sub)).unwrap();
    }
    write_png(&tex.join("rock_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&tex.join("rock_matid.png"), 4, 4, |x, _| x < 2);
    let (o, up) = (s(&d.path().join("out")), tex.join("*").join(".."));
    for last in ["rock_p.png", "rock_*.png"] {
        let (code, out, err) = run(&[&s(&up.join(last)), "--out", &o, "--overwrite"]);
        assert_eq!((code, err.as_str()), (0, ""), "{last}");
        assert_eq!(out.matches("wrote").count(), 1, "{last}: {out}");
    }
}

/// `*.txt` matches only a plain file. Windows resolves `notes.txt\..` to the folder it lies in.
#[test]
fn a_plain_file_is_no_way_to_a_parent_folder() {
    let d = dir();
    let tex = d.path().join("tex");
    write_png(&tex.join("rock_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&tex.join("rock_matid.png"), 4, 4, |x, _| x < 2);
    std::fs::write(tex.join("notes.txt"), b"x").unwrap();
    let (out, up) = (d.path().join("out"), tex.join("*.txt").join(".."));
    for last in ["rock_p.png", "rock_*.png"] {
        let (code, text, err) = run(&[&s(&up.join(last)), "--out", &s(&out)]);
        assert_eq!((code, text.as_str()), (2, ""), "{last}: {err}");
        assert!(!out.exists(), "{last}");
    }
}

#[test]
fn an_existing_output_is_kept_without_overwrite() {
    let d = dir();
    write_png(&d.path().join("foo_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&d.path().join("foo_matid.png"), 4, 4, |x, _| x < 2);
    let dest: PathBuf = d.path().join("dilated").join("foo_p.png");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    std::fs::write(&dest, b"mine").unwrap();
    let src = s(&d.path().join("foo_p.png"));
    let (code, _, err) = run(&[&src]);
    assert_eq!(code, 1);
    assert!(err.contains("Not written (1):"), "{err}");
    // The destination and its reason are on one row.
    let row = format!(
        "{}: exists, and Tessalith has no record of writing it",
        dest.display()
    );
    assert!(err.lines().any(|l| l.trim() == row), "{err}");
    assert!(
        err.trim_end().ends_with("run again with --overwrite"),
        "{err}"
    );
    assert_eq!(std::fs::read(&dest).unwrap(), b"mine");
    assert_eq!(run(&[&src, "--overwrite"]).0, 0);
    assert_eq!(read_png(&dest).0, 1);
}

/// Catches a folder at the output listed as a file to overwrite (exit 1, `--overwrite` advice).
/// The output is looked at before the image and the mask are read: a kept output is said, whatever else is wrong with
/// the input. One that is also an input is still named as that.
#[test]
fn an_output_that_is_there_is_said_before_the_input_is_read() {
    let d = dir();
    let (src, out) = (d.path().join("in"), d.path().join("out"));
    write_png(&src.join("bare.png"), 4, 4, 3, 8, &[90; 48]);
    std::fs::write(src.join("broken.png"), b"not a png").unwrap();
    std::fs::create_dir_all(&out).unwrap();
    for name in ["bare.png", "broken.png"] {
        std::fs::write(out.join(name), b"theirs").unwrap();
    }
    let (code, _, err) = run(&[&s(&src), "--out", &s(&out)]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("bare.png: exists"), "{err}");
    assert!(err.contains("broken.png: exists"), "{err}");
    assert!(!err.contains("no mask"), "{err}");

    let (code, _, err) = run(&[&s(&src.join("bare.png")), "--out", &s(&src)]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("would replace an input of this run"), "{err}");
}

#[test]
fn a_folder_at_the_output_is_exit_3_without_advice() {
    let d = dir();
    write_png(&d.path().join("foo_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&d.path().join("foo_matid.png"), 4, 4, |x, _| x < 2);
    std::fs::create_dir_all(d.path().join("dilated").join("foo_p.png")).unwrap();
    let (code, _, err) = run(&[&s(&d.path().join("foo_p.png"))]);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("foo_p.png"), "{err}");
    assert!(
        !err.contains("--overwrite") && !err.contains("Not written"),
        "{err}"
    );
}

#[test]
fn out_puts_the_images_in_another_folder() {
    let d = dir();
    write_png(&d.path().join("foo_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&d.path().join("foo_matid.png"), 4, 4, |x, _| x < 2);
    let o = d.path().join("elsewhere");
    let (code, _, err) = run(&[&s(&d.path().join("foo_p.png")), "--out", &s(&o)]);
    assert_eq!(code, 0, "{err}");
    assert!(o.join("foo_p.png").is_file());
    assert!(!d.path().join("dilated").exists());
}

#[test]
fn a_float_input_is_refused() {
    let d = dir();
    // Radiance HDR content under a TIFF name: the decoder is chosen by content, so this loads as 32-bit float.
    let p = d.path().join("foo_p.tif");
    let mut hdr = vec![];
    image::codecs::hdr::HdrEncoder::new(&mut hdr)
        .encode(&[image::Rgb([0.5f32; 3]); 16], 4, 4)
        .unwrap();
    std::fs::write(&p, hdr).unwrap();
    write_mask(&d.path().join("foo_matid.png"), 4, 4, |x, _| x < 2);
    let (code, _, err) = run(&[&s(&p)]);
    assert_eq!(code, 1);
    assert!(err.contains("32-bit float"), "{err}");
    assert!(!d.path().join("dilated").exists());
}

#[test]
fn a_pattern_that_names_no_image_is_a_usage_error() {
    let d = dir();
    let (code, _, err) = run(&[&s(&d.path().join("nope*.png"))]);
    assert_eq!(code, 2);
    assert!(err.contains("no image matches"), "{err}");
}

#[test]
fn two_inputs_with_one_output_path_write_the_first_and_refuse_the_rest() {
    let d = dir();
    for (sub, v) in [("a", 90u16), ("b", 200)] {
        write_png(&d.path().join(sub).join("foo_p.png"), 4, 4, 1, 8, &[v; 16]);
        write_mask(&d.path().join(sub).join("foo_matid.png"), 4, 4, |x, _| {
            x < 2
        });
    }
    let o = d.path().join("o");
    let (a, b) = (
        s(&d.path().join("a").join("foo_p.png")),
        s(&d.path().join("b").join("foo_p.png")),
    );
    // --overwrite does not make the second one replace the first
    let (code, out, err) = run(&[&a, &b, "--out", &s(&o), "--overwrite"]);
    assert_eq!(code, 1, "{err}");
    assert_eq!(out.matches("wrote").count(), 1, "{out}");
    assert!(err.contains(&a) && err.contains(&b), "{err}");
    assert_eq!(read_png(&o.join("foo_p.png")).2[0], 90);
}

#[test]
fn a_glob_and_a_file_are_filtered_to_images_and_a_missing_file_is_a_usage_error() {
    let d = dir();
    write_png(&d.path().join("rock_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&d.path().join("rock_matid.png"), 4, 4, |x, _| x < 2);
    for n in ["rock_p.json", "rock_n.dds", "rock_p.txt"] {
        std::fs::write(d.path().join(n), b"x").unwrap();
    }
    let (code, out, err) = run(&[&s(&d.path().join("rock*"))]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.matches("wrote").count(), 1, "{out}");
    for p in ["nope.png", "rock_p.json"] {
        let (code, _, err) = run(&[&s(&d.path().join(p))]);
        assert_eq!(code, 2, "{p}: {err}");
        assert!(err.contains("no image matches"), "{p}: {err}");
    }
}

#[test]
fn a_dilated_folder_above_the_named_path_does_not_skip_it() {
    let d = dir();
    let proj = d.path().join("dilated").join("proj");
    write_png(&proj.join("foo_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&proj.join("foo_matid.png"), 4, 4, |x, _| x < 2);
    // a folder, a file and a glob under it
    for pat in [
        s(&proj),
        s(&proj.join("foo_p.png")),
        s(&proj.join("foo*.png")),
    ] {
        let (code, out, err) = run(&[&pat, "--overwrite"]);
        assert_eq!(code, 0, "{pat}: {err}");
        assert_eq!(out.matches("wrote").count(), 1, "{pat}: {out}");
    }
    // one below the named folder is still skipped
    write_png(
        &proj.join("dilated").join("old_p.png"),
        4,
        4,
        1,
        8,
        &[90; 16],
    );
    let (code, out, err) = run(&[&s(&proj), "--recursive", "--overwrite"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.matches("wrote").count(), 1, "{out}");
}

#[test]
fn a_pattern_that_matches_nothing_is_named_beside_ones_that_do() {
    let d = dir();
    write_png(&d.path().join("good_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_mask(&d.path().join("good_matid.png"), 4, 4, |x, _| x < 2);
    let typo = s(&d.path().join("typo_p.png"));
    let (code, out, err) = run(&[&s(&d.path().join("good_p.png")), &typo]);
    assert_eq!(code, 1, "{err}");
    assert_eq!(out.matches("wrote").count(), 1, "{out}");
    assert!(err.contains(&format!("{typo}: no image matches")), "{err}");
}

#[test]
fn an_input_that_wrote_nothing_does_not_claim_its_output_path() {
    let d = dir();
    // a has no mask, b has one; both want o/foo_p.png
    write_png(&d.path().join("a").join("foo_p.png"), 4, 4, 1, 8, &[90; 16]);
    write_png(
        &d.path().join("b").join("foo_p.png"),
        4,
        4,
        1,
        8,
        &[200; 16],
    );
    write_mask(&d.path().join("b").join("foo_matid.png"), 4, 4, |x, _| {
        x < 2
    });
    let o = d.path().join("o");
    let (code, out, err) = run(&[
        &s(&d.path().join("a").join("foo_p.png")),
        &s(&d.path().join("b").join("foo_p.png")),
        "--out",
        &s(&o),
    ]);
    assert_eq!(code, 1, "{err}");
    assert_eq!(out.matches("wrote").count(), 1, "{out}");
    assert_eq!(read_png(&o.join("foo_p.png")).2[0], 200);
}

/// Note HS10: an output that is any input of the run is refused, `--overwrite` or not.
#[test]
fn an_output_that_would_replace_another_input_of_the_run_is_refused() {
    let d = dir();
    let a = d.path().join("a");
    write_png(&a.join("rock.png"), 4, 4, 3, 8, &[10, 20, 30].repeat(16));
    image::save_buffer(
        a.join("rock.tga"),
        &[100, 150, 200].repeat(16),
        4,
        4,
        image::ColorType::Rgb8,
    )
    .unwrap();
    write_mask(&a.join("rock_matid.png"), 4, 4, |x, _| x < 2);
    let before = std::fs::read(a.join("rock.png")).unwrap();
    let (code, out, err) = run(&[&s(&a), "--out", &s(&a), "--overwrite"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(!out.contains("wrote"), "{out}");
    assert_eq!(std::fs::read(a.join("rock.png")).unwrap(), before);
    assert!(
        err.contains("rock.png") && err.contains("rock.tga"),
        "{err}"
    );
    assert!(err.contains("would replace an input of this run"), "{err}");

    let b = d.path().join("b");
    write_png(&b.join("rock.png"), 4, 4, 3, 8, &[10, 20, 30].repeat(16));
    write_png(
        &b.join("backup").join("rock.png"),
        4,
        4,
        3,
        8,
        &[60, 70, 80].repeat(16),
    );
    write_mask(&b.join("rock_matid.png"), 4, 4, |x, _| x < 2);
    write_mask(&b.join("backup").join("rock_matid.png"), 4, 4, |x, _| x < 2);
    let before = std::fs::read(b.join("rock.png")).unwrap();
    let (code, out, err) = run(&[&s(&b), "--recursive", "--out", &s(&b), "--overwrite"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(!out.contains("wrote"), "{out}");
    assert_eq!(std::fs::read(b.join("rock.png")).unwrap(), before);
}

/// Note NW6: an output that is its own input is refused as such, not with advice to add `--overwrite` (which
/// would not help). A different existing output still gets the hint.
#[test]
fn an_output_that_is_its_own_input_is_refused_without_overwrite() {
    let d = dir();
    let o = d.path().join("out");
    write_png(&o.join("foo_p.png"), 4, 4, 3, 8, &[10, 20, 30].repeat(16));
    write_mask(&o.join("foo_matid.png"), 4, 4, |x, _| x < 2);
    let (code, out, err) = run(&[&s(&o.join("foo_p.png")), "--out", &s(&o)]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(err.contains("would replace an input of this run"), "{err}");
    assert!(!err.contains("--overwrite"), "{err}");

    let i = d.path().join("in");
    write_png(&i.join("foo_p.png"), 4, 4, 3, 8, &[10, 20, 30].repeat(16));
    write_mask(&i.join("foo_matid.png"), 4, 4, |x, _| x < 2);
    write_png(&o.join("foo_p.png"), 4, 4, 3, 8, &[1, 2, 3].repeat(16));
    let (code, out, err) = run(&[&s(&i.join("foo_p.png")), "--out", &s(&o)]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(err.contains("--overwrite"), "{err}");
}

/// Note HS10: the explicit `--mask` file counts as an input too.
#[test]
fn an_output_that_would_replace_the_mask_file_is_refused() {
    let d = dir();
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    std::fs::create_dir_all(&a).unwrap();
    image::save_buffer(
        a.join("m.tga"),
        &[100, 150, 200].repeat(16),
        4,
        4,
        image::ColorType::Rgb8,
    )
    .unwrap();
    write_mask(&b.join("m.png"), 4, 4, |x, _| x < 2);
    let before = std::fs::read(b.join("m.png")).unwrap();
    let (code, out, err) = run(&[
        &s(&a.join("m.tga")),
        "--mask",
        &s(&b.join("m.png")),
        "--out",
        &s(&b),
        "--overwrite",
    ]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(!out.contains("wrote"), "{out}");
    assert_eq!(std::fs::read(b.join("m.png")).unwrap(), before);
}

/// RK5's rule for `sdc dilate`: an input is one path after links are followed, the first spelling of it.
#[test]
fn an_image_named_under_two_spellings_is_one_input() {
    let d = dir();
    write_png(&d.path().join("rock_d.png"), 4, 4, 3, 8, &[90; 48]);
    write_mask(&d.path().join("rock_matid.png"), 4, 4, |x, _| x < 2);
    let o = common::sdc()
        .current_dir(d.path())
        .args(["dilate", "rock_d.png", r".\rock_d.png"])
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert_eq!((o.status.code(), err.as_str()), (Some(0), ""), "{out}");
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.starts_with(r"wrote dilated\rock_d.png:"), "{out}");
    assert_eq!(read_png(&d.path().join("dilated/rock_d.png")).2, [90; 48]);
}

/// `a` is a junction to `z`, so `z/rock.png` and `a/rock.png` are one image, whose place among the others stays that of
/// `a`: it wins the output over `b/rock.png`, whatever order the patterns name them in.
#[test]
fn a_second_spelling_dropped_changes_no_winner() {
    let d = dir();
    let (z, b, a, o) = (
        d.path().join("z"),
        d.path().join("b"),
        d.path().join("a"),
        d.path().join("o"),
    );
    for (folder, v) in [(&z, 90), (&b, 200)] {
        write_png(&folder.join("rock.png"), 4, 4, 3, 8, &[v; 48]);
        write_mask(&folder.join("rock_matid.png"), 4, 4, |x, _| x < 2);
    }
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&a)
        .arg(&z)
        .output();
    assert!(
        made.as_ref().is_ok_and(|o| o.status.success()),
        "mklink /J failed: {made:?}"
    );
    let [zr, br, ar] = [&z, &b, &a].map(|f| s(&f.join("rock.png")));
    let (code, _, err) = run(&[&zr, &br, &ar, "--out", &s(&o), "--overwrite"]);
    assert_eq!(code, 1, "{err}");
    assert_eq!(read_png(&o.join("rock.png")).2[0], 90, "{err}");
}

/// Two junctions to one folder, a `..` behind each, lead a glob to one image twice (RX2).
#[test]
fn an_image_found_over_two_junctions_is_one_input() {
    let d = dir();
    let tex = d.path().join("tex");
    let real = tex.join("real");
    write_png(&real.join("rock.png"), 4, 4, 3, 8, &[90; 48]);
    write_mask(&real.join("rock_matid.png"), 4, 4, |x, _| x < 2);
    std::fs::create_dir_all(real.join("leaf")).unwrap();
    for way in ["a", "b"] {
        std::fs::create_dir_all(tex.join(way)).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(tex.join(way).join("shared"))
            .arg(tex.join("real"))
            .output();
        assert!(
            made.as_ref().is_ok_and(|o| o.status.success()),
            "mklink /J failed: {made:?}"
        );
    }
    // Windows takes the `..` from the spelling: each junction is its own parent.
    let pattern = format!(r"{}\*\shared\*\..\rock.png", s(&tex));
    let (code, out, err) = run(&[&pattern]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert_eq!(out.lines().count(), 1, "{out}");
    assert_eq!(read_png(&real.join("dilated/rock.png")).2, [90; 48]);
}

/// A link to an image file is no second input: only the first spelling's folder gets a copy.
#[test]
fn a_link_to_an_image_is_no_second_copy() {
    let d = dir();
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    write_png(&b.join("rock.png"), 4, 4, 3, 8, &[90; 48]);
    write_mask(&b.join("rock_matid.png"), 4, 4, |x, _| x < 2);
    write_mask(&a.join("rock_matid.png"), 4, 4, |x, _| x < 2);
    if let Err(e) = std::os::windows::fs::symlink_file(b.join("rock.png"), a.join("rock.png")) {
        assert!(
            e.raw_os_error() == Some(1314),
            "cannot create symbolic link: {e}"
        );
        eprintln!("skipped: missing privilege to create a symbolic link ({e})");
        return;
    }
    let [br, ar] = [&b, &a].map(|f| s(&f.join("rock.png")));
    let (code, out, err) = run(&[&br, &ar]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert_eq!(read_png(&b.join("dilated/rock.png")).2, [90; 48]);
    assert!(!a.join("dilated").exists(), "{out}");
}

/// The mask found beside an input is as protected as `--mask`. Here another input's output is that very file, by the
/// mask's short (8.3) name.
#[test]
fn an_output_that_would_replace_a_found_mask_is_refused() {
    let d = dir();
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    // The mask first: the folder's first short name of this stem goes to it.
    let mask = a.join("longmaskname_matid.png");
    write_mask(&mask, 4, 4, |x, _| x < 2);
    write_png(&a.join("longmaskname.png"), 4, 4, 3, 8, &[90; 48]);
    let short = a.join("longma~1.png");
    let same = std::fs::canonicalize(&short).ok() == Some(std::fs::canonicalize(&mask).unwrap());
    if !same {
        eprintln!("skipped: the temp folder gives no such short name");
        return;
    }
    write_png(&b.join("longma~1.png"), 4, 4, 3, 8, &[200; 48]);
    write_mask(&b.join("longma~1_matid.png"), 4, 4, |x, _| x < 2);
    let before = std::fs::read(&mask).unwrap();
    let [one, two] = [a.join("longmaskname.png"), b.join("longma~1.png")].map(|p| s(&p));
    let (code, _, err) = run(&[&one, &two, "--out", &s(&a), "--overwrite"]);
    assert_eq!(std::fs::read(&mask).unwrap(), before, "{err}");
    assert_eq!(code, 1, "{err}");
}

/// The mask beside `src` is a link to the very file the output would be.
#[test]
fn a_linked_mask_that_is_the_output_keeps_its_bytes() {
    let d = dir();
    let (src, out) = (d.path().join("src"), d.path().join("out"));
    write_png(&src.join("rock.png"), 4, 4, 3, 8, &[90; 48]);
    let mask = out.join("rock.png");
    write_mask(&mask, 4, 4, |x, _| x < 2);
    if let Err(e) = std::os::windows::fs::symlink_file(&mask, src.join("rock_matid.png")) {
        assert!(
            e.raw_os_error() == Some(1314),
            "cannot create symbolic link: {e}"
        );
        eprintln!("skipped: missing privilege to create a symbolic link ({e})");
        return;
    }
    let before = std::fs::read(&mask).unwrap();
    let (code, _, err) = run(&[&s(&src.join("rock.png")), "--out", &s(&out), "--overwrite"]);
    assert_eq!(std::fs::read(&mask).unwrap(), before, "{err}");
    assert_eq!(code, 1, "{err}");
}

/// `way` is a junction to `a`, so `a/rock.png` and `way/rock.tga` have one output. Catches claims by the path's text:
/// the second input would replace what the first wrote.
#[test]
fn a_junction_to_the_same_folder_is_no_second_output() {
    let d = dir();
    let (a, way) = (d.path().join("a"), d.path().join("way"));
    write_png(&a.join("rock.png"), 4, 4, 3, 8, &[10, 20, 30].repeat(16));
    image::save_buffer(
        a.join("rock.tga"),
        &[100, 150, 200].repeat(16),
        4,
        4,
        image::ColorType::Rgb8,
    )
    .unwrap();
    write_mask(&a.join("rock_matid.png"), 4, 4, |x, _| x < 2);
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&way)
        .arg(&a)
        .output();
    assert!(
        made.as_ref().is_ok_and(|o| o.status.success()),
        "mklink /J failed: {made:?}"
    );
    let (code, out, err) = run(&[
        &s(&a.join("rock.png")),
        &s(&way.join("rock.tga")),
        "--overwrite",
    ]);
    assert_eq!(code, 1, "{out}{err}");
    assert_eq!(out.matches("wrote").count(), 1, "{out}");
    assert_eq!(read_png(&a.join("dilated").join("rock.png")).2[0], 10);
}

/// `rock` and an unpaired surrogate reads as `rock` and U+FFFD, which is the name of another file.
#[cfg(windows)]
#[test]
fn a_name_that_is_no_unicode_is_refused() {
    use std::os::windows::ffi::OsStringExt;
    let d = dir();
    let mut name: Vec<u16> = "rock".encode_utf16().collect();
    name.push(0xD800);
    name.extend(".png".encode_utf16());
    let named = std::ffi::OsString::from_wide(&name);
    write_png(&d.path().join(named), 4, 4, 1, 8, &[90; 16]);
    write_png(&d.path().join("good.png"), 4, 4, 1, 8, &[90; 16]);
    let mask = d.path().join("m_matid.png");
    write_mask(&mask, 4, 4, |x, _| x < 2);
    let out = d.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let theirs = out.join("rock\u{fffd}.png");
    std::fs::write(&theirs, b"theirs").unwrap();
    let (code, text, err) = run(&[
        &s(d.path()),
        "--mask",
        &s(&mask),
        "--out",
        &s(&out),
        "--overwrite",
    ]);
    assert_eq!((code, text.lines().count()), (1, 1), "{text}{err}");
    assert!(
        err.contains("rock\u{fffd}.png: its name is not valid Unicode"),
        "{err}"
    );
    assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");
    assert!(out.join("good.png").is_file());
}
