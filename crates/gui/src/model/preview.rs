//! The preview state machine (M3a spec §6.3): what the centre column shows for the expanded texture, when work is
//! requested, and which results are still wanted. All timing goes through [`AppModel::tick`], so tests drive time.
use super::cube_cross;
use super::items::{ItemKind, ItemStatus, TextureItem};
use super::view::{channels_of, Channels};
use super::AppModel;
use crate::worker::{spawn_dds, spawn_encode, spawn_source};
use engine::api::CancelToken;
use engine::config::{Format, Subtype};
use engine::dds::DdsPixelFormat;
use engine::decode::decode_level_rgba;
use engine::manifest::sha256_json;
use engine::ops::HdrDisplay;
use engine::policy::{ResolvedJob, SourceStamp};
use engine::session::{first_level_within, pack_key, PreviewResult, SourcePreview};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// How long an edit must rest before a debounced request starts.
pub const DEBOUNCE: Duration = Duration::from_millis(300);

/// The largest side the preview shows, before the GPU's own limit lowers it (Note FM25).
pub const PREVIEW_MAX: u32 = 4096;

const NOTHING: &str = "Nothing to preview";
const ERRORED: &str = "This texture has an error; fix its settings to preview it";
const SUGGESTED: &str = "Preview of the suggested settings";
const DDS_NO_SOURCE: &str = "DDS input: no source image";
const WAITS_FOR_EXPORT: &str = "Preview encoding waits for the export to finish";
pub(crate) const RDO_SKIPPED: &str =
    "Live encode leaves out Archive size. Encode now shows the exported bytes.";
/// What the viewports say when eframe found no usable GPU adapter (M3a spec §7).
pub const NO_GPU: &str = "No usable GPU: the preview is off; everything else works";

#[derive(Debug)]
pub struct PreviewOut {
    pub result: PreviewResult,
    /// What the result was encoded as, for a kept DDS what its name says; `None` where nothing does.
    pub subtype: Option<Subtype>,
    /// CPU decode of the encoded mips, each on its first read: [`PreviewOut::decoded_mip`].
    pub decoded: Decoded,
    /// A line for the preview notice that only the reader of the file knows (an array DDS shows one slice).
    pub note: Option<String>,
}

/// A source response as the preview worker hands it over: the engine's [`SourcePreview`] and, for an `AsSrgbCodes` one,
/// its upload-ready codes (Note NC6).
#[derive(Debug)]
pub struct SourceOut {
    pub preview: SourcePreview,
    /// Each level's sRGB codes as `Rgba16Float` bytes ([`crate::render::srgb_codes_rgba16f`]) for an `AsSrgbCodes`
    /// source, made off the UI thread so its upload only copies them; empty for every other source.
    pub codes: Vec<Vec<u8>>,
}

impl SourceOut {
    /// `preview` with the codes its upload needs, made here: call it off the UI thread.
    pub fn new(preview: SourcePreview) -> Self {
        let codes = match preview.display {
            Some(HdrDisplay::AsSrgbCodes) => preview
                .levels
                .iter()
                .map(|l| crate::render::srgb_codes_rgba16f(&l.px))
                .collect(),
            _ => vec![],
        };
        SourceOut { preview, codes }
    }
}

impl std::ops::Deref for SourceOut {
    type Target = SourcePreview;
    fn deref(&self) -> &SourcePreview {
        &self.preview
    }
}

#[derive(Debug, Clone)]
pub enum SourceState {
    Loading,
    Ready(Arc<SourceOut>),
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum EncodedState {
    NotEncoded,
    Encoding {
        previous: Option<Arc<PreviewOut>>,
    },
    Done(Arc<PreviewOut>),
    /// The settings changed after this result was made.
    Stale(Arc<PreviewOut>),
    Failed(String),
}

impl EncodedState {
    /// The result on show: the finished one, the stale one, or the previous one while a new one is made.
    pub fn shown(&self) -> Option<&Arc<PreviewOut>> {
        match self {
            EncodedState::Done(r) | EncodedState::Stale(r) => Some(r),
            EncodedState::Encoding { previous } => previous.as_ref(),
            _ => None,
        }
    }
}

pub struct PreviewModel {
    /// The item key being previewed (the expanded one).
    pub item: Option<String>,
    pub source: SourceState,
    pub encoded: EncodedState,
    pub live: bool,
    /// What the preview says about itself, one line per reason (the item's status, the GPU limit, ...).
    pub notice: Option<String>,
    base_notice: Option<String>,
    gpu_note: Option<String>,
    /// Set by the first `tick` that sees something scheduled; the debounce counts from there.
    pending_since: Option<Instant>,
    source_pending: bool,
    encode_pending: bool,
    /// An Encode now pressed during an export, or stopped with the plan (`stop_encodes`): it runs once that is over,
    /// Live encode or not.
    encode_after_export: bool,
    /// Note PV: `sdc.toml` can't be used, so the jobs on show are an older plan's: no encode runs until a plan lands.
    stopped: bool,
    inflight_source: Option<(u64, CancelToken)>,
    inflight_encode: Option<(u64, CancelToken)>,
    /// Whether that encode runs Archive size (Encode now), which a stop must ask for again.
    encode_rdo: bool,
    next_token: u64,
    /// Everything that shapes the job's output; a change makes a finished result stale.
    profile_sig: Option<String>,
    /// The stamp and the type (`kept_dds_type`) of the DDS input the preview was made from; a plan that finds another
    /// one reads the file again.
    dds: (Option<SourceStamp>, Option<Subtype>),
    /// Note PQ5: whether the source read in flight, and the one on show, were asked for a single-vector normal.
    source_normal_asked: bool,
    source_normal: bool,
    /// The error heatmap job and the heatmap on show (dropped with the texture).
    pub(crate) heat: crate::model::heatmap::HeatJob,
}

impl PreviewModel {
    pub fn new(live: bool) -> PreviewModel {
        PreviewModel {
            item: None,
            source: SourceState::Loading,
            encoded: EncodedState::NotEncoded,
            live,
            notice: None,
            base_notice: None,
            gpu_note: None,
            pending_since: None,
            source_pending: false,
            encode_pending: false,
            encode_after_export: false,
            stopped: false,
            inflight_source: None,
            inflight_encode: None,
            encode_rdo: false,
            next_token: 0,
            profile_sig: None,
            dds: (None, None),
            source_normal_asked: false,
            source_normal: false,
            heat: Default::default(),
        }
    }

