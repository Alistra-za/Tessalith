use engine::codes::{Code, Severity};
use engine::config::*;
use engine::dds::*;
use engine::encode::{encode_level, EncodeCtx};
use engine::presets::PresetRegistry;
use engine::quantize::EncoderInput;
use engine::validate::*;

fn profile(st: Subtype) -> Profile {
    PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, st)
        .unwrap()
}

type Level = (u32, u32, Vec<[u8; 4]>);

/// Wrap already encoded levels (largest first) in a DDS for `p`.
fn wrap(p: &Profile, w: u32, h: u32, enc: &[Vec<u8>]) -> Vec<u8> {
    let desc = DdsDesc {
        width: w,
        height: h,
        format: p.format,
        srgb: p.srgb_tag(),
        header: resolve_header(p.format, p.srgb_tag(), p.header),
    };
    dds_bytes(&desc, enc).unwrap()
}

fn encode_all(p: &Profile, levels: &[Level]) -> (Vec<Vec<u8>>, Vec<EncoderInput>) {
    let inputs: Vec<EncoderInput> = levels
        .iter()
        .map(|(_, _, px)| EncoderInput::Ldr(px.clone()))
        .collect();
    let enc = levels
        .iter()
        .zip(&inputs)
        .map(|((w, h, _), i)| {
            encode_level(i, *w, *h, p, &EncodeCtx::default())
                .ok()
                .unwrap()
        })
        .collect();
    (enc, inputs)
}

/// Encode explicit levels (largest first) with the engine and wrap them in a DDS.
fn dds(p: &Profile, levels: &[Level]) -> (Vec<u8>, Vec<EncoderInput>) {
    let (enc, inputs) = encode_all(p, levels);
    let (w, h, _) = &levels[0];
    (wrap(p, *w, *h, &enc), inputs)
}

fn run(
    b: &[u8],
    p: &Profile,
    enc: Option<&[EncoderInput]>,
    base_coverage: Option<f64>,
    expected_levels: Option<u32>,
) -> ValidationReport {
    validate(&ValidationInput {
        bytes: b,
        profile: p,
        encoder_input: enc,
        base_coverage,
        source_peak: None,
        expected_levels,
    })
}

#[test]
fn l16_psnr_counts_low_byte_error_in_one_channel() {
    let mut p = profile(Subtype::Gray);
    p.format = serde_json::from_str(r#""l16""#).unwrap();
    let b = wrap(&p, 1, 1, &[vec![0x80, 0x42]]);
    let img = engine::image::Rgba32F::new(1, 1, [0x4200 as f32 / 65535.0; 4]);
    let work = engine::ops::preprocess(img, &p);
    let input = engine::quantize::to_encoder_input(&work.img, &work, &p);
    let r = run(&b, &p, Some(&[input]), None, Some(1));
    assert!(r.summary.passed, "{:?}", r.warnings);
    let expected = 20.0 * (65535.0f64 / 128.0).log10();
    assert!((r.summary.min_mip_psnr_db.unwrap() - expected).abs() < 1e-8);
}

fn codes(r: &ValidationReport) -> Vec<Code> {
    r.warnings.iter().map(|w| w.code).collect()
}

/// One BC7 mode 6 block (7-bit endpoints + p-bits, all indices 0) that decodes to alpha `alpha` on every texel.
/// Bit layout: mode bit 6, then R0 R1 G0 G1 B0 B1 A0 A1 at 7 bits each from bit 7, then p-bits at 63 and 64
/// (see bc7e.ispc / bc7_fixup.rs). The colour endpoints are 10 (decoded 20 or 21).
fn mode6_block(alpha: u8) -> Vec<u8> {
    let mut v: u128 = 1 << 6;
    for i in 0..8 {
        let ep = if i >= 6 { alpha >> 1 } else { 10 };
        v |= u128::from(ep) << (7 + 7 * i);
    }
    let p = u128::from(alpha & 1);
    v |= (p << 63) | (p << 64);
    v.to_le_bytes().to_vec()
}

/// Mode 6 block with alpha endpoints 127 and p-bits 0: decoded alpha 254.
fn mode6_p0_payload(blocks: usize) -> Vec<u8> {
    mode6_block(254).repeat(blocks)
}

/// A 4x4 BC7 file (one block) for `p` whose texels all decode to `alpha`.
fn one_block_file(p: &Profile, alpha: u8) -> Vec<u8> {
    wrap(p, 4, 4, &[mode6_block(alpha)])
}

fn flat(n: u32, px: [u8; 4]) -> Level {
    (n, n, vec![px; (n * n) as usize])
}

/// Deterministic opaque noise.
fn noise(w: u32, h: u32, seed: u32) -> Vec<[u8; 4]> {
    let mut s = seed.wrapping_mul(2_654_435_761).wrapping_add(12345);
    let mut next = move || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 24) as u8
    };
    (0..w * h).map(|_| [next(), next(), next(), 255]).collect()
}

#[test]
fn clean_bc7_passes_and_header_matches() {
    let p = profile(Subtype::Diffuse);
    let px: Vec<[u8; 4]> = (0..64)
        .map(|i| [i as u8 * 4, 100, 200 - i as u8, 255])
        .collect();
    let (b, inputs) = dds(
        &p,
        &[
            (8, 8, px),
            flat(4, [90, 100, 150, 255]),
            flat(2, [90, 100, 150, 255]),
            flat(1, [90, 100, 150, 255]),
        ],
    );
    let r = run(&b, &p, Some(&inputs), None, Some(4));
    assert!(r.summary.passed, "{:?}", r.warnings);
    assert_eq!(r.summary.levels, 4);
    assert_eq!(r.summary.alpha.len(), 4);
    assert!(r.summary.min_mip_psnr_db.unwrap() > MIN_MIP_PSNR_DB);
    assert!(r.summary.coverage.is_empty());
}

