//! The on-disk side of [`crate::session::AnalysisCache`] (DECISIONS Note DZ): each source's (or packed image's)
//! analysis, source info and thumbnail, kept between sessions so an unchanged image is not decoded again.
//!
//! One file per entry, named by the sha256 of its key: a JSON header line, then the thumbnail as BC7 ultrafast
//! blocks (Note NW16), deflated when that makes them smaller (Note HV1). The
//! key holds everything an entry's meaning depends on, and the header repeats it, so a lookup trusts only an entry
//! whose stored key equals the wanted one. Every failure is a miss: the cache is an optimisation, never an error.
use crate::analyse::{AnalyseHints, Analysis};
use crate::dds::write_atomic;
use crate::image::SourceInfo;
use crate::policy::SourceStamp;
use crate::session::{PackEntry, Thumbnail, THUMB_MAX};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// A hit on an entry older than this moves its modification time to now (Note HR7).
const TOUCH_AFTER: Duration = Duration::from_secs(24 * 3600);

/// Bump whenever decoding (`load_image_meta`), `analyse_with`, `make_thumbnail`, pack assembly or any `Analysis` field
/// changes what it produces: entries written under another value are ignored. The pin test (analysis_version.rs)
/// fails when those change for what it runs: PNG (8-bit, 16-bit, gray), an OpenEXR with alpha, 2D BC1/BC5/BC6H/BC7
/// and single-cube DDS, two packs, and the `Analysis` schema. PSD and Krita/ORA decoding are not run by it: bump by
/// hand (Note DZ4). 4: `Analysis::exr_stored`, so a cached entry serves both `alpha.exr_straight` settings.
/// 5: `SourceInfo::stored_half` (Note NC3), so a cached half-float DDS entry is read again.
/// 6: `ExrStoredStats::min` (Note NC16), the stored minima LOSS-CLAMP-HDR reads for a straight-alpha EXR.
/// 7: +inf alpha no longer counts as opaque (Note NW3), so a cached `Constant255` for such a source is read again.
/// 8: the thumbnail is stored as BC7 blocks, not RGBA8 (Note NW16); a raw 2x2 RGBA8 thumbnail written under 7 has one
/// block's length.
/// 9: an orientation tag turns a JPEG or TIFF, a TIFF's associated alpha is divided out, and `SourceInfo::reread` says
/// so (Note SD2), and `Analysis::cross_min` (Note SD4); an entry written under 8 holds the facts of the file read plainly.
/// 10: `Analysis::differing_pairs` for grayscale swizzles (Note TI4).
pub const ANALYSIS_VERSION: u32 = 10;

const EXT: &str = "ent";

pub struct AnalysisStore {
    dir: PathBuf,
    version: u32,
}

#[derive(Serialize, Deserialize)]
struct Head {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trial: Option<crate::closer::Trial>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    other_trial: Option<crate::closer::Trial>,
    id: String,
    analysis: Analysis,
    info: SourceInfo,
    #[serde(default)]
    non_gray: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ignored_alpha: Vec<PathBuf>,
    /// Width and height of the thumbnail after the header line (its BC7 blocks, as `pack_thumb` leaves them).
    thumb: Option<(u32, u32)>,
    /// Checksum of the thumbnail's size and block bytes (`thumb_crc`): raw blocks have no zlib checksum, and a size
    /// that keeps the block count would otherwise read as a wrong picture.
    #[serde(default)]
    thumb_crc: u32,
}

/// A thumbnail's block bytes as an entry holds them (Note HV1): zlib-deflated when that is smaller, else as they are.
/// The two never have the same length, so a reader needs no flag.
fn pack_thumb(rgba: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    use std::io::Write as _;
    // Fast: level 6 saves 2% more of the raw size for several times the work (measured on 600 real entries).
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    match z.write_all(rgba).and_then(|()| z.finish()) {
        Ok(packed) if packed.len() < rgba.len() => packed.into(),
        _ => rgba.into(),
    }
}

/// Bytes of the BC7 blocks that cover a `width` x `height` thumbnail.
fn block_len(width: u32, height: u32) -> usize {
    width.div_ceil(4) as usize * height.div_ceil(4) as usize * 16
}

/// CRC-32 over a thumbnail's size and its block bytes.
fn thumb_crc(width: u32, height: u32, blocks: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(&width.to_le_bytes());
    crc.update(&height.to_le_bytes());
    crc.update(blocks);
    crc.sum()
}