    /// Note PQ5: whether the readout reads what is on show as a single-vector normal. A job's encode says so by its
    /// normal lengths (none for any other type), a source read by the type it was asked for, so a stale one keeps the
    /// mode it was made in. `None` for a DDS input, which has no encode of its own.
    pub(crate) fn shows_single_normal(&self) -> Option<bool> {
        self.profile_sig.as_ref()?;
        Some(match self.encoded.shown() {
            Some(o) => !o.result.normal_len.is_empty(),
            None => self.source_normal,
        })
    }

    fn refresh_notice(&mut self) {
        let lines: Vec<&str> = [&self.base_notice, &self.gpu_note]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        self.notice = (!lines.is_empty()).then(|| {
            lines.join(
                "
",
            )
        });
    }

    /// True while a debounced request waits for its time (the UI keeps frames coming).
    pub fn scheduled(&self) -> bool {
        self.source_pending || (!self.stopped && (self.encode_pending || self.encode_after_export))
    }

    /// True while a worker is reading or encoding for the preview.
    pub fn working(&self) -> bool {
        self.inflight_source.is_some() || self.inflight_encode.is_some()
    }

    fn cancel_source(&mut self) {
        if let Some((_, c)) = self.inflight_source.take() {
            c.cancel();
        }
    }

    fn cancel_encode(&mut self) {
        if let Some((_, c)) = self.inflight_encode.take() {
            c.cancel();
        }
    }

    pub fn stopped(&self) -> bool {
        self.stopped
    }

    /// Stops the running encode of a job (a DDS input's read is none), and queues it with those that already wait.
    pub(super) fn stop_encodes(&mut self) {
        self.stopped = true;
        if self.inflight_encode.is_none() || self.profile_sig.is_none() {
            return;
        }
        self.cancel_encode();
        self.encoded = match self.last_result() {
            Some(r) => EncodedState::Stale(r),
            None => EncodedState::NotEncoded,
        };
        if self.live && !self.encode_rdo {
            self.encode_pending = true;
        } else {
            self.encode_after_export = true;
        }
    }

    pub(super) fn resume_encodes(&mut self) {
        self.stopped = false;
    }

    /// Back to nothing previewed. Cancels both jobs; their results, if they still arrive, are dropped by token.
    fn clear(&mut self) {
        self.cancel_source();
        self.cancel_encode();
        let next_token = self.next_token;
        let heat = self.heat.cleared();
        let stopped = self.stopped;
        *self = PreviewModel::new(self.live);
        self.stopped = stopped;
        self.next_token = next_token;
        self.heat = heat;
    }

    fn fresh_token(&mut self) -> (u64, CancelToken) {
        self.next_token += 1;
        (self.next_token, CancelToken::default())
    }

