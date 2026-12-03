use super::{floored_log_mean, lum, mip_peak, PeakGuard};
use crate::Rgb;

const BLACK: [Rgb; 16] = [[0; 3]; 16];
const QUARTER: Rgb = [0x3400; 3];

#[test]
fn qualifying_texel_cannot_fall_below_the_original_decode() {
    let mut src = [QUARTER; 16];
    src[5] = [0x5c00; 3]; // 256
    let mut base = src;
    base[5] = [0x5800; 3]; // 128
    base[12] = [0x6000; 3]; // 512 keeps the block peak above its floor.
    let guard = PeakGuard::new(&src, &base, 256.0);
    assert_eq!(guard.qmask(), 1 << 5);
    assert_eq!(guard.floor[5].to_bits(), 128.0_f32.to_bits());
    assert_eq!(guard.max_floor.to_bits(), 256.0_f32.to_bits());
    assert!(guard.admits(&base));

    let mut candidate = base;
    candidate[5] = [0x5400; 3]; // 64
    assert!(
        !guard.admits(&candidate),
        "texel 5 fell below the original 128"
    );
}

#[test]
fn qualifying_texel_below_the_block_max_keeps_its_floor() {
    let mut src = [QUARTER; 16];
    src[3] = [0x5c00; 3]; // 256
    src[5] = [0x5800; 3]; // 128
    let mut base = src;
    base[5] = [0x5a00; 3]; // 192
    let guard = PeakGuard::new(&src, &base, 256.0);
    assert_eq!(guard.qmask(), (1 << 3) | (1 << 5));
    assert_eq!(guard.floor[5].to_bits(), 128.0_f32.to_bits());
    assert!(guard.admits(&src));

    let mut candidate = src;
    candidate[5] = [0x5400; 3]; // 64, with the brightest texel unchanged.
    assert!(
        !guard.admits(&candidate),
        "the second qualifying texel lost its floor"
    );
}

#[test]
fn qualifying_overshoot_can_fall_to_source() {
    let mut src = [QUARTER; 16];
    src[6] = [0x5000; 3]; // 32
    let mut base = src;
    base[6] = [0x5400; 3]; // 64
    let guard = PeakGuard::new(&src, &base, 32.0);
    assert_eq!(guard.qmask(), 1 << 6);
    assert!(guard.admits(&src), "both floors allow 64 to fall to 32");
    assert_eq!(guard.floor[6].to_bits(), 32.0_f32.to_bits());
    assert_eq!(guard.max_floor.to_bits(), 32.0_f32.to_bits());
}

#[test]
fn nonqualifying_image_maximum_has_only_a_block_floor() {
    let mut src = [QUARTER; 16];
    src[6] = [0x4400; 3]; // 4, only 16 times the other texels
    let mut base = src;
    base[6] = [0x4800; 3]; // 8
    let guard = PeakGuard::new(&src, &base, 4.0);
    assert_eq!(guard.qmask(), 0);
    assert_eq!(guard.floor[6].to_bits(), 0);
    assert_eq!(guard.max_floor.to_bits(), 4.0_f32.to_bits());

    let mut candidate = [QUARTER; 16];
    candidate[9] = [0x4600; 3]; // 6 at a different texel.
    assert!(guard.admits(&candidate));
    candidate[9] = [0x4400; 3]; // 4
    assert!(guard.admits(&candidate));
    candidate[9] = [0x4200; 3]; // 3
    assert!(!guard.admits(&candidate), "the block lost the image peak");
}

#[test]
fn block_floor_retains_base_peak_below_mip_peak() {
    let mut src = [QUARTER; 16];
    src[6] = [0x4400; 3]; // 4
    let mut base = src;
    base[6] = [0x4800; 3]; // 8
    let guard = PeakGuard::new(&src, &base, 16.0);
    assert_eq!(guard.qmask(), 0);
    assert_eq!(guard.max_floor.to_bits(), 8.0_f32.to_bits());
    assert!(guard.admits(&base));
    let mut candidate = base;
    candidate[6] = [0x4880; 3]; // 9
    assert!(guard.admits(&candidate));
    candidate[6] = [0x4700; 3]; // 7, above the block's source peak but below the base peak.
    assert!(!guard.admits(&candidate), "the original base peak was 8");
}

#[test]
fn black_image_admission_depends_on_the_original_base() {
    let rgba = [[0, 0, 0, 0xffff]; 16];
    let source_peak = mip_peak(&rgba, 4, || false).unwrap();
    let guard = PeakGuard::new(&BLACK, &BLACK, source_peak);
    assert_eq!(guard.qmask(), 0);
    assert!(guard.admits(&BLACK));
    assert_eq!(guard.max_floor.to_bits(), 0);

    let mut bright = BLACK;
    bright[5] = [0x3c00; 3];
    assert!(guard.admits(&bright));
    let guard = PeakGuard::new(&BLACK, &bright, source_peak);
    assert_eq!(guard.qmask(), 0);
    assert!(
        !guard.admits(&BLACK),
        "a bright base cannot fall below the denominator floor"
    );
    assert_eq!(guard.max_floor.to_bits(), 1e-9_f32.to_bits());
    let mut tiny = BLACK;
    tiny[9] = [0, 1, 0]; // Green's smallest positive half is above the floor after weighting.
    assert!(guard.admits(&tiny));
}

fn widen_half(bits: u16) -> f32 {
    let exponent = i32::from(bits >> 10);
    let fraction = bits & 0x03ff;
    if exponent == 0 {
        f32::from(fraction) * 2.0_f32.powi(-24)
    } else {
        f32::from(1024 + fraction) * 2.0_f32.powi(exponent - 25)
    }
}

