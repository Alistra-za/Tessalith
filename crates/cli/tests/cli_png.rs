//! `sdc png`: the picture inside a DDS as a PNG or EXR (Note RK). Every DDS is generated here.
mod common;

use engine::dds::{from_dxgi, DdsPixelFormat as P};
use engine::decode::{decode_level, decode_level_rgba, Decoded};
use image::ColorType as C;
use std::path::{Path, PathBuf};

fn run(args: &[&str]) -> (i32, String, String) {
    let o = common::sdc().arg("png").args(args).output().unwrap();
    (
        o.status.code().unwrap(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// A folder that can't be listed until dropped, also when a test fails.
struct Closed(PathBuf);

impl Closed {
    /// `None` where the ACL can't be set or doesn't stop this process.
    fn new(dir: &Path) -> Option<Self> {
        Self::with(dir, "RD")
    }

    /// `new` that denies `right` of `icacls`.
    fn with(dir: &Path, right: &str) -> Option<Self> {
        std::fs::create_dir_all(dir).unwrap();
        let closed = Closed(dir.to_path_buf());
        // *S-1-1-0 is Everyone, whatever the system language.
        closed.icacls(&["/deny", &format!("*S-1-1-0:({right})")]);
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

/// The names in a folder, sorted; none when it is not there.
fn names(p: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn noise(seed: u32, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9) | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 11) as u8
        })
        .collect()
}

/// How the header names the format.
#[derive(Clone, Copy)]
enum Head {
    Dxgi(u32),
    /// Pixel format flags, bits per texel, the R, G, B and A masks.
    Masks(u32, u32, [u32; 4]),
}

const RGB24: Head = Head::Masks(0x40, 24, [0xff_0000, 0xff00, 0xff, 0]);
const A8L8: Head = Head::Masks(0x2_0001, 16, [0xff, 0, 0, 0xff00]);
const L16: Head = Head::Masks(0x2_0000, 16, [0xffff, 0, 0, 0]);
const RGBA8: Head = Head::Dxgi(28);
const BC1: Head = Head::Dxgi(71);
const RGBA32F: Head = Head::Dxgi(2);

struct Dds {
    head: Head,
    w: u32,
    h: u32,
    mips: u32,
    cube: bool,
    slices: u32,
    volume: bool,
}

fn flat(head: Head, w: u32, h: u32, mips: u32) -> Dds {
    Dds {
        head,
        w,
        h,
        mips,
        cube: false,
        slices: 1,
        volume: false,
    }
}

impl Dds {
    fn bytes(&self, data: &[u8]) -> Vec<u8> {
        let mut hd = [0u32; 31];
        hd[0] = 124;
        hd[1] = 0x1007 | if self.mips > 1 { 0x2_0000 } else { 0 };
        hd[2] = self.h;
        hd[3] = self.w;
        hd[6] = self.mips;
        hd[18] = 32;
        hd[26] = 0x1000;
        if self.cube {
            hd[27] = 0xFE00;
        }
        if self.volume {
            hd[27] = 0x20_0000;
        }
        let mut tail = vec![];
        match self.head {
            Head::Dxgi(d) => {
                hd[19] = 4;
                hd[20] = u32::from_le_bytes(*b"DX10");
                tail = vec![d, 3, if self.cube { 4 } else { 0 }, self.slices, 0];
            }
            Head::Masks(flags, bits, m) => {
                hd[19] = flags;
                hd[21] = bits;
                hd[22..26].copy_from_slice(&m);
            }
        }
        let mut out = b"DDS ".to_vec();
        for v in hd.into_iter().chain(tail) {
            out.extend(v.to_le_bytes());
        }
        out.extend(data);
        out
    }

    fn save(&self, p: &Path, data: &[u8]) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, self.bytes(data)).unwrap();
    }
}

/// A 2x2 RGBA8 DDS whose texels start at `v`.
fn small(p: &Path, v: u8) {
    let data: Vec<u8> = (0..16).map(|i| v + i).collect();
    flat(RGBA8, 2, 2, 1).save(p, &data);
}

