//! Per-thread counts of the CPU work the hot-path tests watch (`edit.rs`, `settings.rs`, `composite.rs`). Counted
//! code calls [`bump`]; without `test-hooks` that is an empty inline function.

#[derive(Clone, Copy)]
pub(crate) enum Counter {
    DrawOrderSorts,
    MaterialClassifications,
    FeatureValueBuilds,
    ReflectedFieldBuilds,
    FeatureCacheClears,
    AmbientIntegrations,
    BoundsTaken,
    BoundsBuffered,
}

#[cfg(feature = "test-hooks")]
mod hooks {
    use super::Counter;
    use std::cell::Cell;

    thread_local! {
        static COUNTS: [Cell<usize>; 8] = const { [const { Cell::new(0) }; 8] };
    }

    pub(crate) fn bump(c: Counter) {
        COUNTS.with(|n| n[c as usize].set(n[c as usize].get() + 1));
    }

    fn read(c: Counter) -> usize {
        COUNTS.with(|n| n[c as usize].get())
    }

    /// `sort_draw_order` runs on this thread.
    pub fn draw_order_sorts() -> usize {
        read(Counter::DrawOrderSorts)
    }

    /// `classify` calls on this thread that built define lists (equal permutation inputs build none).
    pub fn material_classifications() -> usize {
        read(Counter::MaterialClassifications)
    }

    /// `cs_settings::feature_data` builds on this thread.
    pub fn feature_value_builds() -> usize {
        read(Counter::FeatureValueBuilds)
    }

    /// `cs_settings::reflected_fields` builds on this thread (a program's or the composite's field set).
    pub fn reflected_field_builds() -> usize {
        read(Counter::ReflectedFieldBuilds)
    }

    /// Times the renderer dropped its cached feature values (settings change, toggle, texture rebind, composite
    /// rebuild, device replacement).
    pub fn feature_cache_clears() -> usize {
        read(Counter::FeatureCacheClears)
    }

    /// `Environment::ambient6_at` integrations on this thread.
    pub fn ambient_integrations() -> usize {
        read(Counter::AmbientIntegrations)
    }

    /// Bounds of the shapes taken on this thread.
    pub fn bounds_taken() -> usize {
        read(Counter::BoundsTaken)
    }

    /// Of those, the ones that went through the buffer for bent points.
    pub fn bounds_buffered() -> usize {
        read(Counter::BoundsBuffered)
    }
}

#[cfg(feature = "test-hooks")]
pub(crate) use hooks::bump;
#[cfg(feature = "test-hooks")]
pub use hooks::{
    ambient_integrations, bounds_buffered, bounds_taken, draw_order_sorts, feature_cache_clears,
    feature_value_builds, material_classifications, reflected_field_builds,
};

#[cfg(not(feature = "test-hooks"))]
#[inline(always)]
pub(crate) fn bump(_: Counter) {}
