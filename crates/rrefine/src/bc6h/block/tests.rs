//! Compare the unsigned block model with texcore's BC6H decoder.

use super::{
    anchors, decode, delta_fits, finished, normalise_anchors, pack, palette, region_of, unpack,
    BlockError, Model, LAYOUT, MODES,
};
use crate::Rgb;
use half::f16;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use texcore::dds::DdsPixelFormat;
use texcore::decode::{decode_level, Decoded};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n)) as u32
    }
}

/// Exact f32 -> half bits: bcdec's floats come from halves, so the conversion must round-trip.
fn halves(v: [f32; 3]) -> Rgb {
    v.map(|x| {
        let h = f16::from_f32(x);
        assert_eq!(
            h.to_f32().to_bits(),
            x.to_bits(),
            "texcore value {x} is not a half"
        );
        h.to_bits()
    })
}

/// texcore's decode of one block (`decode_level(Bc6hUf16, 4, 4, ..)`), as half bits, texel `t` = row * 4 + column.
fn texcore_block(b: &[u8; 16]) -> [Rgb; 16] {
    let Decoded::Hdr(px) = decode_level(DdsPixelFormat::Bc6hUf16, 4, 4, b).expect("decode_level")
    else {
        panic!("BC6H decoded as LDR")
    };
    std::array::from_fn(|t| halves(px[t]))
}

fn assert_decode_matches(m: &Model, b: &[u8; 16], what: &str) {
    let ours = decode(m);
    let theirs = texcore_block(b);
    for t in 0..16 {
        for c in 0..3 {
            assert_eq!(
                ours[t][c], theirs[t][c],
                "{what}: texel {t} channel {c}: model {:#06x}, texcore {:#06x}; model {m:?}, bytes {b:02x?}",
                ours[t][c], theirs[t][c]
            );
        }
    }
}

fn mask(epb: u8) -> u32 {
    (1u32 << epb) - 1
}

/// A code with a share of edge values (0, 1, max - 1, max).
fn code(rng: &mut Rng, epb: u8) -> u16 {
    let m = mask(epb);
    (match rng.below(8) {
        0 => 0,
        1 => 1,
        2 => m - 1,
        3 => m,
        _ => rng.below(m + 1),
    }) as u16
}

/// A signed `d`-bit delta with a share of the range's ends and zero.
fn delta(rng: &mut Rng, d: u8) -> i32 {
    let half = 1i32 << (d - 1);
    match rng.below(8) {
        0 => -half,
        1 => half - 1,
        2 => 0,
        _ => rng.below(1 << d) as i32 - half,
    }
}

fn model_index_bits(mode: u8) -> u8 {
    if MODES[mode as usize].regions == 2 {
        3
    } else {
        4
    }
}

/// A valid model built by construction: base codes, deltas drawn in their signed range and wrapped, anchors' top
/// bits clear.
fn random_model(rng: &mut Rng, mode: u8) -> Model {
    let info = &MODES[mode as usize];
    let regions = info.regions as usize;
    let mut m = Model {
        mode,
        part: if regions == 2 { rng.below(32) as u8 } else { 0 },
        ep: [[[0; 3]; 2]; 2],
        idx: [0; 16],
    };
    for c in 0..3 {
        m.ep[0][0][c] = code(rng, info.epb);
    }
    for e in 1..2 * regions {
        for c in 0..3 {
            m.ep[e / 2][e % 2][c] = if info.transformed {
                ((i32::from(m.ep[0][0][c]) + delta(rng, info.delta[c])) as u32 & mask(info.epb))
                    as u16
            } else {
                code(rng, info.epb)
            };
        }
    }
    let ib = model_index_bits(mode);
    for t in 0..16 {
        m.idx[t] = rng.below(1 << ib) as u8;
    }
    let a = anchors(&m);
    for &t in &a[..regions] {
        m.idx[t] &= (1 << (ib - 1)) - 1;
    }
    m
}