#[test]
fn alpha_254_passes_with_flag_off_and_is_an_error_with_flag_on() {
    let off = profile(Subtype::Diffuse);
    let mut on = off.clone();
    on.alpha.exact_opaque = true;
    let desc = DdsDesc {
        width: 4,
        height: 4,
        format: Format::Bc7,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let b = dds_bytes(&desc, &[mode6_p0_payload(1)]).unwrap();
    let r = run(&b, &off, None, None, None);
    assert!(r.summary.passed);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(r.summary.alpha[0].eq254 > 0);
    let r = run(&b, &on, None, None, None);
    assert!(!r.summary.passed);
    assert!(codes(&r).contains(&Code::ValAlphaGuarantee));
}

/// Mip 0 has one 254 block in four, the next two mips are 255, the smallest is all 254: each level's own count of
/// 254 is kept, and the file passes.
#[test]
fn alpha_254_counts_are_kept_per_mip() {
    let p = profile(Subtype::Diffuse);
    let mip0 = [mode6_block(254), mode6_block(255).repeat(3)].concat();
    let b = wrap(
        &p,
        8,
        8,
        &[mip0, mode6_block(255), mode6_block(255), mode6_block(254)],
    );
    let r = run(&b, &p, None, None, Some(4));
    assert!(r.summary.passed, "{:?}", r.warnings);
    assert_eq!(r.summary.alpha.len(), 4);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(
        (r.summary.alpha[0].eq254, r.summary.alpha[3].eq254),
        (16, 1)
    );
}

/// Flag off, `remove`: BC7 may decode to 254 but not below. Decoded alpha 253, 200 and 0 are errors.
#[test]
fn remove_without_exact_opaque_rejects_decoded_alpha_below_254() {
    let p = profile(Subtype::Diffuse);
    assert_eq!(p.alpha.policy, AlphaPolicy::Remove);
    assert!(!p.alpha.exact_opaque);
    for alpha in [255u8, 254] {
        let r = run(&one_block_file(&p, alpha), &p, None, None, Some(1));
        assert!(r.summary.passed, "alpha {alpha}: {:?}", r.warnings);
    }
    for alpha in [253u8, 200, 0] {
        let r = run(&one_block_file(&p, alpha), &p, None, None, Some(1));
        assert!(!r.summary.passed, "alpha {alpha}");
        let g: Vec<_> = r
            .warnings
            .iter()
            .filter(|w| w.code == Code::ValAlphaGuarantee)
            .collect();
        assert_eq!(g.len(), 1, "alpha {alpha}: {:?}", r.warnings);
        assert!(g[0].message.contains("below the guarantee 254"));
        assert_eq!(r.summary.alpha[0].min, alpha);
    }
}

#[test]
fn header_and_format_mismatch_are_errors() {
    let p = profile(Subtype::PbrAlbedo); // expects BC7_UNORM_SRGB
    let desc = DdsDesc {
        width: 4,
        height: 4,
        format: Format::Bc7,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let b = dds_bytes(&desc, &[vec![0x20; 16]]).unwrap();
    let r = run(&b, &p, None, None, Some(1));
    assert!(codes(&r).contains(&Code::ValHeader));
    assert!(!r.summary.passed);
}

#[test]
fn mip_count_mismatch_and_unreadable_files_are_header_errors() {
    let p = profile(Subtype::Diffuse);
    let (b, inputs) = dds(&p, &[flat(4, [9, 9, 9, 255]), flat(2, [9, 9, 9, 255])]);
    let r = run(&b, &p, Some(&inputs), None, Some(3));
    assert_eq!(codes(&r), vec![Code::ValHeader]);
    assert!(!r.summary.passed);
    assert!(run(&b, &p, Some(&inputs), None, Some(2)).summary.passed);
    // Truncated, empty and non-DDS inputs report instead of panicking.
    for bytes in [
        &b[..100],
        &b[..b.len() - 1],
        &[][..],
        b"not a dds file".as_slice(),
    ] {
        let r = run(bytes, &p, None, None, None);
        assert!(!r.summary.passed, "{} bytes", bytes.len());
        assert!(codes(&r).iter().all(|c| *c == Code::ValHeader));
    }
}

#[test]
fn sampled_auto_edges_judge_srgb_in_linear_light() {
    let mut p = profile(Subtype::Diffuse);
    p.format = Format::Rgba8;
    p.alpha.policy = AlphaPolicy::Cutout;
    p.alpha.threshold = 254;
    p.alpha.compare = AlphaCompare::Gt;
    p.mips.coverage_target = CoverageTarget::Sampled;
    p.mips.edge = MipEdge::Auto;
    // The seam ratio is 1.81 in linear light but 2.19 in stored codes. Only a clamped
    // last column can contribute a sample at 255.
    let pixels = (0..256)
        .map(|i| {
            let x = i % 16;
            let c = match x {
                0 => 0,
                14 => 255,
                15 => 200,
                _ => 128,
            };
            [c, c, c, if x == 15 { 255 } else { 0 }]
        })
        .collect::<Vec<_>>();
    for (content, share) in [(ColorContent::Srgb, 0.), (ColorContent::Linear, 1. / 32.)] {
        p.color.content = content;
        let (b, inputs) = dds(&p, &[(16, 16, pixels.clone())]);
        let checked = run(&b, &p, Some(&inputs), Some(0.), Some(1));
        assert_eq!(checked.summary.coverage, [share], "{content:?}");
        assert_eq!(codes(&checked).contains(&Code::ValCoverage), share > 0.);
    }
}

#[test]
fn sampled_coverage_checks_the_decoded_bilinear_share() {
    let mut p = profile(Subtype::Diffuse);
    p.format = Format::Rgba8;
    p.alpha.policy = AlphaPolicy::Cutout;
    p.alpha.threshold = 3;
    p.alpha.compare = AlphaCompare::Gt;
    p.mips.coverage_target = CoverageTarget::Sampled;
    // Alternating 0 and 4 pass at half the centres but only a quarter of wrapped samples.
    let pixels = (0..256).map(|i| [50, 30, 10, (i % 2) as u8 * 4]).collect();
    let (b, inputs) = dds(&p, &[(16, 16, pixels)]);
    let checked = |base| run(&b, &p, Some(&inputs), Some(base), Some(1));
    assert_eq!(checked(0.25).summary.coverage, [0.25]);
    assert!(!codes(&checked(0.27)).contains(&Code::ValCoverage));
    assert!(codes(&checked(0.271)).contains(&Code::ValCoverage));
}

#[test]
fn coverage_drift_and_complex_m_margin() {
    let mut p = profile(Subtype::Diffuse);
    p.alpha.policy = AlphaPolicy::Cutout;
    let half: Vec<[u8; 4]> = (0..1024)
        .map(|i| [128, 128, 128, if i % 32 < 16 { 255 } else { 0 }])
        .collect();
    let (b, inputs) = dds(
        &p,
        &[(32, 32, half), (16, 16, vec![[128, 128, 128, 0]; 256])],
    );
    let r = run(&b, &p, Some(&inputs), Some(0.5), Some(2));
    assert!(codes(&r).contains(&Code::ValCoverage));
    assert_eq!(r.summary.coverage.len(), 2);
    // Drift is a warning: the file still passes.
    assert!(r.summary.passed, "{:?}", r.warnings);

    let p = profile(Subtype::ComplexMaterial);
    let lv = |n: u32| flat(n, [80, 160, 40, 250]);
    let (b, inputs) = dds(&p, &[lv(4), lv(2), lv(1)]);
    let r = run(&b, &p, Some(&inputs), None, Some(3));
    assert!(
        codes(&r).contains(&Code::ValMComplexMargin),
        "{:?}",
        r.warnings
    );
}

/// A drift of exactly the tolerance (2.0 points) is within it; f64 gives 2.0000000000000018 for 0.52 - 0.5.
#[test]
fn coverage_drift_of_exactly_the_tolerance_is_not_flagged() {
    let mut p = profile(Subtype::Diffuse);
    p.alpha.policy = AlphaPolicy::Cutout;
    assert_eq!(COVERAGE_TOLERANCE_PTS, 2.0);
    // 20x20 = 400 texels; `on` of them opaque.
    let level = |on: usize| {
        let px: Vec<[u8; 4]> = (0..400)
            .map(|i| [128, 128, 128, if i < on { 255 } else { 0 }])
            .collect();
        (20, 20, px)
    };
    let (b, inputs) = dds(&p, &[level(208)]);
    let r = run(&b, &p, Some(&inputs), Some(0.5), Some(1));
    assert_eq!(r.summary.coverage, vec![208.0 / 400.0]);
    assert!(!codes(&r).contains(&Code::ValCoverage), "{:?}", r.warnings);
    // The other direction at the limit, and one texel beyond it (2.25 points).
    let (b, inputs) = dds(&p, &[level(192)]);
    let r = run(&b, &p, Some(&inputs), Some(0.5), Some(1));
    assert!(!codes(&r).contains(&Code::ValCoverage), "{:?}", r.warnings);
    let (b, inputs) = dds(&p, &[level(209)]);
    let r = run(&b, &p, Some(&inputs), Some(0.5), Some(1));
    assert!(codes(&r).contains(&Code::ValCoverage), "{:?}", r.warnings);
}

#[test]
fn coverage_is_not_checked_below_256_texels_and_needs_a_base() {
    let mut p = profile(Subtype::Diffuse);
    p.alpha.policy = AlphaPolicy::Cutout;
    assert!(p.coverage_enabled());
    let a_flat = |n: u32, on: bool| flat(n, [128, 128, 128, if on { 255 } else { 0 }]);
    // 8x8 (64 texels) is all transparent against a full base: below the floor, so no warning, but recorded.
    let (b, inputs) = dds(&p, &[a_flat(16, true), a_flat(8, false)]);
    let r = run(&b, &p, Some(&inputs), Some(1.0), None);
    assert!(!codes(&r).contains(&Code::ValCoverage), "{:?}", r.warnings);
    assert_eq!(r.summary.coverage.len(), 2);
    assert!(r.summary.coverage[1] < 0.01);
    // Exactly 16x16 (256 texels) is checked.
    let (b, inputs) = dds(&p, &[a_flat(16, false)]);
    let r = run(&b, &p, Some(&inputs), Some(1.0), None);
    assert!(codes(&r).contains(&Code::ValCoverage));
    // No base coverage: nothing to compare.
    let r = run(&b, &p, Some(&inputs), None, None);
    assert!(r.summary.coverage.is_empty());
    // Coverage preservation off: unchecked.
    p.mips.coverage = CoverageMode::Off;
    let r = run(&b, &p, Some(&inputs), Some(1.0), None);
    assert!(!codes(&r).contains(&Code::ValCoverage));
}

#[test]
fn per_mip_error_is_a_warning_not_a_failure() {
    let p = profile(Subtype::Diffuse);
    let (b, _) = dds(&p, &[flat(8, [10, 10, 10, 255])]);
    let other = [EncoderInput::Ldr(vec![[200, 90, 30, 255]; 64])];
    let r = run(&b, &p, Some(&other), None, None);
    let w = r
        .warnings
        .iter()
        .find(|w| w.code == Code::ValMipError)
        .unwrap();
    assert_eq!(w.severity, Severity::Warning);
    assert!(r.summary.passed);
    assert!(r.summary.min_mip_psnr_db.unwrap() < MIN_MIP_PSNR_DB);
}

/// An encoder input that does not match the file is a caller bug: a `debug_assert!` in debug builds, a
/// `VAL-HEADER` error naming the caller in release builds.
fn encoder_input_level_count_mismatch() -> ValidationReport {
    let p = profile(Subtype::Diffuse);
    let (b, inputs) = dds(&p, &[flat(4, [9, 9, 9, 255]), flat(2, [9, 9, 9, 255])]);
    run(&b, &p, Some(&inputs[..1]), None, None)
}

fn encoder_input_texel_count_mismatch() -> ValidationReport {
    let p = profile(Subtype::Diffuse);
    let (b, _) = dds(&p, &[flat(8, [10, 10, 10, 255])]);
    let short = [EncoderInput::Ldr(vec![[1, 2, 3, 255]; 10])];
    run(&b, &p, Some(&short), None, None)
}

#[test]
fn encoder_input_mismatch_is_a_caller_labelled_header_error() {
    let p = profile(Subtype::Diffuse);
    let (b, _) = dds(&p, &[flat(8, [10, 10, 10, 255])]);
    let hdr = [EncoderInput::Hdr(vec![[0x3C00; 4]; 64])];
    for r in [
        encoder_input_level_count_mismatch(),
        encoder_input_texel_count_mismatch(),
        run(&b, &p, Some(&hdr), None, None),
    ] {
        assert!(!r.summary.passed);
        let w = r
            .warnings
            .iter()
            .find(|w| w.code == Code::ValHeader)
            .unwrap();
        assert!(
            w.message
                .contains("caller supplied encoder_input does not match the file"),
            "{}",
            w.message
        );
    }
}

/// Codex-B M1: the texel-count check covers HDR inputs too. A 4x4 BC6H file with a short (empty) or long HDR
/// encoder input is a caller-labelled `VAL-HEADER` error; the matching 16-texel input passes.
#[test]
fn hdr_encoder_input_texel_count_mismatch_is_a_header_error() {
    let p = profile(Subtype::PbrEmissive);
    assert_eq!(p.format, Format::Bc6hUf16);
    let one = EncoderInput::Hdr(vec![[0x3C00; 4]; 16]);
    let enc = encode_level(&one, 4, 4, &p, &EncodeCtx::default())
        .ok()
        .unwrap();
    let b = wrap(&p, 4, 4, &[enc]);
    let ok = run(&b, &p, Some(std::slice::from_ref(&one)), None, Some(1));
    assert!(ok.summary.passed, "{:?}", ok.warnings);
    assert!(!codes(&ok).contains(&Code::ValHeader), "{:?}", ok.warnings);
    for (what, n) in [("short", 0), ("long", 32)] {
        let input = [EncoderInput::Hdr(vec![[0x3C00; 4]; n])];
        let r = run(&b, &p, Some(&input), None, Some(1));
        assert!(!r.summary.passed, "{what}: {:?}", r.warnings);
        let w = r
            .warnings
            .iter()
            .find(|w| w.code == Code::ValHeader)
            .unwrap_or_else(|| panic!("{what}: {:?}", r.warnings));
        assert!(
            w.message.contains(&format!(
                "caller supplied encoder_input does not match the file: mip 0 has {n} texels, the decoded level 16"
            )),
            "{what}: {}",
            w.message
        );
    }
}

#[test]
fn bc1_is_opaque_with_the_rgbcx_model_and_transparent_texels_are_errors() {
    encoders_sys::init();
    let mut p = profile(Subtype::Diffuse);
    p.format = Format::Bc1;
    let (b, inputs) = dds(
        &p,
        &[
            (8, 8, noise(8, 8, 1)),
            (4, 4, noise(4, 4, 2)),
            (2, 2, noise(2, 2, 3)),
            (1, 1, noise(1, 1, 4)),
        ],
    );
    let r = run(&b, &p, Some(&inputs), None, Some(4));
    assert!(r.summary.passed, "{:?}", r.warnings);
    assert!(r.summary.alpha.iter().all(|a| a.eq255 == a.pixels));

    // A 3-colour block (c0 <= c1) whose indices are all 3 decodes to transparent black.
    let block = vec![0, 0, 1, 0, 0xFF, 0xFF, 0xFF, 0xFF];
    let b = wrap(&p, 4, 4, &[block]);
    let r = run(&b, &p, None, None, None);
    assert!(!r.summary.passed);
    assert!(codes(&r).contains(&Code::ValAlphaGuarantee));
}

#[test]
fn complex_m_grayscale_and_height_clip() {
    let p = profile(Subtype::ComplexMaterial);
    let px: Vec<[u8; 4]> = (0..64)
        .map(|i| [100, 100, 100, if i % 2 == 0 { 0 } else { 255 }])
        .collect();
    let (b, inputs) = dds(&p, &[(8, 8, px)]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    let c = codes(&r);
    assert!(c.contains(&Code::ValMGrayscale), "{:?}", r.warnings);
    assert!(c.contains(&Code::ValMHeightClip), "{:?}", r.warnings);
    // Black RGB (every channel below 4) with mid-range height is CS's height-only exception: neither fires.
    let px: Vec<[u8; 4]> = (0..64).map(|i| [2, 2, 2, 100 + i as u8]).collect();
    let (b, inputs) = dds(&p, &[(8, 8, px)]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    assert!(!codes(&r).contains(&Code::ValMGrayscale));
    assert!(!codes(&r).contains(&Code::ValMHeightClip));
}

/// Spike S8 (RenderDoc read of the CS Lighting shader): the black exception needs every channel below 4/255.
/// A dark grey of 10 is still grey, so CS reads the `_m` as a plain env mask.
#[test]
fn complex_m_dark_gray_above_the_black_exception_is_rejected() {
    let p = profile(Subtype::ComplexMaterial);
    let (b, inputs) = complex_m_file(&p, [10, 10, 10]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    assert!(codes(&r).contains(&Code::ValMGrayscale), "{:?}", r.warnings);
    let (b, inputs) = complex_m_file(&p, [3, 3, 3]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    assert!(
        !codes(&r).contains(&Code::ValMGrayscale),
        "{:?}",
        r.warnings
    );
}

/// The black exception also needs the height inside CS's (4, 251) window: black RGB with alpha 255 is a
/// grey env mask to CS.
#[test]
fn complex_m_black_rgb_without_height_is_rejected() {
    let p = profile(Subtype::ComplexMaterial);
    let (b, inputs) = dds(&p, &[flat(8, [0, 0, 0, 255])]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    assert!(codes(&r).contains(&Code::ValMGrayscale), "{:?}", r.warnings);
}

/// CS tests the grey rule on the smallest mip only: a coloured base that averages to grey at 1x1 is rejected,
/// a grey base whose smallest mip is coloured is not.
#[test]
fn complex_m_grayscale_reads_the_smallest_mip() {
    let p = profile(Subtype::ComplexMaterial);
    let checker: Vec<[u8; 4]> = (0..64)
        .map(|i| {
            if i % 2 == 0 {
                [200, 0, 100, 128]
            } else {
                [0, 200, 100, 128]
            }
        })
        .collect();
    let (b, inputs) = dds(
        &p,
        &[
            (8, 8, checker),
            flat(4, [100, 100, 100, 128]),
            flat(2, [100, 100, 100, 128]),
            flat(1, [100, 100, 100, 128]),
        ],
    );
    let r = run(&b, &p, Some(&inputs), None, Some(4));
    assert!(codes(&r).contains(&Code::ValMGrayscale), "{:?}", r.warnings);
    let (b, inputs) = dds(
        &p,
        &[
            flat(8, [100, 100, 100, 128]),
            flat(4, [100, 100, 100, 128]),
            flat(2, [100, 100, 100, 128]),
            flat(1, [80, 160, 40, 128]),
        ],
    );
    let r = run(&b, &p, Some(&inputs), None, Some(4));
    assert!(
        !codes(&r).contains(&Code::ValMGrayscale),
        "{:?}",
        r.warnings
    );
}

/// Complex `_m` file whose texels all have colour `rgb` and a mid-range height.
fn complex_m_file(p: &Profile, rgb: [u8; 3]) -> (Vec<u8>, Vec<EncoderInput>) {
    let px: Vec<[u8; 4]> = (0..64)
        .map(|i| [rgb[0], rgb[1], rgb[2], 100 + i as u8])
        .collect();
    dds(p, &[(8, 8, px)])
}

/// CS's tolerance (spike S8): every pair of channels differs by less than 4/255. (100,102,103) is grey,
/// (100,102,104) is not: R and B differ by exactly 4.
#[test]
fn complex_m_grayscale_uses_the_cs_channel_tolerance() {
    let p = profile(Subtype::ComplexMaterial);
    let (b, inputs) = complex_m_file(&p, [100, 102, 103]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    assert!(codes(&r).contains(&Code::ValMGrayscale), "{:?}", r.warnings);
    let (b, inputs) = complex_m_file(&p, [100, 102, 104]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    assert!(
        !codes(&r).contains(&Code::ValMGrayscale),
        "{:?}",
        r.warnings
    );
}

/// Under `remove` there is no stored alpha, so the alpha-based `_m` checks have nothing to measure, but the
/// grayscale check reads RGB only and still fires.
#[test]
fn complex_m_grayscale_still_fires_when_alpha_is_removed() {
    let mut p = profile(Subtype::ComplexMaterial);
    p.alpha.policy = AlphaPolicy::Remove;
    let (b, inputs) = complex_m_file(&p, [100, 100, 100]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    let c = codes(&r);
    assert!(c.contains(&Code::ValMGrayscale), "{:?}", r.warnings);
    // Decoded alpha is the synthesised 255: not reported as a margin or height-clip problem.
    assert!(!c.contains(&Code::ValMComplexMargin), "{:?}", r.warnings);
    assert!(!c.contains(&Code::ValMHeightClip), "{:?}", r.warnings);
}

/// `complex_m_warn_alpha` (247) is inclusive: the smallest mip at 247 warns, at 246 it does not.
#[test]
fn complex_m_margin_boundary() {
    let p = profile(Subtype::ComplexMaterial);
    assert_eq!(COMPLEX_M_WARN_ALPHA, 247);
    let r = run(&one_block_file(&p, 246), &p, None, None, Some(1));
    assert!(
        !codes(&r).contains(&Code::ValMComplexMargin),
        "{:?}",
        r.warnings
    );
    let r = run(&one_block_file(&p, 247), &p, None, None, Some(1));
    assert!(
        codes(&r).contains(&Code::ValMComplexMargin),
        "{:?}",
        r.warnings
    );
}

/// Spike S8: CS's gate is `smallest-mip alpha < 251/255`, so 250 is still complex (a margin warning) and 251
/// is a plain env mask (the same code, reported as off). The RGB is the S8 colour, so the grey rule stays out.
#[test]
fn complex_m_gate_is_off_from_251() {
    let p = profile(Subtype::ComplexMaterial);
    let margin = |alpha: u8| {
        let (b, inputs) = dds(&p, &[flat(4, [80, 160, 40, alpha])]);
        let r = run(&b, &p, Some(&inputs), None, Some(1));
        assert_eq!(r.summary.alpha[0].min, alpha, "fixture must decode exactly");
        r.warnings
            .into_iter()
            .find(|w| w.code == Code::ValMComplexMargin)
            .unwrap_or_else(|| panic!("no margin warning at {alpha}"))
    };
    let w = margin(250);
    assert_eq!(w.data["complex"], true, "{w:?}");
    assert!(w.message.contains("1 code below"), "{}", w.message);
    for alpha in [251, 252, 255] {
        let w = margin(alpha);
        assert_eq!(w.data["complex"], false, "{w:?}");
        assert!(w.message.contains("plain env mask"), "{}", w.message);
    }
}

/// `pgpatcher_non_white_share` (0.5) is inclusive: 8 of 16 blocks with alpha 100 warn, 7 of 16 do not.
#[test]
fn pgpatcher_share_boundary() {
    let mut p = profile(Subtype::Envmask);
    p.format = Format::Bc7;
    p.alpha.policy = AlphaPolicy::Data;
    assert_eq!(PGPATCHER_NON_WHITE_SHARE, 0.5);
    let file = |non_white_blocks: usize| {
        let mip0: Vec<u8> = (0..16)
            .flat_map(|i| mode6_block(if i < non_white_blocks { 100 } else { 255 }))
            .collect();
        wrap(&p, 16, 16, &[mip0])
    };
    let r = run(&file(7), &p, None, None, Some(1));
    assert!(
        !codes(&r).contains(&Code::ValPgpatcher50),
        "{:?}",
        r.warnings
    );
    assert!((r.summary.alpha[0].share_not_255() - 7.0 / 16.0).abs() < 1e-12);
    let r = run(&file(8), &p, None, None, Some(1));
    assert!(
        codes(&r).contains(&Code::ValPgpatcher50),
        "{:?}",
        r.warnings
    );
}

#[test]
fn pgpatcher_share_for_envmask_with_alpha() {
    let mut p = profile(Subtype::Envmask);
    p.format = Format::Bc7;
    p.alpha.policy = AlphaPolicy::Data;
    let px: Vec<[u8; 4]> = (0..64)
        .map(|i| [128, 128, 128, if i < 40 { 100 } else { 255 }])
        .collect();
    let (b, inputs) = dds(&p, &[(8, 8, px)]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    assert!(
        codes(&r).contains(&Code::ValPgpatcher50),
        "{:?}",
        r.warnings
    );
    let (b, inputs) = dds(&p, &[flat(8, [128, 128, 128, 255])]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    assert!(
        !codes(&r).contains(&Code::ValPgpatcher50),
        "{:?}",
        r.warnings
    );
}

#[test]
fn bc6h_peak_ratio() {
    let p = profile(Subtype::PbrEmissive);
    assert_eq!(p.format, Format::Bc6hUf16);
    let one = EncoderInput::Hdr(vec![[0x3C00; 4]; 16]);
    let enc = encode_level(&one, 4, 4, &p, &EncodeCtx::default())
        .ok()
        .unwrap();
    let b = wrap(&p, 4, 4, &[enc]);
    let with_peak = |peak: f32| {
        validate(&ValidationInput {
            bytes: &b,
            profile: &p,
            encoder_input: None,
            base_coverage: None,
            source_peak: Some(peak),
            expected_levels: Some(1),
        })
    };
    let ok = with_peak(1.0);
    assert!(ok.warnings.is_empty(), "{:?}", ok.warnings);
    assert!((ok.summary.bc6h_peak_ratio.unwrap() - 1.0).abs() < 0.05);
    let low = with_peak(10.0);
    assert!(low.summary.passed);
    assert!(codes(&low).contains(&Code::ValBc6hPeak));
    assert!(with_peak(0.0).summary.bc6h_peak_ratio.is_none());
    assert!(run(&b, &p, None, None, Some(1))
        .summary
        .bc6h_peak_ratio
        .is_none());
}

/// Smoke test: a BC7 encode of opaque noise with `exact_opaque` decodes to alpha 255 at every texel of every
/// level, including levels whose size is not a multiple of 4. It passes with the flag off as well (noise
/// does not pick the blocks the flag fixes), so the mechanism itself is shown by
/// `exact_opaque_flag_is_what_makes_dark_blocks_255`; rotated mode 4/5 blocks are covered by Task 32's tests.
#[test]
fn bc7_exact_opaque_noise_decodes_to_255_everywhere() {
    for policy in [AlphaPolicy::Remove, AlphaPolicy::Data] {
        let mut p = profile(Subtype::Diffuse);
        p.format = Format::Bc7;
        p.alpha.policy = policy;
        p.alpha.exact_opaque = true;
        let levels: Vec<Level> = [(37u32, 21u32), (18, 10), (9, 5), (4, 2), (2, 1), (1, 1)]
            .iter()
            .enumerate()
            .map(|(i, &(w, h))| (w, h, noise(w, h, i as u32 + 7)))
            .collect();
        let (enc, inputs) = encode_all(&p, &levels);
        let b = wrap(&p, 37, 21, &enc);
        let r = run(&b, &p, Some(&inputs), None, Some(6));
        assert!(r.summary.passed, "{policy:?}: {:?}", r.warnings);
        assert_eq!(r.summary.alpha.len(), 6);
        for (l, a) in r.summary.alpha.iter().enumerate() {
            assert_eq!(a.eq255, a.pixels, "{policy:?} level {l}: {a:?}");
        }
    }
}

/// Dark opaque ramp that upstream bc7e encodes as mode 6 with a p-bit-0 endpoint (decoded alpha 254): the flag
/// is what makes it 255, and Validate catches the same encode without the flag.
#[test]
fn exact_opaque_flag_is_what_makes_dark_blocks_255() {
    let ramp = |w: u32, h: u32| -> Vec<[u8; 4]> {
        (0..w * h)
            .map(|i| {
                let t = ((i / w % 4) * 4 + i % 4) as u8;
                [t, t / 2, 100 + t, 255]
            })
            .collect()
    };
    let mut on = profile(Subtype::Diffuse);
    on.format = Format::Bc7;
    on.alpha.exact_opaque = true;
    let mut off = on.clone();
    off.alpha.exact_opaque = false;
    let levels: Vec<Level> = vec![(32, 32, ramp(32, 32)), (16, 16, ramp(16, 16))];
    let (enc_on, inputs) = encode_all(&on, &levels);
    let (enc_off, _) = encode_all(&off, &levels);
    let r = run(
        &wrap(&on, 32, 32, &enc_on),
        &on,
        Some(&inputs),
        None,
        Some(2),
    );
    assert!(r.summary.passed, "{:?}", r.warnings);
    // Same encode as the flag-off output, validated against the flag-on profile: a guarantee violation, both for
    // `remove` (decoded alpha) and for a data policy (all-255 blocks).
    for policy in [AlphaPolicy::Remove, AlphaPolicy::Data] {
        let mut strict = on.clone();
        strict.alpha.policy = policy;
        let r = run(
            &wrap(&strict, 32, 32, &enc_off),
            &strict,
            Some(&inputs),
            None,
            Some(2),
        );
        assert!(!r.summary.passed, "{policy:?}");
        // One error per file; under `remove` it names both causes.
        let g: Vec<_> = r
            .warnings
            .iter()
            .filter(|w| w.code == Code::ValAlphaGuarantee)
            .collect();
        assert_eq!(g.len(), 1, "{policy:?}: {:?}", r.warnings);
        assert!(g[0].message.contains("all-255 blocks"), "{}", g[0].message);
        assert_eq!(
            g[0].message.contains("below the guarantee 255"),
            policy == AlphaPolicy::Remove,
            "{}",
            g[0].message
        );
    }
}

#[test]
fn passed_means_no_error_severity_warning() {
    let p = profile(Subtype::Diffuse);
    let r = run(b"DDS ", &p, None, None, None);
    assert!(!r.summary.passed);
    assert!(r.warnings.iter().any(|w| w.severity == Severity::Error));
}

/// Task 3b: an all-zero height alpha is a deliberate "no parallax" `_m` (the packed default): no
/// VAL-M-HEIGHT-CLIP. A mixed map still warns.
#[test]
fn height_clip_skips_an_all_zero_alpha_but_not_a_mixed_one() {
    let p = profile(Subtype::ComplexMaterial);
    let zero: Vec<[u8; 4]> = (0..64).map(|_| [100, 130, 200, 0]).collect();
    let (b, inputs) = dds(&p, &[(8, 8, zero)]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    assert!(
        !codes(&r).contains(&Code::ValMHeightClip),
        "{:?}",
        r.warnings
    );
    let mixed: Vec<[u8; 4]> = (0..100)
        .map(|i| [100, 130, 200, if i < 40 { 0 } else { 128 }])
        .collect();
    let (b, inputs) = dds(&p, &[(10, 10, mixed)]);
    let r = run(&b, &p, Some(&inputs), None, Some(1));
    assert!(
        codes(&r).contains(&Code::ValMHeightClip),
        "{:?}",
        r.warnings
    );
}

/// Note FM43: with `encoder.perceptual` on, a BC1, BC3 or BC7 mip is scored by Rec.709 luma PSNR against the same floor.
/// The file below equals the input in luma and differs wildly in chroma: the RGB check warns, the luma one does not. A
/// luma error still warns, perceptual or not, and the message says which metric it used.
#[test]
fn perceptual_mips_are_scored_on_luma() {
    let mut p = profile(Subtype::Diffuse);
    // Luma 108.75 and 108.7 (54 R + 183 G + 19 B of 256); the RGB PSNR of the pair is about 6 dB.
    let input = [EncoderInput::Ldr(vec![[200, 90, 30, 255]; 64])];
    let (b, _) = dds(&p, &[flat(8, [60, 110, 235, 255])]);
    let warns = |r: &ValidationReport| r.warnings.iter().any(|w| w.code == Code::ValMipError);
    assert!(warns(&run(&b, &p, Some(&input), None, None)));
    p.encoder.perceptual = true;
    let r = run(&b, &p, Some(&input), None, None);
    assert!(!warns(&r), "{:?}", r.warnings);
    assert!(r.summary.min_mip_psnr_db.unwrap() > 40.0);
    // Other formats ignore the flag: RGBA8 is scored on RGBA as before.
    let mut q = p.clone();
    q.format = Format::Rgba8;
    let (b8, _) = dds(&q, &[flat(8, [60, 110, 235, 255])]);
    assert!(warns(&run(&b8, &q, Some(&input), None, None)));
    // A real luma error warns under perceptual too, naming the metric.
    let dark = [EncoderInput::Ldr(vec![[10, 10, 10, 255]; 64])];
    let r = run(&b, &p, Some(&dark), None, None);
    let w = r
        .warnings
        .iter()
        .find(|w| w.code == Code::ValMipError)
        .expect("a luma error warns");
    assert!(w.message.contains("luma"), "{}", w.message);
}

/// Note NF3: a channel-weighted BC1 is scored by RGB PSNR, as any BC1 without perceptual. The equal-luma file of
/// `perceptual_mips_are_scored_on_luma` warns with the RGB score, not the luma one; and a packed map encoded with
/// the weights raises no Error-severity code.
#[test]
fn channel_weighted_bc1_is_scored_on_rgb() {
    let mut p = profile(Subtype::Diffuse);
    p.format = Format::Bc1;
    p.alpha.policy = AlphaPolicy::Remove;
    p.encoder.perceptual = false;
    p.encoder.bc1_weights = Some(Bc1Weights::Channel);
    let input = [EncoderInput::Ldr(vec![[200, 90, 30, 255]; 64])];
    let (b, _) = dds(&p, &[flat(8, [60, 110, 235, 255])]);
    let r = run(&b, &p, Some(&input), None, None);
    let w = r
        .warnings
        .iter()
        .find(|w| w.code == Code::ValMipError)
        .expect("the RGB score warns");
    assert!(!w.message.contains("luma"), "{}", w.message);
    let rgb = r.summary.min_mip_psnr_db.unwrap();
    assert!(rgb < 10.0, "{rgb}");
    let mut luma = p.clone();
    luma.encoder.perceptual = true;
    let (bl, _) = dds(&luma, &[flat(8, [60, 110, 235, 255])]);
    assert!(
        run(&bl, &luma, Some(&input), None, None)
            .summary
            .min_mip_psnr_db
            .unwrap()
            > 40.0
    );

    let mut rmaos = profile(Subtype::Rmaos);
    rmaos.format = Format::Bc1;
    rmaos.encoder.bc1_weights = Some(Bc1Weights::Channel);
    let packed: Vec<[u8; 4]> = (0..64u32 * 64)
        .map(|i| {
            let (x, y) = (i % 64, i / 64);
            let g = if (x / 8 + y / 8) % 2 == 0 { 40 } else { 210 };
            [
                (x * 3 + (y * 7) % 16) as u8,
                g,
                (y * 3 + (x * 5) % 16) as u8,
                255,
            ]
        })
        .collect();
    let (b, inputs) = dds(&rmaos, &[(64, 64, packed)]);
    let r = run(&b, &rmaos, Some(&inputs), None, Some(1));
    assert!(
        r.warnings.iter().all(|w| w.severity != Severity::Error),
        "{:?}",
        r.warnings
    );
    assert!(r.summary.min_mip_psnr_db.unwrap() > 30.0);
}

/// M6 Track D (Note T5): `validation.mips = smallest` checks PSNR on the last level only; coverage on every level (audit 13, DECISIONS Note Y6).
#[test]
fn smallest_mip_validation_checks_psnr_on_the_last_level_and_coverage_on_all() {
    let mut p = profile(Subtype::Diffuse);
    let (b, _) = dds(
        &p,
        &[flat(8, [10, 10, 10, 255]), flat(4, [10, 10, 10, 255])],
    );
    let other = [
        EncoderInput::Ldr(vec![[200, 90, 30, 255]; 64]),
        EncoderInput::Ldr(vec![[200, 90, 30, 255]; 16]),
    ];
    let levels = |r: &ValidationReport| -> Vec<u64> {
        r.warnings
            .iter()
            .filter(|w| w.code == Code::ValMipError)
            .map(|w| w.data["level"].as_u64().unwrap())
            .collect()
    };
    assert_eq!(levels(&run(&b, &p, Some(&other), None, None)), [0, 1]);
    p.validation.mips = ValidationMips::Smallest;
    assert_eq!(levels(&run(&b, &p, Some(&other), None, None)), [1]);

    let mut p = profile(Subtype::Diffuse);
    p.alpha.policy = AlphaPolicy::Cutout;
    let a_flat = |n: u32| flat(n, [128, 128, 128, 0]);
    let (b, inputs) = dds(&p, &[a_flat(32), a_flat(16)]);
    let r = run(&b, &p, Some(&inputs), Some(1.0), None);
    assert_eq!(
        codes(&r)
            .iter()
            .filter(|c| **c == Code::ValCoverage)
            .count(),
        2
    );
    p.validation.mips = ValidationMips::Smallest;
    let r = run(&b, &p, Some(&inputs), Some(1.0), None);
    let cov_levels: Vec<u64> = r
        .warnings
        .iter()
        .filter(|w| w.code == Code::ValCoverage)
        .map(|w| w.data["level"].as_u64().unwrap())
        .collect();
    assert_eq!(
        cov_levels,
        [0, 1],
        "coverage is checked on every level (Note Y6, amends T5)"
    );
    assert_eq!(r.summary.coverage.len(), 2);

    // A real chain ends at 1x1: under `smallest` the coverage drift on the big levels still fires.
    let (b, inputs) = dds(
        &p,
        &[
            a_flat(32),
            a_flat(16),
            a_flat(8),
            a_flat(4),
            a_flat(2),
            a_flat(1),
        ],
    );
    let r = run(&b, &p, Some(&inputs), Some(1.0), None);
    assert!(codes(&r).contains(&Code::ValCoverage), "{:?}", r.warnings);
    assert_eq!(r.summary.coverage.len(), 6);
}
