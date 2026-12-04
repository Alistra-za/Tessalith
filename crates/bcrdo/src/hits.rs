//! Branch counters local to the calling test thread, in the form of `bcenc::hits`.

#[cfg(test)]
macro_rules! hits {
    ($($name:ident,)*) => {
        #[derive(Clone, Copy, Debug)]
        pub(crate) enum Hit { $($name,)* }
        impl Hit {
            const ALL: &'static [Hit] = &[$(Hit::$name,)*];
        }
    };
}

#[cfg(test)]
hits! {
    LambdaOff,
    Cancelled,
    BeyondReach,
    OriginalMatch,
    MruReuse,
    MruInsert,
    MruEvict,
    LockedAlphaSlot,
    Duplicate,
    IndexOnly,
    ReuseHeader,
    BetterCandidate,
    TryContinuation,
    SpatialSource,
    FarSource,
    RatePrune,
    HeadMismatch,
    PaletteCacheAlloc,
    PaletteReuse,
    PaletteCacheMiss,
    OpaqueReject,
    AlphaReject,
    ChannelReject,
    CutReject,
    ErrorPrune,
    ThreeColorReject,
    TransparentReject,
    InvalidMode,
}

#[cfg(test)]
thread_local! {
    static COUNTS: [std::cell::Cell<u64>; Hit::ALL.len()] =
        const { [const { std::cell::Cell::new(0) }; Hit::ALL.len()] };
}

#[cfg(test)]
pub(crate) fn bump(hit: Hit) {
    COUNTS.with(|c| c[hit as usize].set(c[hit as usize].get() + 1));
}

#[cfg(test)]
pub(crate) fn counts() -> Vec<(Hit, u64)> {
    COUNTS.with(|c| Hit::ALL.iter().map(|&h| (h, c[h as usize].get())).collect())
}

macro_rules! hit {
    ($h:expr) => {
        #[cfg(test)]
        {
            $crate::hits::bump($h);
        }
    };
}
pub(crate) use hit;
