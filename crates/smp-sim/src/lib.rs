//! Skyrim SMP hair and cloth without the game, with the plugin's own Bullet and collision code (Note QF). `tree` has the
//! actor's nodes, `build` makes bodies and joints from a physics file, `drive` moves the actor and runs them.
//!
//! Empty without the feature `native`. Windows and MSVC only, as the plugin is.
#![cfg(feature = "native")]
pub mod animation;
pub mod build;
pub mod drive;
pub mod limits;
pub mod markup;
pub mod pattern;
pub mod place;
pub mod system;
pub mod touch;
pub mod tree;

/// Ask this before anything else: all the C++ is built for these, and what calls it panics without them.
pub fn runs_here() -> bool {
    is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
}

fn needs_cpu() {
    assert!(runs_here(), "physics needs a processor with AVX2 and FMA");
}