/// A PNG's colour type, size and bytes.
fn png(p: &Path) -> (C, u32, u32, Vec<u8>) {
    let img = image::open(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    (img.color(), img.width(), img.height(), img.into_bytes())
}

/// An EXR's channel count and texels, its alpha read as stored.
fn exr(p: &Path) -> (u8, Vec<[f32; 4]>) {
    let (img, info) = engine::load::load_image_as(p, true).unwrap();
    assert!(info.is_float, "{}", p.display());
    (info.channels, img.px)
}

fn bits(px: &[[f32; 4]]) -> Vec<[u32; 4]> {
    px.iter().map(|p| p.map(f32::to_bits)).collect()
}

fn ldr(f: P, w: u32, h: u32, data: &[u8]) -> Vec<[u8; 4]> {
    match decode_level(f, w, h, data).unwrap() {
        Decoded::Ldr(v) => v,
        Decoded::Hdr(_) => panic!("{f:?} is a float format"),
    }
}

/// The lanes of `px` a file of `n` channels holds.
fn lanes(px: &[[u8; 4]], n: usize) -> Vec<u8> {
    px.iter().flat_map(|p| p[..n].to_vec()).collect()
}

// ---- formats ----

#[test]
fn l16_keeps_both_bytes_whole_split_and_in_cube_rows() {
    let d = dir();
    let src = d.path().join("height.dds");
    let values: Vec<u16> = (0..24).map(|i| 0xc807 + i).collect();
    let bytes: Vec<_> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    flat(L16, 6, 4, 1).save(&src, &bytes);
    let out = d.path().join("png");
    assert_eq!(run(&[&s(&src)]).0, 0);
    let whole = out.join("height.png");
    assert_eq!(png(&whole).0, C::L16);
    assert_eq!(
        image::open(&whole).unwrap().into_luma16().into_raw(),
        values
    );
    assert_eq!(run(&[&s(&src), "--channels", "split", "--clip"]).0, 0);
    assert_eq!(names(&out), ["height.png", "height.r.png"]);
    assert_eq!(png(&out.join("height.r.png")), png(&whole));

    let mut cube = flat(L16, 2, 2, 1);
    cube.cube = true;
    cube.save(&src, &bytes);
    assert_eq!(run(&[&s(&src), "--overwrite"]).0, 0);
    let img = image::open(whole).unwrap();
    assert_eq!((img.width(), img.height(), img.color()), (12, 2, C::L16));
    let rows: Vec<_> = [0, 2]
        .into_iter()
        .flat_map(|i| {
            values
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(move |p| &p[i..i + 2])
        })
        .copied()
        .collect();
    assert_eq!(img.into_luma16().into_raw(), rows);
}

/// Each 8-bit format on a size that is no multiple of four, against the decoder and with the file's channels written
/// out. Catches BC5 written as two channels or as grey, BGRX8 with an alpha, and block padding left in the picture.
#[test]
fn every_ldr_format_gives_the_decoders_codes() {
    let d = dir();
    let of = |n: u32| (Head::Dxgi(n), from_dxgi(n).unwrap());
    let table = [
        ("bc2", of(74), C::Rgba8),
        ("bc3", of(77), C::Rgba8),
        ("bc3_srgb", of(78), C::Rgba8),
        ("bc4", of(80), C::L8),
        ("bc5", of(83), C::Rgb8),
        ("bc7", of(98), C::Rgba8),
        ("rgba8", of(28), C::Rgba8),
        ("bgra8", of(87), C::Rgba8),
        ("bgrx8", of(88), C::Rgb8),
        ("rgb8", (RGB24, P::Rgb8), C::Rgb8),
        ("a8l8", (A8L8, P::La8), C::Rgba8),
        ("r8", of(61), C::L8),
        ("rg8", of(49), C::Rgb8),
    ];
    let mut want = vec![];
    for (i, (name, (head, f), color)) in table.into_iter().enumerate() {
        let data = noise(i as u32 + 1, f.level_size(7, 5));
        flat(head, 7, 5, 1).save(&d.path().join(format!("{name}.dds")), &data);
        want.push((name, color, ldr(f, 7, 5, &data)));
    }
    let (code, out, err) = run(&[&s(d.path())]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.lines().count(), want.len(), "{out}");
    for (name, color, px) in want {
        let got = png(&d.path().join("png").join(format!("{name}.png")));
        assert_eq!((got.0, got.1, got.2), (color, 7, 5), "{name}");
        assert!(
            got.3 == lanes(&px, usize::from(color.channel_count())),
            "{name}: the codes differ"
        );
    }
}

/// Hand values, so a lane mix-up the decoder and the command share would show too. Colour under alpha 0 stays.
#[test]
fn uncompressed_texels_keep_their_codes() {
    let d = dir();
    let cases: [(&str, Head, &[u8], &[u8]); 7] = [
        ("rgba", RGBA8, &[1, 2, 3, 0], &[1, 2, 3, 0]),
        ("bgra", Head::Dxgi(87), &[1, 2, 3, 0], &[3, 2, 1, 0]),
        ("bgrx", Head::Dxgi(88), &[1, 2, 3, 9], &[3, 2, 1]),
        ("rgb", RGB24, &[1, 2, 3], &[3, 2, 1]),
        ("la", A8L8, &[5, 0], &[5, 5, 5, 0]),
        ("l16", L16, &[7, 200], &0xc807u16.to_ne_bytes()),
        ("rg", Head::Dxgi(49), &[11, 12], &[11, 12, 0]),
    ];
    for (name, head, texel, want) in cases {
        let p = d.path().join(format!("{name}.dds"));
        flat(head, 1, 1, 1).save(&p, texel);
        let (code, _, err) = run(&[&s(&p)]);
        assert_eq!(code, 0, "{name}: {err}");
        assert_eq!(
            png(&d.path().join("png").join(format!("{name}.png"))).3,
            want,
            "{name}"
        );
    }
}

/// Catches a gamma, sRGB or profile chunk: a viewer would then change the codes it shows.
#[test]
fn the_png_has_no_colour_chunk() {
    let d = dir();
    let p = d.path().join("rock.dds");
    flat(Head::Dxgi(99), 4, 4, 1).save(&p, &noise(3, 16));
    assert_eq!(run(&[&s(&p)]).0, 0);
    let b = std::fs::read(d.path().join("png").join("rock.png")).unwrap();
    let (mut at, mut kinds) = (8, vec![]);
    while at < b.len() {
        let len = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        kinds.push(String::from_utf8_lossy(&b[at + 4..at + 8]).into_owned());
        at += 12 + len;
    }
    kinds.dedup();
    assert_eq!(kinds, ["IHDR", "IDAT", "IEND"]);
}

/// A BC1 block: `c0 > c1` is opaque, else selector 3 is a hole. One selector byte per row, column 0 in the low bits.
fn bc1(c0: u16, c1: u16, rows: [u8; 4]) -> Vec<u8> {
    let mut b = c0.to_le_bytes().to_vec();
    b.extend(c1.to_le_bytes());
    b.extend(rows);
    b
}

/// Catches a verdict from the format, from the block mode, from the texels past the picture's edge, or from mip 0 for
/// every level.
#[test]
fn bc1_has_alpha_only_when_a_texel_of_the_level_is_a_hole() {
    let d = dir();
    let solid = bc1(0xF00F, 0x1234, [0xE4; 4]);
    let hole = bc1(0x1234, 0xF00F, [0xE4; 4]);
    // The 5 texel wide picture shows column 0 of its second block; the hole is in column 1.
    let hidden = bc1(0x1234, 0xF00F, [0b1100; 4]);
    let two = |a: &[u8], b: &[u8]| [a, b].concat();
    let save = |name: &str, w: u32, mips: u32, data: &[u8]| {
        flat(BC1, w, 4, mips).save(&d.path().join(format!("{name}.dds")), data);
    };
    save("solid", 8, 1, &two(&solid, &solid));
    save("holes", 8, 1, &two(&solid, &hole));
    save("hidden", 5, 1, &two(&solid, &hidden));
    save("later", 8, 2, &[two(&solid, &solid), hole.clone()].concat());
    let (code, _, err) = run(&[&s(d.path())]);
    assert_eq!(code, 0, "{err}");
    let got = |n: &str| png(&d.path().join("png").join(n));
    for (name, color, w, data) in [
        ("solid", C::Rgb8, 8, two(&solid, &solid)),
        ("holes", C::Rgba8, 8, two(&solid, &hole)),
        ("hidden", C::Rgb8, 5, two(&solid, &hidden)),
        ("later", C::Rgb8, 8, two(&solid, &solid)),
    ] {
        let g = got(&format!("{name}.png"));
        assert_eq!(g.0, color, "{name}");
        // The NVIDIA model (`decode_level`), not the exact one an import uses.
        let px = ldr(P::Bc1 { srgb: false }, w, 4, &data);
        assert!(
            g.3 == lanes(&px, usize::from(color.channel_count())),
            "{name}"
        );
    }
    let later = s(&d.path().join("later.dds"));
    assert_eq!(run(&[&later, "--mip", "1"]).0, 0);
    assert_eq!(got("later.mip1.png").0, C::Rgba8);
}

// ---- split and mips ----

/// Catches a file for a channel the format does not hold, a missing one, the whole picture written beside them, and a
/// channel swapped with another.
#[test]
fn split_writes_one_grey_file_per_stored_channel() {
    let d = dir();
    let solid = bc1(0xF00F, 0x1234, [0xE4; 4]);
    let hole = bc1(0x1234, 0xF00F, [0xE4; 4]);
    let of = |n: u32| (Head::Dxgi(n), from_dxgi(n).unwrap());
    let table = [
        ("rock_rmaos", of(98), noise(1, 16), "rgba"),
        ("bc5", of(83), noise(2, 16), "rg"),
        ("bc4", of(80), noise(3, 8), "r"),
        ("rg8", of(49), noise(4, 32), "rg"),
        ("rgb8", (RGB24, P::Rgb8), noise(5, 48), "rgb"),
        ("a8l8", (A8L8, P::La8), noise(6, 32), "ra"),
        ("solid", of(71), solid, "rgb"),
        ("holes", of(71), hole, "rgba"),
    ];
    for (name, (head, f), data, channels) in table {
        let p = d.path().join(name).join(format!("{name}.dds"));
        flat(head, 4, 4, 1).save(&p, &data);
        let (code, out, err) = run(&[&s(&p), "--channels", "split"]);
        assert_eq!(code, 0, "{name}: {err}");
        assert_eq!(out.lines().count(), channels.len(), "{name}: {out}");
        let to = p.parent().unwrap().join("png");
        let mut want: Vec<String> = channels
            .chars()
            .map(|c| format!("{name}.{c}.png"))
            .collect();
        want.sort();
        assert_eq!(names(&to), want, "{name}");
        let px = ldr(f, 4, 4, &data);
        for c in channels.chars() {
            let lane = "rgba".find(c).unwrap();
            let got = png(&to.join(format!("{name}.{c}.png")));
            assert_eq!(got.0, C::L8, "{name} {c}");
            assert!(
                got.3 == px.iter().map(|p| p[lane]).collect::<Vec<_>>(),
                "{name} {c}: the codes differ"
            );
        }
    }
}

/// A 16x8 chain. Catches a level read from the wrong offset, the last one refused, and one past it that panics or
/// writes. The header of `more` claims 40 levels; five exist.
#[test]
fn a_mip_is_named_and_one_too_many_writes_nothing() {
    let d = dir();
    let levels: Vec<Vec<u8>> = [16 * 8, 8 * 4, 4 * 2, 2, 1]
        .iter()
        .enumerate()
        .map(|(i, n)| noise(i as u32 + 20, n * 4))
        .collect();
    // A stem with a dot keeps all of it.
    let p = d.path().join("rock.v2.dds");
    flat(RGBA8, 16, 8, 5).save(&p, &levels.concat());
    let more = d.path().join("more.dds");
    flat(RGBA8, 16, 8, 40).save(&more, &levels.concat());
    let to = d.path().join("png");
    for (mip, name, w, h) in [
        ("0", "rock.v2.png", 16, 8),
        ("3", "rock.v2.mip3.png", 2, 1),
        ("4", "rock.v2.mip4.png", 1, 1),
    ] {
        let (code, out, err) = run(&[&s(&p), "--mip", mip]);
        assert_eq!(code, 0, "{err}");
        let want = levels[mip.parse::<usize>().unwrap()].clone();
        assert_eq!(png(&to.join(name)), (C::Rgba8, w, h, want), "{mip}");
        // One line: path, format, level, size, channels.
        assert_eq!(
            out.trim_end(),
            format!(
                "wrote {}: Rgba8, mip {mip}, {w}x{h}, channels rgba",
                to.join(name).display()
            )
        );
    }
    let (code, _, err) = run(&[&s(&p), "--mip", "3", "--channels", "split"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        png(&to.join("rock.v2.mip3.g.png")).3,
        [levels[3][1], levels[3][5]]
    );
    let before = names(&to);
    for q in [&p, &more] {
        let (code, out, err) = run(&[&s(q), "--mip", "5"]);
        assert_eq!((code, out.as_str()), (1, ""), "{err}");
        assert!(err.contains(&s(q)) && err.contains("5 mip levels"), "{err}");
    }
    assert_eq!(names(&to), before);
}

// ---- float ----

/// Catches alpha dropped or multiplied in, values cut at 1, and a curve.
#[test]
fn float_rgba_keeps_its_values_and_alpha_in_an_exr() {
    let d = dir();
    let px = [
        [2.5f32, -1.0, 0.5, 0.25],
        [100.0, 0.25, 1.0, 0.0],
        [0.5, 2.5, 0.0, 1.0],
    ];
    let half = |v: f32| -> u16 {
        match v {
            2.5 => 0x4100,
            -1.0 => 0xBC00,
            0.5 => 0x3800,
            0.25 => 0x3400,
            100.0 => 0x5640,
            1.0 => 0x3C00,
            0.0 => 0,
            _ => panic!("{v}"),
        }
    };
    let f32s: Vec<u8> = px.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let f16s: Vec<u8> = px
        .iter()
        .flatten()
        .flat_map(|v| half(*v).to_le_bytes())
        .collect();
    flat(RGBA32F, 3, 1, 1).save(&d.path().join("full.dds"), &f32s);
    flat(Head::Dxgi(10), 3, 1, 1).save(&d.path().join("half.dds"), &f16s);
    let (code, _, err) = run(&[&s(d.path())]);
    assert_eq!(code, 0, "{err}");
    let to = d.path().join("png");
    assert_eq!(names(&to), ["full.exr", "half.exr"]);
    for n in ["full.exr", "half.exr"] {
        assert_eq!(exr(&to.join(n)), (4, px.to_vec()), "{n}");
    }
    let (code, _, err) = run(&[&s(&d.path().join("half.dds")), "--channels", "split"]);
    assert_eq!(code, 0, "{err}");
    for (lane, c) in ["r", "g", "b", "a"].iter().enumerate() {
        let want: Vec<[f32; 4]> = px
            .iter()
            .map(|p| [p[lane], p[lane], p[lane], 1.0])
            .collect();
        assert_eq!(exr(&to.join(format!("half.{c}.exr"))), (3, want), "{c}");
    }
}

#[test]
fn bc6h_gives_an_rgb_exr_with_the_decoders_values() {
    let d = dir();
    for (name, dxgi) in [("unsigned", 95), ("signed", 96)] {
        let f = from_dxgi(dxgi).unwrap();
        let data = noise(dxgi, f.level_size(7, 5));
        flat(Head::Dxgi(dxgi), 7, 5, 1).save(&d.path().join(format!("{name}.dds")), &data);
        let want = decode_level_rgba(f, 7, 5, &data).unwrap();
        assert!(
            want.iter().flatten().any(|v| *v > 1.5),
            "guard: {name} has values above 1"
        );
        let p = d.path().join(format!("{name}.dds"));
        let (code, _, err) = run(&[&s(&p)]);
        assert_eq!(code, 0, "{err}");
        let got = exr(&d.path().join("png").join(format!("{name}.exr")));
        assert_eq!(got.0, 3, "{name}");
        assert!(bits(&got.1) == bits(&want), "{name}: the values differ");
    }
    let p = s(&d.path().join("unsigned.dds"));
    assert_eq!(run(&[&p, "--channels", "split"]).0, 0);
    assert_eq!(run(&[&p, "--clip"]).0, 0);
    let to = d.path().join("png");
    assert_eq!(
        names(&to),
        [
            "signed.exr",
            "unsigned.b.exr",
            "unsigned.exr",
            "unsigned.g.exr",
            "unsigned.png",
            "unsigned.r.exr"
        ]
    );
    assert_eq!(png(&to.join("unsigned.png")).0, C::Rgb8);
}

/// Hand values: 0.5 is 127.5, so 128; an sRGB curve gives 188 and a cut-off fraction 127.
#[test]
fn clip_cuts_and_rounds_without_a_curve() {
    let d = dir();
    let px = [[-1.0f32, 0.5, 2.5, 0.25], [f32::NAN, 0.2, 1.0, 0.0]];
    let data: Vec<u8> = px.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let p = d.path().join("sky.dds");
    flat(RGBA32F, 2, 1, 1).save(&p, &data);
    let (code, _, err) = run(&[&s(&p), "--clip"]);
    assert_eq!(code, 0, "{err}");
    let to = d.path().join("png");
    let want = [0, 128, 255, 64, 0, 51, 255, 0];
    assert_eq!(png(&to.join("sky.png")), (C::Rgba8, 2, 1, want.to_vec()));
    assert_eq!(run(&[&s(&p), "--clip", "--channels", "split"]).0, 0);
    assert_eq!(png(&to.join("sky.a.png")), (C::L8, 2, 1, vec![64, 0]));
    assert_eq!(png(&to.join("sky.g.png")), (C::L8, 2, 1, vec![128, 51]));

    let q = d.path().join("rock.dds");
    small(&q, 40);
    let read = || std::fs::read(to.join("rock.png")).unwrap();
    assert_eq!(run(&[&s(&q)]).0, 0);
    let plain = read();
    assert_eq!(run(&[&s(&q), "--clip", "--overwrite"]).0, 0);
    assert!(read() == plain, "--clip changed an 8-bit picture");
}

// ---- cubemaps and what is refused ----

/// Six noise faces of 8x8 with a full chain. Catches faces out of order, turned, stacked, or all read from face 0's
/// chain, and mips taken level by level across the faces.
#[test]
fn a_cubemap_is_one_strip_the_importer_cuts_back_into_the_faces() {
    use engine::config::{CubeLayout, CubemapSpec};
    let d = dir();
    let p = d.path().join("sky_e.dds");
    let chain = [64usize, 16, 4, 1];
    let faces: Vec<Vec<Vec<u8>>> = (0..6)
        .map(|f| {
            (chain.iter().enumerate())
                .map(|(m, n)| noise(100 + f * 10 + m as u32, n * 4))
                .collect()
        })
        .collect();
    let mut dds = flat(RGBA8, 8, 8, 4);
    dds.cube = true;
    dds.save(&p, &faces.concat().concat());
    let (code, _, err) = run(&[&s(&p), "--mip", "1"]);
    assert_eq!(code, 0, "{err}");
    let strip = d.path().join("png").join("sky_e.mip1.png");
    let (img, _) = engine::load::load_image(&strip).unwrap();
    assert_eq!((img.width, img.height), (24, 4));
    let layout = engine::cube::layout::detect(24, 4).unwrap();
    assert_eq!(layout, CubeLayout::Hstrip);
    let cut = engine::cube::layout::import_raw(&img, layout, &CubemapSpec::default()).unwrap();
    for (f, face) in cut.iter().enumerate() {
        let got: Vec<u8> = (face.px.iter().flatten())
            .map(|v| (v * 255.0).round() as u8)
            .collect();
        assert!(got == faces[f][1], "face {f} differs");
    }
}

/// Catches BC1's alpha judged on the first face only.
#[test]
fn a_hole_in_one_cube_face_gives_the_strip_alpha() {
    let d = dir();
    let p = d.path().join("cube.dds");
    let mut data = bc1(0xF00F, 0x1234, [0xE4; 4]).repeat(4);
    data.extend(bc1(0x1234, 0xF00F, [0xE4; 4]));
    data.extend(bc1(0xF00F, 0x1234, [0xE4; 4]));
    let mut dds = flat(BC1, 4, 4, 1);
    dds.cube = true;
    dds.save(&p, &data);
    assert_eq!(run(&[&s(&p)]).0, 0);
    let got = png(&d.path().join("png").join("cube.png"));
    assert_eq!((got.0, got.1, got.2), (C::Rgba8, 24, 4));
}

/// Each bad file beside a good one: it is named with its reason, writes nothing, and the good one is still written.
#[test]
fn a_file_that_cannot_be_read_is_named_and_the_others_go_on() {
    let whole = noise(9, 64);
    let base = || flat(RGBA8, 4, 4, 1);
    let mut array = base();
    array.slices = 2;
    let mut volume = base();
    volume.volume = true;
    let mut oblong = flat(RGBA8, 4, 2, 1);
    oblong.cube = true;
    let mut cubes = base();
    cubes.cube = true;
    cubes.slices = 2;
    let huge = flat(RGBA8, u32::MAX, u32::MAX, 1);
    let wide = flat(BC1, 65536, 65536, 1);
    let cases = [
        ("array", array.bytes(&whole.repeat(2)), "array"),
        ("cut_array", array.bytes(&whole), "truncated"),
        ("cube_array", cubes.bytes(&whole.repeat(12)), "array"),
        ("volume", volume.bytes(&whole), "volume"),
        ("oblong", oblong.bytes(&whole.repeat(3)), "square"),
        ("cut_header", base().bytes(&[])[..60].to_vec(), "truncated"),
        ("cut_data", base().bytes(&whole[..63]), "truncated"),
        ("huge", huge.bytes(&whole), "truncated"),
        ("wide", wide.bytes(&whole), "truncated"),
        ("text", b"not a picture".to_vec(), "not a DDS"),
        ("empty", vec![], "not a DDS"),
    ];
    for (name, bytes, why) in cases {
        let d = dir();
        let bad = d.path().join(format!("a_{name}.dds"));
        std::fs::write(&bad, bytes).unwrap();
        small(&d.path().join("good.dds"), 1);
        let (code, out, err) = run(&[&s(d.path())]);
        assert_eq!(code, 1, "{name}: {out}{err}");
        assert!(
            err.lines().any(|l| l.contains(&s(&bad)) && l.contains(why)),
            "{name}: {err}"
        );
        assert_eq!(names(&d.path().join("png")), ["good.png"], "{name}");
    }
}

// ---- patterns and names ----

#[test]
fn patterns_find_dds_files_and_out_mirrors_below_their_root() {
    let d = dir();
    let tex = d.path().join("tex");
    small(&tex.join("rock.DDS"), 1);
    small(&tex.join("armor").join("iron.dds"), 2);
    small(&tex.join("armor").join("worn").join("steel.dds"), 3);
    std::fs::write(tex.join("notes.txt"), b"x").unwrap();
    std::fs::write(tex.join("other.png"), b"x").unwrap();
    let files = |root: &Path| -> Vec<String> {
        fn walk(at: &Path, root: &Path, v: &mut Vec<String>) {
            for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
                if e.path().is_dir() {
                    walk(&e.path(), root, v);
                } else {
                    v.push(s(e.path().strip_prefix(root).unwrap()).replace('\\', "/"));
                }
            }
        }
        let mut v = vec![];
        walk(root, root, &mut v);
        v.sort();
        v
    };
    let iron = s(&tex.join("armor").join("iron.dds"));
    let cases: [(&[&str], &[&str]); 6] = [
        (&[&s(&tex)], &["rock.png"]),
        (
            &[&s(&tex), "--recursive"],
            &["armor/iron.png", "armor/worn/steel.png", "rock.png"],
        ),
        (&[&iron], &["iron.png"]),
        // Below the folders before the first `*`; a folder a glob names is read like a folder.
        (&[&s(&tex.join("ar*").join("i*.dds"))], &["armor/iron.png"]),
        (
            &[&s(&tex.join("ar*")), "--recursive"],
            &["armor/iron.png", "armor/worn/steel.png"],
        ),
        // The first pattern that names a file decides where it goes.
        (
            &[&iron, &s(&tex), "--recursive"],
            &["armor/worn/steel.png", "iron.png", "rock.png"],
        ),
    ];
    for (i, (args, want)) in cases.into_iter().enumerate() {
        let out = d.path().join(format!("out{i}"));
        let out_arg = s(&out);
        let (code, _, err) = run(&[args, &["--out", &out_arg]].concat());
        assert_eq!(code, 0, "{args:?}: {err}");
        assert_eq!(files(&out), want, "{args:?}");
    }
    assert!(!tex.join("png").exists() && !tex.join("armor").join("png").exists());
    let (code, _, err) = run(&[&s(&tex), "--recursive"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(names(&tex.join("png")), ["rock.png"]);
    assert_eq!(names(&tex.join("armor").join("png")), ["iron.png"]);
}

/// Catches a walk that reports `notes.txt`, which the `*` matches, as a folder it can't list.
#[test]
fn a_glob_passes_over_a_file_where_it_needs_a_folder() {
    let d = dir();
    let tex = d.path().join("tex");
    small(&tex.join("armor").join("iron.dds"), 1);
    std::fs::write(tex.join("notes.txt"), b"x").unwrap();
    let out = d.path().join("out");
    let (code, _, err) = run(&[&s(&tex.join("*").join("*.dds")), "--out", &s(&out)]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(names(&out.join("armor")), ["iron.png"]);
}

/// A folder that can't be listed is named and is exit 1, below a named folder and where a glob has to look into it; the
/// files beside it are written. Without `--recursive` nothing below is read.
#[test]
fn a_folder_that_cannot_be_listed_is_named() {
    let d = dir();
    let tex = d.path().join("tex");
    small(&tex.join("rock.dds"), 1);
    small(&tex.join("armor").join("iron.dds"), 1);
    let Some(closed) = Closed::new(&tex.join("closed")) else {
        eprintln!("skipped: the folder cannot be denied here");
        return;
    };
    let line = format!("{}: ", closed.0.display());
    let glob = s(&tex.join("*").join("*.dds"));
    let tex = s(&tex);
    let cases: [(&[&str], &str, bool); 3] = [
        (&[&tex, "--recursive"], "rock.png", true),
        (&[&tex], "rock.png", false),
        (&[&glob], "armor/iron.png", true),
    ];
    for (i, (args, written, named)) in cases.into_iter().enumerate() {
        let out = d.path().join(format!("out{i}"));
        let out_arg = s(&out);
        let (code, _, err) = run(&[args, &["--out", &out_arg]].concat());
        let lines: Vec<_> = err.lines().map(|l| l.starts_with(&line)).collect();
        assert_eq!(lines, vec![true; usize::from(named)], "{args:?}: {err}");
        assert_eq!(code, i32::from(named), "{args:?}: {err}");
        let written = out.join(written);
        assert!(written.is_file(), "{args:?}");
        // RX3: once a folder counts as unread, nothing that is there is replaced.
        std::fs::write(&written, b"old").unwrap();
        let (code, _, err) = run(&[args, &["--out", &out_arg, "--overwrite"]].concat());
        assert_eq!(code, i32::from(named), "{args:?}: {err}");
        let advice = format!("fix the access to {} and run again", closed.0.display());
        assert_eq!(err.contains(&advice), named, "{args:?}: {err}");
        assert_eq!(
            std::fs::read(&written).unwrap() == b"old",
            named,
            "{args:?}"
        );
    }
    // Nothing found is a usage error, said after the folder.
    let (code, _, err) = run(&[&s(&closed.0)]);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with(&line), "{err}");
}

/// `closed\sub` can't even be looked at, so it can't be told from a file. A folder without a `sub`, a plain file and a
/// dangling link are passed over.
#[test]
fn an_entry_that_cannot_be_looked_at_is_named() {
    let d = dir();
    let tex = d.path().join("tex");
    small(&tex.join("armor").join("sub").join("iron.dds"), 1);
    std::fs::create_dir_all(tex.join("bare")).unwrap();
    std::fs::write(tex.join("notes.txt"), b"x").unwrap();
    let (gone, sub) = (d.path().join("gone"), tex.join("closed").join("sub"));
    std::fs::create_dir_all(&gone).unwrap();
    std::fs::create_dir_all(&sub).unwrap();
    junction(&tex.join("dangling"), &gone);
    std::fs::remove_dir(&gone).unwrap();
    let pattern = s(&tex.join("*").join("sub").join("*.dds"));
    let run_to = |out: &str| run(&[&pattern, "--out", &s(&d.path().join(out))]);
    let (code, _, err) = run_to("quiet");
    assert_eq!((code, err.as_str()), (0, ""));
    // Dropped in reverse: icacls can't change `sub` while the folder above it denies listing.
    let inner = Closed::with(&sub, "R");
    let outer = Closed::new(&tex.join("closed"));
    if inner.is_none() || outer.is_none() || std::fs::metadata(&sub).is_ok() {
        eprintln!("skipped: the folder cannot be denied here");
        return;
    }
    let (code, text, err) = run_to("named");
    assert_eq!((code, text.lines().count()), (1, 1), "{err}");
    let line = format!("{}: ", sub.display());
    assert!(err.starts_with(&line) && err.lines().count() == 1, "{err}");
}

#[test]
fn a_pattern_that_matches_no_dds_is_an_error() {
    let d = dir();
    small(&d.path().join("rock.dds"), 1);
    std::fs::write(d.path().join("rock.png"), b"x").unwrap();
    let (none, not_dds) = (
        s(&d.path().join("nope*.dds")),
        s(&d.path().join("rock.png")),
    );
    for p in [&none, &not_dds] {
        let (code, _, err) = run(&[p]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("no DDS file matches"), "{err}");
    }
    let (code, _, err) = run(&[&s(&d.path().join("rock.dds")), &none]);
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains(&format!("{none}: no DDS file matches")),
        "{err}"
    );
    assert_eq!(names(&d.path().join("png")), ["rock.png"]);
}

// ---- what is there already ----

#[test]
fn an_existing_file_is_kept_and_listed_without_overwrite() {
    let d = dir();
    let p = d.path().join("rock.dds");
    small(&p, 1);
    let to = d.path().join("png");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(to.join("rock.g.png"), b"mine").unwrap();
    // The other channels are written.
    let (code, out, err) = run(&[&s(&p), "--channels", "split"]);
    assert_eq!(code, 1, "{err}");
    assert_eq!(out.lines().count(), 3, "{out}");
    let row = format!(
        "{}: exists, and Tessalith has no record of writing it",
        to.join("rock.g.png").display()
    );
    assert!(err.contains("Not written (1):"), "{err}");
    assert!(err.lines().any(|l| l.trim() == row), "{err}");
    assert!(
        err.trim_end().ends_with("run again with --overwrite"),
        "{err}"
    );
    assert_eq!(std::fs::read(to.join("rock.g.png")).unwrap(), b"mine");
    // The file the command itself wrote is kept too, though its bytes are the same.
    let (code, out, err) = run(&[&s(&p), "--channels", "split"]);
    assert_eq!((code, out.as_str()), (1, ""), "{err}");
    assert!(err.contains("Not written (4):"), "{err}");
    let (code, _, err) = run(&[&s(&p), "--channels", "split", "--overwrite"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(png(&to.join("rock.g.png")).3, [2, 6, 10, 14]);
}

/// Exit 3 outranks the 1 of the bad file, and the good file is still written.
#[test]
fn a_folder_at_the_output_is_exit_3_and_the_others_go_on() {
    let d = dir();
    small(&d.path().join("a.dds"), 1);
    std::fs::write(d.path().join("b.dds"), b"x").unwrap();
    small(&d.path().join("c.dds"), 3);
    let at = d.path().join("png").join("a.png");
    std::fs::create_dir_all(&at).unwrap();
    let (code, out, err) = run(&[&s(d.path()), "--overwrite"]);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("is a folder"), "{err}");
    assert!(!err.contains("Not written"), "{err}");
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(at.is_dir());
    assert!(d.path().join("png").join("c.png").is_file());
}

/// The first input writes; a damaged one before it claims nothing.
#[test]
fn two_inputs_for_one_output_write_the_first() {
    let d = dir();
    for (sub, v) in [("b", 40u8), ("c", 80)] {
        small(&d.path().join(sub).join("rock.dds"), v);
    }
    std::fs::create_dir_all(d.path().join("a")).unwrap();
    std::fs::write(d.path().join("a").join("rock.dds"), b"x").unwrap();
    let out = d.path().join("out");
    let of = |sub: &str| s(&d.path().join(sub).join("rock.dds"));
    let (code, text, err) = run(&[
        &of("c"),
        &of("b"),
        &of("a"),
        "--out",
        &s(&out),
        "--overwrite",
    ]);
    assert_eq!(code, 1, "{err}");
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(
        err.lines()
            .any(|l| l.contains(&of("c")) && l.contains(&of("b"))),
        "{err}"
    );
    assert_eq!(png(&out.join("rock.png")).3[0], 40);
}

/// As HS10: the input is a `.dds` link to a file named like the output. Without the check `--overwrite` replaces it.
#[test]
fn an_output_never_replaces_an_input() {
    let d = dir();
    let real = d.path().join("rock.png");
    small(&real, 7);
    let link = d.path().join("rock.dds");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&real, &link);
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(&real, &link);
    if let Err(e) = made {
        assert!(
            cfg!(windows) && e.raw_os_error() == Some(1314),
            "cannot create symbolic link: {e}"
        );
        eprintln!("skipped: missing privilege to create a symbolic link ({e})");
        return;
    }
    let before = std::fs::read(&real).unwrap();
    for extra in [None, Some("--overwrite")] {
        let mut args = vec![s(&link), "--out".into(), s(d.path())];
        args.extend(extra.map(String::from));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, _, err) = run(&args);
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("would replace an input of this run"), "{err}");
        assert!(!err.contains("--overwrite"), "{err}");
        assert!(std::fs::read(&real).unwrap() == before);
    }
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

/// Catches a write that follows a junction below the output root, and one through a `png` folder that is one.
#[test]
fn a_link_below_the_output_root_is_refused() {
    let d = dir();
    let (tex, out, away) = (
        d.path().join("tex"),
        d.path().join("out"),
        d.path().join("away"),
    );
    small(&tex.join("armor").join("iron.dds"), 1);
    small(&tex.join("rock.dds"), 1);
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&away).unwrap();
    for n in ["iron.png", "rock.png"] {
        std::fs::write(away.join(n), b"theirs").unwrap();
    }
    junction(&out.join("armor"), &away);
    junction(&tex.join("png"), &away);
    let (code, text, err) = run(&[&s(&tex), "--recursive", "--overwrite", "--out", &s(&out)]);
    assert_eq!(code, 1, "{err}");
    assert!(
        err.lines()
            .any(|l| l.contains(&s(&out.join("armor"))) && l.contains("link")),
        "{err}"
    );
    assert_eq!(text.lines().count(), 1, "{text}");
    let (code, _, err) = run(&[&s(&tex.join("rock.dds")), "--overwrite"]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("link"), "{err}");
    for n in ["iron.png", "rock.png"] {
        assert_eq!(std::fs::read(away.join(n)).unwrap(), b"theirs", "{n}");
    }
}

