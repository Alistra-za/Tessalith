//! One `ResolvedJob` end to end (spec §5, carry order of Task 31):
//! load → preprocess → mips → coverage → quantise → encode → DDS bytes → validate the bytes → atomic write →
//! manifest record.
//!
//! The caller (`api::Engine::run`) has initialised the encoders with the batch BC1 model, admitted the file
//! against the memory budget and runs this on its rayon pool under `catch_unwind`; the encode stage's band
//! parallelism runs on the same pool. The block encode and the layout of RDO stream units are independent of the
//! thread count, so the written bytes are identical for any `--jobs`.
use crate::api::{BatchRequest, CancelToken, LowDetailMode};
use crate::bake::NormalVariance;
use crate::checks::low_detail_profile_eligible;
use crate::config::{Format, Profile, RdoLevel};
use crate::coverage::fit_coverage;
use crate::dds::{
    dds_bytes, dds_bytes_cube, read_dds_header, resolve_header, DdsDesc, DDS_HEADER_MAX,
};
use crate::encode::{encode_prepared_level, Bc6hRoute, Bc7Route, EncodeCtx};
use crate::events::{EventKind, Reporter, Stage};
use crate::image::Rgba32F;
use crate::load::load_image_as;
use crate::manifest::{
    dispatched_isa, engine_commit, now_rfc3339, output_key, profile_sha256, recorded_sources,
    sha256_file, Bc6hMaxNames, EncoderVersions, Manifest, ManifestEntry, ManifestRecord,
    ManifestSpelling, PresetRef, BC1_ENCODE_ID, ENGINE_VERSION, MANIFEST_SCHEMA,
};
use crate::mips::build_chain_with;
use crate::ops::{preprocess_with, Domain, SourceTransfer};
use crate::pack::assemble::assemble;
use crate::policy::{ResolvedJob, SourceStamp};
use crate::profile::{self, Stage as Timing};
use crate::publish::{Claim, NotWritten, Observation, Outcome, Written};
use crate::quantize::{prepare_encoder_levels, Bc6hMipRef, EncoderInput};
use crate::rdo;
use crate::reuse::{Donor, Donors};
use crate::session::first_level_within;
use crate::sources::Sources;
use crate::validate::{
    always_validated, validate_with_edges, ValidationInput, ValidationReport, ValidationSummary,
};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

#[derive(Debug, Clone, PartialEq)]
pub enum FileError {
    /// Stopped by the cancel token before anything was written.
    Cancelled,
    Failed(Stage, String),
}

/// The message alone, as the export's Problems row words a `FileFailed`, so a preview names a failure the same way.
impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FileError::Cancelled => f.write_str("cancelled"),
            FileError::Failed(_, e) => f.write_str(e),
        }
    }
}

#[derive(Debug)]
pub struct FileOutcome {
    pub output: PathBuf,
    pub report: ValidationReport,
    /// The earlier output whose bytes were published instead of an encode (Note RE).
    pub copied_from: Option<PathBuf>,
}

/// What `process_file` did with a file it converted: wrote (or adopted) its output, or kept the file found there
/// (Note LY).
#[derive(Debug)]
pub enum FileResult {
    Written(FileOutcome),
    NotWritten(NotWritten),
}

/// What the caller needs when `process_file` fails or panics: the last stage the file entered (the stage a panic
/// is reported at) and, once its output was published, the kind of write and the written buffer's hash, set before
/// the manifest append (so the caller cleans up by kind; see `process_file`).
#[derive(Debug)]
pub struct FileTracker {
    pub stage: Cell<Stage>,
    pub written: RefCell<Option<(Written, String)>>,
}

impl Default for FileTracker {
    fn default() -> Self {
        FileTracker {
            stage: Cell::new(Stage::Load),
            written: RefCell::new(None),
        }
    }
}

fn fail(stage: Stage) -> impl Fn(String) -> FileError {
    move |e| FileError::Failed(stage, e)
}

/// The coverage step (spec §5.5), when coverage preservation applies: a stored alpha channel and `mips.coverage` on
/// (by default for `cutout` and `cutout_blend`). Returns the reference coverage, `Prepared::base_coverage`. A resized
/// texture is fitted, mip 0 included, to `source_coverage`, its coverage before the resize (Note HR6); otherwise
/// mip 0 is the reference and is left alone. The same predicate gates the coverage check in `validate`, so a
/// `remove`d channel (decoding to all-255) is never compared.
fn apply_coverage(
    chain: &mut [Rgba32F],
    p: &Profile,
    alpha_present: bool,
    source_coverage: Option<f64>,
) -> Option<f64> {
    if !(alpha_present && p.coverage_enabled()) {
        return None;
    }
    fit_coverage(chain, p, source_coverage)
}

/// Peak Rec. 709 luminance of the HDR base level as the encoder sees it: its stored values (`quantize::stored_rgb`,
/// sRGB-encoded in `Domain::HdrSrgb`, Note NC3) clamped to `[0, 65504]` as `quantize` clamps them, for the BC6H peak
/// check, which reads the decoded stored values. `None` for other formats.
fn source_peak(level: &Rgba32F, p: &Profile, domain: Domain) -> Option<f32> {
    (p.format == Format::Bc6hUf16).then(|| {
        let c = crate::quantize::clamp_half;
        level
            .px
            .iter()
            .map(|q| {
                let s = crate::quantize::stored_rgb(q, domain);
                crate::image::luma_rgb(c(s[0]), c(s[1]), c(s[2]))
            })
            .fold(0.0f32, f32::max)
    })
}

/// Test hook (Task 44): when `SDC_TEST_FAIL_VALIDATION` names the input's file stem, add one `VAL-HEADER` error to
/// its validation report, so a written output fails validation (exit 4). No setting reaches an error-severity
/// `VAL-*` code, so the exit-4 path has no other deterministic trigger. Compiled only with the `test-hooks` cargo
/// feature (off in release builds).
#[cfg(feature = "test-hooks")]
fn force_validation_failure_for_test(job: &ResolvedJob, report: &mut ValidationReport) {
    if std::env::var_os("SDC_TEST_FAIL_VALIDATION")
        .is_some_and(|v| job.input.file_stem() == Some(v.as_os_str()))
    {
        report.warnings.push(crate::codes::Warning::new(
            crate::codes::Code::ValHeader,
            "test hook: SDC_TEST_FAIL_VALIDATION",
        ));
        report.summary.passed = false;
    }
}

/// Test hook (file-safety Task 20): the encode-input hook writes into a folder the caller chose, so it refuses one
/// that is, or lies inside, the user's `%APPDATA%\sdc` or `%LOCALAPPDATA%\sdc` (the engine's copy of the test tools'
/// `ProtectedRoots`). The two folders are read when the hook first runs, before any test redirects them; a caller that
/// redirects them before that first run is protecting the redirected folders, not the real ones (known limit, triage
/// fs-t20 C3). The longest existing ancestor is canonicalised and the compare folds ASCII case. Returns the refusal
/// text.
#[cfg(feature = "test-hooks")]
fn hook_dir_refusal(dir: &Path) -> Option<String> {
    static ROOTS: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();
    let roots = ROOTS.get_or_init(|| {
        ["APPDATA", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .filter(|v| !v.is_empty())
            .map(|v| hook_resolve(&PathBuf::from(v).join("sdc")))
            .collect()
    });
    hook_dir_refusal_in(dir, roots)
}

#[cfg(feature = "test-hooks")]
fn hook_dir_refusal_in(dir: &Path, roots: &[PathBuf]) -> Option<String> {
    let fold = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect()
    };
    let at = fold(&hook_resolve(dir));
    roots.iter().find(|r| at.starts_with(&fold(r))).map(|r| {
        format!(
            "{} is inside {}, which test tools never touch",
            dir.display(),
            r.display()
        )
    })
}

/// `p` made absolute, its longest existing prefix canonicalised and the rest applied lexically.
#[cfg(feature = "test-hooks")]
fn hook_resolve(p: &Path) -> PathBuf {
    use std::path::Component;
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| p.to_path_buf(), |c| c.join(p))
    };
    let parts: Vec<Component> = abs.components().collect();
    for n in (1..=parts.len()).rev() {
        let Ok(mut out) = parts[..n].iter().collect::<PathBuf>().canonicalize() else {
            continue;
        };
        for c in &parts[n..] {
            match c {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                other => out.push(other),
            }
        }
        return out;
    }
    abs
}