    /// The last finished result, kept on screen while a newer one is made.
    fn last_result(&self) -> Option<Arc<PreviewOut>> {
        self.encoded.shown().cloned()
    }
}

/// What the expanded item can show.
enum Previewable {
    Job(Box<ResolvedJob>),
    Dds,
    Blocked(String),
}

fn classify(item: &TextureItem) -> Previewable {
    if item.kind == ItemKind::Dds {
        return Previewable::Dds;
    }
    if matches!(item.status, ItemStatus::Error(_)) {
        // The engine's reason comes with it (a cube with a missing or odd-sized face says which, Note DT16).
        let ItemStatus::Error(codes) = &item.status else {
            unreachable!()
        };
        let why = item
            .warnings
            .iter()
            .filter(|w| codes.contains(&w.code))
            // Note FB8: the reason in words, no code.
            .map(|w| super::code_text::without_codes(&w.message));
        return Previewable::Blocked(
            std::iter::once(ERRORED.to_string())
                .chain(why)
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    match &item.job {
        Some(job)
            if !matches!(
                item.status,
                ItemStatus::Skipped(_) | ItemStatus::Failed(_) | ItemStatus::PackedInto(_)
            ) =>
        {
            Previewable::Job(Box::new(job.clone()))
        }
        _ => Previewable::Blocked(NOTHING.to_string()),
    }
}

/// Note HF3: a no-set texture asks no question, so it carries no "suggested settings" notice.
fn status_notice(m: &AppModel, item: &TextureItem) -> Option<String> {
    (item.status == ItemStatus::NeedsDecision && m.item_in_run(item)).then(|| SUGGESTED.to_string())
}

/// Profile plus, for a packed output, its recipe and sources (with their stamps), plus the job's bake, derive,
/// cube and fill inputs and its BC7 route ([`extra_inputs_key`]), plus the display mode
/// the panes draw it in (Note NC6: it also reads the provenance of `color.content`, which a profile-only key misses).
fn signature(job: &ResolvedJob) -> String {
    let p = sha256_json(&job.profile).unwrap_or_default();
    let head = match &job.pack {
        Some(pk) => format!("{p}:{}", pack_key(pk).unwrap_or_default()),
        None => format!("{p}:{:?}", job.source),
    };
    let display = engine::session::preview_display(job);
    format!("{head}:{}:{display:?}", extra_inputs_key(job))
}

/// What a job reads besides its profile, `source`: the bake's `_n`, the derive's and cube's files
/// and the fill's helper, each with its settings and stamp (Debug: plain structs, no maps, so equal jobs match), and
/// the BC7 route, which reads the game path and the planner's opacity fact beside the profile (Notes NL1, PC4). Shared
/// with the set preview's signature (Note FA1).
pub fn extra_inputs_key(job: &ResolvedJob) -> String {
    format!(
        "{:?}:{:?}:{:?}:{:?}:{:?}",
        job.bake,
        job.derive,
        job.cube,
        job.fill,
        engine::encode::route(job)
    )
}

/// CPU decode of `levels` (mips `first_level..` of the chain `dims`) as `fmt`; a mip that fails comes back black.
fn decode_chain(
    fmt: DdsPixelFormat,
    dims: &[(u32, u32)],
    first_level: usize,
    levels: &[Vec<u8>],
) -> Vec<Vec<[f32; 4]>> {
    levels
        .iter()
        .enumerate()
        .map(|(i, data)| {
            let (w, h) = dims[first_level + i];
            let pixels = w as usize * h as usize;
            match decode_level_rgba(fmt, w, h, data) {
                Ok(mut v) => {
                    v.resize(pixels, [0.0, 0.0, 0.0, 1.0]);
                    v
                }
                Err(_) => vec![[0.0, 0.0, 0.0, 1.0]; pixels],
            }
        })
        .collect()
}

/// Full mip decodes (RGBA f32) for the heatmap and CPU upload. Point reads can reuse a ready mip (Note FY2).
/// A failed decode gives opaque black. A cube decodes to one horizontal cross per mip (Note DT16).
#[derive(Debug, Default)]
pub struct Decoded {
    /// The layout the encoded bytes are in (a DDS input's own, which `PreviewResult::format` only names for display).
    pub(super) fmt: Option<DdsPixelFormat>,
    pub(super) mips: Vec<OnceLock<Vec<[f32; 4]>>>,
    /// An `AsSrgbCodes` result's upload-ready codes, one `Rgba16Float` buffer per mip
    /// ([`PreviewOut::decode_if_cpu_path`]); empty for every other result.
    codes: Vec<Vec<u8>>,
}

impl Decoded {
    /// `n` mips, none decoded yet: `fmt` is the layout of the encoded bytes.
    pub fn lazy(fmt: DdsPixelFormat, n: usize) -> Self {
        Self {
            fmt: Some(fmt),
            mips: (0..n).map(|_| OnceLock::new()).collect(),
            codes: vec![],
        }
    }

    /// The mips of `r`'s encoded levels, as `r.format` stores them.
    pub fn of(r: &PreviewResult) -> Self {
        let n = if r.faces == 6 {
            r.levels.len() / 6
        } else {
            r.levels.len()
        };
        Self::lazy(r.format.pixel_format(r.srgb), n)
    }

    pub fn len(&self) -> usize {
        self.mips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mips.is_empty()
    }

    /// How many mips are decoded so far.
    #[cfg(feature = "test-hooks")]
    pub fn decoded_count(&self) -> usize {
        self.mips.iter().filter(|m| m.get().is_some()).count()
    }
}

impl From<Vec<Vec<[f32; 4]>>> for Decoded {
    /// Mips already decoded.
    fn from(v: Vec<Vec<[f32; 4]>>) -> Self {
        Self {
            fmt: None,
            mips: v.into_iter().map(OnceLock::from).collect(),
            codes: vec![],
        }
    }
}

impl PreviewOut {
    /// What the result's channels hold.
    pub fn channels(&self) -> Channels {
        channels_of(self.result.format, self.subtype)
    }

    /// Mip `i` of the encoded levels (counted from the first one kept), decoded on first read.
    pub fn decoded_mip(&self, i: usize) -> Option<&[[f32; 4]]> {
        let slot = self.decoded.mips.get(i)?;
        let fmt = self.decoded.fmt;
        Some(slot.get_or_init(|| match fmt {
            Some(fmt) => decode_mip(fmt, &self.result, i),
            None => vec![],
        }))
    }

    /// Mip `i`'s upload-ready codes (`Rgba16Float` bytes) for an `AsSrgbCodes` result, made before the hand-off.
    pub fn upload_codes(&self, i: usize) -> Option<&[u8]> {
        self.decoded.codes.get(i).map(Vec::as_slice)
    }

    /// Decode every mip now when the upload will take the CPU path whatever the GPU says: a cube (a cross image),
    /// an uncompressed layout, a base mip that is not a multiple of 4, or an `AsSrgbCodes` result, which also gets its
    /// upload-ready codes ([`PreviewOut::upload_codes`], Note NC6) while the decode stays for the readout and the
    /// heatmap. The worker calls this before the hand-off, so the UI thread never decodes or converts for such an
    /// upload (L12). A BC encode stays lazy: its upload is GPU-side where the adapter supports BC, and a mip then
    /// needs a full decode only for a full-image read such as a heatmap.
    /// shortcut: a worker that holds a mip's `OnceLock` (a heatmap job) makes a UI read of that mip wait for it;
    /// upgrade by decoding the heatmap's mip before it is queued if that ever shows.
    pub fn decode_if_cpu_path(mut self) -> Self {
        let r = &self.result;
        let base = r.source.dims.get(r.source.first_level);
        let codes = r.display == Some(HdrDisplay::AsSrgbCodes);
        if r.faces == 6
            || !r.format.is_block()
            || base.is_none_or(|(w, h)| w % 4 != 0 || h % 4 != 0)
            || codes
        {
            for i in 0..self.decoded.len() {
                self.decoded_mip(i);
            }
        }
        if codes {
            let made = (0..self.decoded.len())
                .map(|i| crate::render::srgb_codes_rgba16f(self.decoded_mip(i).unwrap_or_default()))
                .collect();
            self.decoded.codes = made;
        }
        self
    }
}

/// [`decode_chain`] for mip `i` of one face, or for mip `i` of six face-major chains laid out as one cross.
fn decode_mip(fmt: DdsPixelFormat, r: &PreviewResult, i: usize) -> Vec<[f32; 4]> {
    let (dims, first) = (&r.source.dims, r.source.first_level);
    let one = |at: usize| {
        decode_chain(fmt, dims, first + i, &r.levels[at..=at])
            .pop()
            .unwrap_or_default()
    };
    if r.faces != 6 {
        return one(i);
    }
    let per_face = r.levels.len() / 6;
    let faces: [Vec<[f32; 4]>; 6] = std::array::from_fn(|f| one(f * per_face + i));
    let refs = std::array::from_fn(|f| faces[f].as_slice());
    cube_cross::cross_image(refs, dims[first + i].0).2
}

/// A DDS input as stored: its mips within `max`, no source side (M3a spec §2.2) and no sub-type.
pub fn dds_preview(path: &std::path::Path, max: u32) -> Result<PreviewOut, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let f = engine::dds::read_dds(&bytes).map_err(|e| e.to_string())?;
    // DECISIONS S5: every uncompressed layout previews (N11 ends); BC2 and signed BC6H still cannot.
    let (format, srgb) = match f.format.as_format() {
        Some(v) => v,
        None if f.format.block_bytes().is_none() => {
            let float = matches!(f.format, DdsPixelFormat::Rgba32f);
            (
                if float {
                    Format::Rgba16f
                } else {
                    Format::Rgba8
                },
                false,
            )
        }
        None => {
            return Err(format!(
                "{:?} cannot be previewed (BC2 and signed BC6H are not supported)",
                f.format
            ));
        }
    };
    if f.is_cubemap && f.width != f.height {
        return Err(format!(
            "A cube map's faces must be square; this one is {}x{}.",
            f.width, f.height
        ));
    }
    let dims: Vec<(u32, u32)> = f.levels.iter().map(|(w, h, _)| (*w, *h)).collect();
    // DT22: a cube's cross is 4 faces wide, so its face gets a quarter of the cap.
    let cap = if f.is_cubemap {
        cube_cross::face_cap(max)
    } else {
        max
    };
    let first_level = engine::session::first_level_within(&dims, cap);
    // `first_level_within` falls back to the last mip; a short chain can end above the limit (trace-debug #16).
    if let Some(&(w, h)) = dims.get(first_level).filter(|(w, h)| *w.max(h) > cap) {
        let cube = if f.is_cubemap {
            " (each cube face must fit a quarter of it)"
        } else {
            ""
        };
        return Err(format!(
            "{w}x{h} (the smallest mip) is above the preview limit of {max}{cube}"
        ));
    }
    // T16: a cube keeps all six faces' levels from `first_level` (face-major), so the cross builds (Note DT16).
    let faces: u8 = if f.is_cubemap { 6 } else { 1 };
    let per_face = f.levels.len();
    let surfaces = f.surfaces();
    let mut levels: Vec<Vec<u8>> = vec![];
    for face in 0..usize::from(faces) {
        let chain = surfaces
            .get(face * per_face + first_level..(face + 1) * per_face)
            .ok_or("the cubemap does not hold six full mip chains")?;
        for (_, _, r) in chain {
            levels.push(
                f.data
                    .get(r.clone())
                    .ok_or("the file ends inside a mip level")?
                    .to_vec(),
            );
        }
    }
    // An array shows its first slice (first cube): say so.
    let note = f.dx10.map(|d| d.array_size).filter(|n| *n > 1).map(|n| {
        format!(
            "Array of {n}: only the first {} is shown",
            if f.is_cubemap { "cube" } else { "slice" }
        )
    });
    // Decoded as the file's own layout: for a format sdc never writes, `format` above is only the display kind.
    let (n, own_layout) = (levels.len() / usize::from(faces), f.format);
    let result = PreviewResult {
        rdo_skipped: false,
        source: SourcePreview {
            first_level,
            dims,
            levels: vec![],
            display: None,
        },
        format,
        srgb,
        // Note NC6: a bare DDS has no sub-type, so its float values are tone-mapped (FM31).
        display: is_hdr_dds(f.format).then_some(HdrDisplay::ToneMap),
        faces,
        levels,
        validation: Default::default(),
        warnings: vec![],
        normal_len: vec![],
    };
    Ok(PreviewOut {
        decoded: Decoded::lazy(own_layout, n),
        result,
        subtype: None,
        note,
    }
    .decode_if_cpu_path())
}

/// Whether a DDS stores float values that can pass 1: `Format::is_hdr` (BC6H UF16, RGBA16F) and RGBA32F, which has no
/// `Format`. Signed BC6H is refused before this is asked.
pub fn is_hdr_dds(f: DdsPixelFormat) -> bool {
    f == DdsPixelFormat::Rgba32f || f.as_format().is_some_and(|(fmt, _)| fmt.is_hdr())
}

/// A skipped DDS input's tile image (Note FI1): its largest mip of at most `THUMB_MAX`, else its smallest mip
/// box-downsampled, as stored (RGBA8).
/// shortcut: a mipless 4K DDS decodes its full level once on the worker; read a cached thumb from the DZ disk cache
/// if open time shows it.
/// An HDR (BC6H, float) DDS is tone-mapped like the preview pane at 0 EV: `x / (1 + x)` per colour channel, then
/// sRGB (Note FM31).
pub fn dds_thumbnail(path: &std::path::Path) -> Result<engine::session::Thumbnail, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    read_dds_thumbnail(&mut file, len)
}

fn read_dds_thumbnail(
    file: &mut (impl std::io::Read + std::io::Seek),
    len: u64,
) -> Result<engine::session::Thumbnail, String> {
    use engine::dds::{read_dds_header, DDS_HEADER_MAX};
    use engine::session::THUMB_MAX;
    use std::io::SeekFrom;

    // Validate every face and slice against this handle's length, including the mips we skip.
    let mut head = [0; DDS_HEADER_MAX];
    let head = &mut head[..len.min(DDS_HEADER_MAX as u64) as usize];
    file.read_exact(head).map_err(|e| e.to_string())?;
    let f = read_dds_header(head, len).map_err(|e| e.to_string())?;
    // The same refusals as `dds_preview`: BC2 and signed BC6H cannot be decoded.
    if f.format.as_format().is_none() && f.format.block_bytes().is_some() {
        return Err(format!(
            "{:?} cannot be previewed (BC2 and signed BC6H are not supported)",
            f.format
        ));
    }
    let dims: Vec<(u32, u32)> = f.levels.iter().map(|(w, h, _)| (*w, *h)).collect();
    let first = first_level_within(&dims, THUMB_MAX);
    let (w, h, range) = f.levels.get(first).ok_or("no mip levels")?.clone();
    file.seek(SeekFrom::Start((f.payload_offset() + range.start) as u64))
        .map_err(|e| e.to_string())?;
    let mut data = vec![0; range.len()];
    file.read_exact(&mut data).map_err(|e| e.to_string())?;
    let mut px = decode_level_rgba(f.format, w, h, &data).map_err(|e| e.to_string())?;
    px.resize(w as usize * h as usize, [0.0, 0.0, 0.0, 1.0]);
    let img = engine::image::Rgba32F {
        width: w,
        height: h,
        px,
    };
    // `make_thumbnail` box-downsamples a mip still over the limit, then tone-maps a float image (negatives to 0) or
    // clamps an LDR one as stored.
    let info = engine::image::SourceInfo {
        bit_depth: 8,
        channels: 4,
        has_alpha: true,
        is_float: is_hdr_dds(f.format),
        // `make_thumbnail` does not read it.
        stored_half: false,
        reread: false,
    };
    Ok(engine::session::make_thumbnail(&img, &info))
}

/// The shared view controls of the two panes (Note NC6), from what each pane draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewControls {
    /// The sRGB / UNORM buttons act: a drawn response is not tone-mapped (or none is drawn yet).
    pub view_buttons: bool,
    /// The exposure slider shows: a drawn response is tone-mapped.
    pub exposure: bool,
}