#[test]
fn every_mode_round_trips_random_models() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for mode in 0..14u8 {
        let mut parts = [0u32; 32];
        for _ in 0..20_000 {
            let m = random_model(&mut rng, mode);
            assert!(delta_fits(&m), "mode {mode}: fixture breaks a delta: {m:?}");
            let b = pack(&m).unwrap_or_else(|e| panic!("mode {mode}: pack {e:?} on {m:?}"));
            assert_eq!(
                unpack(&b),
                Ok(m),
                "mode {mode}: unpack(pack(m)) != m, bytes {b:02x?}"
            );
            assert_decode_matches(&m, &b, &format!("mode {mode}"));
            parts[m.part as usize] += 1;
        }
        if MODES[mode as usize].regions == 2 {
            assert!(
                parts.iter().all(|&n| n > 0),
                "mode {mode}: a partition was never drawn: {parts:?}"
            );
        }
    }
}

/// The frozen dumps name each image `<set>_<image>_<width>x<height>.bin`.
fn size_of(name: &str) -> (u32, u32) {
    let stem = name.strip_suffix(".bin").expect(".bin");
    let (_, size) = stem.rsplit_once('_').expect("_<width>x<height>");
    let (w, h) = size.split_once('x').expect("<width>x<height>");
    (w.parse().expect("width"), h.parse().expect("height"))
}

#[derive(Default)]
struct Counts {
    blocks: u64,
    unpack_errors: u64,
    repack_mismatches: u64,
    decode_mismatches: u64,
}

impl Counts {
    fn add(&mut self, other: &Self) {
        self.blocks += other.blocks;
        self.unpack_errors += other.unpack_errors;
        self.repack_mismatches += other.repack_mismatches;
        self.decode_mismatches += other.decode_mismatches;
    }

    fn write(&self, log: &mut impl Write, label: &str) {
        writeln!(
            log,
            "{label}: {} blocks, {} unpack errors, {} repack mismatches, {} decode mismatches",
            self.blocks, self.unpack_errors, self.repack_mismatches, self.decode_mismatches
        )
        .expect("write corpus counts");
    }
}

