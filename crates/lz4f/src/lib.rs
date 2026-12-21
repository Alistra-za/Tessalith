//! liblz4 1.11.1's frame API (vendored in `vendor/liblz4`, compiled by `build.rs`) behind a one-shot frame
//! compressor at level 10 with `favorDecSpeed` (linked blocks, or independent blocks with
//! `compress_frame_independent`; Notes IJ3, PO) and an exact-length frame decompressor (Note IJ). A C shim (`shim/lz4f_shim.c`) owns every
//! liblz4 struct, so no struct layout is mirrored here.
use std::ffi::{c_char, c_int, c_void, CStr};

unsafe extern "C" {
    fn lz4f_shim_version() -> u32;
    fn lz4f_shim_bound(n: usize, independent: c_int) -> usize;
    fn lz4f_shim_compress(
        src: *const c_void,
        n: usize,
        independent: c_int,
        dst: *mut c_void,
        cap: usize,
        written: *mut usize,
        err: *mut *const c_char,
    ) -> c_int;
    fn lz4f_shim_dctx_new() -> *mut c_void;
    fn lz4f_shim_dctx_free(dctx: *mut c_void);
    fn lz4f_shim_decompress_step(
        dctx: *mut c_void,
        src: *const c_void,
        src_len: *mut usize,
        dst: *mut c_void,
        dst_len: *mut usize,
        err: *mut *const c_char,
    ) -> c_int;
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("lz4 frame compression failed: {0}")]
    Compress(String),
    /// A liblz4 error, a truncated frame, or a decoder that stopped making progress.
    #[error("corrupt lz4 frame: {0}")]
    Corrupt(String),
    /// The frame decodes to more than declared; the value is `expected + 1`.
    #[error("lz4 frame decodes to at least {0} bytes")]
    TooLong(usize),
    #[error("lz4 frame decodes to {got} bytes, expected {expected}")]
    TooShort { got: usize, expected: usize },
}

/// The text of a liblz4 error name (a static C string).
fn err_text(p: *const c_char) -> String {
    if p.is_null() {
        return "unknown error".into();
    }
    // SAFETY: the shim sets `p` to `LZ4F_getErrorName`'s result, a NUL-terminated static string.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// The liblz4 version number (`LZ4_versionNumber`): 11101 for 1.11.1.
pub fn liblz4_version() -> u32 {
    // SAFETY: no arguments, no state.
    unsafe { lz4f_shim_version() }
}

/// Appends one LZ4 frame of `src` to `dst` at level 10 with `favorDecSpeed` (64 KB linked blocks, auto-flush, no
/// checksums, no content size; Note PO) and returns the bytes appended. Reserves the compress bound in `dst` and nothing else.
pub fn compress_frame(src: &[u8], dst: &mut Vec<u8>) -> Result<usize, Error> {
    compress(src, dst, false)
}

/// `compress_frame` with independent blocks (FLG 0x60): each 64 KB block decodes on its own, so a reader can decode
/// the blocks of one frame in parallel (Note IJ3). Every other setting is `compress_frame`'s.
pub fn compress_frame_independent(src: &[u8], dst: &mut Vec<u8>) -> Result<usize, Error> {
    compress(src, dst, true)
}

/// An entry decoding to more than this many bytes is stored as an LZ4 frame of independent 64 KiB blocks.
/// The Faster Archives mod decodes these blocks in parallel (Note IK10, owner: "Default on cheaper form, 3.3").
pub const INDEPENDENT_ABOVE: usize = 256 * 1024;

/// Appends the frame Pack stores for one BSA entry and returns the bytes appended.
/// Calls [`compress_frame_independent`] above [`INDEPENDENT_ABOVE`] and [`compress_frame`] otherwise.
/// `src` is the whole entry. The RDO guard prices with the same rule (Note LP).
pub fn compress_entry(src: &[u8], dst: &mut Vec<u8>) -> Result<usize, Error> {
    if src.len() > INDEPENDENT_ABOVE {
        compress_frame_independent(src, dst)
    } else {
        compress_frame(src, dst)
    }
}

/// The shared frame compressor. `independent` picks the block mode.
fn compress(src: &[u8], dst: &mut Vec<u8>, independent: bool) -> Result<usize, Error> {
    let mode = c_int::from(independent);
    // SAFETY: pure arithmetic on `src.len()` and the block mode.
    let bound = unsafe { lz4f_shim_bound(src.len(), mode) };
    dst.reserve(bound);
    let start = dst.len();
    let mut written = 0usize;
    let mut err: *const c_char = std::ptr::null();
    // SAFETY: `src` is readable for `src.len()` bytes (an empty slice's pointer may dangle; the shim then passes
    // liblz4 a static byte, so no pointer arithmetic runs on it); `dst` has `bound` spare bytes after `start` (reserved above)
    // and the shim writes at most the `cap` it is given; `written` and `err` are valid for the call.
    let rc = unsafe {
        lz4f_shim_compress(
            src.as_ptr().cast(),
            src.len(),
            mode,
            dst.as_mut_ptr().add(start).cast(),
            bound,
            &mut written,
            &mut err,
        )
    };
    if rc != 0 {
        return Err(Error::Compress(err_text(err)));
    }
    // SAFETY: liblz4 initialised `written <= bound` bytes at `start`.
    unsafe { dst.set_len(start + written) };
    Ok(written)
}

/// Frees the decompression context on every path.
struct Dctx(*mut c_void);

impl Dctx {
    fn new() -> Result<Self, Error> {
        // SAFETY: no arguments; the result is checked for null.
        let p = unsafe { lz4f_shim_dctx_new() };
        if p.is_null() {
            return Err(Error::Corrupt("out of memory".into()));
        }
        Ok(Self(p))
    }
}

impl Drop for Dctx {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from `lz4f_shim_dctx_new` and is freed once, here.
        unsafe { lz4f_shim_dctx_free(self.0) };
    }
}