impl ViewControls {
    /// The controls while the Source pane draws a response in mode `source` and the Encoded pane one in mode
    /// `encoded` (`None`: that pane draws no response: nothing yet, a failed upload, or the heatmap over the encode).
    pub fn of(source: Option<Option<HdrDisplay>>, encoded: Option<Option<HdrDisplay>>) -> Self {
        let tone_mapped = |d: Option<HdrDisplay>| d.is_some_and(HdrDisplay::tone_mapped);
        let drawn = || [source, encoded].into_iter().flatten();
        ViewControls {
            view_buttons: drawn().next().is_none() || drawn().any(|d| !tone_mapped(d)),
            exposure: drawn().any(tone_mapped),
        }
    }
}

impl AppModel {
    /// The size limit in effect: [`PREVIEW_MAX`], lowered to what the GPU can hold (Note FM25).
    pub fn preview_limit(&self) -> u32 {
        PREVIEW_MAX.min(self.gpu_max_dim)
    }

    fn set_base_notice(&mut self, notice: Option<String>) {
        self.preview.base_notice = notice;
        self.preview.refresh_notice();
    }

    /// Say so when the GPU's limit, not the setting, left mips out of a result (`dims` is the whole chain).
    fn note_gpu_limit(&mut self, dims: &[(u32, u32)], first_level: usize) {
        let lowered =
            self.gpu_max_dim < PREVIEW_MAX && first_level > first_level_within(dims, PREVIEW_MAX);
        self.preview.gpu_note = lowered.then(|| {
            format!(
                "This GPU shows at most {} px: previewing from the first mip that fits",
                self.gpu_max_dim
            )
        });
        self.preview.refresh_notice();
    }