/// Test hook (Note DM): SHA-256 of everything that decides a file's encoded bytes and validation verdict, so the
/// encode-version guard pins it per sub-type without depending on ISA-specific encoder output. Covers the header,
/// each level's quantised encoder input (length-prefixed), the manifest's profile hash and the verdict.
#[cfg(feature = "test-hooks")]
fn encode_input_sha256(header: &[u8], prep: &Prepared, p: &Profile, passed: bool) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(header);
    for (i, level) in prep.inputs.iter().enumerate() {
        let bytes: Vec<u8> = match level {
            EncoderInput::Ldr(px) => px.iter().flatten().copied().collect(),
            EncoderInput::L16(px) => px.iter().flat_map(|v| v.to_le_bytes()).collect(),
            EncoderInput::Hdr(px) => px.iter().flatten().flat_map(|v| v.to_le_bytes()).collect(),
        };
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(&bytes);
        if let Some(reference) = prep.bc6h.get(i).and_then(|mip| mip.stored_rgb.as_deref()) {
            h.update(b"BC6H MaxValue stored RGB f32\0");
            for v in reference.iter().flatten() {
                h.update(v.to_bits().to_le_bytes());
            }
        }
    }
    h.update(crate::manifest::profile_sha256(p).expect("profile json"));
    h.update([passed as u8]);
    hex::encode(h.finalize())
}

/// What `prepare` keeps of the chain (M3a spec §6.5). `Encode` is the export: every mip is quantised, none of the
/// float chain is kept. `Preview` and `SourceOnly` start at the first mip within `max_size`; `SourceOnly` stops
/// before quantising.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    Encode,
    Preview {
        max_size: u32,
    },
    /// `face` picks which of a six-face cube's processed chains is kept (0 for everything else).
    SourceOnly {
        max_size: u32,
        face: usize,
    },
}

/// The stages up to quantise. `chain` and `inputs` start at mip `first_level`; `dims` covers every mip. `chain` is
/// empty for `Keep::Encode`, `inputs` for `Keep::SourceOnly`.
pub(crate) struct Prepared {
    #[cfg(test)]
    pub alpha_present: bool,
    #[cfg(test)]
    pub weighted: bool,
    /// Mip 0's alpha before the coverage fit, which weighted the RGB mips, where the fit rewrites it (a resized cutout).
    #[cfg(test)]
    pub weight_alpha: Option<Vec<f32>>,
    pub first_level: usize,
    pub dims: Vec<(u32, u32)>,
    pub chain: Vec<Rgba32F>,
    /// What `chain`'s values mean (the working domain, not the stored values).
    pub domain: Domain,
    pub inputs: Vec<EncoderInput>,
    /// BC6H search inputs in the same order as `inputs`. Empty for other formats.
    pub bc6h: Vec<Bc6hMipRef>,
    pub base_coverage: Option<f64>,
    /// The working RGB seam can change on encode, or mip 0 can be absent from a preview.
    pub coverage_edges: Option<crate::coverage::Edges>,
    pub source_peak: Option<f32>,
    /// Check 3's ratio, when measuring was asked for and the texture is eligible.
    pub detail_ratio: Option<f64>,
    /// 6 for an encode or measure of a cube job (`dims` and `inputs` face-major), else 1.
    pub faces: usize,
    /// The job writes alpha 0 on a complex `_m` (`ops::complex_alpha_zero` of the profile and the source; Note NU2).
    pub alpha_zero: bool,
}

/// Source stamps (final review I7): the plan's decisions (alpha policy, sub-type facts, ...) hold only for the
/// file it analysed; a packed job checks every source, and a baking roughness member its `_n` too (M4 carry).
fn check_stamps(job: &ResolvedJob) -> Result<(), FileError> {
    let mut stamps: Vec<(&Path, Option<SourceStamp>)> = match (&job.pack, &job.derive) {
        (Some(pk), _) => pk
            .sources
            .iter()
            .map(|s| (s.path.as_path(), s.stamp))
            .collect(),
        (None, Some(dj)) => dj
            .sources
            .iter()
            .map(|s| (s.path.as_path(), s.stamp))
            .collect(),
        (None, None) => vec![(job.input.as_path(), job.source)],
    };
    // DECISIONS DS8: a six-file cube checks every face (its first is `job.input`, already in the list).
    let faces = job.cube.as_ref().filter(|c| c.sources.len() > 1);
    for s in faces.iter().flat_map(|c| c.sources.iter().skip(1)) {
        stamps.push((s.path.as_path(), s.stamp));
    }
    if let Some(b) = &job.bake {
        stamps.push((b.normal.as_path(), b.stamp));
        if let Some(f) = &b.fill {
            stamps.push((f.source.path.as_path(), f.source.stamp));
        }
    }
    if let Some(f) = &job.fill {
        stamps.push((f.source.path.as_path(), f.source.stamp));
    }
    let named = job.pack.is_some()
        || job.derive.is_some()
        || faces.is_some()
        || job.bake.is_some()
        || job.fill.is_some();
    for (src, planned) in stamps {
        if let Some(planned) = planned {
            if SourceStamp::of(src) != Some(planned) {
                let what = if named {
                    format!("{}: ", src.display())
                } else {
                    String::new()
                };
                return Err(fail(Stage::Load)(format!(
                    "{what}source changed since planning; re-run"
                )));
            }
        }
    }
    Ok(())
}

/// Stamp check → load → preprocess → mips → coverage → quantise, shared by the export and the GUI preview.
pub(crate) fn prepare(
    job: &ResolvedJob,
    cancel: &CancelToken,
    tracker: &FileTracker,
    keep: Keep,
) -> Result<Prepared, FileError> {
    tracker.stage.set(Stage::Load);
    timed_stamps(job)?;
    prepare_stamped(job, cancel, tracker, keep, false)
}

fn timed_stamps(job: &ResolvedJob) -> Result<(), FileError> {
    if let Some(why) = crate::type_file::export_error(job.profile.subtype) {
        return Err(FileError::Failed(Stage::Resolve, why));
    }
    let _span = profile::span(Timing::StampCheck);
    check_stamps(job)
}

