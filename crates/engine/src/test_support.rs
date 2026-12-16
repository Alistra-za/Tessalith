//! Helpers the unit tests of several modules share.
use crate::config::{Profile, Subtype, Target};
use crate::image::Rgba32F;
use crate::ops::{Domain, Work};
use crate::presets::PresetRegistry;

pub(crate) fn profile(st: Subtype) -> Profile {
    PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, st)
        .unwrap()
}

pub(crate) fn work(img: Rgba32F, domain: Domain, alpha: bool) -> Work {
    Work {
        img,
        alpha_present: alpha,
        domain,
        roughness_r_squared: false,
        nonfinite_samples: 0,
        source_coverage: None,
    }
}

/// A `w`x`h` image of LCG noise in [0, 1) on every channel.
pub(crate) fn rnd_image(w: u32, h: u32, seed: u32) -> Rgba32F {
    let mut seed = seed;
    let mut rnd = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / 16_777_216.0
    };
    let mut img = Rgba32F::new(w, h, [0.0; 4]);
    for p in &mut img.px {
        *p = [rnd(), rnd(), rnd(), rnd()];
    }
    img
}
