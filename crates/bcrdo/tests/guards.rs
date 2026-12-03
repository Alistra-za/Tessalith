use bcrdo::{apply_level, Format, Place, Spec};

const LINKED: Place = Place {
    offset: 128,
    independent: false,
};

fn spec(format: Format) -> Spec {
    Spec {
        format,
        lambda: 4096.0,
        opaque_alpha_min: None,
        cut: None,
        exact_mask: 0,
        exact_alpha: false,
    }
}

fn mode6(end0: [u8; 4], end1: [u8; 4], indices: u64) -> [u8; 16] {
    let mut bits = 1u128 << 6;
    for (c, (&a, &b)) in end0.iter().zip(&end1).enumerate() {
        bits |= u128::from(a >> 1) << (7 + 14 * c);
        bits |= u128::from(b >> 1) << (14 + 14 * c);
    }
    bits |= u128::from(end0[3] & 1) << 63 | u128::from(end1[3] & 1) << 64;
    (bits | (u128::from(indices) << 65)).to_le_bytes()
}

fn solid7(p: [u8; 4]) -> [u8; 16] {
    mode6(p, p, 0)
}

fn bc3_alpha(a0: u8, a1: u8, index: u64) -> [u8; 16] {
    let inds = (0..16).fold(0, |bits, t| bits | index << (3 * t));
    let mut block = [0; 16];
    block[..8].copy_from_slice(&(u64::from(a0) | u64::from(a1) << 8 | inds << 16).to_le_bytes());
    block[8] = 1;
    block
}

fn decode(format: Format, b: &[u8]) -> [[u8; 4]; 16] {
    let mut out = [0u8; 64];
    match format {
        Format::Bc7 => bcdec_rs::bc7(b, &mut out, 16),
        Format::Bc3 => bcdec_rs::bc3(b, &mut out, 16),
        Format::Bc1 => bcdec_rs::bc1(b, &mut out, 16),
    }
    out.as_chunks::<4>().0.try_into().unwrap()
}

fn raster(blocks: &[[[u8; 4]; 16]], cols: usize) -> Vec<[u8; 4]> {
    let width = cols * 4;
    let mut out = vec![[0; 4]; blocks.len() * 16];
    for (b, block) in blocks.iter().enumerate() {
        for (t, &p) in block.iter().enumerate() {
            out[(b / cols * 4 + t / 4) * width + b % cols * 4 + t % 4] = p;
        }
    }
    out
}

fn pair(source: [u8; 16], target: [u8; 16], reference: [[u8; 4]; 16], spec: &Spec) -> [u8; 16] {
    let bb = spec.format.block_bytes();
    let mut bytes = [&source[..bb], &target[..bb]].concat();
    let pixels = raster(&[decode(spec.format, &source[..bb]), reference], 2);
    apply_level(&mut bytes, &pixels, 8, 4, LINKED, spec, &|| false).unwrap();
    let mut block = [0; 16];
    block[..bb].copy_from_slice(&bytes[bb..]);
    block
}

#[test]
fn bc7_opaque_alpha_stays_at_least_254() {
    let source = solid7([60, 70, 80, 252]);
    let target = solid7([62, 72, 82, 254]);
    let reference = [[62, 72, 82, 255]; 16];
    let relaxed = spec(Format::Bc7);
    assert!(
        decode(Format::Bc7, &pair(source, target, reference, &relaxed))
            .iter()
            .any(|p| p[3] < 254)
    );
    let guarded = Spec {
        opaque_alpha_min: Some(254),
        ..relaxed
    };
    assert!(
        decode(Format::Bc7, &pair(source, target, reference, &guarded))
            .iter()
            .all(|p| p[3] >= 254)
    );
}

#[test]
fn exact_opaque_keeps_255() {
    let source = solid7([60, 70, 80, 254]);
    let target = solid7([61, 71, 81, 255]);
    let reference = [[61, 71, 81, 255]; 16];
    let relaxed = Spec {
        opaque_alpha_min: Some(254),
        ..spec(Format::Bc7)
    };
    assert!(
        decode(Format::Bc7, &pair(source, target, reference, &relaxed))
            .iter()
            .any(|p| p[3] == 254)
    );
    let guarded = Spec {
        opaque_alpha_min: Some(255),
        ..relaxed
    };
    assert!(
        decode(Format::Bc7, &pair(source, target, reference, &guarded))
            .iter()
            .all(|p| p[3] == 255)
    );
}

fn channel_pair(channel: usize, value: u8, protected: bool) {
    let parity = value & 1;
    let mut target = [62 + parity, 72 + parity, 82 + parity, 132 + parity];
    target[channel] = value;
    let mut source = [60 + parity, 70 + parity, 80 + parity, 130 + parity];
    source[channel] = if protected {
        value
    } else if value == 0 {
        2
    } else {
        253
    };
    let (a, b) = (solid7(source), solid7(target));
    let reference = [target; 16];
    let relaxed = spec(Format::Bc7);
    assert_eq!(pair(a, b, reference, &relaxed), a);
    let guarded = Spec {
        exact_mask: 1 << channel,
        ..relaxed
    };
    let output = pair(a, b, reference, &guarded);
    assert!(decode(Format::Bc7, &output)
        .iter()
        .all(|p| p[channel] == value));
    if protected {
        assert_ne!(output, b);
        assert_eq!(output, a); // The other channels are free to move.
    }
}