/// `prepare` of a job whose stamps the caller has checked. `detail` measures check 3's ratio on an eligible chain.
fn prepare_stamped(
    job: &ResolvedJob,
    cancel: &CancelToken,
    tracker: &FileTracker,
    keep: Keep,
    detail: bool,
) -> Result<Prepared, FileError> {
    let enter = |st: Stage| tracker.stage.set(st);
    let p = &job.profile;
    let stop = || {
        if cancel.is_cancelled() {
            Err(FileError::Cancelled)
        } else {
            Ok(())
        }
    };
    enter(Stage::Load);
    // DECISIONS DS10: a cube job builds its faces and mips in direction space.
    if let Some(cj) = &job.cube {
        let _span = profile::span(Timing::CubePrepare);
        return crate::cube::run::prepare(job, cj, keep, cancel, tracker);
    }
    // Spec §6.2–6.3 (DECISIONS R4): a roughness member decodes its `_n` first and keeps only the footprint lengths,
    // so the two images are never held together.
    let lengths = match &job.bake {
        // `load_image`'s errors already name the `_n`.
        Some(b) => Some(
            {
                let _span = profile::span(Timing::BakeLoad);
                b.load_lengths()
            }
            .map_err(fail(Stage::Load))?,
        ),
        None => None,
    };
    stop()?;
    let (mut img, mut info) = match (&job.pack, &job.derive) {
        (Some(pk), _) => {
            // The gray source fixed at plan time (Note M6), not `p.channels.grayscale_source` of the final profile.
            let _span = profile::span(Timing::PackAssemble);
            let asm = assemble(pk, pk.gray).map_err(|e| fail(Stage::Load)(e.to_string()))?;
            (asm.image, asm.info)
        }
        // Note CN11: the recipe's image, encoded as any other.
        (None, Some(dj)) => {
            let _span = profile::span(Timing::DeriveAssemble);
            let asm = crate::derive::assemble::assemble_derived(dj)
                .map_err(|e| fail(Stage::Load)(e.to_string()))?;
            (asm.image, asm.info)
        }
        (None, None) => {
            let _span = profile::span(Timing::Decode);
            load_image_as(&job.input, p.alpha.exr_straight)
        }
        .map_err(|e| fail(Stage::Load)(e.to_string()))?,
    };
    // Note DY: the helper's channel becomes the alpha, as the plan analysed it (Ruling 11: a cube returned above).
    if let Some(f) = &job.fill {
        let _span = profile::span(Timing::Fill);
        crate::helper::apply_fill(&mut img, &mut info, f, p).map_err(fail(Stage::Load))?;
    }
    let transfer = SourceTransfer::for_profile(&info, p);
    let alpha_zero = crate::ops::complex_alpha_zero(p, info.has_alpha);
    if alpha_zero {
        // Constant, so every mip stays 0.
        for px in &mut img.px {
            px[3] = 0.0;
        }
    }
    let bake = match (lengths, &job.bake) {
        (Some(l), Some(b)) => {
            let member = crate::resize::target_dims((img.width, img.height), p);
            let nv = NormalVariance::new(l, member, p.mips.bake_clamp).map_err(|e| {
                fail(Stage::Load)(format!("variance bake with {}: {e}", b.normal.display()))
            })?;
            if nv.shift() != b.shift {
                return Err(fail(Stage::Load)(format!(
                    "{}: size changed since planning; re-run",
                    b.normal.display()
                )));
            }
            Some(nv)
        }
        _ => None,
    };
    stop()?;

    enter(Stage::Preprocess);
    // Complex grass builds each half's chain on its own (design §3.4); the stacked chain comes with its Work.
    let grass = p.subtype.is_complex_grass();
    let (mut work, grass_chain) = if grass {
        let _span = profile::span(Timing::Preprocess);
        let (w, c) = crate::grass::build(img, p, transfer).map_err(fail(Stage::Preprocess))?;
        (w, Some(c))
    } else {
        let _span = profile::span(Timing::Preprocess);
        (preprocess_with(img, p, transfer), None)
    };
    stop()?;

    enter(Stage::Mipmaps);
    let mut chain = match grass_chain {
        Some(c) => c,
        None => {
            let _span = profile::span(Timing::Mips);
            build_chain_with(&work, p, bake.as_ref())
        }
    };
    drop(bake);
    #[cfg(test)]
    let weighted = crate::mips::weighted_rgb(&work, p);
    #[cfg(test)]
    let weight_alpha = (weighted && work.source_coverage.is_some())
        .then(|| chain[0].px.iter().map(|t| t[3]).collect());
    // Audit 21: mip 0 is in `chain` now; nothing below reads `work.img` (`to_encoder_input` reads only
    // `alpha_present` and `domain`), so free the source-sized copy before quantise, the peak.
    work.img = Rgba32F::new(0, 0, [0.0; 4]);
    let alpha_present = work.alpha_present;
    // Spec §5.5 (Task 30): coverage runs after the mips and before quantise; for `cutout_blend` it rewrites the
    // only alpha channel. Complex grass preserved its top half already; its bottom half's alpha is specular data,
    // so coverage measured on the stacked image is not checked either (Note BC, audit #4).
    let base_coverage = if grass {
        None
    } else {
        let _span = profile::span(Timing::Coverage);
        apply_coverage(&mut chain, p, alpha_present, work.source_coverage)
    };
    let coverage_edges = (base_coverage.is_some()
        && p.mips.coverage_target == crate::config::CoverageTarget::Sampled)
        .then(|| crate::mips::resolve_edges(&chain[0], p));
    // Check 3 runs on the finished chain. An eligible job has `resize = none`, so `chain[0]` is the power-of-two size.
    let detail_ratio = (detail
        && crate::checks::low_detail_eligible(p, (chain[0].width, chain[0].height)))
    .then(|| {
        let _span = profile::span(Timing::DetailCheck);
        crate::checks::detail_ratio(&chain)
    })
    .flatten();
    let dims: Vec<(u32, u32)> = chain.iter().map(|l| (l.width, l.height)).collect();
    let first_level = match keep {
        Keep::Encode => 0,
        Keep::Preview { max_size } | Keep::SourceOnly { max_size, .. } => {
            first_level_within(&dims, max_size)
        }
    };
    // The BC6H peak check compares the first decoded level with this peak, so it is measured on the first level kept
    // (mip 0 for an export). `base_coverage` stays the reference (mip 0's, or the source's after a resize, Note HR6):
    // coverage is compared with it on every level.
    let source_peak = source_peak(&chain[first_level], p, work.domain);
    // Quantise clamps mip 0 (Task 31). These exact levels are encoded and handed to Validate (Task 35).
    let (inputs, bc6h) = match keep {
        Keep::SourceOnly { .. } => (vec![], vec![]),
        _ => {
            let _span = profile::span(Timing::Quantize);
            prepare_encoder_levels(chain[first_level..].iter(), &work, p)
        }
    };
    let chain = match keep {
        Keep::Encode => {
            drop(chain);
            vec![]
        }
        _ => chain.split_off(first_level),
    };
    let domain = work.domain;
    drop(work);
    stop()?;
    Ok(Prepared {
        #[cfg(test)]
        alpha_present,
        #[cfg(test)]
        weighted,
        #[cfg(test)]
        weight_alpha,
        first_level,
        dims,
        chain,
        domain,
        inputs,
        bc6h,
        base_coverage,
        coverage_edges,
        source_peak,
        detail_ratio,
        faces: 1,
        alpha_zero,
    })
}

/// The bytes one output is published from, and what its record says of the encode that made them: this run's, or that
/// of the earlier output they were read from (Note RE), as an Also copy keeps its twin's.
struct Made {
    bytes: Vec<u8>,
    dims: (u32, u32),
    /// Mips per face.
    levels: u32,
    encoders: EncoderVersions,
    engine_version: String,
    engine_commit: String,
    isa: String,
    copied_from: Option<PathBuf>,
}

impl Made {
    /// `None` when the donor's file or record cannot say all of it, or when an encode of `p` would write another size.
    fn copied(donor: Donor, p: &Profile) -> Option<Made> {
        let head = &donor.bytes[..donor.bytes.len().min(DDS_HEADER_MAX)];
        let dds = read_dds_header(head, donor.bytes.len() as u64).ok()?;
        if !crate::resize::loads((dds.width, dds.height), p) {
            return None;
        }
        let text = |k: &str| donor.record.raw.get(k)?.as_str().map(str::to_owned);
        Some(Made {
            dims: (dds.width, dds.height),
            levels: dds.mip_count,
            encoders: donor.record.encoders.clone()?,
            engine_version: donor.record.engine_version.clone(),
            engine_commit: text("engine_commit")?,
            isa: text("isa")?,
            bytes: donor.bytes,
            copied_from: Some(donor.path),
        })
    }
}

pub(crate) fn dds_desc(p: &Profile, width: u32, height: u32) -> DdsDesc {
    let srgb = p.srgb_tag();
    DdsDesc {
        width,
        height,
        format: p.format,
        srgb,
        header: resolve_header(p.format, srgb, p.header),
    }
}

/// Note PC4: the signed route rests on the planned analysis, and a stamp is only a size and a date, so a file replaced
/// behind its stamp is found here, before its alpha is encoded as if it were opaque. Saving it again moves the stamp,
/// without which the next plan would reuse the same analysis.
///
/// Note PC6: only a job that claims opaque alpha is held to it. A `data_alpha` job's route takes any alpha, so it is
/// refused only when a complex `_m` lost its source alpha (`prep.alpha_zero`), which its stats could not see; the
/// opaque claim is refused that too, whatever a swizzle then writes. Other routes check nothing, and no texel is read
/// off the signed route.
pub(crate) fn check_opaque(
    prep: &Prepared,
    route: Bc7Route,
    data_alpha: bool,
) -> Result<(), FileError> {
    if route != Bc7Route::PdmSigned {
        return Ok(());
    }
    let opaque = |input: &EncoderInput| match input {
        EncoderInput::Ldr(px) => px.iter().all(|t| t[3] == 255),
        EncoderInput::Hdr(_) | EncoderInput::L16(_) => false,
    };
    // A swizzle can write alpha 1 over the zero, so `alpha_zero` is read apart from the texels.
    if prep.alpha_zero || (!data_alpha && !prep.inputs.iter().all(opaque)) {
        return Err(fail(Stage::Load)(
            "source changed since planning; save it again and re-run".into(),
        ));
    }
    Ok(())
}

/// Encode `prep.inputs[i]` at `prep.dims[prep.first_level + i]`, emitting a `Compress` progress event per mip
/// (`done` 1..=n, carrying `job_key`). `route` is the job's [`crate::encode::route`], decided once per file.
#[allow(
    clippy::too_many_arguments,
    reason = "the encode and its progress event context"
)]
pub(crate) fn encode_levels(
    prep: &Prepared,
    p: &Profile,
    route: Bc7Route,
    data_alpha: bool,
    rdo: bool,
    cancel: &CancelToken,
    rep: &Reporter,
    job_key: &str,
    set: Option<&str>,
    path: Option<&Path>,
) -> Result<Vec<Vec<u8>>, FileError> {
    check_opaque(prep, route, data_alpha)?;
    let ectx = EncodeCtx {
        cancel: Some(cancel.flag()),
        route,
        alpha_zero: prep.alpha_zero,
    };
    let flag = ectx
        .cancel
        .as_ref()
        .expect("the encode has the caller's cancel flag");
    let cancelled = || flag.load(Ordering::Relaxed);
    let active_rdo = if let Some((class, lambda)) = rdo.then(|| rdo::lambda(p)).flatten() {
        debug_assert!(prep.faces == 1);
        let (w, h) = prep.dims[0];
        let layout = rdo::layout(&dds_desc(p, w, h), &prep.dims, p)
            .map_err(|e| fail(Stage::Write)(e.to_string()))?;
        Some((class, rdo::spec(p, class, lambda), layout))
    } else {
        None
    };
    let filter = active_rdo.as_ref().is_some_and(|(class, _, _)| {
        *class == rdo::RdoClass::Bc1Colour && p.encoder.rdo == RdoLevel::Strong
    });
    let total = prep.inputs.len() as u32;
    let mut levels = Vec::with_capacity(prep.inputs.len());
    for (i, (inp, &(w, h))) in prep
        .inputs
        .iter()
        // A six-face preview repeats one chain's dims per face.
        .zip(prep.dims[prep.first_level..].iter().cycle())
        .enumerate()
    {
        let filtered;
        let inp = if filter {
            let EncoderInput::Ldr(px) = inp else {
                unreachable!("BC6H and RGBA16F have no RDO class");
            };
            let pixels = bcrdo::prefilter_bc1_strong_cancellable(px, w, h, cancelled)
                .map_err(|_| FileError::Cancelled)?;
            filtered = EncoderInput::Ldr(pixels);
            &filtered
        } else {
            inp
        };
        let mut level = encode_prepared_level(inp, prep.bc6h.get(i), w, h, p, &ectx)
            .map_err(|_| FileError::Cancelled)?;
        if let Some((_, spec, layout)) = &active_rdo {
            rdo::apply_level(
                &mut level,
                inp,
                w,
                h,
                prep.first_level + i,
                layout,
                spec,
                &cancelled,
            )?;
        }
        levels.push(level);
        rep.emit_job(
            Some(job_key),
            set,
            path,
            EventKind::Progress {
                stage: Stage::Compress,
                done: i as u32 + 1,
                total,
            },
        );
    }
    Ok(levels)
}