/// A `..` after the glob's first `*` would put the file above `--out`. Without a wildcard in the last part, Windows
/// resolves the whole pattern to one file; taken as a literal, that would replace `out\rock.png`.
#[test]
fn a_mirrored_path_cannot_leave_out() {
    let d = dir();
    small(&d.path().join("rock.dds"), 1);
    std::fs::create_dir_all(d.path().join("tex").join("armor")).unwrap();
    let out = d.path().join("deep").join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("rock.png"), b"theirs").unwrap();
    let pattern = d.path().join("tex").join("*").join("..").join("..");
    for last in ["rock.dds", "ro*.dds"] {
        let p = s(&pattern.join(last));
        let (code, text, err) = run(&[&p, "--out", &s(&out), "--overwrite"]);
        assert_eq!((code, text.as_str()), (1, ""), "{last}: {err}");
        assert!(err.contains(&p) && err.contains(".."), "{last}: {err}");
        assert_eq!(names(&d.path().join("deep")), ["out"], "{last}");
        assert_eq!(std::fs::read(out.join("rock.png")).unwrap(), b"theirs");
    }
    // Before the first wildcard a `..` is only where the files are.
    let up = d.path().join("tex").join("..").join("ro*.dds");
    let (code, _, err) = run(&[&s(&up), "--out", &s(&d.path().join("ok"))]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(names(&d.path().join("ok")), ["rock.png"]);
}

