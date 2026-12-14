//! DDS container (spec §5.7): the writer the engine uses, and the reader Validate uses to re-parse what was written.
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

// The two enums below are what `config.rs` used to build with its `cfg_enum!` macro. Their serialised form and JSON
// schema are pinned by `schema/` and the `schemas` test: keep the derives, the `rename_all`, the `bc6h_uf16`
// rename and the variant order, and use `//` (never `///`) on them, because a doc comment on a variant turns the
// schema into `oneOf`.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Bc1,
    Bc3,
    Bc4,
    Bc5,
    #[serde(rename = "bc6h_uf16")]
    Bc6hUf16,
    Bc7,
    Rgba8,
    Rgb8,
    R8,
    Rg8,
    Rgba16f,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum HeaderForm {
    Auto,
    Dx10,
    Legacy,
}

impl Format {
    /// The name serde writes for this variant (Note LH4).
    pub fn id(self) -> &'static str {
        match self {
            Format::Bc1 => "bc1",
            Format::Bc3 => "bc3",
            Format::Bc4 => "bc4",
            Format::Bc5 => "bc5",
            Format::Bc6hUf16 => "bc6h_uf16",
            Format::Bc7 => "bc7",
            Format::Rgba8 => "rgba8",
            Format::Rgb8 => "rgb8",
            Format::R8 => "r8",
            Format::Rg8 => "rg8",
            Format::Rgba16f => "rgba16f",
        }
    }
    /// The DDS pixel format this format and tag are written as (DECISIONS S4: `rgba8` is B8G8R8A8; Note FM38: `rgb8` is
    /// the legacy 24-bit B8G8R8).
    pub fn pixel_format(self, srgb: bool) -> DdsPixelFormat {
        use DdsPixelFormat as P;
        match self {
            Format::Bc1 => P::Bc1 { srgb },
            Format::Bc3 => P::Bc3 { srgb },
            Format::Bc4 => P::Bc4,
            Format::Bc5 => P::Bc5,
            Format::Bc6hUf16 => P::Bc6hUf16,
            Format::Bc7 => P::Bc7 { srgb },
            Format::Rgba8 => P::Bgra8 { srgb },
            Format::Rgb8 => P::Rgb8,
            Format::R8 => P::R8,
            Format::Rg8 => P::Rg8,
            Format::Rgba16f => P::Rgba16f,
        }
    }
    /// Bytes per 4x4 block, or `None` for an uncompressed format.
    #[inline]
    pub fn block_bytes(self) -> Option<usize> {
        self.pixel_format(false).block_bytes()
    }
    /// Bytes per texel of an uncompressed format (0 for a block format).
    #[inline]
    pub fn bytes_per_pixel(self) -> usize {
        self.pixel_format(false).bytes_per_pixel()
    }
    #[inline]
    pub fn is_block(self) -> bool {
        self.block_bytes().is_some()
    }
    /// Float formats: no `_SRGB`/UNORM tag (`n/a`), the `Hdr` domain, `cs` only (DECISIONS S4).
    pub fn is_hdr(self) -> bool {
        matches!(self, Format::Bc6hUf16 | Format::Rgba16f)
    }
    pub fn has_alpha(self) -> bool {
        matches!(
            self,
            Format::Bc1 | Format::Bc3 | Format::Bc7 | Format::Rgba8 | Format::Rgba16f
        )
    }
}

