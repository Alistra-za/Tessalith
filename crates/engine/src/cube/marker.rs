//! The CS/ENB dynamic-cubemap marker: a 1x1 six-face RGBA8 cube DDS (152 bytes) whose texel carries the F0 colour
//! in RGB and the roughness in alpha. Only `sdc cubemap-marker` writes a 1x1 cube.
use crate::config::Format;
use crate::dds::{header_bytes_with, DdsDesc, ResolvedHeader};
use crate::publish::{observe, publish, Claim, NotWritten, Outcome};
use std::path::Path;

#[cfg(test)]
thread_local! {
    static BUILD_START: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Test seam: run `f` in `write_marker` after the destination was observed and before the bytes are built.
#[cfg(test)]
#[must_use = "the hook is removed when this guard drops"]
struct BuildHook;

#[cfg(test)]
impl Drop for BuildHook {
    fn drop(&mut self) {
        BUILD_START.with(|h| *h.borrow_mut() = None);
    }
}

#[cfg(test)]
fn on_build_start(f: impl Fn() + 'static) -> BuildHook {
    BUILD_START.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    BuildHook
}

fn build_start() {
    #[cfg(test)]
    BUILD_START.with(|h| {
        if let Some(f) = &*h.borrow() {
            f();
        }
    });
}

/// The magic and header: the marker's bytes before face 0's texel.
const HEADER_LEN: usize = 128;

/// Header plus six BGRA texels (face 0 carries the colour; the other five are zero).
pub fn marker_bytes(rgb: [u8; 3], alpha: u8) -> Vec<u8> {
    let desc = DdsDesc {
        width: 1,
        height: 1,
        format: Format::Rgba8,
        srgb: false,
        header: ResolvedHeader::Legacy,
    };
    let mut b = header_bytes_with(&desc, 1, true).expect("a 1x1 RGBA8 legacy cube header is valid");
    b.extend_from_slice(&[rgb[2], rgb[1], rgb[0], alpha]);
    b.resize(b.len() + 5 * 4, 0);
    b
}

/// Alpha for a roughness: `None` is 255 (CS's defaults, the ParallaxGen marker); `Some(r)` is
/// `min(round(r * 255), 254)` so a given roughness never reads as the default.
pub fn alpha_of(roughness: Option<f64>) -> Result<u8, String> {
    match roughness {
        None => Ok(255),
        Some(r) if (0.0..=1.0).contains(&r) => Ok(((r * 255.0).round() as u32).min(254) as u8),
        Some(r) => Err(format!("--roughness {r}: must be between 0 and 1")),
    }
}

/// Which existing marker file `write_marker` may replace besides one it can show is a marker (Note LY).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkerOverwrite {
    /// Only a marker this writer could have written in another colour (the same bytes but face 0's texel; FO12,
    /// FS-C22), or equal bytes.
    No,
    /// Only a file whose bytes hash to this SHA-256, whatever it is: the user's approval of that file. A different
    /// file, a valid marker included, is kept.
    Approved(String),
    /// Whatever file is there.
    Any,
}