    fn expanded_item(&self) -> Option<&TextureItem> {
        self.expanded.as_deref().and_then(|k| self.item(k))
    }

    /// `expand` calls this: a fresh preview of `key`.
    pub(super) fn preview_open(&mut self, key: &str) {
        self.preview.clear();
        self.preview.item = Some(key.to_string());
        self.view.exposure = 0.0;
        self.view.source_face = 0;
        let Some(item) = self.item(key) else {
            return;
        };
        if !self.gpu_available && !matches!(classify(item), Previewable::Blocked(_)) {
            self.preview.source = SourceState::Failed(NO_GPU.to_string());
            self.set_base_notice(Some(NO_GPU.to_string()));
            return;
        }
        match classify(item) {
            Previewable::Blocked(why) => {
                self.preview.source = SourceState::Failed(why.clone());
                self.set_base_notice(Some(why));
            }
            Previewable::Dds => {
                let (path, stamp) = (item.input.clone(), item.stamp);
                let subtype = self.kept_dds_type(key);
                self.preview.dds = (stamp, subtype);
                self.preview.source = SourceState::Ready(Arc::new(SourceOut::new(SourcePreview {
                    first_level: 0,
                    dims: vec![],
                    levels: vec![],
                    display: None,
                })));
                self.set_base_notice(Some(DDS_NO_SOURCE.to_string()));
                self.start_dds(path, subtype);
            }
            Previewable::Job(job) => {
                let notice = status_notice(self, item);
                let sig = signature(&job);
                self.set_base_notice(notice);
                self.preview.profile_sig = Some(sig);
                self.start_source();
                if self.preview.live {
                    self.preview.encode_pending = true;
                }
            }
        }
    }

    /// The source pane of a six-file cube shows face `face` (+X..-Z): read the source again for it.
    pub fn set_source_face(&mut self, face: usize) {
        let face = face.min(5);
        if self.view.source_face == face {
            return;
        }
        self.view.source_face = face;
        self.preview.cancel_source();
        self.preview.source_pending = true;
        self.preview.pending_since = None;
    }

