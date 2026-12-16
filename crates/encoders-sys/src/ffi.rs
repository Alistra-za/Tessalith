//! Raw C ABI of shim/sdc_shim.cpp. Only this crate calls these.
extern "C" {
    pub fn sdc_init();
    pub fn sdc_bc7e_compress(
        n: u32,
        blocks: *mut u64,
        px: *const u32,
        level: i32,
        perceptual: i32,
        exact: i32,
        target: i32,
    );
    pub fn sdc_bc7e_compress_tuned(
        n: u32,
        blocks: *mut u64,
        px: *const u32,
        level: i32,
        perceptual: i32,
        exact: i32,
        t: *const i32,
        target: i32,
    );
    pub fn sdc_bc7e_compress_weighted(
        n: u32,
        blocks: *mut u64,
        px: *const u32,
        level: i32,
        exact: i32,
        t: *const i32,
        w: *const u32,
        target: i32,
    );
    #[cfg(feature = "test-hooks")]
    pub fn sdc_bc7e_level_flat_tolerance(level: i32, perceptual: i32, exact: i32) -> f32;
    pub fn sdc_bc6h_compress(
        rgba16f: *const u16,
        width: i32,
        rows: i32,
        stride_bytes: i32,
        dst: *mut u8,
        level: i32,
        target: i32,
    );
    #[cfg(feature = "test-hooks")]
    pub fn sdc_bc6h_probe_metric(
        rgba16f: *const u16,
        width: i32,
        stride_bytes: i32,
        dec: *const u16,
        value_src: *const f32,
        tones: *const f64,
        qmask: *const u16,
        mip_peak: f32,
        fp_barrier: i64,
        out: *mut crate::Bc6hRefineProbe,
        target: i32,
    );
    pub fn sdc_bc6h_refine(
        rgba16f: *const u16,
        width: i32,
        stride_bytes: i32,
        blocks: *mut u8,
        flags: *const u8,
        peak: i32,
        value_src: *const f32,
        tones: *const f64,
        qmask: *const u16,
        mip_peak: f32,
        items: i32,
        fp_barrier: i64,
        probe: *mut crate::Bc6hRefineProbe,
        scratch: *mut u64,
        target: i32,
    );
}