fn check_dump(
    log: &mut impl Write,
    path: &std::path::Path,
    name: &str,
    hist: &mut [u64; 14],
) -> Counts {
    let bytes = fs::read(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let (w, h) = size_of(name);
    assert!(
        w > 0 && h > 0 && w.is_multiple_of(4) && h.is_multiple_of(4),
        "{name}: expected complete 4x4 blocks"
    );
    assert_eq!(
        bytes.len(),
        w as usize * h as usize,
        "{name}: expected {w}x{h} BC6H"
    );
    let Decoded::Hdr(px) =
        decode_level(DdsPixelFormat::Bc6hUf16, w, h, &bytes).expect("decode dump")
    else {
        panic!("{name}: BC6H decoded as LDR");
    };
    let width = w as usize;
    let block_width = width / 4;
    let mut counts = Counts::default();
    let (blocks, _) = bytes.as_chunks::<16>();
    for (i, b) in blocks.iter().enumerate() {
        counts.blocks += 1;
        let m = match unpack(b) {
            Ok(m) => m,
            Err(err) => {
                counts.unpack_errors += 1;
                if counts.unpack_errors == 1 {
                    writeln!(log, "{name} block {i}: unpack {err:?}, bytes {b:02x?}").unwrap();
                }
                continue;
            }
        };
        hist[m.mode as usize] += 1;
        let packed = pack(&m);
        if packed != Ok(*b) {
            counts.repack_mismatches += 1;
            if counts.repack_mismatches == 1 {
                writeln!(
                    log,
                    "{name} block {i}: repack {packed:02x?}, expected {b:02x?}; {m:?}"
                )
                .unwrap();
            }
        }
        let (bx, by) = (i % block_width, i / block_width);
        let mismatch = decode(&m).into_iter().enumerate().find_map(|(t, ours)| {
            let theirs = halves(px[(by * 4 + t / 4) * width + bx * 4 + t % 4]);
            (ours != theirs).then_some((t, ours, theirs))
        });
        if let Some((t, ours, theirs)) = mismatch {
            counts.decode_mismatches += 1;
            if counts.decode_mismatches == 1 {
                writeln!(
                    log,
                    "{name} block {i} texel {t}: model {ours:04x?}, texcore {theirs:04x?}, bytes {b:02x?}; {m:?}"
                )
                .unwrap();
            }
        }
    }
    counts.write(log, name);
    counts
}

/// Set BC6H_BLOCK_DUMPS, BC6H_BLOCK_LOG (a new file) and BC6H_BLOCK_REVISION before running this test.
#[test]
#[ignore = "requires the frozen ISPC dumps and an explicit output log"]
fn every_dumped_block_repacks_bit_exact() {
    let root = PathBuf::from(std::env::var_os("BC6H_BLOCK_DUMPS").expect("BC6H_BLOCK_DUMPS"));
    let out = PathBuf::from(std::env::var_os("BC6H_BLOCK_LOG").expect("BC6H_BLOCK_LOG"));
    let revision = std::env::var("BC6H_BLOCK_REVISION").expect("BC6H_BLOCK_REVISION");
    assert!(
        !revision.trim().is_empty(),
        "BC6H_BLOCK_REVISION must name the tested revision"
    );
    let mut log = BufWriter::new(
        File::create_new(&out).unwrap_or_else(|err| panic!("{}: {err}", out.display())),
    );
    writeln!(
        log,
        "Revision {revision}; set dumps-t4 L6/L7n A1k+B512, L5/L8q hdr_real"
    )
    .unwrap();
    log.flush().unwrap();

    let sets: [(&str, &[&str], u64); 4] = [
        ("L6", &["A1k_", "B512_"], 2_531_328),
        ("L7n", &["A1k_", "B512_"], 2_531_328),
        ("L5", &["hdr_real_"], 589_824),
        ("L8q", &["hdr_real_"], 589_824),
    ];
    let mut total = Counts::default();
    for (folder, prefixes, expected) in sets {
        let dir = root.join(folder);
        let mut names: Vec<String> = fs::read_dir(&dir)
            .unwrap_or_else(|err| panic!("{}: {err}", dir.display()))
            .map(|e| {
                e.expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|n| n.ends_with(".bin") && prefixes.iter().any(|p| n.starts_with(p)))
            .collect();
        names.sort();
        let mut counts = Counts::default();
        let mut hist = [0; 14];
        writeln!(log, "{folder}: {} images", names.len()).unwrap();
        for name in names {
            counts.add(&check_dump(&mut log, &dir.join(&name), &name, &mut hist));
            log.flush().unwrap();
        }
        counts.write(&mut log, folder);
        writeln!(log, "{folder} D3D modes 1–14: {hist:?}").unwrap();
        log.flush().unwrap();
        assert_eq!(counts.blocks, expected, "{folder}: block count");
        total.add(&counts);
    }
    total.write(&mut log, "Total");
    log.flush().unwrap();
    assert_eq!(total.blocks, 6_242_304, "corpus block count");
    assert_eq!(
        (
            total.unpack_errors,
            total.repack_mismatches,
            total.decode_mismatches
        ),
        (0, 0, 0),
        "unpack, repack and decode mismatches (see {})",
        out.display()
    );
}

/// Every endpoint equal to `base`, indices 0: a model whose deltas are all 0.
fn flat(mode: u8, base: u16) -> Model {
    let mut m = Model {
        mode,
        part: 0,
        ep: [[[base; 3]; 2]; 2],
        idx: [0; 16],
    };
    if MODES[mode as usize].regions == 1 {
        m.ep[1] = [[0; 3]; 2];
    }
    m
}

#[test]
fn a_delta_one_past_its_range_is_refused() {
    let mut checked = 0;
    for mode in 0..14u8 {
        let info = &MODES[mode as usize];
        if !info.transformed {
            continue;
        }
        let size = 1i64 << info.epb;
        // A mid base, and base 0 so the negative side wraps through the top of the code range.
        for base in [(size / 2) as u16 + 3, 0] {
            for e in 1..2 * info.regions as usize {
                for c in 0..3 {
                    let half = 1i64 << (info.delta[c] - 1);
                    let at = |off: i64| {
                        let mut m = flat(mode, base);
                        m.ep[e / 2][e % 2][c] = (i64::from(base) + off).rem_euclid(size) as u16;
                        m
                    };
                    for off in [half, -half - 1] {
                        let m = at(off);
                        assert!(
                            !delta_fits(&m),
                            "mode {mode} ep {e} ch {c} base {base} off {off}: fits"
                        );
                        assert_eq!(
                            pack(&m),
                            Err(BlockError::DeltaRange),
                            "mode {mode} ep {e} ch {c} off {off}"
                        );
                    }
                    for off in [half - 1, -half] {
                        let m = at(off);
                        assert!(
                            delta_fits(&m),
                            "mode {mode} ep {e} ch {c} base {base} off {off}: refused"
                        );
                        let b = pack(&m).unwrap_or_else(|er| {
                            panic!("mode {mode} ep {e} ch {c} off {off}: {er:?}")
                        });
                        assert_eq!(unpack(&b), Ok(m));
                        assert_decode_matches(
                            &m,
                            &b,
                            &format!("mode {mode} ep {e} ch {c} off {off}"),
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    // 9 two-region transformed modes x 3 endpoints + 3 one-region x 1, x 3 channels x 2 bases x 2 offsets
    assert_eq!(checked, (9 * 3 + 3) * 3 * 2 * 2);
}

#[test]
fn a_wrapped_delta_packs() {
    // D3D mode 1 (index 0): 10-bit endpoints, 5-bit deltas. Base R 1023, region 0 B R 0: (0 - 1023) mod 1024 = +1.
    // A plain signed difference (-1023) would refuse it.
    let mut m = flat(0, 500);
    m.ep[0][0][0] = 1023;
    m.ep[0][1][0] = 0;
    m.ep[1] = [[1023, 500, 500], [1023, 500, 500]];
    m.idx = [0, 1, 2, 3, 4, 5, 6, 7, 0, 1, 2, 3, 4, 5, 6, 3];
    assert!(delta_fits(&m));
    let b = pack(&m).expect("a wrapped +1 packs");
    let v = u128::from_le_bytes(b);
    assert_eq!((v >> 35) & 31, 1, "rx[4:0] holds the delta +1");
    assert_eq!(unpack(&b), Ok(m));
    assert_decode_matches(&m, &b, "wrapped delta");
}

#[test]
fn every_delta_is_relative_to_region_zero_a() {
    // D3D mode 1: deltas of 5 bits, -16..=15. Region 0 A = 100 on every channel.
    let mut m = flat(0, 100);
    m.part = 13;
    // Region 1 A = +15 and B = -15 from region 0's A (both fit); B - region 1's A = -30 does not.
    m.ep[1][0][1] = 115;
    m.ep[1][1][1] = 85;
    assert!(delta_fits(&m));
    let b = pack(&m).expect("region 1 within range of region 0's A packs");
    assert_eq!(unpack(&b), Ok(m));
    assert_decode_matches(&m, &b, "deltas against region 0 A");
    // The converse: region 1 B = +25 from region 0's A (does not fit), +10 from region 1's A (would fit).
    let mut n = flat(0, 100);
    n.part = 13;
    n.ep[1][0][1] = 115;
    n.ep[1][1][1] = 125;
    assert!(!delta_fits(&n));
    assert_eq!(pack(&n), Err(BlockError::DeltaRange));
}

#[test]
fn an_anchor_swap_that_breaks_a_delta_gives_none() {
    // D3D mode 1: region 0 R A = 32, B = 16 (delta -16). Region 1 R = 24 fits under base 32 (-8) and under base 16
    // (+8); G and B are equal everywhere. Texel 0's index has its top bit set.
    let mut m = flat(0, 300);
    m.ep[0][0][0] = 32;
    m.ep[0][1][0] = 16;
    m.ep[1][0][0] = 24;
    m.ep[1][1][0] = 24;
    m.idx[0] = 5;
    assert!(delta_fits(&m));
    assert_eq!(pack(&m), Err(BlockError::AnchorMsb));
    // The swap makes region 0 (16, 32): +16 needs a sixth bit.
    let mut swapped = m;
    swapped.ep[0].swap(0, 1);
    assert!(!delta_fits(&swapped));
    assert_eq!(normalise_anchors(&m), None);
}

fn check_normalised(m: &Model, what: &str) {
    assert_eq!(pack(m), Err(BlockError::AnchorMsb), "{what}");
    let n = normalise_anchors(m)
        .unwrap_or_else(|| panic!("{what}: the swap fits, so normalise gives a model"));
    assert_eq!(
        decode(&n),
        decode(m),
        "{what}: normalising changed the decode"
    );
    let ib = model_index_bits(m.mode);
    for &t in &anchors(&n)[..MODES[m.mode as usize].regions as usize] {
        assert!(
            n.idx[t] < 1 << (ib - 1),
            "{what}: anchor {t} keeps its top bit"
        );
    }
    let b = pack(&n).unwrap_or_else(|e| panic!("{what}: {e:?}"));
    assert_eq!(unpack(&b), Ok(n));
    assert_decode_matches(&n, &b, what);
}

#[test]
fn an_anchor_with_its_top_bit_set_is_refused_and_normalised() {
    // D3D mode 1, region 0's anchor: R (32, 20), swap gives +12; region 1 R 26 fits both bases.
    let mut m = flat(0, 300);
    m.ep[0][0][0] = 32;
    m.ep[0][1][0] = 20;
    m.ep[1] = [[26, 300, 300], [26, 300, 300]];
    m.idx = [5, 1, 2, 7, 0, 6, 3, 4, 1, 2, 3, 4, 5, 6, 7, 2];
    check_normalised(&m, "region 0 anchor");
    // Region 1's anchor (partition 0: texel 15), D3D mode 3 (index 2).
    let mut m = flat(2, 1000);
    m.ep[1][0][0] = 1010;
    m.ep[1][1][0] = 990;
    m.idx = [1, 2, 3, 4, 5, 6, 7, 0, 1, 2, 3, 4, 5, 6, 7, 6];
    check_normalised(&m, "region 1 anchor");
    // Partition 17 (second anchor texel 2), both anchors set.
    let mut m = flat(5, 200);
    m.part = 17;
    m.ep[0][1] = [210, 190, 205];
    // Region 1 B fits under the old base (-5, +4, -4) and the swapped one (-15, +14, -9).
    m.ep[1][1] = [195, 204, 196];
    m.idx = [4, 1, 7, 0, 5, 6, 3, 2, 1, 2, 3, 4, 5, 6, 7, 2];
    check_normalised(&m, "both anchors, partition 17");
    // One-region modes: D3D 11 (not transformed) and D3D 12 (transformed), texel 0's index above 7.
    let mut m = flat(10, 0);
    m.ep[0] = [[10, 700, 1023], [900, 3, 512]];
    m.idx = std::array::from_fn(|t| 15 - t as u8);
    check_normalised(&m, "one region, D3D 11");
    let mut m = flat(11, 1500);
    m.ep[0][1] = [1700, 1300, 1755];
    m.idx = std::array::from_fn(|t| (t as u8 * 7 + 9) % 16);
    check_normalised(&m, "one region, D3D 12");
    // Random models with random anchors: every Some packs to the same decode; None only when the swap breaks a delta.
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    let (mut some, mut none) = (0, 0);
    for mode in 0..14u8 {
        for _ in 0..2_000 {
            let mut m = random_model(&mut rng, mode);
            let ib = model_index_bits(mode);
            for t in 0..16 {
                m.idx[t] = rng.below(1 << ib) as u8;
            }
            match normalise_anchors(&m) {
                Some(n) => {
                    some += 1;
                    assert_eq!(decode(&n), decode(&m), "mode {mode}");
                    let b = pack(&n).unwrap_or_else(|e| panic!("mode {mode}: {e:?} on {n:?}"));
                    assert_decode_matches(&m, &b, &format!("mode {mode} normalised"));
                }
                None => {
                    none += 1;
                    assert!(
                        MODES[mode as usize].transformed,
                        "mode {mode}: None without deltas"
                    );
                }
            }
        }
    }
    println!("random normalise: {some} Some, {none} None");
    assert!(some > 0 && none > 0);
}

#[test]
fn unquantise_edges_match_texcore() {
    for mode in 0..14u8 {
        let info = &MODES[mode as usize];
        let top = mask(info.epb) as u16;
        assert_eq!(finished(0, info.epb), 0, "mode {mode}");
        assert_eq!(finished(top, info.epb), 0x7BFF, "mode {mode}");
        let n_entries = if info.regions == 2 { 8 } else { 16 };
        // (A, B) on every channel of every endpoint pair, 0 and all-ones; on a transformed mode (0, top) is the
        // wrapped delta -1 and (top, 0) the wrapped +1.
        for (a, b) in [(0, 0), (top, top), (0, top), (top, 0)] {
            let mut m = flat(mode, a);
            for r in 0..info.regions as usize {
                m.ep[r] = [[a; 3], [b; 3]];
            }
            m.idx = std::array::from_fn(|t| (t % n_entries) as u8);
            for &t in &anchors(&m)[..info.regions as usize] {
                m.idx[t] = 0;
            }
            m.part = 0;
            let bytes = pack(&m).unwrap_or_else(|e| panic!("mode {mode} ({a}, {b}): {e:?}"));
            assert_decode_matches(&m, &bytes, &format!("mode {mode} ({a:#x}, {b:#x})"));
            let p = palette(&m, 0);
            assert_eq!(
                p[0],
                [finished(a, info.epb); 3],
                "mode {mode}: entry 0 is A's finish"
            );
            assert_eq!(
                p[n_entries - 1],
                [finished(b, info.epb); 3],
                "mode {mode}: the last entry is B's finish"
            );
        }
    }
    // D3D 14 (16-bit endpoints: unquantise is the identity), codes 0x0000, 0x3C00, 0xFFFF and wraps around them.
    for (a, b) in [
        (0x0000u16, 0xFFFFu16),
        (0xFFFF, 0x0000),
        (0x3C00, 0x3C07),
        (0x3C00, 0x3BF8),
        (0xFFFF, 0xFFFF),
    ] {
        let mut m = flat(13, a);
        m.ep[0] = [[a; 3], [b; 3]];
        m.idx = std::array::from_fn(|t| t as u8);
        m.idx[0] = 0;
        let bytes = pack(&m).unwrap_or_else(|e| panic!("D3D 14 ({a:#x}, {b:#x}): {e:?}"));
        assert_decode_matches(&m, &bytes, &format!("D3D 14 ({a:#x}, {b:#x})"));
        assert_eq!(texcore_block(&bytes)[0], [finished(a, 16); 3]);
    }
    assert_eq!(finished(0x3C00, 16), ((0x3C00u32 * 31) >> 6) as u16);
}

#[test]
fn a_reserved_mode_field_is_an_error() {
    let mut rng = Rng(0xDEAD_BEEF_0BAD_F00D);
    // Check a reserved prefix first, then cycle through every five-bit field.
    for field in (0..32).map(|i| (i + 19) % 32) {
        let reserved = [0b10011, 0b10111, 0b11011, 0b11111].contains(&field);
        for _ in 0..200 {
            let mut b = [0u8; 16];
            for (k, byte) in b.iter_mut().enumerate() {
                *byte = (rng.next() >> (8 * (k % 8))) as u8;
            }
            b[0] = (b[0] & !31) | field;
            let r = unpack(&b);
            if reserved {
                assert_eq!(r, Err(BlockError::ReservedMode), "field {field:#07b}");
            } else {
                let m = r.unwrap_or_else(|e| panic!("field {field:#07b}: {e:?}"));
                assert_eq!(
                    pack(&m),
                    Ok(b),
                    "field {field:#07b}: every bit of a non-reserved mode is a field"
                );
                assert_decode_matches(&m, &b, &format!("field {field:#07b}"));
            }
        }
    }
}

#[test]
fn region_of_reads_the_mode() {
    let two = flat(0, 10);
    assert_eq!(region_of(&two, 3), 1, "partition 0, texel 3, two regions");
    assert_eq!(region_of(&two, 0), 0);
    assert_eq!(anchors(&two), [0, 15]);
    let one = flat(10, 10);
    assert_eq!(one.part, 0);
    assert_eq!(region_of(&one, 3), 0, "one region");
    let mut p17 = two;
    p17.part = 17;
    assert_eq!(anchors(&p17), [0, 2]);
    assert_eq!(region_of(&p17, 2), 1);
    assert_eq!(region_of(&p17, 3), 1);
    assert_eq!(region_of(&p17, 4), 0);
}
#[test]
fn mixed_channel_interpolation_rounds_before_finishing() {
    // D3D 11, with 10-bit endpoint codes and 4-bit indices.
    let mut m = flat(10, 0);
    m.ep[0] = [[1, 24, 900], [705, 1023, 50]];
    m.idx[1] = 1;
    m.idx[10] = 12;
    let decoded = decode(&m);
    // At weight 4, G is (356220 + 32) >> 6 = 5566 before the UF16 finish.
    assert_eq!(decoded[1], [0x0582, 0x0a88, 0x669c]);
    // At weight 51, G is (3362669 + 32) >> 6 = 52542.
    assert_eq!(decoded[10], [0x441d, 0x636a, 0x1b05]);
    assert_decode_matches(&m, &pack(&m).unwrap(), "mixed-channel interpolation");
}

#[test]
fn pack_refuses_out_of_range_fields() {
    let mut m = flat(10, 0);
    m.idx[1] = 16;
    assert_eq!(
        pack(&m),
        Err(BlockError::Field),
        "a non-anchor index uses four bits"
    );
    m.idx[1] = 0;
    m.mode = 14;
    assert_eq!(
        pack(&m),
        Err(BlockError::Field),
        "the model mode index ends at 13"
    );

    let two = flat(0, 0);
    assert_eq!(pack(&Model { part: 32, ..two }), Err(BlockError::Field));
    let mut too_large = two;
    too_large.ep[0][0][1] = 1024;
    assert_eq!(pack(&too_large), Err(BlockError::Field));

    let one = flat(10, 0);
    assert_eq!(pack(&Model { part: 1, ..one }), Err(BlockError::Field));
    let mut extra_region = one;
    extra_region.ep[1][1][2] = 1;
    assert_eq!(pack(&extra_region), Err(BlockError::Field));
}

/// Each stored field gets each of its bits exactly once: `epb` bits for the base, `delta[c]` for the rest, and the
/// endpoints end at bit 77 (two regions) or 65 (one).
#[test]
fn every_layout_stores_each_field_bit_once() {
    for (mode, info) in MODES.iter().enumerate() {
        let mut seen = [[0u32; 3]; 4];
        let mut total = if mode < 2 { 2 } else { 5 };
        for g in LAYOUT[mode] {
            for k in g.lo..g.lo + g.n {
                let f = &mut seen[g.e as usize][g.c as usize];
                assert_eq!(
                    *f & (1 << k),
                    0,
                    "mode {mode}: endpoint {} channel {} bit {k} twice",
                    g.e,
                    g.c
                );
                *f |= 1 << k;
            }
            total += u32::from(g.n);
        }
        assert_eq!(
            total,
            if info.regions == 2 { 77 } else { 65 },
            "mode {mode}"
        );
        for (e, fields) in seen.iter().enumerate() {
            for (c, &field) in fields.iter().enumerate() {
                let n = if e >= 2 * info.regions as usize {
                    0
                } else if e == 0 {
                    info.epb
                } else {
                    info.delta[c]
                };
                assert_eq!(
                    field,
                    (1u32 << n) - 1,
                    "mode {mode}: endpoint {e} channel {c}"
                );
            }
        }
    }
}