    /// `collapse` calls this.
    pub(super) fn preview_close(&mut self) {
        self.preview.clear();
    }

    /// After a plan replaced the items: mark a changed preview stale, or re-open one whose kind changed.
    /// (A vanished item is handled by `apply_plan`.)
    pub(super) fn preview_after_plan(&mut self) {
        let Some(key) = self.expanded.clone() else {
            return;
        };
        let Some(item) = self.item(&key) else {
            return;
        };
        let notice = status_notice(self, item);
        match classify(item) {
            Previewable::Dds => {
                if (item.stamp, self.kept_dds_type(&key)) != self.preview.dds {
                    self.preview_open(&key);
                }
            }
            Previewable::Blocked(why) => {
                if self.preview.profile_sig.is_some() {
                    self.preview_open(&key);
                } else {
                    // T15: the reason may have changed since the preview opened.
                    self.preview.source = SourceState::Failed(why.clone());
                    self.set_base_notice(Some(why));
                }
            }
            Previewable::Job(job) => {
                let sig = signature(&job);
                match self.preview.profile_sig.clone() {
                    None => self.preview_open(&key),
                    Some(old) if old == sig => self.set_base_notice(notice),
                    Some(_) => {
                        self.set_base_notice(notice);
                        self.preview.profile_sig = Some(sig);
                        self.restart_job_preview();
                    }
                }
            }
        }
    }

    /// The result on show is out of date: keep it as stale, read the source again, and encode again when live.
    fn restart_job_preview(&mut self) {
        let last = self.preview.last_result();
        self.preview.cancel_encode();
        self.preview.cancel_source();
        self.preview.encoded = match last {
            Some(r) => EncodedState::Stale(r),
            None => EncodedState::NotEncoded,
        };
        self.preview.source_pending = true;
        self.preview.pending_since = None;
        if self.preview.live {
            self.preview.encode_pending = true;
        }
    }

    /// Start whatever has waited out the debounce. The UI calls this every frame with `Instant::now()`.
    pub fn tick(&mut self, now: Instant) {
        self.expire_undo_note(now);
        let p = &mut self.preview;
        if !p.scheduled() {
            p.pending_since = None;
            return;
        }
        let since = *p.pending_since.get_or_insert(now);
        if now.saturating_duration_since(since) < DEBOUNCE {
            return;
        }
        if p.source_pending {
            p.source_pending = false;
            self.start_source();
        }
        let p = &mut self.preview;
        if (p.encode_pending && p.live || p.encode_after_export)
            && !p.stopped
            && self.export.running.is_none()
        {
            let rdo = p.encode_after_export;
            p.encode_pending = false;
            p.encode_after_export = false;
            self.end_export_wait();
            self.start_encode(rdo);
        }
        if !self.preview.scheduled() {
            self.preview.pending_since = None;
        }
    }

    /// Encode the expanded texture now, whether Live encode is on or not.
    pub fn encode_now(&mut self) {
        let Some(item) = self.expanded_item() else {
            return;
        };
        if !matches!(classify(item), Previewable::Job(_)) || self.preview.stopped {
            return;
        }
        if !self.gpu_available {
            self.set_base_notice(Some(NO_GPU.to_string()));
            return;
        }
        if self.export.running.is_some() {
            // The notice says it waits, so it does: `tick` encodes once the export is done (trace #32).
            self.preview.encode_after_export = true;
            self.set_base_notice(Some(WAITS_FOR_EXPORT.to_string()));
            return;
        }
        self.preview.encode_pending = false;
        self.preview.encode_after_export = false;
        self.end_export_wait();
        self.start_encode(true);
    }

    /// The wait for a running export is over (it encodes now): the item's own notice replaces "waits for the export".
    fn end_export_wait(&mut self) {
        if self.preview.base_notice.as_deref() == Some(WAITS_FOR_EXPORT) {
            let notice = self.expanded_item().and_then(|i| status_notice(self, i));
            self.set_base_notice(notice);
        }
    }

    pub fn set_live(&mut self, on: bool) {
        self.settings.live_encode = on;
        self.save_settings();
        self.preview.live = on;
        if !on {
            self.preview.encode_pending = false;
            return;
        }
        let waiting = matches!(
            self.preview.encoded,
            EncodedState::Stale(_) | EncodedState::NotEncoded
        );
        let job = self
            .expanded_item()
            .is_some_and(|i| matches!(classify(i), Previewable::Job(_)));
        if waiting && job && self.preview.inflight_encode.is_none() {
            self.preview.encode_pending = true;
        }
    }

    fn start_source(&mut self) {
        if !self.gpu_available {
            return;
        }
        let Some(Previewable::Job(job)) = self.expanded_item().map(classify) else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let max = self.preview_limit();
        self.preview.cancel_source();
        let (token, cancel) = self.preview.fresh_token();
        self.preview.inflight_source = Some((token, cancel.clone()));
        self.preview.source_normal_asked = job.profile.subtype.info().rgb_normal();
        let max = cube_cross::source_cap(&job, max);
        spawn_source(
            self.tx.clone(),
            session,
            *job,
            self.view.source_face,
            max,
            cancel,
            token,
        );
    }

    fn start_encode(&mut self, rdo: bool) {
        if !self.gpu_available {
            return;
        }
        let Some(Previewable::Job(job)) = self.expanded_item().map(classify) else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let max = self.preview_limit();
        let previous = self.preview.last_result();
        self.preview.cancel_encode();
        let (token, cancel) = self.preview.fresh_token();
        self.preview.inflight_encode = Some((token, cancel.clone()));
        self.preview.encode_rdo = rdo;
        self.preview.encoded = EncodedState::Encoding { previous };
        spawn_encode(self.tx.clone(), session, *job, max, cancel, token, rdo);
    }