/// `p` as an absolute path (the current directory for an empty or relative one); `p` itself when that fails.
pub fn absolute_or_same(p: &Path) -> PathBuf {
    let p = if p.as_os_str().is_empty() {
        Path::new(".")
    } else {
        p
    };
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

pub const DDSD_CAPS: u32 = 0x1;
pub const DDSD_HEIGHT: u32 = 0x2;
pub const DDSD_WIDTH: u32 = 0x4;
/// The pitch field holds the row pitch of an uncompressed format.
pub const DDSD_PITCH: u32 = 0x8;
pub const DDSD_PIXELFORMAT: u32 = 0x1000;
pub const DDSD_MIPMAPCOUNT: u32 = 0x2_0000;
pub const DDSD_LINEARSIZE: u32 = 0x8_0000;
/// `dwDepth` is valid: a volume texture when it is above 1.
pub const DDSD_DEPTH: u32 = 0x80_0000;
pub const DDPF_FOURCC: u32 = 0x4;
/// Non-standard flag some tools set for normal maps. Defined so tests and the reader can assert it is absent;
/// the writer never sets it (spec §5.7).
pub const DDPF_NORMAL: u32 = 0x8000_0000;
pub const DDSCAPS_COMPLEX: u32 = 0x8;
pub const DDSCAPS_TEXTURE: u32 = 0x1000;
pub const DDSCAPS_MIPMAP: u32 = 0x40_0000;
/// caps2 of a complete cubemap: DDSCAPS2_CUBEMAP plus all six face bits.
pub const DDSCAPS2_CUBE_ALLFACES: u32 = 0xFE00;

/// `D3D10_RESOURCE_DIMENSION_TEXTURE2D`.
const DIMENSION_TEXTURE2D: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ResolvedHeader {
    Dx10,
    Legacy,
}

/// Legacy FourCC for `format`. `ATI1`/`ATI2` are never written; BC4/BC5 use `BC4U`/`BC5U`.
pub fn legacy_fourcc(format: Format) -> Option<[u8; 4]> {
    match format {
        Format::Bc1 => Some(*b"DXT1"),
        Format::Bc3 => Some(*b"DXT5"),
        Format::Bc4 => Some(*b"BC4U"),
        Format::Bc5 => Some(*b"BC5U"),
        Format::Bc6hUf16
        | Format::Bc7
        | Format::Rgba8
        | Format::Rgb8
        | Format::R8
        | Format::Rg8
        | Format::Rgba16f => None,
    }
}

/// Legacy uncompressed pixel format: RGB bit masks are valid.
pub const DDPF_RGB: u32 = 0x40;
/// Legacy uncompressed pixel format: the alpha mask is valid.
pub const DDPF_ALPHAPIXELS: u32 = 0x1;

/// The legacy pixel-format block `(flags, bit count, [R, G, B, A] masks)` of an uncompressed format: `rgba8` UNORM is
/// B8G8R8A8 (DECISIONS S4), `rgb8` is B8G8R8 (Note FM38).
pub fn legacy_masks(format: Format) -> Option<(u32, u32, [u32; 4])> {
    match format {
        Format::Rgba8 => Some((
            DDPF_RGB | DDPF_ALPHAPIXELS,
            32,
            [0xff_0000, 0xff00, 0xff, 0xff00_0000],
        )),
        Format::Rgb8 => Some((DDPF_RGB, 24, [0xff_0000, 0xff00, 0xff, 0])),
        _ => None,
    }
}

/// Header form for a request. `Auto` picks legacy for BC1/BC3/RGBA8 UNORM, and RGB8 is always legacy.
///
/// An explicit `legacy` on a format with no legacy form (BC6H, BC7, any `_SRGB`) maps to DX10 here as a defensive
/// fallback only; Resolve rejects such requests as a user error (`CFG-INVALID`) before this is reached. `rgb8` is
/// the reverse: DXGI has no 24-bit format, so it is always legacy (Note FM38; Resolve rejects an explicit `dx10`).
pub fn resolve_header(format: Format, srgb: bool, h: HeaderForm) -> ResolvedHeader {
    let legacy_ok = !srgb && (legacy_fourcc(format).is_some() || legacy_masks(format).is_some());
    match h {
        _ if format == Format::Rgb8 => ResolvedHeader::Legacy,
        HeaderForm::Auto
            if !srgb && matches!(format, Format::Bc1 | Format::Bc3 | Format::Rgba8) =>
        {
            ResolvedHeader::Legacy
        }
        HeaderForm::Legacy if legacy_ok => ResolvedHeader::Legacy,
        _ => ResolvedHeader::Dx10,
    }
}

pub fn dxgi_format(format: Format, srgb: bool) -> u32 {
    match (format, srgb) {
        (Format::Bc1, false) => 71,
        (Format::Bc1, true) => 72,
        (Format::Bc3, false) => 77,
        (Format::Bc3, true) => 78,
        (Format::Bc4, _) => 80,
        (Format::Bc5, _) => 83,
        (Format::Bc6hUf16, _) => 95,
        (Format::Bc7, false) => 98,
        (Format::Bc7, true) => 99,
        (Format::Rgba8, false) => 87,
        (Format::Rgba8, true) => 91,
        // DXGI has no 24-bit format; `header_bytes` refuses a DX10 header for it, so this is never written.
        (Format::Rgb8, _) => 0,
        (Format::R8, _) => 61,
        (Format::Rg8, _) => 49,
        (Format::Rgba16f, _) => 10,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DdsDesc {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    pub srgb: bool,
    pub header: ResolvedHeader,
}

/// Bytes in one mip level: whole blocks for a block format, `w * h * bytes_per_pixel` otherwise, or `None` if
/// that overflows `usize`. A dimension of 1..=3 is already one block, so no explicit clamp is needed; a zero
/// dimension gives 0 (and is rejected by `dds_bytes`).
#[inline]
pub fn checked_level_size(format: Format, w: u32, h: u32) -> Option<usize> {
    format.pixel_format(false).checked_level_size(w, h)
}

/// `checked_level_size`, saturating to `usize::MAX` on overflow so it never panics and never equals a real
/// buffer length.
#[inline]
pub fn level_size(format: Format, w: u32, h: u32) -> usize {
    checked_level_size(format, w, h).unwrap_or(usize::MAX)
}

/// Levels in a full mip chain down to 1x1 for `w` x `h` (both non-zero): `floor(log2(max(w, h))) + 1`.
#[inline]
pub fn full_chain_len(w: u32, h: u32) -> usize {
    (u32::BITS - w.max(h).leading_zeros()) as usize
}

/// Why `dds_bytes` refused to serialise a texture. Every variant is an engine invariant violation (the encode
/// stage produced the wrong thing), not a user error.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DdsError {
    #[error("DDS has a zero dimension ({width}x{height})")]
    ZeroDimension { width: u32, height: u32 },
    #[error("DDS has no mip levels")]
    NoLevels,
    #[error("{levels} mip levels exceed the full chain of {max} for {width}x{height}")]
    TooManyLevels {
        levels: usize,
        max: usize,
        width: u32,
        height: u32,
    },
    #[error("mip level {level} is {actual} bytes, expected {expected}")]
    LevelSize {
        level: usize,
        expected: usize,
        actual: usize,
    },
    #[error("no legacy FourCC for {format:?} (srgb={srgb}); use dx10")]
    NoLegacyForm { format: Format, srgb: bool },
    #[error("no DX10 form for {format:?}; use a legacy header")]
    NoDx10Form { format: Format },
    /// A cube file that is not six square, equal-length chains.
    #[error("cubemap shape: {0}")]
    CubeShape(String),
    #[error("level 0 size {0} does not fit the 32-bit linear size field")]
    LinearSizeOverflow(usize),
    #[error("mip level {level} of {width}x{height} overflows the size arithmetic")]
    SizeOverflow {
        level: usize,
        width: u32,
        height: u32,
    },
    /// Reader: the input does not start with the `DDS ` magic.
    #[error("not a DDS file")]
    NotDds,
    /// Reader: the header, or the pixel data it promises, runs past the end of the input.
    #[error("truncated DDS file")]
    Truncated,
    /// Reader and `decode`: a file the engine does not handle, or an invalid header field.
    #[error("unsupported DDS: {0}")]
    Unsupported(String),
}

/// Serialise a DDS file: magic, 124-byte header, optional DX10 block, then `levels` (mip 0 first) back to back.
///
/// Validates what the header promises: non-zero dimensions, at least one level and no more than the full chain,
/// every level exactly `level_size` for its dimensions, and a legacy header only where one exists (not for
/// BC6H, BC7 or any `_SRGB` tag, which would otherwise lose the tag).
pub fn dds_bytes(desc: &DdsDesc, levels: &[Vec<u8>]) -> Result<Vec<u8>, DdsError> {
    check_chain(desc, levels)?;
    let mut out = header_bytes(desc, levels.len() as u32)?;
    out.reserve(levels.iter().map(Vec::len).sum::<usize>());
    for l in levels {
        out.extend_from_slice(l);
    }
    Ok(out)
}

/// Serialise a single cubemap: levels is face-major (+X, -X, +Y, -Y, +Z, -Z, each face's whole chain), so
/// 6 x n entries. Square faces, equal chains, and every level checked as dds_bytes checks it.
pub fn dds_bytes_cube(desc: &DdsDesc, levels: &[Vec<u8>]) -> Result<Vec<u8>, DdsError> {
    if desc.width != desc.height {
        return Err(DdsError::CubeShape(format!(
            "faces are {}x{}, not square",
            desc.width, desc.height
        )));
    }
    if levels.is_empty() || !levels.len().is_multiple_of(6) {
        return Err(DdsError::CubeShape(format!(
            "{} levels is not six equal chains",
            levels.len()
        )));
    }
    let n = levels.len() / 6;
    for face in levels.chunks(n) {
        check_chain(desc, face)?;
    }
    let mut out = header_bytes_with(desc, n as u32, true)?;
    out.reserve(levels.iter().map(Vec::len).sum::<usize>());
    for l in levels {
        out.extend_from_slice(l);
    }
    Ok(out)
}

/// The shared checks of dds_bytes and dds_bytes_cube for one chain.
fn check_chain(desc: &DdsDesc, levels: &[Vec<u8>]) -> Result<(), DdsError> {
    let (w, h) = (desc.width, desc.height);
    if w == 0 || h == 0 {
        return Err(DdsError::ZeroDimension {
            width: w,
            height: h,
        });
    }
    if levels.is_empty() {
        return Err(DdsError::NoLevels);
    }
    let max = full_chain_len(w, h);
    if levels.len() > max {
        return Err(DdsError::TooManyLevels {
            levels: levels.len(),
            max,
            width: w,
            height: h,
        });
    }
    for (i, l) in levels.iter().enumerate() {
        // The clamp matters here: `w >> i` reaches 0 on the short axis of a non-square chain.
        let expected = checked_level_size(desc.format, (w >> i).max(1), (h >> i).max(1)).ok_or(
            DdsError::SizeOverflow {
                level: i,
                width: w,
                height: h,
            },
        )?;
        if l.len() != expected {
            return Err(DdsError::LevelSize {
                level: i,
                expected,
                actual: l.len(),
            });
        }
    }
    Ok(())
}

/// The magic, the 124-byte header and (for DX10) the 20-byte DX10 block of a `desc` file with `mips` levels. A block
/// format carries `DDSD_LINEARSIZE` and the mip-0 size, an uncompressed one `DDSD_PITCH` and the row pitch.
pub fn header_bytes(desc: &DdsDesc, mips: u32) -> Result<Vec<u8>, DdsError> {
    header_bytes_with(desc, mips, false)
}

/// header_bytes, or with cube the header of a single cubemap: COMPLEX always set, caps2 0xFE00, DX10 misc 4.
/// Refuses non-square dimensions for a cube.
pub fn header_bytes_with(desc: &DdsDesc, mips: u32, cube: bool) -> Result<Vec<u8>, DdsError> {
    let (w, h) = (desc.width, desc.height);
    if cube && w != h {
        return Err(DdsError::CubeShape(format!(
            "faces are {w}x{h}, not square"
        )));
    }
    if w == 0 || h == 0 {
        return Err(DdsError::ZeroDimension {
            width: w,
            height: h,
        });
    }
    let block = desc.format.is_block();
    let size = if block {
        checked_level_size(desc.format, w, h)
    } else {
        checked_level_size(desc.format, w, 1)
    }
    .ok_or(DdsError::SizeOverflow {
        level: 0,
        width: w,
        height: h,
    })?;
    let size = u32::try_from(size).map_err(|_| DdsError::LinearSizeOverflow(size))?;
    let mut hd = [0u32; 31];
    hd[0] = 124;
    hd[1] = DDSD_CAPS
        | DDSD_HEIGHT
        | DDSD_WIDTH
        | DDSD_PIXELFORMAT
        | if block { DDSD_LINEARSIZE } else { DDSD_PITCH }
        | if mips > 1 { DDSD_MIPMAPCOUNT } else { 0 };
    hd[2] = h;
    hd[3] = w;
    hd[4] = size;
    hd[5] = 1; // depth: texconv writes 1 for 2D textures; not a reserved field
    hd[6] = mips;
    hd[18] = 32;
    match desc.header {
        ResolvedHeader::Legacy => {
            let no_form = DdsError::NoLegacyForm {
                format: desc.format,
                srgb: desc.srgb,
            };
            if desc.srgb {
                return Err(no_form);
            }
            if let Some(cc) = legacy_fourcc(desc.format) {
                hd[19] = DDPF_FOURCC;
                hd[20] = u32::from_le_bytes(cc);
            } else if let Some((flags, bits, m)) = legacy_masks(desc.format) {
                hd[19] = flags;
                hd[21] = bits;
                hd[22..26].copy_from_slice(&m);
            } else {
                return Err(no_form);
            }
        }
        ResolvedHeader::Dx10 => {
            if desc.format == Format::Rgb8 {
                return Err(DdsError::NoDx10Form {
                    format: desc.format,
                });
            }
            hd[19] = DDPF_FOURCC;
            hd[20] = u32::from_le_bytes(*b"DX10");
        }
    }
    hd[26] = DDSCAPS_TEXTURE
        | if mips > 1 {
            DDSCAPS_COMPLEX | DDSCAPS_MIPMAP
        } else if cube {
            DDSCAPS_COMPLEX
        } else {
            0
        };
    if cube {
        hd[27] = DDSCAPS2_CUBE_ALLFACES;
    }
    let mut out = Vec::with_capacity(148);
    out.extend_from_slice(b"DDS ");
    for v in hd {
        out.extend_from_slice(&v.to_le_bytes());
    }
    if desc.header == ResolvedHeader::Dx10 {
        for v in [
            dxgi_format(desc.format, desc.srgb),
            DIMENSION_TEXTURE2D,
            if cube { DX10_MISC_CUBEMAP } else { 0 },
            1,
            0,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    Ok(out)
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Removes the temp file while armed (disarmed after a successful rename, or when another file holds its name).
struct TempGuard {
    path: PathBuf,
    armed: bool,
}
impl Drop for TempGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// DECISIONS S6: whether writing `out` would overwrite `src` (canonical, else lexical; case-insensitive).
pub fn same_file(src: &Path, out: &Path) -> bool {
    let canon = |p: &Path| {
        std::fs::canonicalize(p).ok().or_else(|| {
            let dir = std::fs::canonicalize(p.parent()?).ok()?;
            Some(dir.join(p.file_name()?))
        })
    };
    let lexical = |p: &Path| absolute_or_same(p).to_string_lossy().to_lowercase();
    match (canon(src), canon(out)) {
        (Some(a), Some(b)) => {
            a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        }
        _ => lexical(src) == lexical(out),
    }
}

/// Write `bytes` to `path` via a temp file in the same directory, then rename over any existing file.
///
/// The temp is named `.sdc-<pid>-<thread>-<counter>.tmp` and created with `create_new`, so concurrent writers in
/// one directory never share a temp; a name left by a crashed run with a recycled pid is skipped. The temp is
/// removed on any error. A temp left behind by a crash (process killed between create and rename) is not
/// cleaned up: discovery ignores it (not `.dds`) and a sweep is deferred.
///
/// Failures surface as `io::Error`: for example the rename fails with access denied when the target is read-only
/// or open elsewhere without delete sharing, and when it is a directory.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (mut temp, file) = write_temp(path, bytes)?;
    drop(file);
    // On Windows std::fs::rename replaces an existing target (MoveFileExW with MOVEFILE_REPLACE_EXISTING).
    std::fs::rename(&temp.path, path)?;
    temp.armed = false;
    Ok(())
}

/// [`write_atomic`], returning a read handle on the file it published. The handle is opened on the temp file before
/// the rename and denies writes on Windows, so metadata read through it is the published file's own: neither a file
/// put at `path` after the rename nor a write to the published file before the handle is dropped can change it.
///
/// That handle reopens the temp file by name once the writing handle has closed, so it must be the file written:
/// `id` gives an open file's identity (texcore has no file-id call of its own). The written file's id is taken while
/// its writing handle is open, and a no-access handle keeps that file, and so its id, in use until the rename. A
/// reopened handle with another id, or whose id cannot be read, publishes nothing and leaves the file at the temp
/// name alone (it may be another program's). `None` when the read handle could not be opened and the temp name still
/// holds the file written; the write itself still happened. `before_reopen` runs between the close and the reopen.
pub fn write_atomic_held<I: PartialEq>(
    path: &Path,
    bytes: &[u8],
    id: impl Fn(&std::fs::File) -> std::io::Result<I>,
    before_reopen: impl FnOnce(),
) -> std::io::Result<Option<std::fs::File>> {
    let (mut temp, file) = write_temp(path, bytes)?;
    let written = id(&file)?;
    let _pin = open_pin(&temp.path)?;
    drop(file);
    before_reopen();
    let is_written = |f: &std::fs::File| id(f).is_ok_and(|now| now == written);
    let held = match open_held(&temp.path) {
        Ok(held) if is_written(&held) => Some(held),
        Err(_) if open_pin(&temp.path).is_ok_and(|pin| is_written(&pin)) => None,
        _ => {
            temp.armed = false;
            return Err(std::io::Error::other(format!(
                "{}: its temporary file was moved or replaced by another program; nothing was written",
                path.display()
            )));
        }
    };
    // shortcut: FS-T1 R6 - a temp file swapped between the check above and this rename is published, as the rename
    // takes a path; upgrade to a rename through the checked handle (FileRenameInfo) if that is ever seen.
    std::fs::rename(&temp.path, path)?;
    temp.armed = false;
    Ok(held)
}

/// `path` with no data access, sharing everything, so it blocks no reader, writer, rename or delete (Windows).
#[cfg(windows)]
fn open_pin(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE: texcore has no `windows-sys`.
    std::fs::File::options()
        .access_mode(0)
        .share_mode(0x1 | 0x2 | 0x4)
        .open(path)
}

#[cfg(not(windows))]
fn open_pin(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

/// `path` for reading, sharing reads and the rename but no writes (Windows).
#[cfg(windows)]
fn open_held(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_SHARE_READ | FILE_SHARE_DELETE: texcore has no `windows-sys`.
    std::fs::File::options()
        .read(true)
        .share_mode(0x1 | 0x4)
        .open(path)
}

#[cfg(not(windows))]
fn open_held(path: &Path) -> std::io::Result<std::fs::File> {
    // shortcut: non-Windows has no share modes, so a write to the published file before its metadata is read is
    // stamped; Windows is the supported target.
    std::fs::File::open(path)
}

/// A temp file beside `path` holding `bytes`, flushed, with its writing handle still open; removed again on any
/// error here, and when the guard drops while armed.
fn write_temp(path: &Path, bytes: &[u8]) -> std::io::Result<(TempGuard, std::fs::File)> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let thread: String = format!("{:?}", std::thread::current().id())
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let (tmp_path, mut file) = loop {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = dir.join(format!(".sdc-{}-{thread}-{n}.tmp", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(f) => break (tmp_path, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let guard = TempGuard {
        path: tmp_path,
        armed: true,
    };
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok((guard, file))
}

/// Why [`may_replace`] keeps an existing file.
#[derive(Debug)]
pub enum Kept {
    /// Something is there but it cannot be read (never treated as absent).
    Unreadable(std::io::Error),
    /// Its bytes are neither the new ones nor ones the caller knows as its own.
    Foreign,
}

impl Kept {
    /// The note a writer shows for the kept file.
    pub fn note(&self, path: &Path) -> String {
        match self {
            Kept::Unreadable(e) => format!("{} kept: it could not be read ({e})", path.display()),
            Kept::Foreign => format!(
                "{} kept as edited outside Tessalith (delete it to let Tessalith write it again)",
                path.display()
            ),
        }
    }
}

/// The one rule for replacing an existing file Tessalith may not have written (DECISIONS Note BV3): absent → yes;
/// unreadable → kept; bytes equal to `new` → yes (the caller records it as its own); `ours(bytes)` → yes (the
/// caller's record says it wrote them); anything else → kept. DDS outputs keep their manifest check in `run`.
pub fn may_replace(path: &Path, new: &[u8], ours: impl FnOnce(&[u8]) -> bool) -> Result<(), Kept> {
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Kept::Unreadable(e)),
        Ok(b) if b == new || ours(&b) => Ok(()),
        Ok(_) => Err(Kept::Foreign),
    }
}

/// Pixel format of a DDS file as the reader understands it (the formats spec §2 lists as inputs, plus BC2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum DdsPixelFormat {
    Bc1 { srgb: bool },
    Bc2 { srgb: bool },
    Bc3 { srgb: bool },
    Bc4,
    Bc5,
    Bc6hUf16,
    Bc6hSf16,
    Bc7 { srgb: bool },
    Rgba8 { srgb: bool },
    Bgra8 { srgb: bool },
    Bgrx8,
    // Legacy 24-bit B8G8R8 (Note FM38): read, and written as `Format::Rgb8`.
    Rgb8,
    // Legacy A8L8: grey in R, alpha in A. Read only.
    La8,
    // Legacy L16: 16-bit grey. Read only; the LDR decode keeps the high byte.
    R16,
    R8,
    Rg8,
    Rgba16f,
    Rgba32f,
}

impl DdsPixelFormat {
    /// Bytes per 4x4 block, or `None` for an uncompressed format.
    #[inline]
    pub fn block_bytes(self) -> Option<usize> {
        use DdsPixelFormat::*;
        match self {
            Bc1 { .. } | Bc4 => Some(8),
            Bc2 { .. } | Bc3 { .. } | Bc5 | Bc6hUf16 | Bc6hSf16 | Bc7 { .. } => Some(16),
            _ => None,
        }
    }

    #[inline]
    pub fn bytes_per_pixel(self) -> usize {
        use DdsPixelFormat::*;
        match self {
            Rgba8 { .. } | Bgra8 { .. } | Bgrx8 => 4,
            Rgb8 => 3,
            R8 => 1,
            Rg8 | La8 | R16 => 2,
            Rgba16f => 8,
            Rgba32f => 16,
            _ => 0,
        }
    }

    /// Bytes in a `w` x `h` level, or `None` when the size overflows `usize`.
    #[inline]
    pub fn checked_level_size(self, w: u32, h: u32) -> Option<usize> {
        match self.block_bytes() {
            Some(b) => (w.div_ceil(4) as usize)
                .checked_mul(h.div_ceil(4) as usize)?
                .checked_mul(b),
            None => (w as usize)
                .checked_mul(h as usize)?
                .checked_mul(self.bytes_per_pixel()),
        }
    }

    /// Bytes in a `w` x `h` level; `usize::MAX` when the size overflows (never panics, never matches a real length).
    #[inline]
    pub fn level_size(self, w: u32, h: u32) -> usize {
        self.checked_level_size(w, h).unwrap_or(usize::MAX)
    }

    /// The writable format and `_SRGB` tag, or `None` for formats sdc never writes (BC2, signed BC6H, RGBA-order
    /// RGBA8, BGRX8, A8L8, L16, RGBA32F).
    pub fn as_format(self) -> Option<(Format, bool)> {
        use DdsPixelFormat as P;
        Some(match self {
            P::Bc1 { srgb } => (Format::Bc1, srgb),
            P::Bc3 { srgb } => (Format::Bc3, srgb),
            P::Bc4 => (Format::Bc4, false),
            P::Bc5 => (Format::Bc5, false),
            P::Bc6hUf16 => (Format::Bc6hUf16, false),
            P::Bc7 { srgb } => (Format::Bc7, srgb),
            P::Bgra8 { srgb } => (Format::Rgba8, srgb),
            P::Rgb8 => (Format::Rgb8, false),
            P::R8 => (Format::R8, false),
            P::Rg8 => (Format::Rg8, false),
            P::Rgba16f => (Format::Rgba16f, false),
            _ => return None,
        })
    }

    /// The DXGI number of this pixel format (a legacy header's format maps to its DXGI equivalent).
    pub fn dxgi(self) -> u32 {
        use DdsPixelFormat::*;
        match self {
            Rgba32f => 2,
            Rgba16f => 10,
            Rgba8 { srgb } => {
                if srgb {
                    29
                } else {
                    28
                }
            }
            Rg8 => 49,
            R8 => 61,
            // Legacy-only layouts have no DXGI equivalent the reader maps back: 0 (unknown). A8L8 must not read as
            // R8G8 (49), which `policy` takes for a two-channel normal.
            Rgb8 | La8 | R16 => 0,
            Bc1 { srgb } => {
                if srgb {
                    72
                } else {
                    71
                }
            }
            Bc2 { srgb } => {
                if srgb {
                    75
                } else {
                    74
                }
            }
            Bc3 { srgb } => {
                if srgb {
                    78
                } else {
                    77
                }
            }
            Bc4 => 80,
            Bc5 => 83,
            Bgra8 { srgb } => {
                if srgb {
                    91
                } else {
                    87
                }
            }
            Bgrx8 => 88,
            Bc6hUf16 => 95,
            Bc6hSf16 => 96,
            Bc7 { srgb } => {
                if srgb {
                    99
                } else {
                    98
                }
            }
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum HeaderKind {
    Legacy,
    Dx10,
}

/// The five DWORDs of the `DDS_HEADER_DXT10` block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Dx10Fields {
    pub dxgi: u32,
    pub dimension: u32,
    pub misc: u32,
    pub array_size: u32,
    pub misc2: u32,
}

/// A parsed DDS file. `levels` describes face 0 / array slice 0 as `(width, height, range into data)`; `data`
/// is everything after the header(s).
#[derive(Debug, Clone)]
pub struct DdsFile {
    pub width: u32,
    pub height: u32,
    /// The header's mip count (at least 1). `levels` holds at most the full chain for the dimensions, so on a
    /// file whose count exceeds it `levels.len() < mip_count` and `check_header` reports the violation.
    pub mip_count: u32,
    pub format: DdsPixelFormat,
    pub header_kind: HeaderKind,
    pub fourcc: [u8; 4],
    pub dx10: Option<Dx10Fields>,
    pub flags: u32,
    pub pf_flags: u32,
    pub caps: u32,
    pub caps2: u32,
    /// The pitch / linear-size field: the row pitch for an uncompressed format, the mip-0 size for a compressed one.
    pub linear_size: u32,
    /// Any of `reserved1[11]`, `caps3`, `caps4`, `reserved2` is non-zero.
    pub reserved_nonzero: bool,
    pub is_cubemap: bool,
    pub levels: Vec<(u32, u32, Range<usize>)>,
    pub data: Vec<u8>,
}

impl DdsFile {
    /// Every surface as (width, height, range into data). 2D: levels. Cube: the six faces' levels, face-major,
    /// each range offset by face × chain bytes (levels describes face 0).
    pub fn surfaces(&self) -> Vec<(u32, u32, Range<usize>)> {
        if !self.is_cubemap {
            return self.levels.clone();
        }
        let chain = self.levels.last().map_or(0, |l| l.2.end);
        (0..6)
            .flat_map(|f| {
                self.levels
                    .iter()
                    .map(move |(w, h, r)| (*w, *h, r.start + f * chain..r.end + f * chain))
            })
            .collect()
    }
}

const MAGIC_AND_HEADER: usize = 128;
const DX10_END: usize = 148;
const DDSCAPS2_CUBEMAP: u32 = 0x200;
const DDSCAPS2_VOLUME: u32 = 0x20_0000;
const DX10_MISC_CUBEMAP: u32 = 0x4;

pub fn from_dxgi(d: u32) -> Option<DdsPixelFormat> {
    use DdsPixelFormat::*;
    Some(match d {
        2 => Rgba32f,
        10 => Rgba16f,
        28 => Rgba8 { srgb: false },
        29 => Rgba8 { srgb: true },
        49 => Rg8,
        61 => R8,
        71 => Bc1 { srgb: false },
        72 => Bc1 { srgb: true },
        74 => Bc2 { srgb: false },
        75 => Bc2 { srgb: true },
        77 => Bc3 { srgb: false },
        78 => Bc3 { srgb: true },
        80 => Bc4,
        83 => Bc5,
        87 => Bgra8 { srgb: false },
        91 => Bgra8 { srgb: true },
        88 => Bgrx8,
        95 => Bc6hUf16,
        96 => Bc6hSf16,
        98 => Bc7 { srgb: false },
        99 => Bc7 { srgb: true },
        _ => return None,
    })
}

/// Parse a DDS file.
///
/// Never panics and never allocates from a header field: the level table has at most 32 entries (clamped to the
/// full chain for the dimensions) and the only large allocation is the copy of `bytes` itself. Sizes use checked
/// arithmetic and are compared with the bytes actually present, so an absurd dimension reports `Truncated`.
/// Zero dimensions, a wrong header size, unknown FourCC / DXGI values and a legacy volume declaration
/// (`DDSD_DEPTH` with a depth above 1, or `DDSCAPS2_VOLUME`) or a DX10 3D dimension report `Unsupported`; the volume check comes before
/// the length check, so a volume missing depth slices is unsupported too. Cubemaps count six faces and DX10
/// arrays `array_size` slices when checking the length.
pub fn read_dds(bytes: &[u8]) -> Result<DdsFile, DdsError> {
    let (mut f, off) = parse_layout(bytes, bytes.len() as u64)?;
    f.data = bytes[off..].to_vec();
    Ok(f)
}

/// Bytes [`read_dds_header`] needs: the header and the DX10 extension.
pub const DDS_HEADER_MAX: usize = DX10_END;

/// [`read_dds`]'s checks on a file's first `min(file_len, DDS_HEADER_MAX)` bytes and its total length, without the
/// payload: the same verdict and the same fields, with `data` empty.
pub fn read_dds_header(head: &[u8], file_len: u64) -> Result<DdsFile, DdsError> {
    parse_layout(head, file_len).map(|(f, _)| f)
}

/// The header and layout parse behind [`read_dds`]: `bytes` holds at least the header (all of it, or the first
/// `DDS_HEADER_MAX` bytes), `len` is the file's length. Returns the file with `data` empty and the payload offset.
fn parse_layout(bytes: &[u8], len: u64) -> Result<(DdsFile, usize), DdsError> {
    if bytes.len() < 4 || &bytes[..4] != b"DDS " {
        return Err(DdsError::NotDds);
    }
    if bytes.len() < MAGIC_AND_HEADER {
        return Err(DdsError::Truncated);
    }
    let u = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    if u(4) != 124 || u(76) != 32 {
        return Err(DdsError::Unsupported(format!(
            "header sizes {}/{} (want 124/32)",
            u(4),
            u(76)
        )));
    }
    let (flags, height, width, linear_size, mips) = (u(8), u(12), u(16), u(20), u(28).max(1));
    if width == 0 || height == 0 {
        return Err(DdsError::Unsupported(format!(
            "zero dimension ({width}x{height})"
        )));
    }
    let reserved_nonzero = bytes[32..76]
        .iter()
        .chain(&bytes[116..MAGIC_AND_HEADER])
        .any(|&b| b != 0);
    let (pf_flags, fourcc) = (u(80), [bytes[84], bytes[85], bytes[86], bytes[87]]);
    let (bits, rm, gm, bm, am) = (u(88), u(92), u(96), u(100), u(104));
    let (caps, caps2) = (u(108), u(112));
    // This pipeline is 2D only: a declared volume is rejected rather than read as its first slice.
    if (flags & DDSD_DEPTH != 0 && u(24) > 1) || caps2 & DDSCAPS2_VOLUME != 0 {
        return Err(DdsError::Unsupported("volume texture".into()));
    }
    let mut off = MAGIC_AND_HEADER;
    let mut dx10 = None;
    use DdsPixelFormat::*;
    let format = if pf_flags & DDPF_FOURCC != 0 {
        match &fourcc {
            b"DX10" => {
                if bytes.len() < DX10_END {
                    return Err(DdsError::Truncated);
                }
                let f = Dx10Fields {
                    dxgi: u(128),
                    dimension: u(132),
                    misc: u(136),
                    array_size: u(140),
                    misc2: u(144),
                };
                // D3D10_RESOURCE_DIMENSION_TEXTURE3D: a volume even without the legacy flags.
                if f.dimension == 4 {
                    return Err(DdsError::Unsupported("volume texture".into()));
                }
                off = DX10_END;
                dx10 = Some(f);
                from_dxgi(f.dxgi)
                    .ok_or_else(|| DdsError::Unsupported(format!("DXGI format {}", f.dxgi)))?
            }
            b"DXT1" => Bc1 { srgb: false },
            b"DXT2" | b"DXT3" => Bc2 { srgb: false },
            b"DXT4" | b"DXT5" => Bc3 { srgb: false },
            b"ATI1" | b"BC4U" => Bc4,
            b"ATI2" | b"BC5U" => Bc5,
            // D3DFMT_A16B16G16R16F, D3DFMT_A32B32G32R32F.
            [113, 0, 0, 0] => Rgba16f,
            [116, 0, 0, 0] => Rgba32f,
            other => {
                return Err(DdsError::Unsupported(format!(
                    "FourCC {:?}",
                    String::from_utf8_lossy(other)
                )))
            }
        }
    } else {
        match (bits, rm, gm, bm, am) {
            (32, 0xff, 0xff00, 0xff_0000, 0xff00_0000) => Rgba8 { srgb: false },
            (32, 0xff_0000, 0xff00, 0xff, 0xff00_0000) => Bgra8 { srgb: false },
            (32, 0xff_0000, 0xff00, 0xff, 0) => Bgrx8,
            (24, 0xff_0000, 0xff00, 0xff, 0) => Rgb8,
            (8, 0xff, 0, 0, 0) => R8,
            (16, 0xff, 0xff00, 0, 0) => Rg8,
            // A8L8 (luminance in the low byte, alpha in the high byte). Some writers put a bit count of 8 on it, but
            // the alpha mask is above bit 8, so the texel is two bytes either way.
            (16 | 8, 0xff, 0, 0, 0xff00) => La8,
            (16, 0xffff, 0, 0, 0) => R16,
            _ => {
                return Err(DdsError::Unsupported(format!(
                    "uncompressed layout {bits} bits, masks {rm:x}/{gm:x}/{bm:x}/{am:x}"
                )))
            }
        }
    };
    let is_cubemap =
        caps2 & DDSCAPS2_CUBEMAP != 0 || dx10.is_some_and(|d| d.misc & DX10_MISC_CUBEMAP != 0);
    // Backlog T13: a legacy cube that lists only some faces is a partial cube, not a truncated file.
    if dx10.is_none() && is_cubemap && caps2 & DDSCAPS2_CUBE_ALLFACES != DDSCAPS2_CUBE_ALLFACES {
        return Err(DdsError::Unsupported(format!(
            "partial cube: caps2 {caps2:#x} does not list all six faces"
        )));
    }
    // A header count above the full chain is kept in `mip_count` for `check_header`, but only the chain that can
    // exist is laid out, so a hostile count cannot drive the loop or the length check.
    let chain = full_chain_len(width, height).min(mips as usize);
    let mut levels = Vec::with_capacity(chain);
    let (mut w, mut h, mut pos) = (width, height, 0usize);
    for _ in 0..chain {
        let size = format.checked_level_size(w, h).ok_or(DdsError::Truncated)?;
        let end = pos.checked_add(size).ok_or(DdsError::Truncated)?;
        levels.push((w, h, pos..end));
        pos = end;
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    let slices = if is_cubemap { 6 } else { 1 } * dx10.map_or(1, |d| d.array_size.max(1) as usize);
    let total = pos.checked_mul(slices).ok_or(DdsError::Truncated)?;
    if len.saturating_sub(off as u64) < total as u64 {
        return Err(DdsError::Truncated);
    }
    let file = DdsFile {
        width,
        height,
        mip_count: mips,
        format,
        header_kind: if dx10.is_some() {
            HeaderKind::Dx10
        } else {
            HeaderKind::Legacy
        },
        fourcc,
        dx10,
        flags,
        pf_flags,
        caps,
        caps2,
        linear_size,
        reserved_nonzero,
        is_cubemap,
        levels,
        data: Vec::new(),
    };
    Ok((file, off))
}

/// Spec §5.7 rules for a written 2D file. Returns one message per violation; empty means the header is as the
/// writer would have produced it. A compressed format carries `DDSD_LINEARSIZE` and the mip-0 surface size; an
/// uncompressed one (which sdc writes since M6) carries `DDSD_PITCH` and the row
/// pitch (Codex-B I2).
pub fn check_header(f: &DdsFile) -> Vec<String> {
    let mut v = vec![];
    let compressed = f.format.block_bytes().is_some();
    let (size_flag, size_name) = if compressed {
        (DDSD_LINEARSIZE, "LINEARSIZE")
    } else {
        (DDSD_PITCH, "PITCH")
    };
    let need = DDSD_CAPS | DDSD_HEIGHT | DDSD_WIDTH | DDSD_PIXELFORMAT | size_flag;
    if f.flags & need != need {
        v.push(format!(
            "flags {:#x} lack CAPS|HEIGHT|WIDTH|PIXELFORMAT|{size_name}",
            f.flags
        ));
    }
    if f.caps & DDSCAPS_TEXTURE == 0 {
        v.push("caps lack TEXTURE".into());
    }
    if f.mip_count > 1 {
        if f.flags & DDSD_MIPMAPCOUNT == 0 {
            v.push("mips present but flags lack MIPMAPCOUNT".into());
        }
        if f.caps & (DDSCAPS_COMPLEX | DDSCAPS_MIPMAP) != DDSCAPS_COMPLEX | DDSCAPS_MIPMAP {
            v.push("mips present but caps lack COMPLEX|MIPMAP".into());
        }
    }
    let full = full_chain_len(f.width.max(1), f.height.max(1));
    if f.mip_count as usize > full {
        v.push(format!(
            "mip count {} exceeds {} for {}x{}",
            f.mip_count, full, f.width, f.height
        ));
    }
    if compressed {
        let size0 = f.format.level_size(f.width, f.height);
        if f.linear_size as usize != size0 {
            v.push(format!(
                "linear size {} != mip 0 size {size0}",
                f.linear_size
            ));
        }
    } else {
        let row = f.format.level_size(f.width, 1);
        if f.linear_size as usize != row {
            v.push(format!("pitch {} != row pitch {row}", f.linear_size));
        }
    }
    if f.pf_flags & DDPF_NORMAL != 0 {
        v.push("DDPF_NORMAL set (non-standard)".into());
    }
    if f.reserved_nonzero {
        v.push("reserved fields are not zero".into());
    }
    if &f.fourcc == b"ATI1" || &f.fourcc == b"ATI2" {
        v.push("ATI1/ATI2 FourCC is never written by sdc".into());
    }
    if f.is_cubemap {
        if f.caps & DDSCAPS_COMPLEX == 0 {
            v.push("cubemap caps lack COMPLEX".into());
        }
        if f.caps2 != DDSCAPS2_CUBE_ALLFACES {
            v.push(format!(
                "partial cube: caps2 {:#x} (want {DDSCAPS2_CUBE_ALLFACES:#x})",
                f.caps2
            ));
        }
        if f.width != f.height {
            v.push(format!(
                "cubemap faces {}x{} are not square",
                f.width, f.height
            ));
        }
        if let Some(d) = f.dx10 {
            if d.dimension != DIMENSION_TEXTURE2D
                || d.array_size != 1
                || d.misc2 != 0
                || d.misc & DX10_MISC_CUBEMAP == 0
            {
                v.push(format!(
                    "DX10 cube header: dimension {}, array {}, misc {:#x}, misc2 {} (want {DIMENSION_TEXTURE2D}, 1, 4, 0)",
                    d.dimension, d.array_size, d.misc, d.misc2
                ));
            }
        }
    } else if let Some(d) = f.dx10 {
        if d.dimension != DIMENSION_TEXTURE2D || d.array_size != 1 || d.misc2 != 0 {
            v.push(format!(
                "DX10 header: dimension {}, array {}, misc2 {} (want {DIMENSION_TEXTURE2D}, 1, 0)",
                d.dimension, d.array_size, d.misc2
            ));
        }
    }
    v
}