/// Windows drops the dot at the end of `armor.`, so a plain join would write into the folder `armor`.
#[cfg(windows)]
#[test]
fn a_folder_name_windows_would_change_is_refused() {
    let d = dir();
    // A `\\?\` path keeps the name as it is.
    let tex = d.path().canonicalize().unwrap().join("tex");
    small(&tex.join("armor.").join("iron.dds"), 1);
    let out = d.path().join("out");
    let theirs = out.join("armor").join("iron.png");
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::write(&theirs, b"theirs").unwrap();
    let runs = [tex.clone(), tex.join("ar*")]
        .map(|p| run(&[&s(&p), "--recursive", "--overwrite", "--out", &s(&out)]));
    std::fs::remove_dir_all(&tex).unwrap();
    for (code, text, err) in runs {
        assert_eq!((code, text.as_str()), (1, ""), "{err}");
        assert!(err.contains("not a safe path"), "{err}");
        assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");
    }
}

/// One file under a relative and an absolute spelling. Taken for two, the second has its own root and replaces the
/// flat `iron.png`.
#[test]
fn a_file_named_twice_is_written_once_below_its_first_root() {
    let d = dir();
    let iron = d.path().join("tex").join("armor").join("iron.dds");
    small(&iron, 1);
    let out = d.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("iron.png"), b"theirs").unwrap();
    let o = common::sdc()
        .current_dir(d.path())
        .args(["png", "tex", &s(&iron), "--recursive", "--overwrite"])
        .args(["--out", "out"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert_eq!(String::from_utf8_lossy(&o.stdout).lines().count(), 1);
    assert!(out.join("armor").join("iron.png").is_file());
    assert_eq!(std::fs::read(out.join("iron.png")).unwrap(), b"theirs");
}

/// `rock` and an unpaired surrogate reads as `rock` and U+FFFD, which is the name of another file.
#[cfg(windows)]
#[test]
fn a_name_that_is_no_unicode_is_refused() {
    use std::os::windows::ffi::OsStringExt;
    let d = dir();
    let mut name: Vec<u16> = "rock".encode_utf16().collect();
    name.push(0xD800);
    name.extend(".dds".encode_utf16());
    small(&d.path().join(std::ffi::OsString::from_wide(&name)), 1);
    small(&d.path().join("good.dds"), 1);
    let out = d.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let theirs = out.join("rock\u{fffd}.png");
    std::fs::write(&theirs, b"theirs").unwrap();
    let (code, text, err) = run(&[&s(d.path()), "--out", &s(&out), "--overwrite"]);
    assert_eq!((code, text.lines().count()), (1, 1), "{text}{err}");
    assert!(
        err.contains("rock\u{fffd}.dds") && err.contains("Unicode"),
        "{err}"
    );
    assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");
    assert!(out.join("good.png").is_file());
}

/// `σ` and `ς` share a claim. Judged by the claim first, the folder at `ς.png` is listed as a file to overwrite.
#[test]
fn a_folder_at_the_output_is_exit_3_though_its_claim_is_held() {
    let d = dir();
    let out = d.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("\u{3c3}.png"), b"theirs").unwrap();
    if std::fs::create_dir(out.join("\u{3c2}.png")).is_err() {
        eprintln!("skipped: the temp folder folds the two sigmas into one name");
        return;
    }
    let (a, b) = (
        d.path().join("a").join("\u{3c3}.dds"),
        d.path().join("b").join("\u{3c2}.dds"),
    );
    small(&a, 1);
    small(&b, 1);
    let (code, _, err) = run(&[&s(&a), &s(&b), "--out", &s(&out)]);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("Not written (1):"), "{err}");
    assert!(err.contains("\u{3c2}.png is a folder"), "{err}");
}