/// A thumbnail's BC7 blocks (Note NW16), ultrafast: display only, and one encode per source file on its first plan.
/// `None` when `rgba` is not `width * height` texels. A zero side gives no blocks (`gather_blocks` asserts on it).
fn thumb_blocks(t: &Thumbnail) -> Option<Vec<u8>> {
    use encoders_sys::{Bc7Level, Bc7Params};
    let (texels, rest) = t.rgba.as_chunks::<4>();
    if !rest.is_empty() || texels.len() != t.width as usize * t.height as usize {
        return None;
    }
    if texels.is_empty() {
        return Some(Vec::new());
    }
    let src = encoders_sys::gather_blocks(texels, t.width, t.height);
    let mut out = vec![0u8; block_len(t.width, t.height)];
    let params = Bc7Params {
        level: Bc7Level::Ultrafast,
        perceptual: true,
        exact_opaque: true,
    };
    encoders_sys::bc7e_compress_blocks(&src, &mut out, params);
    // Opaque alpha stays 255 without a fixup: ultrafast sends opaque non-solid blocks through mode 6 with both p-bits 1
    // and solid ones through unrotated mode 5 (bc7e.ispc, ~5176 and ~5321).
    Some(out)
}

/// The RGBA8 thumbnail of `width` x `height` behind BC7 `blocks` (exactly [`block_len`] bytes), or `None`.
fn thumb_texels(blocks: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    use crate::dds::DdsPixelFormat;
    if width == 0 || height == 0 {
        return blocks.is_empty().then(Vec::new);
    }
    match crate::decode::decode_level(DdsPixelFormat::Bc7 { srgb: false }, width, height, blocks) {
        Ok(crate::decode::Decoded::Ldr(px)) => Some(px.into_flattened()),
        _ => None,
    }
}

/// The `len` thumbnail bytes behind `stored`: `stored` itself when it has that length (not deflated), else its
/// inflated bytes. `None` unless `stored` is one whole zlib stream, with its checksum and
/// nothing after it, that inflates to exactly `len` bytes. The caller bounds `len`; no more than that is reserved.
fn unpack_thumb(stored: &[u8], len: usize) -> Option<Vec<u8>> {
    if stored.len() == len {
        return Some(stored.to_vec());
    }
    // `decompress_vec` fills the reserved room only, so a longer stream does not end and is a miss.
    let mut out = Vec::with_capacity(len);
    let mut z = flate2::Decompress::new(true);
    let end = z
        .decompress_vec(stored, &mut out, flate2::FlushDecompress::Finish)
        .ok()?;
    let whole = end == flate2::Status::StreamEnd && z.total_in() == stored.len() as u64;
    (whole && out.len() == len).then_some(out)
}

impl AnalysisStore {
    pub fn new(dir: PathBuf) -> AnalysisStore {
        AnalysisStore {
            dir,
            version: ANALYSIS_VERSION,
        }
    }
    /// A store that behaves as another analysis version (tests).
    #[doc(hidden)]
    pub fn with_version(mut self, version: u32) -> AnalysisStore {
        self.version = version;
        self
    }

    fn id(&self, hints: AnalyseHints, what: &str) -> String {
        let AnalyseHints {
            bands,
            curl,
            normal_ag,
            steps,
            exr_straight,
        } = hints;
        // Spelled out: a hint that is off leaves the names of the entries already on disk as they are.
        let read = if normal_ag {
            "|ag"
        } else if exr_straight {
            "|stored"
        } else {
            ""
        };
        format!(
            "{}|AnalyseHints {{ bands: {bands}, curl: {curl}, steps: {steps:?} }}{read}|{what}",
            self.version
        )
    }
    fn file_id(&self, path: &Path, stamp: SourceStamp, hints: AnalyseHints) -> String {
        // Absolute, so a relative path never matches another folder's file after a cwd change (Note DZ9).
        let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let what = format!("file|{}|{}|{}", abs.display(), stamp.size, stamp.mtime_ns);
        self.id(hints, &what)
    }
    fn pack_id(&self, key: &str, hints: AnalyseHints) -> String {
        self.id(hints, &format!("pack|{key}"))
    }
    fn path_of(&self, id: &str) -> PathBuf {
        self.dir
            .join(format!("{}.{EXT}", hex::encode(Sha256::digest(id))))
    }