fn reference_luminance(rgb: Rgb) -> f32 {
    let [r, g, b] = rgb.map(widen_half);
    let rg = r * 0.2126_f32 + g * 0.7152_f32;
    rg + b * 0.0722_f32
}

fn reference_qualification(src: &[Rgb; 16]) -> (u16, f32, f32, [f32; 16]) {
    let luminance = src.map(reference_luminance);
    let peak = luminance.iter().copied().reduce(f32::max).unwrap();
    let floor = (peak / 4096.0).max(1e-6_f32);
    let log_terms = luminance.map(|value| value.max(floor).ln());
    let mean = log_terms.into_iter().fold(0.0_f32, |sum, term| sum + term) / 16.0;
    let differences = luminance.map(|value| value.max(1e-6).ln() - mean);
    let mut mask = 0;
    for (texel, difference) in differences.iter().enumerate() {
        if *difference >= 32.0_f32.ln() {
            mask |= 1 << texel;
        }
    }
    (mask, floor, mean, differences)
}

#[test]
fn qualification_uses_both_luminance_floors() {
    let (black_mask, black_floor, black_mean, _) = reference_qualification(&BLACK);
    assert_eq!(black_mask, 0);
    assert_eq!(black_floor.to_bits(), 1e-6_f32.to_bits());
    assert_eq!(floored_log_mean(&[0.0; 16]).to_bits(), black_mean.to_bits());
    assert_eq!(PeakGuard::new(&BLACK, &BLACK, 1e-9).qmask(), black_mask);

    let mut src = BLACK;
    src[3] = [0x1800, 0x1d00, 0x2100];
    src[14] = [0x3e00, 0x3c00, 0x3800];
    let (mask, floor, _, _) = reference_qualification(&src);
    assert_eq!(mask, 0x4000);
    assert_eq!(floor.to_bits(), (1.070_200_1_f32 / 4096.0).to_bits());
    assert_eq!(PeakGuard::new(&src, &BLACK, 1.0).qmask(), mask);
}

#[test]
fn asymmetric_qualification_straddles_the_rounded_comparison() {
    let mut src = std::array::from_fn(|texel| {
        let texel = u16::try_from(texel).unwrap();
        [0x2700 + texel * 4, 0x2600 + texel * 9, 0x2000 + texel * 17]
    });
    src[11] = [0x3a10, 0x3d00, 0x3b29];
    let threshold = 32.0_f32.ln();
    for (green, hand_mask) in [(0x3496, 0x0800), (0x3497, 0)] {
        src[4] = [0x2400, green, 0x2500];
        let (mask, _, mean, differences) = reference_qualification(&src);
        assert_eq!(mask, hand_mask);
        let margin = differences[11] - threshold;
        assert!(margin.abs() < 0.0001 && margin != 0.0);
        let luminance = src.map(lum);
        assert_eq!(
            luminance.map(f32::to_bits),
            src.map(reference_luminance).map(f32::to_bits)
        );
        assert_eq!(floored_log_mean(&luminance).to_bits(), mean.to_bits());
        assert_eq!(PeakGuard::new(&src, &BLACK, 1.0).qmask(), mask);
    }
}

#[test]
fn qualification_includes_an_exact_log_threshold() {
    // Seven pairs cancel in the ordered sum. The eighth pair sets the boundary.
    let mut src = std::array::from_fn(|texel| [if texel % 2 == 0 { 0x5000 } else { 0x2800 }; 3]);
    let (mask, floor, mean, differences) = reference_qualification(&src);
    assert_eq!(floor.to_bits(), (32.0_f32 / 4096.0).to_bits());
    assert_eq!(mean.to_bits(), 0);
    assert_eq!(differences[0].to_bits(), 32.0_f32.ln().to_bits());
    assert_eq!(mask, 0x5555);
    assert_eq!(PeakGuard::new(&src, &BLACK, 32.0).qmask(), mask);

    for (last, hand_mask) in [(0x27ff, 0x5555), (0x2801, 0)] {
        src[15] = [last; 3];
        let (expected, _, _, _) = reference_qualification(&src);
        assert_eq!(expected, hand_mask);
        assert_eq!(PeakGuard::new(&src, &BLACK, 32.0).qmask(), expected);
    }
}

#[test]
fn mip_peak_scans_unpadded_rgba_rows_and_ignores_alpha() {
    // Two unpadded rows of three texels. The largest RGB luminance is at the end.
    let rgba = [
        [0x3c00, 0, 0, 0x7bff],
        [0, 0, 0x4000, 0],
        [0; 4],
        [0, 0x3c00, 0, 0],
        [0; 4],
        [0x3e00, 0x3c00, 0x3800, 0],
    ];
    let mut probes = 0;
    let actual = mip_peak(&rgba, 3, || {
        probes += 1;
        false
    });
    assert_eq!(probes, 2);
    assert_eq!(actual.map(f32::to_bits), Some(1.070_200_1_f32.to_bits()));
}

#[test]
fn mip_peak_cancels_at_the_next_row_boundary() {
    let mut probes = 0;
    let actual = mip_peak(&[[0; 4]; 9], 3, || {
        probes += 1;
        probes == 2
    });
    assert_eq!(actual, None);
    assert_eq!(probes, 2, "the third row must not be reached");
}

#[test]
fn mip_peak_floors_black_rgb() {
    let black = [[0, 0, 0, 0x7bff]];
    assert_eq!(
        mip_peak(&black, 1, || false).map(f32::to_bits),
        Some(1e-9_f32.to_bits())
    );
}