// ---- projects ----

fn touch(p: PathBuf) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b"").unwrap();
}

fn project_lines(err: &str) -> usize {
    err.lines().filter(|l| l.contains("sdc.toml")).count()
}

/// The default folder would be read as textures by the next export. An in-place export has both marks in one folder.
#[test]
fn a_dds_in_a_project_needs_out() {
    for in_place in [false, true] {
        let d = dir();
        let proj = d.path().join("proj");
        touch(proj.join("sdc.toml"));
        if in_place {
            touch(proj.join("_sdc").join("manifest.jsonl"));
        }
        let armor = proj.join("textures").join("armor");
        small(&armor.join("iron.dds"), 1);
        small(&armor.join("steel.dds"), 1);
        let (code, out, err) = run(&[&s(&armor)]);
        assert_eq!((code, out.as_str()), (1, ""), "{err}");
        assert!(
            err.contains(&s(&armor.join("iron.dds"))) && err.contains("--out"),
            "{err}"
        );
        assert!(!armor.join("png").exists());
        // Outside the project nothing is said; inside it one line, however many files.
        let away = s(&d.path().join("away"));
        let (code, _, err) = run(&[&s(&armor), "--out", &away]);
        assert_eq!((code, project_lines(&err)), (0, 0), "{err}");
        let inside = proj.join("check");
        let (code, out, err) = run(&[&s(&armor), "--out", &s(&inside)]);
        assert_eq!((code, project_lines(&err)), (0, 1), "{err}");
        assert_eq!(out.lines().count(), 2, "{out}");
        assert_eq!(names(&inside), ["iron.png", "steel.png"]);
    }
}