#[test]
fn channel_guard_keeps_exact_g() {
    // Three pairs in one level. The first two have flat protected G at opposite extremes.
    // A third pair can change R, B and A while preserving its G.
    let colours = [
        [60, 2, 80, 130],
        [62, 0, 82, 132],
        [61, 253, 81, 131],
        [63, 255, 83, 133],
        [60, 0, 80, 130],
        [62, 0, 82, 132],
    ];
    let baseline: Vec<_> = colours.into_iter().flat_map(solid7).collect();
    let pixels = raster(&colours.map(|p| [p; 16]), 6);
    let mut out = baseline.clone();
    apply_level(
        &mut out,
        &pixels,
        24,
        4,
        LINKED,
        &Spec {
            exact_mask: 2,
            ..spec(Format::Bc7)
        },
        &|| false,
    )
    .unwrap();
    assert_ne!(out, baseline);
    for i in [1, 3, 4, 5] {
        assert!(decode(Format::Bc7, &out[i * 16..][..16])
            .iter()
            .all(|p| p[1] == colours[i][1]));
    }
    channel_pair(1, 0, false);
    channel_pair(1, 255, false);
}

#[test]
fn channel_guard_routes_r_and_b() {
    for c in [0, 2] {
        for value in [0, 255] {
            channel_pair(c, value, false);
            channel_pair(c, value, true);
        }
    }
}

#[test]
fn channel_guard_a_keeps_alpha_0_and_255() {
    channel_pair(3, 0, false);
    channel_pair(3, 255, false);
    // Anchor texel 0 uses index 0. Texel 1 uses index 15 and texel 2 uses index 7.
    let indices = 15 << 3 | 7 << 7;
    let target = mode6([60, 70, 80, 0], [101, 111, 121, 255], indices);
    let source = mode6([62, 72, 82, 2], [103, 113, 123, 253], indices);
    let reference = decode(Format::Bc7, &target);
    assert_eq!([reference[0][3], reference[1][3]], [0, 255]);
    let relaxed = spec(Format::Bc7);
    let free = decode(Format::Bc7, &pair(source, target, reference, &relaxed));
    assert_ne!([free[0][3], free[1][3]], [0, 255]);
    let guarded = Spec {
        exact_mask: 8,
        ..relaxed
    };
    let out = decode(Format::Bc7, &pair(source, target, reference, &guarded));
    assert_eq!([out[0][3], out[1][3]], [0, 255]);
}

fn cut_pair(format: Format, source: [u8; 16], target: [u8; 16], expected: u8) {
    let reference = decode(format, &target);
    assert!(reference.iter().all(|p| p[3] == 130));
    let relaxed = spec(format);
    assert!(decode(format, &pair(source, target, reference, &relaxed))
        .iter()
        .any(|p| p[3] == expected));
    let guarded = Spec {
        cut: Some(128),
        ..relaxed
    };
    assert!(decode(format, &pair(source, target, reference, &guarded))
        .iter()
        .all(|p| p[3] >= 128));
}

#[test]
fn cut_guard_keeps_the_wrong_side_count() {
    cut_pair(
        Format::Bc7,
        solid7([60, 70, 80, 126]),
        solid7([62, 72, 82, 130]),
        126,
    );
    cut_pair(
        Format::Bc3,
        bc3_alpha(126, 125, 0),
        bc3_alpha(130, 131, 0),
        126,
    );
}

#[test]
fn bc3_cut_uses_the_shipping_decode() {
    // Hand value: (6 * 129 + 119 + 1) / 7 = 127, below cut 128. rgbcx rounds to 128.
    cut_pair(
        Format::Bc3,
        bc3_alpha(129, 119, 2),
        bc3_alpha(130, 131, 0),
        127,
    );
}

#[test]
fn bc1_never_uses_selector_3_in_opaque_blocks() {
    let mut source = [0; 16];
    source[2] = 1;
    source[4..8].fill(255);
    let mut target = [0; 16];
    target[0] = 1;
    target[4..8].fill(85);
    let out = pair(source, target, [[0, 0, 0, 255]; 16], &spec(Format::Bc1));
    assert!(decode(Format::Bc1, &out[..8]).iter().all(|p| p[3] == 255));
}

#[test]
fn bc3_colour_has_no_three_colour_block() {
    let mut source = bc3_alpha(130, 129, 0);
    source[8] = 0;
    source[10] = 1;
    let mut target = bc3_alpha(130, 129, 0);
    target[12..].fill(85);
    let out = pair(source, target, [[0, 0, 0, 130]; 16], &spec(Format::Bc3));
    assert!(u16::from_le_bytes([out[8], out[9]]) > u16::from_le_bytes([out[10], out[11]]));
}