/// Convert one file, publish it through `publish::publish` under `claim` from the observation `first` made before
/// encoding, and append its manifest record. Returns `FileResult::NotWritten` when the file found there is not
/// Tessalith's (Note LY). Cancellation is checked between stages and encode bands, last just before the write.
/// A cancelled file never leaves an output behind. Everything that can fail
/// before the output exists (validation of the in-memory DDS bytes, the profile hash, the record)
/// runs before the write; only the manifest append comes after it. When that fails,
/// or anything panics, `tracker.written` gives the caller the write's kind and hash, so it removes a created output
/// whose bytes are still the ones written and keeps a replaced one (spec C4). An output on disk then has its record,
/// or is a replaced one the next run lists as changed; except after a second Ctrl-C: that aborts the process (exit
/// 3) and can leave `.sdc-*.tmp` files, or an output without a record (`OUT-UNKNOWN-EXISTING` on the next run). A
/// failed validation (`passed = false`) is not a failure here: the output is written and recorded.
/// With `req.validate` off the output is not decoded again and its record says `validation.skipped`, unless its
/// sub-type is always validated (`validate::always_validated`, Note LG9). `bc6h` is the run's route names, built once
/// (Note NN).
///
/// Check 3 (`req.low_detail`): a flagged texture is written in full and carries the warning in its report under
/// `Warn`.
///
/// Note RE: with `donors`, an output an earlier one already holds is published from that file's bytes and not
/// compressed. Its sources are still decoded and its mips built where a check of this run reads them (validation, check
/// 3); every other refusal follows from the sources, identities, profile and route the record was matched by.
#[allow(
    clippy::too_many_arguments,
    reason = "one file's whole conversion: the job, request, preset, cancel token, reporter, manifest, claim, first observation, donors and sources from the batch worker, and the tracker its caller reads after a panic, each with a different owner"
)]
pub fn process_file(
    job: &ResolvedJob,
    req: &BatchRequest,
    preset: &PresetRef,
    cancel: &CancelToken,
    rep: &Reporter,
    manifest: &Manifest,
    tracker: &FileTracker,
    claim: &Claim,
    first: Option<Observation>,
    bc6h: &Bc6hMaxNames,
    donors: Option<&Donors>,
    dds_sources: &Sources,
) -> Result<FileResult, FileError> {
    let enter = |st: Stage| tracker.stage.set(st);
    enter(Stage::Load);
    // Test hook (Task 44, `test-hooks` feature only): panic on the named input file to prove per-file panic isolation.
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("SDC_TEST_PANIC_ON")
        .is_some_and(|v| job.input.file_name() == Some(v.as_os_str()))
    {
        panic!("test hook: SDC_TEST_PANIC_ON");
    }
    let p = &job.profile;
    let set = Some(job.set_key.as_str());
    let path = Some(job.input.as_path());
    let key = output_key(&req.output_root, &job.output);
    let stop = || {
        if cancel.is_cancelled() {
            Err(FileError::Cancelled)
        } else {
            Ok(())
        }
    };

    // Only a ratio below the threshold acts; its warning names the base size.
    let flagged = |prep: &Prepared| {
        prep.detail_ratio
            .filter(|r| crate::checks::is_low_detail(*r))
            .map(|r| {
                // dims[0] is the source size only because an eligible job has resize none and no dropped mip.
                let (w, h) = prep.dims[0];
                crate::codes::Warning::new(
                    crate::codes::Code::ChkLowDetail,
                    format!(
                        "mip 0 adds little detail over mip 1 ({r:.2}); a {w}x{h} texture carries about {}x{} of detail",
                        w / 2,
                        h / 2
                    ),
                )
                .with_data(serde_json::json!({ "width": w, "height": h, "ratio": r }))
            })
    };
    let detail = req.low_detail != LowDetailMode::Off;
    let validated = req.validate || always_validated(p.subtype);
    timed_stamps(job)?;
    // The hashes sit between the stamp check and the load: a source that cannot be hashed fails before it is decoded.
    let (source_sha256, sources) = {
        let _span = profile::span(Timing::HashSource);
        let input = sha256_file(&job.input).map_err(|e| fail(Stage::Load)(e.to_string()))?;
        let sources = recorded_sources(job, &input).map_err(fail(Stage::Load))?;
        (input, sources)
    };
    let profile_sha256 = profile_sha256(p).map_err(|e| fail(Stage::Write)(e.to_string()))?;
    stop()?;
    let copy = donors
        .and_then(|d| d.find(job, &profile_sha256, &source_sha256, &sources, cancel))
        .and_then(|donor| Made::copied(donor, p));
    stop()?;
    let decode = copy.is_none() || validated || (detail && low_detail_profile_eligible(p));
    let prep = decode
        .then(|| prepare_stamped(job, cancel, tracker, Keep::Encode, detail))
        .transpose()?;
    let low_detail = prep.as_ref().and_then(flagged);

    // Decided once per file: the encode and the record's `bc7e_fixes` name take this one value (Note NL4).
    let route = crate::encode::route(job);
    let made = match (copy, &prep) {
        (Some(copy), prep) => {
            if let Some(prep) = prep {
                check_opaque(prep, route, job.data_alpha)?;
            }
            copy
        }
        (None, None) => unreachable!("a file without a copy is decoded"),
        (None, Some(prep)) => {
            enter(Stage::Compress);
            let levels = {
                let _span = profile::span(Timing::Encode);
                encode_levels(
                    prep,
                    p,
                    route,
                    job.data_alpha,
                    true,
                    cancel,
                    rep,
                    &key,
                    set,
                    path,
                )?
            };
            enter(Stage::Write);
            let desc = dds_desc(p, prep.dims[0].0, prep.dims[0].1);
            let bytes = {
                let _span = profile::span(Timing::DdsAssemble);
                if prep.faces == 6 {
                    dds_bytes_cube(&desc, &levels)
                } else {
                    dds_bytes(&desc, &levels)
                }
            }
            .map_err(|e| fail(Stage::Write)(e.to_string()))?;
            // Note NN5: the record names the Max BC6H routes this output's mips took.
            let took = |route| prep.bc6h.iter().any(|mip| mip.route == route);
            let (ir, hdr) = (took(Bc6hRoute::MaxValue), took(Bc6hRoute::MaxPeak));
            Made {
                bytes,
                dims: prep.dims[0],
                levels: levels_per_face(prep),
                encoders: EncoderVersions {
                    bc6h_max: (ir || hdr).then(|| bc6h.record_tag(ir, hdr)).flatten(),
                    ..EncoderVersions::current(route)
                },
                engine_version: ENGINE_VERSION.into(),
                engine_commit: engine_commit().into(),
                isa: dispatched_isa().into(),
                copied_from: None,
            }
        }
    };

    // Validate the exact bytes about to be written: `validate` parses them with the engine's DDS reader (spec §5.8).
    // Skipped, it only reads, so the bytes written are the same.
    let mut report = match &prep {
        Some(prep) if validated => {
            enter(Stage::Validate);
            let _span = profile::span(Timing::Validate);
            validate_prepared(&made.bytes, p, prep)
        }
        _ => ValidationReport {
            summary: ValidationSummary::not_run(made.levels),
            warnings: vec![],
        },
    };
    // Test hook (Note DM, `test-hooks` only): record this output's encode-input hash for the encode-version guard.
    #[cfg(feature = "test-hooks")]
    if let (Some(dir), Some(prep), None) = (
        std::env::var_os("SDC_TEST_ENCODE_INPUT_DIR"),
        &prep,
        &made.copied_from,
    ) {
        if let Some(e) = hook_dir_refusal(Path::new(&dir)) {
            panic!("SDC_TEST_ENCODE_INPUT_DIR: {e}");
        }
        let desc = dds_desc(p, made.dims.0, made.dims.1);
        let header =
            crate::dds::header_bytes_with(&desc, made.levels, prep.faces == 6).expect("header");
        let sha256 = encode_input_sha256(&header, prep, p, report.summary.passed);
        let json = serde_json::json!({ "subtype": p.subtype.id(), "sha256": sha256 });
        let file = Path::new(&dir).join(format!("{}.json", key.replace('/', "~")));
        std::fs::write(file, json.to_string()).expect("encode input hook");
    }
    profile::note_job(|| profile::JobNote {
        input: job.input.clone(),
        subtype: p.subtype.id().into(),
        format: p.format.id().into(),
        // The serde name (Note LH4 removed the generic `serde_id`; `AlphaPolicy` has no `id`); profiling only, so the
        // allocation is off the plain path.
        alpha_policy: serde_json::to_value(p.alpha.policy)
            .expect("unit enum serialises as a string")
            .as_str()
            .expect("unit enum serialises as a string")
            .to_owned(),
        packed: job.pack.is_some(),
        baked: job.bake.is_some(),
        width: made.dims.0,
        height: made.dims.1,
        levels: made.levels,
    });
    drop(prep);
    // Note K: the hook fails a validation, so it runs only when one ran.
    #[cfg(feature = "test-hooks")]
    if validated {
        force_validation_failure_for_test(job, &mut report);
    }
    enter(Stage::Write);
    let mut record = {
        let _span = profile::span(Timing::ManifestRecord);
        ManifestRecord {
            schema: MANIFEST_SCHEMA,
            ts: now_rfc3339(),
            engine_version: made.engine_version,
            encode_version: Some(crate::manifest::encode_version(p.subtype).into()),
            engine_commit: made.engine_commit,
            encoders: made.encoders,
            isa: made.isa,
            preset: preset.clone(),
            profile: p.clone(),
            profile_sha256,
            provenance: job.provenance.clone(),
            source: job.input.to_string_lossy().replace('\\', "/"),
            source_sha256,
            sources,
            output: crate::manifest::record_path(&req.output_root, &job.output),
            spelling: Some(ManifestSpelling::Exact),
            validation: report.summary.clone(),
            bc1_model: Some(BC1_ENCODE_ID.into()),
            rdo: crate::rdo::lambda(p).map(|_| crate::rdo::RDO_ENCODE_ID.into()),
            shader: job.shader.clone(),
            // Both set from what `publish` reports below.
            output_stamp: None,
            output_sha256: None,
            copied_from: None,
        }
    };
    stop()?;
    // Again, after the last read of a source or an old file: a source saved since it was hashed would put this output
    // beside the hash of another image, and a later export would take or copy it for that image (Note RE6).
    timed_stamps(job)?;

    // Note PX53: the claim's record alone tells an earlier output; an overwrite answer does not.
    let own = Claim {
        recorded_sha256: claim.recorded_sha256,
        legacy_stamp: if req.manual.is_none() {
            claim.legacy_stamp
        } else {
            None
        },
        ..Claim::default()
    };
    let ours = |sha: &str| crate::publish::judge(&job.output, sha, &own).is_ok();
    if let Some(why) = dds_sources.refuses(&job.output, ours) {
        return Err(fail(Stage::Write)(why));
    }

    let published = {
        let _span = profile::span(Timing::Write);
        crate::publish::publish(&job.output, &made.bytes, claim, first)
            .map_err(|e| fail(Stage::Write)(e.to_string()))?
    };
    drop(made.bytes);
    let (kind, sha256, stamp) = match published {
        Outcome::Done {
            kind,
            sha256,
            stamp,
        } => (kind, sha256, stamp),
        Outcome::NotWritten(nw) => return Ok(FileResult::NotWritten(nw)),
    };
    // Note LY: the hash of the buffer written, never a re-read of the destination. Note Y1: the published file's own
    // stamp, read through a handle on it, so `if-changed` notices any file put there since.
    record.output_sha256 = Some(sha256.clone());
    record.output_stamp = stamp;
    // Review r3 I1: known before the append, so a failure or panic from here on cleans up by kind (`run_one`).
    tracker.written.replace(Some((kind, sha256)));
    {
        let _span = profile::span(Timing::ManifestAppend);
        #[cfg(test)]
        panic_on_append(&job.output);
        manifest.append(&record)
    }
    .map_err(|e| fail(Stage::Write)(format!("manifest {}: {e}", manifest.path().display())))?;
    // `Warn`: listed with the file's warnings only; the record and its validation summary do not carry it.
    report.warnings.extend(low_detail);
    Ok(FileResult::Written(FileOutcome {
        output: job.output.clone(),
        report,
        copied_from: made.copied_from,
    }))
}