/// Writes the marker. `Ok(Ok(()))` written; `Ok(Err(nw))` kept (a file Tessalith did not write, or an
/// unreadable one); `Err(msg)` the write itself failed.
pub fn write_marker(
    path: &Path,
    rgb: [u8; 3],
    alpha: u8,
    overwrite: MarkerOverwrite,
) -> Result<Result<(), NotWritten>, String> {
    // Looked at once, before the bytes are built: `publish` judges the file against what it held then, so an edit
    // made while the marker is built is kept, not taken as the baseline.
    let first = observe(path);
    build_start();
    let bytes = marker_bytes(rgb, alpha);
    // FO12, FS-C22: a file is Tessalith's marker, whatever its colour, only when its bytes are what this writer would
    // produce for some colour: the header and every byte but face 0's four texel bytes, exactly. A parsed-field
    // comparison would pass data on faces 1-5 and a raw mip count of 0. An approval alone decides when there is one.
    let is_marker = |b: &[u8]| {
        let texel = HEADER_LEN..HEADER_LEN + 4;
        b.len() == bytes.len()
            && b[..HEADER_LEN] == bytes[..HEADER_LEN]
            && b[texel.end..] == bytes[texel.end..]
    };
    let claim = match &overwrite {
        MarkerOverwrite::No => Claim {
            accept: Some(&is_marker),
            ..Claim::default()
        },
        MarkerOverwrite::Approved(sha256) => Claim {
            approved_sha256: Some(sha256),
            ..Claim::default()
        },
        MarkerOverwrite::Any => Claim {
            any: true,
            ..Claim::default()
        },
    };
    match publish(path, &bytes, &claim, Some(first)) {
        Ok(Outcome::Done { .. }) => Ok(Ok(())),
        Ok(Outcome::NotWritten(nw)) => Ok(Err(nw)),
        // `publish` names the path in its errors.
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dds::read_dds;
    use crate::publish::NotWrittenReason;

    fn u(b: &[u8], i: usize) -> u32 {
        u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
    }

    #[test]
    fn marker_is_exactly_152_bytes() {
        let b = marker_bytes([255, 197, 78], 26);
        assert_eq!(b.len(), 152);
        assert_eq!(u(&b, 8), 0x100F);
        assert_eq!((u(&b, 12), u(&b, 16), u(&b, 20), u(&b, 28)), (1, 1, 4, 1));
        assert_eq!((u(&b, 80), u(&b, 88)), (0x41, 32));
        assert_eq!(
            [u(&b, 92), u(&b, 96), u(&b, 100), u(&b, 104)],
            [0xff0000, 0xff00, 0xff, 0xff000000]
        );
        assert_eq!((u(&b, 108), u(&b, 112)), (0x1008, 0xFE00));
        assert_eq!(&b[128..132], &[78, 197, 255, 26]);
        assert!(b[132..].iter().all(|&x| x == 0));
    }

    const TEN: &[u8] = b"0123456789";

    fn reason(r: Result<Result<(), NotWritten>, String>) -> NotWrittenReason {
        r.unwrap().unwrap_err().reason
    }

    /// Catches `write_atomic` for a new marker: it replaces the file that appeared before the move.
    #[test]
    fn a_new_marker_never_replaces_a_late_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m_e.dds");
        let late = p.clone();
        let _hook = crate::publish::on_before_swap(&p, move || {
            std::fs::write(&late, b"late").unwrap();
        });
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::No);
        assert_eq!(reason(r), NotWrittenReason::AppearedDuringExport);
        assert_eq!(std::fs::read(&p).unwrap(), b"late");
    }

    /// Catches an approval that degrades to a blanket overwrite: the wrong hash would be written over.
    #[test]
    fn the_marker_keeps_a_foreign_file_unless_told() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m_e.dds");
        let want = marker_bytes([1, 2, 3], 255);
        std::fs::write(&p, TEN).unwrap();
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::No);
        assert_eq!(reason(r), NotWrittenReason::Unrecorded);
        let other = crate::publish::sha256_hex(b"other");
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::Approved(other));
        assert_eq!(reason(r), NotWrittenReason::ChangedSinceApproved);
        assert_eq!(std::fs::read(&p).unwrap(), TEN, "kept twice");
        let ten = crate::publish::sha256_hex(TEN);
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::Approved(ten));
        assert_eq!(r, Ok(Ok(())));
        assert_eq!(std::fs::read(&p).unwrap(), want);
        std::fs::write(&p, TEN).unwrap();
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::Any);
        assert_eq!(r, Ok(Ok(())));
        assert_eq!(std::fs::read(&p).unwrap(), want);
    }

    /// FS-C82: an approval names the marker the dialog showed; when that file is deleted before the write, nothing is
    /// created in its place.
    #[test]
    fn an_approved_marker_deleted_before_the_write_is_not_created() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m_e.dds");
        std::fs::write(&p, TEN).unwrap();
        let ten = crate::publish::sha256_hex(TEN);
        std::fs::remove_file(&p).unwrap();
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::Approved(ten));
        assert_eq!(reason(r), NotWrittenReason::ChangedSinceApproved);
        assert!(!p.exists());
    }

    /// Catches a marker that observes the destination after building its bytes (or passes `None`): `--overwrite`
    /// would take the edited bytes as its baseline and replace them.
    #[test]
    fn a_file_edited_while_the_marker_is_built_is_kept_under_any() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m_e.dds");
        std::fs::write(&p, TEN).unwrap();
        let q = p.clone();
        let _h = on_build_start(move || std::fs::write(&q, b"edited by hand").unwrap());
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::Any);
        assert_eq!(reason(r), NotWrittenReason::ChangedDuringExport);
        assert_eq!(std::fs::read(&p).unwrap(), b"edited by hand");
    }

    /// Catches the shape test rescuing a file the user approved under another hash (FO12).
    #[test]
    fn an_approved_marker_replaced_by_a_valid_marker_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m_e.dds");
        let valid = marker_bytes([9, 9, 9], 5);
        assert_eq!(valid.len(), 152);
        std::fs::write(&p, &valid).unwrap();
        let ten = crate::publish::sha256_hex(TEN);
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::Approved(ten));
        assert_eq!(reason(r), NotWrittenReason::ChangedSinceApproved);
        assert_eq!(std::fs::read(&p).unwrap(), valid);
    }

    /// FO12 covers a 1x1 cube only: a 152-byte legacy cube of another shape (1x4 R8 fills the same 24 payload bytes)
    /// is another program's file. Catches a guard that checks the width alone.
    #[test]
    fn a_152_byte_cube_that_is_not_1x1_is_kept() {
        let mut b = marker_bytes([1, 2, 3], 255);
        let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(12, 4); // height
        put(80, 0x40); // DDPF_RGB, no alpha
        put(88, 8); // bits, then the R, G, B and A masks
        put(92, 0xff);
        put(96, 0);
        put(100, 0);
        put(104, 0);
        let f = read_dds(&b).unwrap();
        assert!(f.is_cubemap && (f.width, f.height) == (1, 4) && b.len() == 152);
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m_e.dds");
        std::fs::write(&p, &b).unwrap();
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::No);
        assert_eq!(reason(r), NotWrittenReason::Unrecorded);
        assert_eq!(std::fs::read(&p).unwrap(), b);
    }

    /// `bytes`, a 152-byte 1x1 six-face cube that differs from a real marker in one header field, written at a new
    /// path: `No` keeps it as it is (FS-C22).
    fn kept_under_no(bytes: &[u8]) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m_e.dds");
        std::fs::write(&p, bytes).unwrap();
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::No);
        assert_eq!(reason(r), NotWrittenReason::Unrecorded);
        assert_eq!(std::fs::read(&p).unwrap(), bytes);
    }

    fn put(b: &mut [u8], at: usize, v: u32) {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// FS-C22: a 1x1 cube in another format (RGBA texel order instead of the writer's BGRA) is another program's
    /// file. Catches a guard that checks size and shape alone.
    #[test]
    fn a_1x1_cube_in_another_format_is_kept() {
        let mut b = marker_bytes([1, 2, 3], 255);
        put(&mut b, 92, 0xff); // the R mask
        put(&mut b, 100, 0xff_0000); // the B mask
        let f = read_dds(&b).unwrap();
        let ours = read_dds(&marker_bytes([1, 2, 3], 255)).unwrap();
        assert!(f.is_cubemap && (f.width, f.height, f.mip_count) == (1, 1, 1) && b.len() == 152);
        assert_ne!(f.format, ours.format);
        kept_under_no(&b);
    }

    /// FS-C22: a 1x1 cube whose header declares two mips is not the writer's one-mip marker. Catches a guard that
    /// ignores the mip count.
    #[test]
    fn a_1x1_cube_with_two_mips_is_kept() {
        let mut b = marker_bytes([1, 2, 3], 255);
        put(&mut b, 28, 2); // the mip count
        let f = read_dds(&b).unwrap();
        let ours = read_dds(&marker_bytes([1, 2, 3], 255)).unwrap();
        assert!(f.is_cubemap && (f.width, f.height, f.format) == (1, 1, ours.format));
        assert!(f.mip_count == 2 && b.len() == 152);
        kept_under_no(&b);
    }

    /// FS-C22: a nonzero texel on face 1 (the writer zeroes faces 1-5) is a real cube's data. Catches a guard that
    /// compares the header and face 0 only.
    #[test]
    fn a_marker_shaped_cube_with_data_on_face_1_is_kept() {
        let mut b = marker_bytes([1, 2, 3], 255);
        b[132] = 7;
        assert_eq!(b.len(), 152);
        kept_under_no(&b);
    }

    /// FS-C22: a raw mip count of 0 reads as 1 (`read_dds` normalises it) but is not what the writer writes. Catches a
    /// guard that compares the parsed fields instead of the bytes.
    #[test]
    fn a_marker_shaped_cube_with_a_raw_mip_count_of_0_is_kept() {
        let mut b = marker_bytes([1, 2, 3], 255);
        put(&mut b, 28, 0);
        assert_eq!(read_dds(&b).unwrap().mip_count, 1);
        kept_under_no(&b);
    }

    /// A marker of another colour is still the writer's marker, so `No` replaces it (FO12, FS-C22).
    #[test]
    fn a_marker_of_another_colour_is_replaced() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m_e.dds");
        std::fs::write(&p, marker_bytes([9, 9, 9], 5)).unwrap();
        let r = write_marker(&p, [1, 2, 3], 255, MarkerOverwrite::No);
        assert_eq!(r, Ok(Ok(())));
        assert_eq!(std::fs::read(&p).unwrap(), marker_bytes([1, 2, 3], 255));
    }

    #[test]
    fn roughness_mapping() {
        assert_eq!(alpha_of(None), Ok(255));
        assert_eq!(alpha_of(Some(0.0)), Ok(0));
        assert_eq!(alpha_of(Some(1.0)), Ok(254));
        assert_eq!(alpha_of(Some(0.1)), Ok(26));
        assert!(alpha_of(Some(1.5)).is_err());
    }
}