    /// The picture on show is a cube (a job says so before any encode, a kept DDS once it is read): no tiling, no heatmap,
    /// face labels on offer.
    pub fn shows_cube(&self) -> bool {
        (self.preview.encoded.shown()).is_some_and(|o| o.result.faces == 6)
            || (self.expanded_item())
                .and_then(|i| i.job.as_ref())
                .is_some_and(|j| j.cube.is_some())
    }

    /// The expanded texture is a kept DDS not read yet, which only its read can say is a cube: no tiling until then.
    pub fn kept_dds_unread(&self) -> bool {
        self.preview.encoded.shown().is_none()
            && self.expanded_item().is_some_and(TextureItem::kept_dds)
    }

    /// The type of the kept DDS `key`, which has no job to say it: what the engine suggests for the suffix of
    /// the name the plan read it as.
    /// shortcut: a skin set's detail map (`_detail`) gets none, so a BC5 one shows its stored blue; ask the set's shader
    /// if that matters.
    fn kept_dds_type(&self, key: &str) -> Option<Subtype> {
        use engine::suggest::{suggest, SuggestContext};
        let item = self.item(key)?;
        if let Some(st) = self.own_type(key) {
            return Some(st);
        }
        if let Some(rules) = self.type_mode().rules {
            if let Some(slot) = item.extra.and_then(|i| rules.extras.get(i)) {
                return Some(slot.st);
            }
            if !rules.groups.is_empty() {
                if let Some(v) = self.view_index().of_member(key) {
                    if let Some(super::sets::SlotKind::Group(_, i)) = v.incoming(self, item) {
                        return Some(rules.group(v.group_id()?)?.slots.get(i)?.st);
                    }
                }
            }
        }
        let game_path = item.game_path.as_deref()?;
        let stem = std::path::Path::new(game_path).file_stem()?;
        let split = engine::group::split_suffix_with(&stem.to_string_lossy(), &self.suffix_aliases);
        let suffix = split.suffix?;
        suggest(&SuggestContext {
            target: self.target,
            suffix: Some(&suffix),
            game_path,
            set_suffixes: &Default::default(),
            alpha: engine::presets::AlphaContent::None,
            is_float: false,
            advanced_skin: false,
            may_wait: false,
        })
        .first()
        .map(|s| s.subtype)
    }

    fn start_dds(&mut self, path: std::path::PathBuf, subtype: Option<Subtype>) {
        if !self.gpu_available {
            return;
        }
        let max = self.preview_limit();
        let (token, cancel) = self.preview.fresh_token();
        self.preview.inflight_encode = Some((token, cancel));
        self.preview.encoded = EncodedState::Encoding { previous: None };
        spawn_dds(self.tx.clone(), path, subtype, max, token);
    }

    pub(super) fn on_source(&mut self, token: u64, result: Result<Arc<SourceOut>, String>) {
        if self.preview.inflight_source.as_ref().map(|t| t.0) != Some(token) {
            self.note_stale_drop(super::StaleKind::Source);
            return;
        }
        self.preview.inflight_source = None;
        if let Ok(s) = &result {
            self.note_gpu_limit(&s.dims, s.first_level);
            self.preview.source_normal = self.preview.source_normal_asked;
        }
        self.preview.source = match result {
            Ok(s) => SourceState::Ready(s),
            Err(e) => SourceState::Failed(e),
        };
    }

    pub(super) fn on_encoded(&mut self, token: u64, result: Result<Arc<PreviewOut>, String>) {
        if self.preview.inflight_encode.as_ref().map(|t| t.0) != Some(token) {
            self.note_stale_drop(super::StaleKind::Encode);
            return;
        }
        self.preview.inflight_encode = None;
        if let Ok(r) = &result {
            self.note_gpu_limit(&r.result.source.dims, r.result.source.first_level);
            if let Some(n) = &r.note {
                let base = self.preview.base_notice.take();
                self.set_base_notice(Some(base.map_or(n.clone(), |b| format!("{b}\n{n}"))));
            }
        }
        self.preview.encoded = match result {
            Ok(r) => EncodedState::Done(r),
            Err(e) => EncodedState::Failed(e),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::bare_model;
    use crate::model::{preview, Dialog};
    use crate::worker::WorkerMsg;

    #[test]
    fn a_dds_tile_reads_only_the_header_and_selected_mip() {
        use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader, DDS_HEADER_MAX};
        use std::io::{self, Cursor, Read, Seek, SeekFrom};

        struct Counted(Cursor<Vec<u8>>, usize);
        impl Read for Counted {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.0.read(buf)?;
                self.1 += n;
                Ok(n)
            }
        }
        impl Seek for Counted {
            fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
                self.0.seek(pos)
            }
        }