    /// The entry stored under `id`; a missing, unreadable, corrupt or mismatched file is `None`.
    fn get(&self, id: &str) -> Option<(Head, Option<Arc<Thumbnail>>)> {
        let path = self.path_of(id);
        let mut file = std::fs::File::open(&path).ok()?;
        let modified = file.metadata().and_then(|m| m.modified()).ok();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut bytes).ok()?;
        drop(file);
        let nl = bytes.iter().position(|&b| b == b'\n')?;
        let head: Head = serde_json::from_slice(&bytes[..nl]).ok()?;
        if head.id != id {
            return None;
        }
        let stored = &bytes[nl + 1..];
        let thumb = match head.thumb {
            // No thumbnail is larger than `THUMB_MAX` a side: a header that says so is damaged, and its size is not
            // reserved.
            Some((width, height)) if width.max(height) <= THUMB_MAX => {
                let blocks = unpack_thumb(stored, block_len(width, height))?;
                if thumb_crc(width, height, &blocks) != head.thumb_crc {
                    return None;
                }
                Some(Arc::new(Thumbnail {
                    width,
                    height,
                    rgba: thumb_texels(&blocks, width, height)?,
                }))
            }
            None if stored.is_empty() => None,
            _ => return None,
        };
        if modified.is_some_and(|m| m.elapsed().is_ok_and(|age| age > TOUCH_AFTER)) {
            // A failed touch (read-only entry, share lock) is still a hit.
            let _ = std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|f| f.set_modified(SystemTime::now()));
        }
        Some((head, thumb))
    }
    /// Store an entry; errors are ignored.
    fn put(&self, mut head: Head, thumb: Option<&Thumbnail>) {
        let blocks = match thumb {
            Some(t) => match thumb_blocks(t) {
                Some(b) => Some(b),
                None => return,
            },
            None => None,
        };
        if let (Some(t), Some(b)) = (thumb, &blocks) {
            head.thumb_crc = thumb_crc(t.width, t.height, b);
        }
        let Ok(mut bytes) = serde_json::to_vec(&head) else {
            return;
        };
        // serde_json writes a non-finite float as `null`, which does not read back: such an analysis is not stored.
        match serde_json::from_slice::<Head>(&bytes) {
            Ok(back) if back.analysis == head.analysis => {}
            _ => return,
        }
        bytes.push(b'\n');
        if let Some(blocks) = &blocks {
            bytes.extend_from_slice(&pack_thumb(blocks));
        }
        let _ = write_atomic(&self.path_of(&head.id), &bytes);
    }

    pub(crate) fn get_file(
        &self,
        path: &Path,
        stamp: SourceStamp,
        hints: AnalyseHints,
    ) -> Option<(Analysis, SourceInfo, Option<Arc<Thumbnail>>)> {
        let (mut h, t) = self.get(&self.file_id(path, stamp, hints))?;
        h.analysis.trial = h.trial;
        h.analysis.other_trial = h.other_trial;
        Some((h.analysis, h.info, t))
    }
    pub(crate) fn put_file(
        &self,
        path: &Path,
        stamp: SourceStamp,
        hints: AnalyseHints,
        analysis: &Analysis,
        info: SourceInfo,
        thumb: Option<&Thumbnail>,
    ) {
        let mut analysis = analysis.clone();
        let head = Head {
            id: self.file_id(path, stamp, hints),
            trial: analysis.trial.take(),
            other_trial: analysis.other_trial.take(),
            analysis,
            info,
            non_gray: Vec::new(),
            ignored_alpha: Vec::new(),
            thumb: thumb.map(|t| (t.width, t.height)),
            thumb_crc: 0,
        };
        self.put(head, thumb);
    }
    pub(crate) fn get_pack(&self, key: &str, hints: AnalyseHints) -> Option<PackEntry> {
        let (h, thumb) = self.get(&self.pack_id(key, hints))?;
        Some(PackEntry {
            analysis: h.analysis,
            info: h.info,
            non_gray: h.non_gray,
            ignored_alpha: h.ignored_alpha,
            thumb,
            hints,
        })
    }
    pub(crate) fn put_pack(&self, key: &str, hints: AnalyseHints, e: &PackEntry) {
        let head = Head {
            id: self.pack_id(key, hints),
            trial: None,
            other_trial: None,
            analysis: e.analysis.clone(),
            info: e.info,
            non_gray: e.non_gray.clone(),
            ignored_alpha: e.ignored_alpha.clone(),
            thumb: e.thumb.as_ref().map(|t| (t.width, t.height)),
            thumb_crc: 0,
        };
        self.put(head, e.thumb.as_deref());
    }

    /// Delete the oldest entries (by modification time) until the folder holds at most `max_bytes`, and any temp file
    /// a crashed write left behind more than a day ago.
    // An entry's time is when it was written or, once a day, last read (Note HR7).
    pub fn prune(&self, max_bytes: u64) {
        let Ok(dir) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut all: Vec<_> = dir
            .filter_map(|e| {
                let e = e.ok()?;
                let path = e.path();
                let m = e.metadata().ok()?;
                // FS-C23: regular files only; a link or a folder is never deleted or counted (`DirEntry::metadata`
                // does not follow a link).
                if !m.is_file() {
                    return None;
                }
                let name = e.file_name();
                let name = name.to_str()?;
                // Only Tessalith's own names (Note LY): another program's `.tmp` or `.ent` is not ours to delete.
                if name.starts_with(".sdc-") && name.ends_with(".tmp") {
                    let day = std::time::Duration::from_secs(24 * 3600);
                    if m.modified().ok()?.elapsed().is_ok_and(|age| age > day) {
                        let _ = std::fs::remove_file(&path);
                    }
                    return None;
                }
                let stem = name.strip_suffix(EXT)?.strip_suffix('.')?;
                let is_hex = stem.len() == 64
                    && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
                is_hex.then_some(())?;
                Some((m.modified().ok()?, m.len(), path))
            })
            .collect();
        let mut total: u64 = all.iter().map(|e| e.1).sum();
        all.sort();
        for (_, len, path) in all {
            if total <= max_bytes {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                total -= len;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyse::analyse;
    use crate::image::Rgba32F;

    fn sample() -> (Analysis, SourceInfo) {
        let info = SourceInfo {
            bit_depth: 8,
            channels: 4,
            has_alpha: true,
            is_float: false,
            stored_half: false,
            reread: false,
        };
        (
            analyse(&Rgba32F::new(2, 2, [0.5, 0.25, 1.0, 1.0]), &info),
            info,
        )
    }
    const STAMP: SourceStamp = SourceStamp {
        size: 7,
        mtime_ns: 9,
    };

    #[test]
    fn a_stored_entry_reads_back_and_another_version_misses() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let thumb = Thumbnail {
            width: 1,
            height: 2,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
        };
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        s.put_file(p, STAMP, h, &a, info, Some(&thumb));
        let (a2, i2, t2) = s.get_file(p, STAMP, h).unwrap();
        assert_eq!((a2, i2), (a.clone(), info));
        assert_close(&t2.unwrap(), &thumb);
        let other = AnalysisStore::new(dir.path().into()).with_version(ANALYSIS_VERSION + 1);
        assert!(other.get_file(p, STAMP, h).is_none());
    }

    #[test]
    fn an_entry_from_before_the_inf_alpha_fix_is_not_reused() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        AnalysisStore::new(dir.path().into())
            .with_version(6)
            .put_file(p, STAMP, h, &a, info, None);
        let now = AnalysisStore::new(dir.path().into());
        assert!(now.get_file(p, STAMP, h).is_none());
    }

    /// 64 x 64 texels of two ramps: bytes that repeat, as a real thumbnail's do.
    fn ramp_thumb() -> Thumbnail {
        Thumbnail {
            width: 64,
            height: 64,
            rgba: (0..64 * 64)
                .flat_map(|i| [(i % 64) as u8, (i / 64) as u8, 128, 255])
                .collect(),
        }
    }
    /// Display-only tolerance (Note NW16): well above what the AVX2 ultrafast path gives (measured max 19, mean 2.4 on
    /// `photo_tile`), because the ISPC path and CPU vendor on CI differ.
    const MAX_ERR: u8 = 48;
    const MEAN_ERR: f64 = 6.0;
    /// A noisy, photo-like tile: smooth shading with grain, so deflate gains little on its RGBA8.
    fn photo_tile(width: u32, height: u32, alpha: impl Fn(u32, u32) -> u8) -> Thumbnail {
        let mut x = 7u32;
        let mut rgba = Vec::new();
        for y in 0..height {
            for u in 0..width {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let grain = ((x >> 24) % 13) as f32 - 6.0;
                let (fu, fy) = (u as f32, y as f32);
                let r = 128.0 + 90.0 * (fu / 9.0).sin() * (fy / 13.0).cos() + grain;
                let g = 110.0 + 70.0 * ((fu + fy) / 21.0).sin() + grain;
                let b = 60.0 + 1.2 * fy + 0.6 * fu + grain;
                rgba.extend([r, g, b].map(|c| c.clamp(0.0, 255.0) as u8));
                rgba.push(alpha(u, y));
            }
        }
        Thumbnail {
            width,
            height,
            rgba,
        }
    }
    /// Largest and mean absolute per-channel error between two thumbnails of the same size.
    fn error(got: &Thumbnail, want: &Thumbnail) -> (u8, f64) {
        assert_eq!((got.width, got.height), (want.width, want.height));
        assert_eq!(got.rgba.len(), want.rgba.len());
        let d = got.rgba.iter().zip(&want.rgba).map(|(a, b)| a.abs_diff(*b));
        (
            d.clone().max().unwrap_or(0),
            d.map(f64::from).sum::<f64>() / got.rgba.len().max(1) as f64,
        )
    }
    fn assert_close(got: &Thumbnail, want: &Thumbnail) {
        let (max, mean) = error(got, want);
        assert!(
            max <= MAX_ERR && mean <= MEAN_ERR,
            "{}x{}: max {max}, mean {mean}",
            want.width,
            want.height
        );
    }
    /// The one entry file in `dir`, and where its thumbnail bytes start.
    fn only_entry(dir: &Path) -> (PathBuf, Vec<u8>, usize) {
        let path = std::fs::read_dir(dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let bytes = std::fs::read(&path).unwrap();
        let at = bytes.iter().position(|&b| b == b'\n').unwrap() + 1;
        (path, bytes, at)
    }
    fn zlib(data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast());
        z.write_all(data).unwrap();
        z.finish().unwrap()
    }

    /// Note NW16: a photo-like thumbnail is stored as BC7 blocks, deflated, which is smaller than its deflated RGBA8,
    /// and reads back at the same size within the display tolerance. Catches the old RGBA8 form (equal size).
    #[test]
    fn a_thumbnail_is_stored_as_bc7_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let thumb = photo_tile(128, 128, |_, _| 255);
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        s.put_file(p, STAMP, h, &a, info, Some(&thumb));
        let (_, bytes, at) = only_entry(dir.path());
        let (stored, rgba_deflated) = (bytes.len() - at, zlib(&thumb.rgba).len());
        assert!(
            stored < rgba_deflated && stored <= 128 * 128,
            "{stored} bytes stored; RGBA8 deflated is {rgba_deflated}"
        );
        let (_, _, t) = s.get_file(p, STAMP, h).unwrap();
        assert_close(&t.unwrap(), &thumb);
    }

    /// Sides that are not a multiple of 4, a single texel and a thin strip read back at their real size.
    #[test]
    fn odd_thumbnail_sizes_read_back_at_their_size() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        for (w, ht) in [(128, 77), (1, 1), (3, 128), (5, 2), (127, 1), (4, 4)] {
            let thumb = photo_tile(w, ht, |_, _| 255);
            s.put_file(p, STAMP, h, &a, info, Some(&thumb));
            let (_, _, t) = s.get_file(p, STAMP, h).unwrap();
            assert_close(&t.unwrap(), &thumb);
        }
    }

    /// A thumbnail with a zero side stores no bytes and reads back empty, as before BC7 (`gather_blocks` asserts on it).
    #[test]
    fn an_empty_thumbnail_reads_back_empty() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        for (width, height) in [(0, 5), (7, 0), (0, 0)] {
            let thumb = Thumbnail {
                width,
                height,
                rgba: Vec::new(),
            };
            s.put_file(p, STAMP, h, &a, info, Some(&thumb));
            let (_, bytes, at) = only_entry(dir.path());
            assert_eq!(bytes.len(), at);
            let (_, _, t) = s.get_file(p, STAMP, h).unwrap();
            assert_eq!(t.as_deref(), Some(&thumb));
        }
    }

    /// Straight alpha that varies across the tile survives within the tolerance. Catches a store that drops or
    /// premultiplies alpha.
    #[test]
    fn varying_alpha_survives_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let thumb = photo_tile(64, 64, |x, y| ((x * 4 + y) % 256) as u8);
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        s.put_file(p, STAMP, h, &a, info, Some(&thumb));
        let (_, _, t) = s.get_file(p, STAMP, h).unwrap();
        let t = t.unwrap();
        assert_close(&t, &thumb);
        let alphas: std::collections::HashSet<u8> = t.rgba.chunks(4).map(|px| px[3]).collect();
        assert!(alphas.len() > 32, "{} distinct alphas", alphas.len());
    }

    /// An opaque tile decodes alpha 255 at every texel, whatever mode the encoder picked (LR6 `force_opaque_rotated`).
    /// Run over several tiles so a rotated mode 4 or 5 winner would show.
    #[test]
    fn an_opaque_thumbnail_stays_opaque() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        for (w, ht) in [(128, 128), (64, 37), (9, 9)] {
            let mut thumb = photo_tile(w, ht, |_, _| 255);
            // Make one channel carry most of the signal, so the encoder is tempted to rotate it into alpha.
            for px in thumb.rgba.chunks_mut(4) {
                px[1] = px[0] / 2;
                px[2] = 255 - px[0];
            }
            s.put_file(p, STAMP, h, &a, info, Some(&thumb));
            let (_, _, t) = s.get_file(p, STAMP, h).unwrap();
            assert!(t.unwrap().rgba.chunks(4).all(|px| px[3] == 255), "{w}x{ht}");
        }
    }

    /// HV1: block bytes deflate cannot shrink are stored as they are, so the length alone says which form an entry
    /// holds.
    #[test]
    fn a_thumbnail_that_does_not_shrink_is_stored_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let thumb = Thumbnail {
            width: 1,
            height: 2,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
        };
        let blocks = thumb_blocks(&thumb).unwrap();
        assert_eq!(blocks.len(), 16, "one block");
        assert!(zlib(&blocks).len() >= blocks.len());
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        s.put_file(p, STAMP, h, &a, info, Some(&thumb));
        let (_, bytes, at) = only_entry(dir.path());
        assert_eq!(bytes.len() - at, 16);
        assert!(s.get_file(p, STAMP, h).is_some());
    }

    /// HV1: what `pack_thumb` returns is the input itself or strictly shorter, so no deflated thumbnail has the
    /// length of its texels, which is all a reader goes by. The inputs are noise followed by a growing run of zeros,
    /// so their deflated length passes their own length; at least one must land exactly on it.
    #[test]
    fn a_packed_thumbnail_never_has_the_length_of_its_texels() {
        let mut x = 1u32;
        let mut data: Vec<u8> = (0..64)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect();
        let mut ties = 0;
        for _ in 0..200 {
            data.push(0);
            let packed = pack_thumb(&data);
            assert!(
                *packed == *data || packed.len() < data.len(),
                "{} bytes packed to {}",
                data.len(),
                packed.len()
            );
            assert_eq!(unpack_thumb(&packed, data.len()).as_deref(), Some(&*data));
            ties += usize::from(zlib(&data).len() == data.len());
        }
        assert!(
            ties > 0,
            "no input deflates to its own length: this test pins nothing"
        );
    }

    /// A same-length change to raw block bytes (no zlib checksum there) and a stored width that keeps the block count
    /// are both misses: the header's checksum covers the size and the blocks.
    #[test]
    fn a_changed_payload_or_size_with_the_same_block_count_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let thumb = Thumbnail {
            width: 1,
            height: 2,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
        };
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        s.put_file(p, STAMP, h, &a, info, Some(&thumb));
        let (path, good, at) = only_entry(dir.path());
        assert_eq!(good.len() - at, 16, "one raw block");
        assert!(s.get_file(p, STAMP, h).is_some());

        let mut flipped = good.clone();
        flipped[at + 3] ^= 0x55;
        std::fs::write(&path, flipped).unwrap();
        assert!(s.get_file(p, STAMP, h).is_none(), "raw byte changed");

        let head = std::str::from_utf8(&good[..at]).unwrap();
        assert!(head.contains(r#""thumb":[1,2]"#), "{head}");
        let mut wider = head
            .replace(r#""thumb":[1,2]"#, r#""thumb":[3,2]"#)
            .into_bytes();
        wider.extend_from_slice(&good[at..]);
        std::fs::write(&path, wider).unwrap();
        assert!(s.get_file(p, STAMP, h).is_none(), "width 1 -> 3");
    }

    /// A block payload that is cut, changed, or longer or shorter than its header's size needs is a miss, never a
    /// wrong picture. A raw (not deflated) payload of the wrong length is one too.
    #[test]
    fn a_damaged_compressed_thumbnail_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let thumb = ramp_thumb();
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        s.put_file(p, STAMP, h, &a, info, Some(&thumb));
        let (path, good, at) = only_entry(dir.path());
        assert!(s.get_file(p, STAMP, h).is_some());
        let blocks = thumb_blocks(&thumb).unwrap();
        assert!(good.len() - at < blocks.len(), "the ramp's blocks deflate");

        let mut cut = good.clone();
        cut.truncate(good.len() - 5);
        let mut changed = good.clone();
        let mid = at + (good.len() - at) / 2;
        changed[mid] ^= 0x55;
        let mut longer = good[..at].to_vec();
        longer.extend(zlib(&[blocks.clone(), blocks.clone()].concat()));
        let mut shorter = good[..at].to_vec();
        shorter.extend(zlib(&blocks[..blocks.len() / 2]));
        // The last four bytes are the stream's checksum: every texel comes out without them.
        let mut no_checksum = good.clone();
        no_checksum.truncate(good.len() - 4);
        let mut bad_checksum = good.clone();
        *bad_checksum.last_mut().unwrap() ^= 1;
        let mut trailing = good.clone();
        trailing.push(0);
        let mut raw_short = good[..at].to_vec();
        raw_short.extend(&blocks[..blocks.len() - 16]);
        let mut raw_long = good[..at].to_vec();
        raw_long.extend(&blocks);
        raw_long.extend([0; 16]);
        for (name, bytes) in [
            ("raw short", raw_short),
            ("raw long", raw_long),
            ("cut", cut),
            ("changed", changed),
            ("longer", longer),
            ("shorter", shorter),
            ("no checksum", no_checksum),
            ("bad checksum", bad_checksum),
            ("trailing", trailing),
        ] {
            std::fs::write(&path, bytes).unwrap();
            assert!(s.get_file(p, STAMP, h).is_none(), "{name}");
        }
    }

    #[test]
    fn a_non_finite_analysis_is_not_stored() {
        let dir = tempfile::tempdir().unwrap();
        let (mut a, info) = sample();
        a.corner_err = f32::INFINITY;
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        s.put_file(p, STAMP, h, &a, info, None);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        assert!(s.get_file(p, STAMP, h).is_none());
    }

    #[test]
    fn prune_keeps_the_newest_entries() {
        let dir = tempfile::tempdir().unwrap();
        let t0 = std::time::SystemTime::now();
        let named = |c: &str| format!("{}.{EXT}", c.repeat(64));
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            let f = std::fs::File::create(dir.path().join(named(name))).unwrap();
            f.set_len(100).unwrap();
            f.set_modified(t0 + std::time::Duration::from_secs(i as u64))
                .unwrap();
        }
        AnalysisStore::new(dir.path().into()).prune(250);
        assert!(!dir.path().join(named("a")).exists());
        assert!(dir.path().join(named("b")).exists() && dir.path().join(named("c")).exists());
    }

    fn age(path: &Path, by: Duration) {
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_modified(SystemTime::now() - by).unwrap();
    }
    const DAY: Duration = Duration::from_secs(24 * 3600);

    /// Note HR7: a hit on an entry older than a day makes it the newest, so the prune takes the unused one.
    #[test]
    fn a_hit_on_an_old_entry_survives_the_prune() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let h = AnalyseHints::default();
        let s = AnalysisStore::new(dir.path().into());
        let (used, unused) = (Path::new("used.png"), Path::new("unused.png"));
        s.put_file(used, STAMP, h, &a, info, None);
        s.put_file(unused, STAMP, h, &a, info, None);
        let (pu, pn) = (
            s.path_of(&s.file_id(used, STAMP, h)),
            s.path_of(&s.file_id(unused, STAMP, h)),
        );
        age(&pu, 3 * DAY);
        age(&pn, 2 * DAY);
        assert!(s.get_file(used, STAMP, h).is_some());
        // The budget is the used entry's size: the test relies on it fitting alone and not fitting with the other.
        s.prune(std::fs::metadata(&pu).unwrap().len());
        assert!(pu.exists() && !pn.exists());
    }

    /// Note HR7: a hit within the day writes nothing (guard: pins the day threshold).
    #[test]
    fn a_recent_hit_leaves_the_time_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let h = AnalyseHints::default();
        let s = AnalysisStore::new(dir.path().into());
        let p = Path::new("a.png");
        s.put_file(p, STAMP, h, &a, info, None);
        let path = s.path_of(&s.file_id(p, STAMP, h));
        age(&path, DAY / 24);
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert!(s.get_file(p, STAMP, h).is_some());
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before
        );
    }

    /// Note HR7: an entry that cannot be written is still a hit (guard: pins existing behaviour).
    #[test]
    fn a_read_only_old_entry_is_still_a_hit() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let h = AnalyseHints::default();
        let s = AnalysisStore::new(dir.path().into());
        let p = Path::new("a.png");
        s.put_file(p, STAMP, h, &a, info, None);
        let path = s.path_of(&s.file_id(p, STAMP, h));
        age(&path, 3 * DAY);
        let set_ro = |ro: bool| {
            let mut perm = std::fs::metadata(&path).unwrap().permissions();
            perm.set_readonly(ro);
            std::fs::set_permissions(&path, perm).unwrap();
        };
        set_ro(true);
        let hit = s.get_file(p, STAMP, h).is_some();
        set_ro(false);
        assert!(hit);
    }

    #[test]
    fn prune_removes_old_stray_temp_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let day = std::time::Duration::from_secs(24 * 3600);
        for (name, age) in [(".sdc-1-2-3.tmp", 2 * day), (".sdc-1-2-4.tmp", day / 24)] {
            let f = std::fs::File::create(dir.path().join(name)).unwrap();
            f.set_modified(std::time::SystemTime::now() - age).unwrap();
        }
        AnalysisStore::new(dir.path().into()).prune(u64::MAX);
        assert!(!dir.path().join(".sdc-1-2-3.tmp").exists());
        assert!(dir.path().join(".sdc-1-2-4.tmp").exists());
    }

    /// Note LY: the prune deletes only Tessalith's own names (`.sdc-*.tmp`, `<64 hex>.ent`); another program's files in
    /// the folder stay, whatever their extension.
    #[test]
    fn prune_leaves_foreign_tmp_and_ent_files() {
        let dir = tempfile::tempdir().unwrap();
        let day = std::time::Duration::from_secs(24 * 3600);
        let hex64 = format!("{}.{EXT}", "ab12".repeat(16));
        for name in ["notes.tmp", ".sdc-1-1-1.tmp"] {
            let f = std::fs::File::create(dir.path().join(name)).unwrap();
            f.set_modified(std::time::SystemTime::now() - 2 * day)
                .unwrap();
        }
        // A 64-character stem that is not hex, and one in uppercase hex, are not ours either.
        let non_hex = format!("{}.{EXT}", "xy12".repeat(16));
        let upper = format!("{}.{EXT}", "CD56".repeat(16));
        for name in ["mine.ent", hex64.as_str(), non_hex.as_str(), upper.as_str()] {
            let f = std::fs::File::create(dir.path().join(name)).unwrap();
            f.set_len(100).unwrap();
        }
        AnalysisStore::new(dir.path().into()).prune(0);
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let mut want = vec![
            "mine.ent".to_string(),
            "notes.tmp".to_string(),
            non_hex,
            upper,
        ];
        want.sort();
        assert_eq!(left, want);
    }

    /// FS-C23: the prune considers regular files only. An old link named like a stray temp file is not unlinked, and a
    /// folder named like an entry is neither removed nor counted toward the quota.
    #[test]
    fn prune_touches_regular_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let hex_dir = dir.path().join(format!("{}.{EXT}", "cd34".repeat(16)));
        std::fs::create_dir(&hex_dir).unwrap();
        #[cfg(windows)]
        let link = {
            use std::os::windows::fs::OpenOptionsExt as _;
            let target = dir.path().join("target.bin");
            std::fs::write(&target, b"x").unwrap();
            let link = dir.path().join(".sdc-x.tmp");
            if let Err(e) = std::os::windows::fs::symlink_file(&target, &link) {
                assert!(
                    e.raw_os_error() == Some(1314),
                    "cannot create symbolic link: {e}"
                );
                eprintln!("skipped: missing privilege to create a symbolic link ({e})");
                return;
            }
            // Age the link itself, not its target.
            let handle = std::fs::OpenOptions::new()
                .access_mode(0x100) // FILE_WRITE_ATTRIBUTES
                .custom_flags(0x0020_0000) // FILE_FLAG_OPEN_REPARSE_POINT
                .open(&link)
                .unwrap();
            handle
                .set_modified(
                    std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 3600),
                )
                .unwrap();
            drop(handle);
            let age = std::fs::symlink_metadata(&link)
                .unwrap()
                .modified()
                .unwrap();
            assert!(
                age.elapsed().unwrap().as_secs() > 24 * 3600,
                "the link itself is old"
            );
            link
        };
        #[cfg(not(windows))]
        let link = {
            eprintln!("skipped: the old-link half is Windows-only (aging a link needs utimensat)");
            dir.path().join(".sdc-x.tmp")
        };
        AnalysisStore::new(dir.path().into()).prune(0);
        assert!(hex_dir.is_dir(), "a folder named like an entry stays");
        #[cfg(windows)]
        assert!(
            std::fs::symlink_metadata(&link).is_ok(),
            "an old link named like a temp file is not unlinked"
        );
        #[cfg(not(windows))]
        let _ = link;
    }

    #[test]
    fn an_overflowing_thumbnail_size_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        let head = Head {
            id: s.file_id(p, STAMP, h),
            trial: None,
            other_trial: None,
            analysis: a,
            info,
            non_gray: Vec::new(),
            ignored_alpha: Vec::new(),
            thumb: Some((u32::MAX, u32::MAX)),
            thumb_crc: 0,
        };
        s.put(head, None);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(s.get_file(p, STAMP, h).is_none());
    }

    /// A thumbnail of the largest size reads; a header that names a larger one is a miss, whatever follows it, so a
    /// damaged header never sizes the buffer its thumbnail is inflated into.
    #[test]
    fn a_thumbnail_larger_than_any_made_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let (a, info) = sample();
        let (p, h) = (Path::new("a.png"), AnalyseHints::default());
        let s = AnalysisStore::new(dir.path().into());
        for (width, hit) in [(THUMB_MAX, true), (THUMB_MAX + 1, false)] {
            let thumb = Thumbnail {
                width,
                height: 1,
                rgba: vec![7; width as usize * 4],
            };
            s.put_file(p, STAMP, h, &a, info, Some(&thumb));
            assert_eq!(s.get_file(p, STAMP, h).is_some(), hit, "{width} wide");
        }
    }

    /// Note NC3, P4: a BC6H DDS input's facts say `stored_half`, and a fresh store instance reads it back, so a cached
    /// entry keeps the input read as stored values. Catches the field left out of the entry (it would read as false).
    #[test]
    fn stored_half_survives_the_store() {
        use crate::config::{Format, HeaderForm};
        use crate::dds::{dds_bytes, resolve_header, DdsDesc};
        let dir = tempfile::tempdir().unwrap();
        let d = DdsDesc {
            width: 4,
            height: 4,
            format: Format::Bc6hUf16,
            srgb: false,
            header: resolve_header(Format::Bc6hUf16, false, HeaderForm::Auto),
        };
        let src = dir.path().join("glow.dds");
        write_atomic(&src, &dds_bytes(&d, &[vec![0; 16]]).unwrap()).unwrap();
        let (img, info, _) = crate::load::load_image_meta(&src).unwrap();
        assert!(info.stored_half, "{info:?}");
        let store = dir.path().join("store");
        let h = AnalyseHints::default();
        AnalysisStore::new(store.clone()).put_file(
            &src,
            STAMP,
            h,
            &analyse(&img, &info),
            info,
            None,
        );
        let (_, back, _) = AnalysisStore::new(store).get_file(&src, STAMP, h).unwrap();
        assert_eq!(back, info);
    }

    #[test]
    fn a_relative_path_keys_as_its_absolute_one() {
        let s = AnalysisStore::new(PathBuf::new());
        let h = AnalyseHints::default();
        let abs = std::path::absolute("x/a.png").unwrap();
        assert_eq!(
            s.file_id(Path::new("x/a.png"), STAMP, h),
            s.file_id(&abs, STAMP, h)
        );
    }
}