/// An export skips its own output folder, so a `png` folder in there is never read, though a project lies above.
#[test]
fn an_export_folder_inside_a_project_takes_the_png_folder() {
    let d = dir();
    let proj = d.path().join("proj");
    let export = proj.join("export");
    touch(proj.join("sdc.toml"));
    touch(export.join("_sdc").join("manifest.jsonl"));
    let armor = export.join("textures").join("armor");
    small(&armor.join("iron.dds"), 1);
    let (code, _, err) = run(&[&s(&armor)]);
    assert_eq!((code, project_lines(&err)), (0, 0), "{err}");
    assert_eq!(names(&armor.join("png")), ["iron.png"]);
}

/// Catches a check of `--out` alone: the project is a folder the mirrored path runs into.
#[test]
fn a_project_below_out_is_named_once() {
    let d = dir();
    let tex = d.path().join("tex");
    small(&tex.join("a.dds"), 1);
    small(&tex.join("mod").join("b.dds"), 1);
    small(&tex.join("mod").join("c.dds"), 1);
    let out = d.path().join("out");
    touch(out.join("mod").join("sdc.toml"));
    let (code, _, err) = run(&[&s(&tex), "--recursive", "--out", &s(&out)]);
    assert_eq!((code, project_lines(&err)), (0, 1), "{err}");
    assert_eq!(names(&out.join("mod")), ["b.png", "c.png", "sdc.toml"]);
}

/// An export follows links, so a project reads a folder a junction points at. The DDS is named through the project,
/// then through a junction that leads into it.
#[test]
fn a_project_is_found_through_a_junction_either_way() {
    let d = dir();
    let (proj, store) = (d.path().join("proj"), d.path().join("store"));
    touch(proj.join("sdc.toml"));
    small(&store.join("rock.dds"), 1);
    small(&proj.join("own").join("iron.dds"), 1);
    junction(&proj.join("textures"), &store);
    junction(&d.path().join("way in"), &proj.join("own"));
    for p in [
        proj.join("textures").join("rock.dds"),
        d.path().join("way in").join("iron.dds"),
    ] {
        let (code, out, err) = run(&[&s(&p)]);
        assert_eq!((code, out.as_str()), (1, ""), "{}: {err}", p.display());
    }
    assert_eq!(names(&store), ["rock.dds"]);
    assert_eq!(names(&proj.join("own")), ["iron.dds"]);
}

/// The two things a user must know before relying on the files.
#[test]
fn the_help_says_what_the_files_are_for() {
    let (code, out, _) = run(&["--help"]);
    assert_eq!(code, 0);
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for want in [
        "What compression lost stays lost",
        "An export reads every folder below its source",
        "look darker than in the game",
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
}