        let desc = DdsDesc {
            width: 512,
            height: 512,
            format: Format::Bc7,
            srgb: false,
            header: ResolvedHeader::Dx10,
        };
        let mips: Vec<_> = [512, 256, 128, 64].map(|s| vec![0x40; s * s]).into();
        let bytes = dds_bytes(&desc, &mips).unwrap();
        let len = bytes.len() as u64;
        let mut file = Counted(Cursor::new(bytes), 0);
        read_dds_thumbnail(&mut file, len).unwrap();
        assert_eq!(file.1, DDS_HEADER_MAX + mips[2].len());
    }

    /// Trace-debug #26: a panicking encode fails only the encode; the source read in flight still lands.
    #[test]
    fn an_encode_panic_keeps_the_source_read_in_flight() {
        let mut m = bare_model();
        m.preview.inflight_source = Some((7, CancelToken::default()));
        m.preview.inflight_encode = Some((8, CancelToken::default()));
        m.preview.encoded = preview::EncodedState::Encoding { previous: None };
        let (tx, rx) = std::sync::mpsc::channel();
        crate::worker::spawn_guarded(tx, "preview", |tx| {
            let _ = crate::worker::or_send(
                tx,
                || -> Result<Arc<preview::PreviewOut>, String> { panic!("boom") },
                |e| WorkerMsg::Encoded {
                    token: 8,
                    result: Err(e),
                },
            );
        });
        for msg in rx.iter() {
            m.handle(msg);
        }
        assert!(
            m.preview.inflight_source.is_some(),
            "the source read is still awaited"
        );
        assert!(m.preview.inflight_encode.is_none());
        assert!(
            matches!(&m.preview.encoded, preview::EncodedState::Failed(e) if e.contains("boom"))
        );
        assert!(matches!(m.dialog, Some(Dialog::Error(_))));
    }

    fn stamped(n: u64) -> Option<SourceStamp> {
        Some(SourceStamp {
            size: n,
            mtime_ns: n,
        })
    }

    /// A plain job carrying every extra input the change signature must cover: a fill, a bake, a derive, a cube.
    fn job_with_inputs() -> ResolvedJob {
        use engine::config::{CubeLayout, GraySource, RawMap, Subtype, Target};
        use engine::cube::{CubeJob, CubeSource};
        use engine::derive::{DeriveJob, DeriveKind, DeriveSource};
        use engine::helper::FillJob;
        use engine::pack::{ChannelSource, PackSource};
        let profile = engine::presets::PresetRegistry::builtin()
            .unwrap()
            .base_profile(Target::Cs, Subtype::Diffuse);
        let d = |value| ChannelSource::Default { value };
        ResolvedJob {
            input: "a.png".into(),
            output: "a.dds".into(),
            game_path: "a".into(),
            set_key: "x/a".into(),
            profile: profile.clone(),
            provenance: Default::default(),
            suggestions: vec![],
            warnings: vec![],
            status: engine::policy::JobStatus::Ready,
            suffix_alias: None,
            source: stamped(1),
            pack: None,
            bake: Some(engine::bake::BakeJob {
                loose_canvas: None,
                normal: "a_n.png".into(),
                normal_profile: profile,
                fill: None,
                shift: 1,
                stamp: stamped(2),
                fit: None,
            }),
            shader: None,
            derive: Some(DeriveJob {
                kind: DeriveKind::LegacyN,
                landscape: false,
                albedo: None,
                normal: Some("a_n.png".into()),
                rough: d(0.5),
                metal: d(0.0),
                ao: d(1.0),
                height: None,
                curves: None,
                cavity: None,
                gray: GraySource::R,
                params: Default::default(),
                sources: vec![DeriveSource {
                    path: "a_n.png".into(),
                    role: "normal".into(),
                    stamp: stamped(3),
                }],
            }),
            cube: Some(CubeJob {
                layout: CubeLayout::Faces,
                sources: (0..6)
                    .map(|f| CubeSource {
                        path: format!("f{f}.png").into(),
                        stamp: stamped(10 + f as u64),
                        face: Some(f),
                    })
                    .collect(),
            }),
            fill: Some(FillJob {
                source: PackSource {
                    path: "h.png".into(),
                    role: RawMap::Roughness,
                    stamp: stamped(4),
                    read: None,
                },
                read: None,
                invert: false,
                assigned: true,
            }),
            named: None,
            entries: vec![],
            unknown_suffix: false,
            format_from_preset: false,
            target_replacement: None,
            flip_green_forced: false,
            bc1_alpha_before_storage: None,
            read_by_non_pbr: false,
            keeps_blue: false,
            hdr_source: false,
            opaque_alpha: false,
            data_alpha: false,
            offer: Default::default(),
        }
    }

    /// Trace-debug G4: the change signature covers the fill, bake, derive and cube inputs, not only the profile and
    /// `source` (toggling Invert on a helper must re-encode); two identical jobs, or a clone, stay equal.
    #[test]
    fn signature_changes_with_fill_bake_derive_cube() {
        use engine::config::{Effort, Subtype};
        let job = job_with_inputs();
        let a = signature(&job);
        assert_eq!(a, signature(&job_with_inputs()), "an identical job");
        assert_eq!(a, signature(&job.clone()), "a re-plan with nothing changed");
        // The route reads the game path and the opacity fact, with the profile unchanged (Notes NL1, PC4).
        let mut normal = job.clone();
        normal.profile.subtype = Subtype::PbrNormal;
        normal.profile.format = Format::Bc7;
        let mut terrain = normal.clone();
        terrain.game_path = "textures/terrain/a_n.png".into();
        assert_ne!(signature(&normal), signature(&terrain), "direction weights");
        let mut data = normal.clone();
        data.profile.subtype = Subtype::GenericData;
        data.profile.encoder.effort = Effort::Max;
        let mut opaque = data.clone();
        opaque.opaque_alpha = true;
        assert_ne!(signature(&data), signature(&opaque), "signed estimate");
        type Edit = fn(&mut ResolvedJob);
        let edits: [(&str, Edit); 6] = [
            ("fill invert", |j| j.fill.as_mut().unwrap().invert = true),
            ("fill read", |j| {
                j.fill.as_mut().unwrap().read = Some(engine::helper::HelperRead::G)
            }),
            ("fill source stamp", |j| {
                j.fill.as_mut().unwrap().source.stamp = stamped(99)
            }),
            ("bake stamp", |j| {
                j.bake.as_mut().unwrap().stamp = stamped(99)
            }),
            ("cube face 1 stamp", |j| {
                j.cube.as_mut().unwrap().sources[1].stamp = stamped(99)
            }),
            ("derive source stamp", |j| {
                j.derive.as_mut().unwrap().sources[0].stamp = stamped(99)
            }),
        ];
        for (what, edit) in edits {
            let mut j = job.clone();
            edit(&mut j);
            assert_ne!(a, signature(&j), "{what}");
        }
    }
}