/// Outputs whose manifest append panics (unit tests only), keyed by output path so parallel tests never meet.
#[cfg(test)]
pub(crate) static PANIC_ON_APPEND: std::sync::Mutex<Vec<PathBuf>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn panic_on_append(output: &Path) {
    let listed = PANIC_ON_APPEND
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .any(|p| p == output);
    if listed {
        panic!("test hook: the manifest append panics");
    }
}

/// Mips per face: the header's count, and the level count validation expects, on the encode and the check path alike.
fn levels_per_face(prep: &Prepared) -> u32 {
    (prep.inputs.len() / prep.faces) as u32
}

fn validate_prepared(bytes: &[u8], profile: &Profile, prep: &Prepared) -> ValidationReport {
    validate_with_edges(
        &ValidationInput {
            bytes,
            profile,
            encoder_input: Some(&prep.inputs),
            base_coverage: prep.base_coverage,
            source_peak: prep.source_peak,
            expected_levels: Some(levels_per_face(prep)),
        },
        prep.coverage_edges,
    )
}

/// Rebuild the encoder input for a current DDS and append its verdict without writing the DDS.
pub(crate) fn check_in_place(
    job: &ResolvedJob,
    entry: &ManifestEntry,
    cancel: &CancelToken,
    manifest: &Manifest,
) -> Result<ValidationReport, FileError> {
    if cancel.is_cancelled() {
        return Err(FileError::Cancelled);
    }
    let bytes = std::fs::read(&job.output).map_err(|e| fail(Stage::Validate)(e.to_string()))?;
    check_output_stamp(job, entry)?;
    let prep =
        prepare(job, cancel, &FileTracker::default(), Keep::Encode).map_err(|e| match e {
            FileError::Failed(_, msg) => FileError::Failed(Stage::Validate, msg),
            FileError::Cancelled => FileError::Cancelled,
        })?;
    #[cfg_attr(
        not(feature = "test-hooks"),
        allow(
            unused_mut,
            reason = "only the test hook (force_validation_failure_for_test) mutates the report"
        )
    )]
    let mut report = validate_prepared(&bytes, &job.profile, &prep);
    #[cfg(feature = "test-hooks")]
    force_validation_failure_for_test(job, &mut report);
    commit_check(job, entry, &report, cancel, manifest)?;
    Ok(report)
}

fn check_output_stamp(job: &ResolvedJob, entry: &ManifestEntry) -> Result<(), FileError> {
    if SourceStamp::of(&job.output) != entry.output_stamp {
        return Err(FileError::Failed(
            Stage::Validate,
            "the output changed during the run".into(),
        ));
    }
    Ok(())
}