#[test]
fn invalid_bc7_mode_is_rejected() {
    let source = [0; 16];
    let target = solid7([2, 2, 2, 2]);
    let out = pair(source, target, [[2; 4]; 16], &spec(Format::Bc7));
    assert_ne!(out[0], 0);
}

#[test]
fn guards_read_the_block_at_its_level_index() {
    let cols = 128;
    let source = solid7([60, 2, 80, 126]);
    let target = solid7([62, 0, 82, 130]);
    let later = 4098; // Second block of the third unit at this offset.
    let mut blocks = vec![source; cols * 33];
    blocks[later] = target;
    for guard in 0..3 {
        let mut pixels = vec![[[60, 2, 80, 134]; 16]; blocks.len()];
        let (alpha, spec) = match guard {
            0 => (
                255,
                Spec {
                    opaque_alpha_min: Some(254),
                    ..spec(Format::Bc7)
                },
            ),
            1 => (
                130,
                Spec {
                    cut: Some(128),
                    ..spec(Format::Bc7)
                },
            ),
            _ => (
                130,
                Spec {
                    exact_mask: 2,
                    ..spec(Format::Bc7)
                },
            ),
        };
        // A legal opaque baseline makes only that unit's target opaque.
        blocks[later] = if guard == 0 {
            solid7([62, 0, 82, 254])
        } else {
            target
        };
        if guard == 0 {
            blocks[later - 1] = solid7([60, 2, 80, 252]);
            pixels[later - 1] = [[60, 2, 80, 252]; 16];
        } else {
            blocks[later - 1] = source;
        }
        pixels[later] = [[62, 0, 82, alpha]; 16];
        let mut out: Vec<_> = blocks.iter().flatten().copied().collect();
        let place = Place {
            offset: 65_520,
            independent: true,
        };
        let pixels = raster(&pixels, cols);
        let mut free = out.clone();
        apply_level(
            &mut free,
            &pixels,
            512,
            132,
            place,
            &self::spec(Format::Bc7),
            &|| false,
        )
        .unwrap();
        let read = |bytes: &[u8]| decode(Format::Bc7, &bytes[later * 16..][..16]);
        let holds = |p: [u8; 4]| match guard {
            0 => p[3] >= 254,
            1 => p[3] >= 128,
            _ => p[1] == 0,
        };
        assert!(read(&free).into_iter().any(|p| !holds(p)), "guard {guard}");
        apply_level(&mut out, &pixels, 512, 132, place, &spec, &|| false).unwrap();
        assert!(read(&out).into_iter().all(holds), "guard {guard}");
    }
}

#[test]
fn units_follow_the_place() {
    let cols = 128;
    let source = solid7([60, 70, 80, 130]);
    let target = solid7([62, 72, 82, 132]);
    // Hand values: the first unit ends before block 4088 at 128, and before block 4087 at 148.
    let boundary = 4087;
    let mut blocks = vec![source; cols * 32];
    blocks[boundary] = target;
    let px = raster(
        &blocks
            .iter()
            .map(|b| decode(Format::Bc7, b))
            .collect::<Vec<_>>(),
        cols,
    );
    let baseline: Vec<_> = blocks.iter().flatten().copied().collect();
    let run = |offset| {
        let mut out = baseline.clone();
        apply_level(
            &mut out,
            &px,
            512,
            128,
            Place {
                offset,
                independent: true,
            },
            &spec(Format::Bc7),
            &|| false,
        )
        .unwrap();
        <[u8; 16]>::try_from(&out[boundary * 16..][..16]).unwrap()
    };
    assert_eq!(run(128), source);
    assert_eq!(run(148), target);

    // An isolated mip starting before a grid line still starts with an empty dictionary.
    let mut out = target;
    apply_level(
        &mut out,
        &decode(Format::Bc7, &target),
        4,
        4,
        Place {
            offset: 128 + boundary * 16,
            independent: true,
        },
        &spec(Format::Bc7),
        &|| false,
    )
    .unwrap();
    assert_eq!(out, target);
}

#[test]
fn the_original_block_is_always_legal() {
    // The original is already below 254 despite opaque input. The search can keep it.
    let original = solid7([60, 70, 80, 252]);
    let mut output = original;
    let guarded = Spec {
        opaque_alpha_min: Some(254),
        cut: Some(128),
        exact_mask: 15,
        exact_alpha: true,
        ..spec(Format::Bc7)
    };
    let stats = apply_level(
        &mut output,
        &[[60, 70, 80, 255]; 16],
        4,
        4,
        LINKED,
        &guarded,
        &|| false,
    )
    .unwrap();
    assert_eq!(stats.modified, 0);
    assert_eq!(output, original);
}