/// First output window; each window that fills completely doubles the next.
const FIRST_WINDOW: usize = 64 * 1024;

/// Decodes `src` (one or more LZ4 frames back to back) to exactly `expected` bytes. The output grows as bytes decode
/// and never sizes itself from `expected`, which comes from an archive header (audit 2026-10-14 finding 1).
pub fn decompress_frame(src: &[u8], expected: usize) -> Result<Vec<u8>, Error> {
    let cap = expected
        .checked_add(1)
        .ok_or_else(|| Error::Corrupt("declared length too large".into()))?;
    let dctx = Dctx::new()?;
    let mut out: Vec<u8> = Vec::new();
    let mut pos = 0usize;
    let mut window = FIRST_WINDOW;
    loop {
        let offered = window.min(cap - out.len());
        out.reserve(offered);
        let mut src_len = src.len() - pos;
        let mut dst_len = offered;
        let mut err: *const c_char = std::ptr::null();
        // SAFETY: `src[pos..]` is readable for `src_len` bytes (empty at the end of the input, where its pointer may
        // be one past the end or dangling; the shim then passes a static byte); `out` has `offered` spare bytes after
        // its length (reserved above); liblz4 reads at most `src_len` and writes at most `dst_len`, both updated in
        // place.
        let status = unsafe {
            lz4f_shim_decompress_step(
                dctx.0,
                src.as_ptr().add(pos).cast(),
                &mut src_len,
                out.as_mut_ptr().add(out.len()).cast(),
                &mut dst_len,
                &mut err,
            )
        };
        if status < 0 {
            return Err(Error::Corrupt(err_text(err)));
        }
        // SAFETY: liblz4 initialised `dst_len <= offered` bytes after the old length.
        unsafe { out.set_len(out.len() + dst_len) };
        pos += src_len;
        if out.len() == cap {
            return Err(Error::TooLong(cap));
        }
        // This call completed a frame and the input is used up: done, whatever it produced.
        if status == 0 && pos == src.len() {
            break;
        }
        if src_len == 0 && dst_len == 0 {
            return Err(Error::Corrupt(if pos < src.len() {
                "decoder made no progress".into()
            } else {
                "truncated frame".into()
            }));
        }
        if dst_len == offered {
            window = window.saturating_mul(2);
        }
    }
    if out.len() < expected {
        return Err(Error::TooShort {
            got: out.len(),
            expected,
        });
    }
    Ok(out)
}