pub(crate) fn commit_check(
    job: &ResolvedJob,
    entry: &ManifestEntry,
    report: &ValidationReport,
    cancel: &CancelToken,
    manifest: &Manifest,
) -> Result<(), FileError> {
    let mut record = entry.raw.clone();
    let fields = record
        .as_object_mut()
        .ok_or_else(|| fail(Stage::Validate)("manifest record is not an object".into()))?;
    fields.insert("validation".into(), serde_json::json!(&report.summary));
    fields.insert("ts".into(), now_rfc3339().into());
    if cancel.is_cancelled() {
        return Err(FileError::Cancelled);
    }
    check_output_stamp(job, entry)?;
    manifest
        .append_raw(entry, fields)
        .map_err(|e| fail(Stage::Validate)(format!("manifest {}: {e}", manifest.path().display())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AlphaCompare, ResizeMode};
    use crate::coverage::passes;
    use crate::ops::tests::{cutout_profile, sparse_cutout};
    use crate::publish::{long_form, needs_long_form, publish_new, NewFile};

    fn unchecked_output(dir: &Path) -> (ResolvedJob, Manifest, ManifestEntry) {
        use crate::api::Engine;
        use crate::config::Target;
        use crate::events::VecSink;
        let input = dir.join("textures/a/stone.png");
        std::fs::create_dir_all(input.parent().unwrap()).unwrap();
        ::image::RgbImage::new(32, 32).save(&input).unwrap();
        let mut req = BatchRequest::new(vec![input], dir.join("out"), Target::Cs);
        req.overrides
            .push(crate::overrides::parse_set("subtype=diffuse").unwrap());
        let rep = Reporter::new(std::sync::Arc::new(VecSink::default()), "check-guards");
        let engine = Engine::new().unwrap();
        let cancel = CancelToken::default();
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let job = plan.jobs[0].clone();
        let manifest = Manifest::at(&plan.request.output_root);
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        let entry = manifest.read().unwrap().into_values().next().unwrap();
        (job, manifest, entry)
    }

    fn line_count(manifest: &Manifest) -> usize {
        std::fs::read_to_string(manifest.path())
            .unwrap()
            .lines()
            .count()
    }

    #[test]
    fn check_in_place_stops_at_its_entry_guards() {
        let dir = tempfile::tempdir().unwrap();
        let (job, manifest, mut entry) = unchecked_output(dir.path());
        let lines = line_count(&manifest);
        entry.output_stamp.as_mut().unwrap().size += 1;
        // Preparing would now fail, so the error identifies the entry guard specifically.
        std::fs::remove_file(&job.input).unwrap();
        let cancel = CancelToken::default();
        assert_eq!(
            check_in_place(&job, &entry, &cancel, &manifest).unwrap_err(),
            FileError::Failed(Stage::Validate, "the output changed during the run".into())
        );
        assert_eq!(line_count(&manifest), lines);
        cancel.cancel();
        std::fs::remove_file(&job.output).unwrap();
        assert_eq!(
            check_in_place(&job, &entry, &cancel, &manifest).unwrap_err(),
            FileError::Cancelled
        );
        assert_eq!(line_count(&manifest), lines);
    }

    #[test]
    fn the_final_guards_stop_the_append() {
        let dir = tempfile::tempdir().unwrap();
        let (job, manifest, entry) = unchecked_output(dir.path());
        let cancel = CancelToken::default();
        let bytes = std::fs::read(&job.output).unwrap();
        let modified = std::fs::metadata(&job.output).unwrap().modified().unwrap();
        let prep = prepare(&job, &cancel, &FileTracker::default(), Keep::Encode).unwrap();
        let report = validate_prepared(&bytes, &job.profile, &prep);
        let lines = line_count(&manifest);
        std::fs::write(&job.output, b"changed").unwrap();
        let changed = commit_check(&job, &entry, &report, &cancel, &manifest);
        assert_eq!(line_count(&manifest), lines, "changed output");
        assert_eq!(
            changed,
            Err(FileError::Failed(
                Stage::Validate,
                "the output changed during the run".into()
            ))
        );
        std::fs::write(&job.output, bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&job.output)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(SourceStamp::of(&job.output), entry.output_stamp);
        let stopped = CancelToken::default();
        stopped.cancel();
        let result = commit_check(&job, &entry, &report, &stopped, &manifest);
        assert_eq!(line_count(&manifest), lines, "cancelled");
        assert_eq!(result, Err(FileError::Cancelled));
        commit_check(&job, &entry, &report, &cancel, &manifest).unwrap();
        assert_eq!(line_count(&manifest), lines + 1);
    }

    /// QA2: a failure reads as its message alone, as the export's Problems row shows `FileFailed`.
    #[test]
    fn file_error_reads_as_text() {
        assert_eq!(
            FileError::Failed(Stage::Load, r"C:\mods\a.png: bad".into()).to_string(),
            r"C:\mods\a.png: bad"
        );
        assert_eq!(FileError::Cancelled.to_string(), "cancelled");
    }

    /// Note HR6: a resized cutout's chain, mip 0 included, is fitted to the source's coverage; without a resize mip 0
    /// is untouched.
    #[test]
    fn a_resized_cutout_keeps_its_source_coverage() {
        let mut p = cutout_profile();
        p.resize = ResizeMode::Half;
        let work = preprocess_with(sparse_cutout(), &p, SourceTransfer::Stored);
        let mut chain = build_chain_with(&work, &p, None);
        let base = apply_coverage(&mut chain, &p, work.alpha_present, work.source_coverage);
        assert_eq!(base, Some(0.125));
        assert_eq!(chain[0].px.len(), 16);
        let pass = chain[0]
            .px
            .iter()
            .filter(|q| passes(crate::analyse::code8(q[3]), 128, AlphaCompare::Ge))
            .count();
        assert_eq!(pass, 2);

        let p = cutout_profile();
        let mut work = preprocess_with(sparse_cutout(), &p, SourceTransfer::Stored);
        // A failing alpha inside the threshold margin (code 126 of 128): a fit of level 0 would push it clear.
        work.img.at_mut(1, 1)[3] = 126.0 / 255.0;
        let mut chain = build_chain_with(&work, &p, None);
        let base = apply_coverage(&mut chain, &p, work.alpha_present, work.source_coverage);
        assert_eq!(base, Some(0.125));
        assert_eq!(chain[0], work.img);
    }

    /// `coverage::tests::uneven()`'s mip 0 tiled to `w` x `h`, with RGB that varies by texel.
    fn uneven_tiled(w: u32, h: u32) -> Rgba32F {
        let mut img = Rgba32F::new(w, h, [0.0; 4]);
        for y in 0..h {
            for x in 0..w {
                *img.at_mut(x, y) = [
                    x as f32 / w as f32,
                    y as f32 / h as f32,
                    0.4,
                    crate::coverage::tests::uneven_alpha(x),
                ];
            }
        }
        img
    }

    #[test]
    fn sampled_single_level_validates_encoder_drift_without_fitting() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("hair.png");
        ::image::RgbaImage::from_fn(64, 64, |x, _| {
            ::image::Rgba([50, 30, 10, 127 + (x % 2) as u8])
        })
        .save(&input)
        .unwrap();
        let plan = crate::mip_quality::plan(
            &input,
            &d.path().join("out"),
            "subtype=diffuse;alpha.policy=cutout;alpha.threshold=127;alpha.compare=gt;format=rgba8;mips.levels=none;mips.coverage_target=sampled",
        );
        let job = &plan.jobs[0];
        let prep = crate::mip_quality::prepare_job(job).unwrap();
        let [EncoderInput::Ldr(px)] = prep.inputs.as_slice() else {
            panic!("expected one LDR level");
        };
        assert!(px
            .iter()
            .enumerate()
            .all(|(i, p)| p[3] == 127 + (i % 2) as u8));
        // Simulate the encoder shifting every 127 to 128, independent of the BC implementation.
        let desc = dds_desc(&job.profile, 64, 64);
        let bytes = dds_bytes(&desc, &[[50, 30, 10, 128].repeat(64 * 64)]).unwrap();
        let report = validate_prepared(&bytes, &job.profile, &prep);
        assert_eq!(report.summary.coverage, [1.0]);
        assert_eq!(prep.base_coverage, Some(0.5));
        assert!(report
            .warnings
            .iter()
            .any(|w| w.code == crate::codes::Code::ValCoverage));
    }

    #[test]
    fn sampled_coverage_uses_the_source_before_resize() {
        let mut p = cutout_profile();
        p.resize = ResizeMode::Half;
        p.mips.coverage_target = crate::config::CoverageTarget::Sampled;
        let mut src = uneven_tiled(8, 8);
        for (i, q) in src.px.iter_mut().enumerate() {
            q[3] = if i % 2 == 0 && i / 8 % 2 == 0 {
                1.0
            } else {
                0.0
            };
        }
        let mask: Vec<_> = src.px.iter().map(|q| crate::analyse::code8(q[3])).collect();
        let target =
            crate::mip_metrics::bilinear_coverage(&mask, 8, 8, p.alpha.threshold, p.alpha.compare);
        assert_ne!(target, 0.25);
        let work = preprocess_with(src, &p, SourceTransfer::Stored);
        assert_eq!(work.source_coverage, Some(target));
        let mut chain = build_chain_with(&work, &p, None);
        assert_eq!(
            apply_coverage(&mut chain, &p, true, work.source_coverage),
            Some(target)
        );
        assert_ne!(chain[0], work.img);
    }

    /// Per level: RGB as bits, and the alpha-test pass count under `p`.
    fn rgb_bits_and_count(l: &Rgba32F, p: &Profile) -> (Vec<[u32; 3]>, usize) {
        let rgb =
            l.px.iter()
                .map(|q| [0, 1, 2].map(|c| q[c].to_bits()))
                .collect();
        let count =
            l.px.iter()
                .filter(|q| {
                    passes(
                        crate::analyse::code8(q[3]),
                        p.alpha.threshold,
                        p.alpha.compare,
                    )
                })
                .count();
        (rgb, count)
    }

    /// Note LX6: `mips.coverage_rank = tent` on a cutout diffuse planned and prepared end to end (the working chain
    /// kept): RGB of every level is bit-identical, every level passes as many texels, and the alpha moves on at least
    /// one level. Catches a key that never reaches the pipeline's fit, or a fit that touches RGB.
    #[test]
    fn coverage_rank_tent_changes_only_the_alpha() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("leaf.png");
        let img = uneven_tiled(32, 8);
        ::image::RgbaImage::from_fn(32, 8, |x, y| {
            ::image::Rgba(img.at(x, y).map(|v| (v * 255.0).round() as u8))
        })
        .save(&input)
        .unwrap();
        let prepared = |out: &str, sets: &str| {
            let plan = crate::mip_quality::plan(&input, &d.path().join(out), sets);
            let job = plan.jobs.into_iter().next().unwrap();
            let prep = crate::mip_quality::prepare_job(&job).unwrap();
            (job.profile, prep)
        };
        let base = "subtype=diffuse;alpha.policy=cutout";
        let (p, off) = prepared("off", base);
        let (q, on) = prepared("on", &format!("{base};mips.coverage_rank=tent"));
        use crate::config::{CoverageRank, MipEdge};
        assert_eq!(p.mips.coverage_rank, CoverageRank::Box);
        assert_eq!(q.mips.coverage_rank, CoverageRank::Tent);
        assert_eq!(q.mips.edge, MipEdge::Wrap);
        assert!(q.coverage_enabled());
        let dims = [(32, 8), (16, 4), (8, 2), (4, 1), (2, 1), (1, 1)];
        for prep in [&off, &on] {
            assert_eq!(prep.first_level, 0);
            let got: Vec<(u32, u32)> = prep.chain.iter().map(|l| (l.width, l.height)).collect();
            assert_eq!(got, dims);
        }
        assert_eq!(off.base_coverage, Some(3.0 / 8.0));
        assert_eq!(on.base_coverage, off.base_coverage);
        let mut moved = 0;
        for (i, (a, b)) in off.chain.iter().zip(&on.chain).enumerate() {
            assert_eq!(
                rgb_bits_and_count(a, &p),
                rgb_bits_and_count(b, &q),
                "level {i}"
            );
            moved += usize::from(a.px.iter().zip(&b.px).any(|(x, y)| x[3] != y[3]));
        }
        assert!(moved > 0, "the key moved no alpha");
    }

    /// Note LX6 (pre-check): ranking goes through the same coverage predicate, so `blend` on a BC1 with one-bit alpha,
    /// which preserves coverage, is ranked too, and `apply_coverage` still returns mip 0's coverage. Catches a
    /// dispatch that lists only `cutout` and `cutout_blend`.
    #[test]
    fn coverage_rank_tent_reaches_a_bc1_one_bit_blend() {
        let mut p = cutout_profile();
        p.alpha.policy = crate::config::AlphaPolicy::Blend;
        p.format = Format::Bc1;
        p.encoder.bc1_alpha = true;
        assert!(p.coverage_enabled());
        let work = preprocess_with(uneven_tiled(32, 8), &p, SourceTransfer::Stored);
        let boxed = build_chain_with(&work, &p, None);
        let mut off = boxed.clone();
        let base = apply_coverage(&mut off, &p, work.alpha_present, work.source_coverage);
        p.mips.coverage_rank = crate::config::CoverageRank::Tent;
        let mut on = boxed.clone();
        assert_eq!(
            apply_coverage(&mut on, &p, work.alpha_present, work.source_coverage),
            base
        );
        assert_eq!(base, Some(3.0 / 8.0));
        let mut moved = 0;
        for (i, (a, b)) in off.iter().zip(&on).enumerate() {
            assert_eq!(
                rgb_bits_and_count(a, &p),
                rgb_bits_and_count(b, &p),
                "level {i}"
            );
            moved += usize::from(a != b);
        }
        assert!(moved > 0, "a BC1 one-bit blend was not ranked");
        p.mips.coverage_target = crate::config::CoverageTarget::Sampled;
        // A centred threshold makes 130/125 interpolate like 255/0. Here both
        // the source reference and the choice of k depend on one-bit storage.
        p.alpha.threshold = 170;
        let mut src = uneven_tiled(32, 8);
        for (i, q) in src.px.iter_mut().enumerate() {
            q[3] = if i % 2 == 0 && i / 32 % 2 == 0 {
                0.9
            } else {
                0.4
            };
        }
        let work = preprocess_with(src, &p, SourceTransfer::Stored);
        let mut fitted = build_chain_with(&work, &p, None);
        let target = apply_coverage(&mut fitted, &p, true, None).unwrap();
        let codes = |l: &Rgba32F| {
            let EncoderInput::Ldr(px) = crate::quantize::to_encoder_input(l, &work, &p) else {
                panic!()
            };
            let a: Vec<_> = px.iter().map(|q| q[3]).collect();
            crate::mip_metrics::bilinear_coverage(
                &a,
                l.width,
                l.height,
                p.alpha.threshold,
                p.alpha.compare,
            )
        };
        let base = codes(&fitted[0]);
        assert_eq!(base, 1. / 16.);
        assert_eq!((target, codes(&fitted[1])), (base, base));

        // A wrong reference and wrong trial codes can cancel. Also test the
        // lower level with the binary reference supplied independently (HR6).
        let mut resized = build_chain_with(&work, &p, None);
        apply_coverage(&mut resized, &p, true, Some(base));
        assert_eq!(codes(&resized[1]), base);
    }

    /// A folder under `root` deep enough that a file in it has a full path over MAX_PATH (260 characters), built
    /// from 60-character parts so the length does not depend on TEMP (Note LC3).
    fn past_max_path(root: &Path) -> PathBuf {
        let mut dir = std::path::absolute(root).unwrap();
        while dir.as_os_str().len() < 265 {
            dir.push("x".repeat(60));
        }
        dir
    }

    /// Note LV1: the long form normalises a drive path before its `\\?\`, gives a UNC path `\\?\UNC\`, keeps a
    /// verbatim or device path, and makes a relative path absolute.
    #[cfg(windows)]
    #[test]
    fn the_long_form_keeps_each_kind_of_path() {
        let long = |p: &str| long_form(Path::new(p)).unwrap();
        assert_eq!(long("C:/out/./a/../b.dds"), Path::new(r"\\?\C:\out\b.dds"));
        assert_eq!(
            long(r"\\server\share\out\b.dds"),
            Path::new(r"\\?\UNC\server\share\out\b.dds")
        );
        assert_eq!(long(r"\\?\C:\out\b.dds"), Path::new(r"\\?\C:\out\b.dds"));
        assert_eq!(long(r"\\.\pipe\x"), Path::new(r"\\.\pipe\x"));
        // A relative path is made absolute from the current directory, whatever form that has.
        let rel = long("b.dds");
        let want = long_form(&std::env::current_dir().unwrap().join("b.dds")).unwrap();
        assert_eq!(rel, want);
        let cwd = std::env::current_dir().unwrap();
        if matches!(cwd.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        {
            assert_eq!(rel, Path::new(&format!(r"\\?\{}\b.dds", cwd.display())));
        } else {
            eprintln!("skipped the drive-form check: the current directory is not a drive path");
        }
    }

    /// A folder of exactly `len` characters under `root` (parts of at most 60 characters).
    fn dir_of_len(root: &Path, len: usize) -> PathBuf {
        let mut dir = std::path::absolute(root).unwrap();
        assert!(dir.as_os_str().len() + 2 <= len, "{}", dir.display());
        while dir.as_os_str().len() < len {
            // Each part is at least 1 character: never leave a gap of 1 that only a separator could fill.
            let left = len - dir.as_os_str().len();
            let part = if left == 62 { 59 } else { (left - 1).min(60) };
            dir.push("x".repeat(part));
        }
        assert_eq!(dir.as_os_str().len(), len);
        dir
    }

    /// Note LV1: the long form is added only where the folder, the output or its temp file reaches the legacy limit.
    #[test]
    fn the_long_form_is_only_for_paths_near_the_limit() {
        let d = tempfile::tempdir().unwrap();
        let short = d.path().join("out");
        assert!(!needs_long_form(&short, &short.join("a.dds")).unwrap());
        // A folder of 243: the temp (243 + 16 = 259) still fits.
        let dir = dir_of_len(d.path(), 243);
        assert!(!needs_long_form(&dir, &dir.join("a.dds")).unwrap());
        // 244: the output is 250, but the temp is 260.
        let dir = dir_of_len(d.path(), 244);
        assert!(dir.join("a.dds").as_os_str().len() < 260);
        assert!(needs_long_form(&dir, &dir.join("a.dds")).unwrap());
        // A long file name in a short folder reaches the file limit.
        let name = "n".repeat(250);
        assert!(needs_long_form(&short, &short.join(name)).unwrap());
    }

    /// Note LV1: an output under MAX_PATH whose temp file in the same folder reaches it is written, and leaves no temp.
    #[test]
    fn a_new_dds_whose_temp_path_reaches_max_path_is_written() {
        let d = tempfile::tempdir().unwrap();
        let dir = dir_of_len(d.path(), 245);
        let path = dir.join("a.dds");
        assert!(path.as_os_str().len() < 260, "{}", path.display());
        assert!(matches!(
            publish_new(&path, b"first").unwrap(),
            NewFile::Created(Some(_))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    /// Note LV1: a write that fails on a short path names the path as given, never in the `\\?\` form.
    #[test]
    fn a_failed_write_on_a_short_path_names_no_verbatim_path() {
        // The temp cannot be created in the output folder: everyone is denied creating files there.
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir(&out).unwrap();
        let icacls = |flag: &str, rule: &str| {
            std::process::Command::new("icacls")
                .arg(&out)
                .arg(flag)
                .arg(rule)
                .output()
                .is_ok_and(|o| o.status.success())
        };
        if !icacls("/deny", "*S-1-1-0:(WD,AD)") {
            eprintln!("skipped: icacls could not deny file creation");
            return;
        }
        let path = out.join("a.dds");
        let r = publish_new(&path, b"x");
        icacls("/remove:d", "*S-1-1-0");
        let e = r.expect_err("the denied folder takes no new file");
        assert!(!e.to_string().contains(r"\\?\"), "{e}");
        // The message names the destination as given (review I4).
        let given = format!("{}: ", path.display());
        assert!(e.to_string().starts_with(&given), "{e}");
    }

    /// Note LV1: a new DDS whose full path is over MAX_PATH is written, a second write to it is still a skip that
    /// keeps the first bytes, and no temp file is left.
    #[test]
    fn a_new_dds_past_max_path_is_written_and_never_replaced() {
        let d = tempfile::tempdir().unwrap();
        let path = past_max_path(d.path()).join("stone.dds");
        assert!(path.as_os_str().len() > 260, "{}", path.display());
        assert!(matches!(
            publish_new(&path, b"first").unwrap(),
            NewFile::Created(Some(_))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert_eq!(publish_new(&path, b"second").unwrap(), NewFile::Exists);
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [std::ffi::OsString::from("stone.dds")]);
    }

    /// Note LV1: a convert from a short input writes its output and manifest record under an output folder whose
    /// files are over MAX_PATH, and a changed source then replaces that output.
    #[test]
    fn a_convert_writes_and_replaces_an_output_past_max_path() {
        use crate::api::Engine;
        use crate::config::Target;
        use crate::events::{EventKind, VecSink};
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("stone.png");
        ::image::RgbImage::new(32, 32).save(&input).unwrap();
        let out = past_max_path(d.path());
        let run = || {
            let mut req = BatchRequest::new(vec![input.clone()], out.clone(), Target::Cs);
            req.overrides
                .push(crate::overrides::parse_set("subtype=diffuse").unwrap());
            let sink = std::sync::Arc::new(VecSink::default());
            let rep = Reporter::new(sink.clone(), "long-paths");
            let engine = Engine::new().unwrap();
            let cancel = CancelToken::default();
            let plan = engine.plan(req, &rep, &cancel).unwrap();
            let output = plan.jobs[0].output.clone();
            let summary = engine.run(plan, &rep, &cancel).unwrap();
            let failures: Vec<String> = sink
                .take()
                .into_iter()
                .filter_map(|e| match e.kind {
                    EventKind::FileFailed { error, .. } => Some(error),
                    _ => None,
                })
                .collect();
            assert_eq!(summary.converted, 1, "{failures:?}");
            output
        };
        let output = run();
        assert!(output.as_os_str().len() > 260, "{}", output.display());
        let first = std::fs::read(&output).unwrap();
        ::image::RgbImage::from_pixel(32, 32, ::image::Rgb([200, 40, 10]))
            .save(&input)
            .unwrap();
        assert_eq!(run(), output);
        assert_ne!(std::fs::read(&output).unwrap(), first);
        assert_eq!(Manifest::at(&out).load().unwrap().len(), 1);
    }

    /// `prepare` of a 32x32 complex `_m` with `sets` applied; its source has an alpha channel when `alpha` is true.
    fn prepared_m(dir: &Path, alpha: bool, sets: &[&str]) -> Prepared {
        use crate::api::Engine;
        use crate::config::Target;
        use crate::events::VecSink;
        let input = dir.join("textures/a/iron_m.png");
        std::fs::create_dir_all(input.parent().unwrap()).unwrap();
        if alpha {
            ::image::RgbaImage::from_fn(32, 32, |x, y| {
                ::image::Rgba([x as u8 * 7, y as u8 * 5, 90, 10 + (x + y) as u8 * 3])
            })
            .save(&input)
            .unwrap();
        } else {
            ::image::RgbImage::new(32, 32).save(&input).unwrap();
        }
        let mut req = BatchRequest::new(vec![input], dir.join("out"), Target::Cs);
        for s in ["file:**/iron_m.png.subtype=complex_material"]
            .into_iter()
            .chain(sets.iter().copied())
        {
            req.overrides.push(crate::overrides::parse_set(s).unwrap());
        }
        let rep = Reporter::new(std::sync::Arc::new(VecSink::default()), "alpha-zero");
        let plan = Engine::new()
            .unwrap()
            .plan(req, &rep, &CancelToken::default())
            .unwrap();
        let job = &plan.jobs[0];
        prepare(
            job,
            &CancelToken::default(),
            &FileTracker::default(),
            Keep::Encode,
        )
        .unwrap()
    }

    /// Note PC6: `check_opaque` guards the opaque claim only. A `_m` with no source alpha and parallax on writes alpha 0
    /// at every level (`alpha_zero`), so no level is opaque. On the signed route an opaque-claim job refuses it, a data
    /// job refuses it as `alpha_zero` does, and another route or a data job without `alpha_zero` is let through.
    /// Catches the opaque check left on a data job, the `alpha_zero` refusal dropped or run on every route.
    #[test]
    fn check_opaque_guards_the_opaque_claim_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut prep = prepared_m(
            dir.path(),
            false,
            &["file:**/iron_m.png.alpha.parallax=true"],
        );
        assert!(prep.alpha_zero);
        let changed = "source changed since planning; save it again and re-run";
        let refused =
            |r: Result<(), FileError>| matches!(r, Err(FileError::Failed(_, e)) if e == changed);
        let signed = Bc7Route::PdmSigned;
        assert!(refused(check_opaque(&prep, signed, false)), "opaque claim");
        assert!(refused(check_opaque(&prep, signed, true)), "alpha_zero");
        for route in [Bc7Route::Pdm, Bc7Route::Std] {
            assert!(check_opaque(&prep, route, true).is_ok(), "{route:?}");
            assert!(check_opaque(&prep, route, false).is_ok(), "{route:?}");
        }
        prep.alpha_zero = false;
        assert!(
            check_opaque(&prep, signed, true).is_ok(),
            "data, not alpha_zero"
        );
        assert!(refused(check_opaque(&prep, signed, false)), "opaque claim");
    }

    /// Note NU2 (guard): a source with alpha keeps it as height under parallax on; no alpha-0 route.
    #[test]
    fn a_parallax_on_m_with_source_alpha_takes_no_route() {
        let dir = tempfile::tempdir().unwrap();
        let prep = prepared_m(
            dir.path(),
            true,
            &["file:**/iron_m.png.alpha.parallax=true"],
        );
        assert!(!prep.alpha_zero);
        let dir = tempfile::tempdir().unwrap();
        let prep = prepared_m(
            dir.path(),
            false,
            &["file:**/iron_m.png.alpha.parallax=true"],
        );
        assert!(
            prep.alpha_zero,
            "the control: no source alpha takes the route"
        );
    }

    /// Note NU2 (guard): `alpha.policy = remove` writes alpha 255, so a no-alpha `_m` takes no route.
    #[test]
    fn a_removed_alpha_m_takes_no_route() {
        let dir = tempfile::tempdir().unwrap();
        let prep = prepared_m(
            dir.path(),
            false,
            &["file:**/iron_m.png.alpha.policy=remove"],
        );
        assert!(!prep.alpha_zero);
    }

    /// The encode-input hook refuses a folder inside a protected root, one that does not exist yet and a `..` path
    /// included, and accepts its own temp folder. Catches a check that canonicalises only what exists.
    #[test]
    fn the_encode_input_hook_refuses_a_protected_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("sdc");
        std::fs::create_dir(&root).unwrap();
        let roots = [hook_resolve(&root)];
        assert!(hook_dir_refusal_in(&root.join("new").join("dir"), &roots).is_some());
        assert!(hook_dir_refusal_in(&tmp.path().join("other/../SDC/x"), &roots).is_some());
        assert!(hook_dir_refusal_in(&tmp.path().join("sdc2"), &roots).is_none());
        assert!(hook_dir_refusal_in(&tmp.path().join("sdc/../hooks"), &roots).is_none());
    }
}
