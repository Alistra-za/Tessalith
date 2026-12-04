//! Batch manifest (spec §3.6): one JSON Lines file per output root, last record per output wins.
use crate::config::{NormalMips, Profile, RawMap, Subtype};
use crate::presets::{PresetFile, PresetRegistry, Provenance};
use crate::profile::{self, Stage as Timing};
use crate::validate::ValidationSummary;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{self, BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub use crate::events::now_rfc3339;

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The newest released engine version. The release commit sets it to [`ENGINE_VERSION`]; the encode-version guard
/// accepts a changed hash only for an arm bumped in the current, unreleased cycle.
pub const RELEASED_ENGINE_VERSION: &str = "3.2.0";

/// The engine version in which each sub-type's output last changed. Set an arm to the current `ENGINE_VERSION` in
/// the same commit that changes that type's output bytes or validation verdict. Bumping the engine version moves
/// only the arms written as `ENGINE_VERSION`; every other arm is a literal and stays. 2.0.0 re-encodes everything once, so every type started on one version (Note FM9); the arms for
/// `skin_wet`, `skin_detail`, `rmaos`, `skin_rfaos` and the complex `_m` have moved to 3.0.0 (the 2.1 work ships in 3.0, Note HW1), and with Note HR6
/// `diffuse`, `pbr_albedo`, `ui_sky` and `skin_albedo`; `pbr_emissive` and `hdr_sky` moved to the current version
/// with the BC6H kernel fixes (Note LO) and moved again with ISPC TC patch 0007 (Note LT); `msn` and `skin_wet` moved
/// to the current version with the per-type BC7 settings (Note LR); the colour types that can reach Kaiser moved to
/// the current version with its texel-mean taps (Note LX8). Those moves shipped in 3.2.0. In 3.3 every colour type but
/// the cubemap moves to the current version with FMT-BC6H-SOURCE (Note NC2). These colour types and `hdr_sky` share
/// the 3.3.0 arm for the BC6H Max refinement (Note NG5), including outputs written earlier on the unreleased 3.3.0
/// branch. No `_` arm: a new `Subtype` fails to compile until it gets one.
/// An output whose record names an older arm is kept by `if-changed` unless the run's `--ev` covers it (Note JA).
pub const fn encode_version(st: Subtype) -> &'static str {
    match st {
        Subtype::GenericData
        | Subtype::Envmask
        | Subtype::Flow
        | Subtype::Height
        | Subtype::MsnSpecular
        | Subtype::GenericTwoChannel
        | Subtype::SkinSk
        | Subtype::ProjectedNoise
        | Subtype::ComplexGrass
        | Subtype::Cubemap
        | Subtype::Gray => "2.0.0",
        // The built-in BC6H types: ISPC TC patch 0004 changed BC6H bytes (Note LO) and patch 0007 changes them again
        // (Note LT), so they followed the version until 3.2.0 named it. A pbr_emissive written as BC7 is reported as an
        // older encode too (ruling BC6H-Q1); `--ev --property bc6h_uf16` re-encodes only the BC6H outputs.
        // shortcut: a format = "bc6h_uf16" set by hand on any other sub-type is not marked. If that is reported, add a
        // BC6H-scoped `ispctc_patch` tag compared like `rgbcx_patch` (in api::currency) instead of moving more arms.
        // 3.3: MaxPeak uses the L5 base plus Rust peak refinement for HDR sky (Note NG).
        Subtype::HdrSky => ENGINE_VERSION,
        // 3.3: BC6H on a colour map needs a 16-bit or deeper source without alpha (FMT-BC6H-SOURCE, Note NC2), which
        // changes the validation verdict of every colour sub-type but the cubemap, whose BC6H stays refused.
        // BC6H Max also uses Rust refinement on these types, with L7 for in-range sRGB mips and L5 otherwise (Note NG).
        // Before that, `pbr_emissive` was on 3.2.0 with `hdr_sky` (above), and the other ten were on 3.2.0 because
        // Kaiser's taps became the kernel's mean over each source texel (Note LX8): each can reach Kaiser (sRGB colour
        // through the polyphase chain or a down-resize; `ui_sky` through a resize even with mips off). The cubemap's
        // faces use their own area resize, and complex grass falls back or is rejected before Kaiser. `diffuse`,
        // `pbr_albedo`, `ui_sky` and `skin_albedo` were on 3.0.0 before that, where a resized cutout began to be
        // fitted to its source's coverage (Note HR6): the sub-types a built-in layer can make a cutout (the mesh
        // layer and alpha suggestion, `alpha_from_mesh`; the hair shader).
        // shortcut: a hand-written cutout on any other sub-type that is also resized keeps its old bytes under
        // if-changed; move that arm if it is ever reported (Note HR6).
        Subtype::PbrEmissive
        | Subtype::Diffuse
        | Subtype::PbrAlbedo
        | Subtype::UiSky
        | Subtype::SkinAlbedo
        | Subtype::LandscapeDiffuse
        | Subtype::Glow
        | Subtype::SubsurfaceTint
        | Subtype::BacklightTint
        | Subtype::PbrSubsurface
        | Subtype::PbrFuzz => ENGINE_VERSION,
        // 3.2: `sdc-base` gives these the per-type BC7 flat tolerance (Note LR, LR8), which changes their profile hash
        // and may change their BC7 bytes. Every other type it sets that for is on `ENGINE_VERSION` below already.
        Subtype::Msn | Subtype::SkinWet => "3.2.0",
        // XY-only normal outputs need unit directions even with Keep (Note LA7).
        Subtype::DetailNormal => "3.2.0",
        // Advanced Skin detail needs a unit base even with Keep (Note LA6).
        Subtype::SkinDetail => "3.2.0",
        // Keep carries authored normal length and bakes angular spread (Note LA). 3.2 also gives these, and the two
        // above, the per-type BC7 settings (Note LR, LR8).
        Subtype::Normal
        | Subtype::LandscapeNormal
        | Subtype::PbrNormal
        | Subtype::CoatNormal
        | Subtype::Rmaos
        | Subtype::SkinRfaos
        | Subtype::ComplexMaterial => "3.2.0",
    }
}

/// The `schema` written into every [`ManifestRecord`]. `load` keeps records of a newer schema as raw entries
/// (see [`ManifestEntry::is_newer_schema`]) instead of interpreting them.
pub const MANIFEST_SCHEMA: u32 = 2;

/// The vendored bc7e patch 0001 as built into `encoders-sys`; hashed for the manifest's `bc7e_patch` tag on every
/// format. `vendor/**` is `-text` in `.gitattributes`, so the bytes do not depend on the checkout.
const BC7E_PATCH: &[u8] =
    include_bytes!("../../encoders-sys/vendor/bc7e/patches/0001-exact-opaque-alpha.patch");

/// bc7e patch 0005, which changes BC7 bytes; hashed whole (its `index` line included) into the BC7-only tag
/// `bc7e_fixes` (Note LR).
const BC7E_FIXES: &[u8] =
    include_bytes!("../../encoders-sys/vendor/bc7e/patches/0005-bc7e-fixes.patch");

/// The SHA-256 of the patched vendored `rgbcx.h` followed by `rgbcx.cpp` (the patches were applied in place, so both
/// files were hashed, header first; DECISIONS T13), frozen: the `rgbcx_patch` tag's hash. The C++ left the build
/// after commit e2423519, whose `rgbcx_digest_matches_the_vendored_files` checked this value against the files;
/// `api::tests::a_record_with_todays_tag_is_current` keeps a record carrying the tag current.
pub const RGBCX_DIGEST: &str = "14b2900111525b03f1fec6c3d1ae2df6e0024ab34818e3da6dd9dc035f963135";

/// Git commit of the source tree at build time (12 hex digits, plus `-dirty` when tracked files had uncommitted
/// changes when the build script last ran), or `unknown` (no git, or not a checkout; see `build.rs`).
pub fn engine_commit() -> &'static str {
    env!("SDC_GIT_COMMIT")
}

/// The instruction set bc7e and the texture compressor run at on this CPU. The name comes from `encoders-sys`,
/// which owns the choice of ISPC target.
pub fn dispatched_isa() -> &'static str {
    encoders_sys::ispc_target().name()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EncoderVersions {
    pub bc7enc_rdo: String,
    pub ispctc: String,
    pub ispc: String,
    /// `<patch name>@sha256:<hash of the patch file>`; `None` when the vendored bc7e is unpatched.
    pub bc7e_patch: Option<String>,
    /// `<patch name>@sha256:<hash of the patched rgbcx.h and rgbcx.cpp>`; `None` before the patch, so BC3/BC4/BC5 re-encode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rgbcx_patch: Option<String>,
    /// `<patch name>@sha256:<hash of the patch file>`; `None` before patch 0005, so BC7 outputs written before it
    /// re-encode under `--ev`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bc7e_fixes: Option<String>,
}

impl EncoderVersions {
    pub fn current() -> Self {
        let v = encoders_sys::versions();
        EncoderVersions {
            bc7enc_rdo: v.bc7enc_rdo.into(),
            ispctc: v.ispctc.into(),
            ispc: v.ispc.into(),
            rgbcx_patch: v
                .rgbcx_patch
                .map(|name| format!("{name}@sha256:{RGBCX_DIGEST}")),
            bc7e_patch: v
                .bc7e_patch
                .map(|name| format!("{name}@sha256:{}", hex::encode(Sha256::digest(BC7E_PATCH)))),
            bc7e_fixes: v
                .bc7e_fixes
                .map(|name| format!("{name}@sha256:{}", hex::encode(Sha256::digest(BC7E_FIXES)))),
        }
    }
}

/// The preset that resolved a file. For a file matched by a suffix alias this is the alias preset, with
/// `alias_chain` holding its full inheritance chain, root base first, so a reader can tell which presets
/// contributed. Empty for a file resolved by the batch preset's own chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PresetRef {
    pub id: String,
    pub version: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alias_chain: Vec<String>,
}

impl PresetRef {
    /// `id`'s version and hash from `registry`. Pass the `PresetRegistry::alias_chain` chain for an aliased file.
    /// `None` when `id` is not in the registry.
    pub fn for_preset(
        registry: &PresetRegistry,
        id: &str,
        alias_chain: Option<&[&PresetFile]>,
    ) -> Option<Self> {
        Some(PresetRef {
            id: id.to_string(),
            version: registry.get(id)?.version.clone(),
            sha256: registry.sha256(id)?,
            alias_chain: alias_chain
                .map(|c| c.iter().map(|p| p.id.clone()).collect())
                .unwrap_or_default(),
        })
    }
}

/// One source file of a record: its path and SHA-256. A recipe built from several sources (`_rmaos`, `_p`) lists
/// them all so `if-changed` can re-encode when any of them changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceRef {
    pub path: String,
    pub sha256: String,
    /// The raw-map role this source fills in a packed output (DECISIONS N7). Absent in schema-1 records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<RawMap>,
    /// The source is stored inverted (a gloss map in a roughness channel).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// The `_n` a roughness member baked its variance from (DECISIONS R12): the SHA-256 of its decode settings and
    /// level shift (`BakeJob::identity_sha256`). Absent on every other source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bake: Option<String>,
    /// Track A (DECISIONS Note CN12): a derived job's source, with the job's `DeriveJob::identity_sha256`. Absent on
    /// every other source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derive: Option<String>,
    /// The slots that source fills in a derived job (`albedo`, `rough+metal+ao`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derive_role: Option<String>,
    /// The face (`posx` .. `negz`) a six-file cube's source fills (DECISIONS DS8). Absent on every other source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cube_face: Option<String>,
    /// Note DY: a helper that fills this output's alpha (`FillJob::identity`, `a:r`, `a:luma:inv`), or a packed
    /// source's explicit `helper.read` (`read:g`) and the channels it feeds (`ch:ba`, `pack::source_fill`), with the
    /// inverted ones when only some are (`ch:ra,inv:r`, Note HS3). Absent on every other source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
}

impl SourceRef {
    /// `path` ('/'-separated, as the record's `source`) and its SHA-256; no role.
    pub fn of(path: &Path) -> io::Result<SourceRef> {
        Ok(SourceRef {
            path: path.to_string_lossy().replace('\\', "/"),
            sha256: sha256_file(path)?,
            role: None,
            invert: false,
            bake: None,
            derive: None,
            derive_role: None,
            cube_face: None,
            fill: None,
        })
    }

    /// A helper that fills this output's alpha, with its `FillJob::identity` (Note DY).
    pub fn of_fill(path: &Path, identity: String) -> io::Result<SourceRef> {
        Ok(SourceRef {
            fill: Some(identity),
            ..SourceRef::of(path)?
        })
    }

    /// A packed output's source with the role it fills (DECISIONS N7).
    pub fn of_pack(path: &Path, role: RawMap, invert: bool) -> io::Result<SourceRef> {
        Ok(SourceRef {
            role: Some(role),
            invert,
            ..SourceRef::of(path)?
        })
    }

    /// The `_n` a roughness member bakes from, with its bake identity (DECISIONS R12).
    pub fn of_bake(path: &Path, identity: String) -> io::Result<SourceRef> {
        Ok(SourceRef {
            bake: Some(identity),
            ..SourceRef::of(path)?
        })
    }

    /// A derived job's source, with the slots it fills and the job's identity (Note CN12).
    pub fn of_derive(path: &Path, role: &str, identity: String) -> io::Result<SourceRef> {
        Ok(SourceRef {
            derive: Some(identity),
            derive_role: Some(role.into()),
            ..SourceRef::of(path)?
        })
    }

    /// One face file of a six-file cube, with its face name (`posx` .. `negz`, DECISIONS DS8).
    pub fn of_cube(path: &Path, face: usize) -> io::Result<SourceRef> {
        Ok(SourceRef {
            cube_face: Some(crate::cube::FACES[face].into()),
            ..SourceRef::of(path)?
        })
    }
}

/// Every recorded source of `job`, in record order: the pack sources, a derived job's sources, a six-file cube's
/// faces, the baked `_n`, then the helper that fills the alpha. `process_file` records this list and `if-changed`
/// compares against it (`api::current_sources`), so the two never drift. Empty for an ordinary file; the error is
/// `"<path>: <io error>"` for the first source that cannot be hashed.
pub(crate) fn recorded_sources(job: &crate::policy::ResolvedJob) -> Result<Vec<SourceRef>, String> {
    fn at(p: &Path) -> impl FnOnce(io::Error) -> String + '_ {
        move |e| format!("{}: {e}", p.display())
    }
    // Spec §6.4 "Provenance": a packed output records every source (its first source is `job.input`, Note M8).
    let mut sources = match &job.pack {
        Some(pk) => pk
            .sources
            .iter()
            .map(|s| {
                let invert = crate::pack::invert_of(pk, &s.path);
                Ok(SourceRef {
                    fill: Some(crate::pack::source_fill(pk, s)),
                    ..SourceRef::of_pack(&s.path, s.role, invert).map_err(at(&s.path))?
                })
            })
            .collect::<Result<Vec<_>, String>>()?,
        None => vec![],
    };
    // Note CN12: a derived output records every file it read, with its slots and the job's identity.
    if let Some(dj) = &job.derive {
        let identity = dj.identity_sha256();
        for s in &dj.sources {
            sources.push(
                SourceRef::of_derive(&s.path, &s.role, identity.clone()).map_err(at(&s.path))?,
            );
        }
    }
    // DECISIONS DS8: a six-file cube records every face, in face order (`source_sha256` covers a one-file cube).
    for s in job
        .cube
        .iter()
        .filter(|c| c.sources.len() > 1)
        .flat_map(|c| &c.sources)
    {
        sources.push(SourceRef::of_cube(&s.path, s.face.unwrap_or(0)).map_err(at(&s.path))?);
    }
    // DECISIONS R12: the baked `_n`, with the identity of its decode settings.
    if let Some(b) = &job.bake {
        sources.push(SourceRef::of_bake(&b.normal, b.identity_sha256()).map_err(at(&b.normal))?);
    }
    // Note DY: the helper that fills the alpha, with its read and invert, so `if-changed` re-encodes on either.
    if let Some(f) = &job.fill {
        sources.push(SourceRef::of_fill(&f.source.path, f.identity()).map_err(at(&f.source.path))?);
    }
    Ok(sources)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ManifestRecord {
    pub schema: u32,
    /// RFC 3339, UTC.
    pub ts: String,
    pub engine_version: String,
    /// The `encode_version` of `profile.subtype` when this output was written; absent in records written by 1.x engines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encode_version: Option<String>,
    pub engine_commit: String,
    pub encoders: EncoderVersions,
    pub isa: String,
    pub preset: PresetRef,
    pub profile: Profile,
    pub profile_sha256: String,
    pub provenance: BTreeMap<String, Provenance>,
    pub source: String,
    pub source_sha256: String,
    /// Every source of a multi-source recipe, then the `_n` a roughness member baked from (DECISIONS R12); empty for a
    /// single-source output that does not bake (`source` is then the only one).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRef>,
    /// The canonical key from [`output_key`].
    pub output: String,
    pub validation: ValidationSummary,
    /// The BC1 target ([`BC1_ENCODE_ID`]) that rgbcx encoded the BC1 colour blocks for (BC1 and BC3). 1.x records hold
    /// the decoder model the batch chose; `None` in records written before the field existed.
    #[serde(default)]
    pub bc1_model: Option<String>,
    /// The set's shader and why (M6 spec §4.4); `None` in records written before shaders existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<crate::shader::ShaderPick>,
    /// Size and mtime of the output as written (audit 5, DECISIONS Note Y1); `None` in records written before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_stamp: Option<crate::policy::SourceStamp>,
    /// Track A (Note CN): a Vanilla-folder copy of a PBR-folder output records the PBR file's `output_stamp` it was
    /// copied from, so the copy is redone when the PBR file changes. Absent on every encoded output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_from: Option<crate::policy::SourceStamp>,
}

/// The BC1 target of every BC1 and BC3 output: rgbcx scores NVIDIA and AMD decoder error together (Note FM).
pub const BC1_ENCODE_ID: &str = "dual";

/// What the up-to-date check needs from a stored record, read tolerantly: a field added to or removed from
/// `Profile`, `ValidationSummary` or the other embedded types never makes an older record unreadable.
/// `raw` is the whole line as JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct ManifestEntry {
    pub schema: u32,
    /// The canonical key (re-normalised on load).
    pub output: String,
    pub source_sha256: String,
    pub sources: Vec<SourceRef>,
    pub profile_sha256: String,
    pub engine_version: String,
    /// `ManifestRecord::encode_version`; `None` when absent or not a string.
    pub encode_version: Option<String>,
    pub encoders: Option<EncoderVersions>,
    pub preset: Option<PresetRef>,
    pub bc1_model: Option<String>,
    pub output_stamp: Option<crate::policy::SourceStamp>,
    /// `ManifestRecord::copied_from`.
    pub copied_from: Option<crate::policy::SourceStamp>,
    pub raw: serde_json::Value,
}

impl ManifestEntry {
    /// Written by a newer engine: only `raw` and `output` are dependable, so a caller should treat the record as
    /// not comparable (and warn) rather than as up to date.
    pub fn is_newer_schema(&self) -> bool {
        self.schema > MANIFEST_SCHEMA
    }

    /// `None` when the line is not a manifest record (no string `output`, no integer `schema`).
    fn from_value(raw: serde_json::Value) -> Option<Self> {
        let get = |k: &str| raw.get(k);
        let text = |k: &str| {
            get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        fn lenient<T: serde::de::DeserializeOwned>(raw: &serde_json::Value, k: &str) -> Option<T> {
            serde_json::from_value(raw.get(k)?.clone()).ok()
        }
        let schema = get("schema")?.as_u64()?.try_into().unwrap_or(u32::MAX);
        let output = normalize_key(get("output")?.as_str()?);
        Some(ManifestEntry {
            schema,
            output,
            source_sha256: text("source_sha256"),
            sources: lenient(&raw, "sources").unwrap_or_default(),
            profile_sha256: text("profile_sha256"),
            engine_version: text("engine_version"),
            encode_version: get("encode_version")
                .and_then(|v| v.as_str())
                .map(String::from),
            encoders: lenient(&raw, "encoders"),
            preset: lenient(&raw, "preset"),
            bc1_model: lenient(&raw, "bc1_model"),
            output_stamp: lenient(&raw, "output_stamp"),
            copied_from: lenient(&raw, "copied_from"),
            raw,
        })
    }
}

/// Folds a root-relative path into the manifest key form: `/` separators, no empty or `.` segments (so no leading
/// `./`), and Unicode lower case, because Windows paths are case-insensitive.
fn normalize_key(rel: &str) -> String {
    rel.replace('\\', "/")
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect::<Vec<_>>()
        .join("/")
        .to_lowercase()
}

/// The canonical manifest key for `output` under `output_root`: root-relative, `/` separators, no leading `./`,
/// case-folded. `ManifestRecord::output` stores it and `Manifest::load` is keyed by it, so the up-to-date check
/// (Task 37) must look records up with this function and nothing else. An `output` that is not under
/// `output_root` keeps its whole (normalised) path.
pub fn output_key(output_root: &Path, output: &Path) -> String {
    let root = normalize_key(&output_root.to_string_lossy());
    let out = normalize_key(&output.to_string_lossy());
    if root.is_empty() {
        return out;
    }
    match out.strip_prefix(&root) {
        Some(rest) if rest.starts_with('/') => rest[1..].to_string(),
        _ => out,
    }
}

/// Audit EC-5 (Note BJ): `load` rewrites a manifest bigger than this whose line count is over 3x its entry count.
pub const COMPACT_MIN_BYTES: u64 = 32 << 20;

/// Serialises appends from every `Manifest` in the process, so two values on one root cannot interleave either.
static APPEND_LOCK: Mutex<()> = Mutex::new(());

pub struct Manifest {
    path: PathBuf,
}

impl Manifest {
    pub fn at(output_root: &Path) -> Self {
        Manifest {
            path: output_root.join("_sdc").join("manifest.jsonl"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one line. Safe to call from several worker threads: the whole line goes out in one write under a
    /// process-wide lock. If an earlier crashed writer left the file without a final newline, a newline is written
    /// first so the torn line cannot swallow this record.
    pub fn append(&self, r: &ManifestRecord) -> io::Result<()> {
        let mut line = serde_json::to_vec(r).map_err(io::Error::other)?;
        line.push(b'\n');
        let _g = {
            let _span = profile::span(Timing::ManifestWait);
            APPEND_LOCK.lock().unwrap_or_else(|e| e.into_inner())
        };
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&self.path)?;
        if f.metadata()?.len() > 0 {
            let mut last = [0u8; 1];
            f.seek(SeekFrom::End(-1))?;
            f.read_exact(&mut last)?;
            if last[0] != b'\n' {
                line.insert(0, b'\n');
            }
        }
        f.write_all(&line)
    }

    /// The latest entry per canonical output key. Lines that are not a manifest record (torn, foreign, not UTF-8)
    /// are skipped; records of a newer schema are kept (see [`ManifestEntry::is_newer_schema`]).
    pub fn load(&self) -> io::Result<BTreeMap<String, ManifestEntry>> {
        self.scan(true)
    }

    /// [`Manifest::load`] without the compaction rewrite: for a reader that writes nothing (a dry run, `inspect`),
    /// which must not rewrite a manifest another process may be appending to (trace-debug #22, Note BQ).
    pub fn read(&self) -> io::Result<BTreeMap<String, ManifestEntry>> {
        self.scan(false)
    }

    fn scan(&self, compact: bool) -> io::Result<BTreeMap<String, ManifestEntry>> {
        let mut map = BTreeMap::new();
        let big = match std::fs::metadata(&self.path) {
            Ok(m) => compact && m.len() > COMPACT_MIN_BYTES,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(map),
            Err(e) => return Err(e),
        };
        // A big manifest may be rewritten below: hold the append lock from the read to the rewrite, so no append in
        // this process lands in between and is lost.
        let _g = big.then(|| APPEND_LOCK.lock().unwrap_or_else(|e| e.into_inner()));
        let f = match std::fs::File::open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(map),
            Err(e) => return Err(e),
        };
        let mut lines = 0usize;
        for line in io::BufReader::new(f).split(b'\n') {
            lines += 1;
            let Ok(raw) = serde_json::from_slice::<serde_json::Value>(&line?) else {
                continue;
            };
            if let Some(e) = ManifestEntry::from_value(raw) {
                map.insert(e.output.clone(), e);
            }
        }
        if big && lines > 3 * map.len() {
            let mut bytes = vec![];
            for e in map.values() {
                serde_json::to_writer(&mut bytes, &e.raw).map_err(io::Error::other)?;
                bytes.push(b'\n');
            }
            // A failed rewrite leaves the old file whole; the next load tries again.
            let _ = crate::dds::write_atomic(&self.path, &bytes);
        }
        Ok(map)
    }
}

pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    io::copy(&mut f, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

/// SHA-256 of the value's compact JSON. Struct fields serialise in declaration order and maps are ordered, so the
/// hash is stable for equal values.
pub fn sha256_json<T: Serialize>(v: &T) -> Result<String, serde_json::Error> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(v)?)))
}

/// The manifest's `profile_sha256` for an output written with `p` (spec §8 `if-changed`). A `pbr_normal`'s, and a
/// `landscape_normal`'s (Note JS2, N-13), `mips.normal = renormalize_bake` hashes as `renormalize`: whether its set bakes changes none of the `_n`'s own
/// bytes (only its roughness member's), so the bake turning on or off does not re-encode the `_n` (DECISIONS R12,
/// M4 final review Minor 2). A `normal`'s opt-in gloss bake (Note CL40) hashes the same way, for the same reason. A
/// `coat_normal`'s self-bake does change its bytes and keeps its own hash.
pub fn profile_sha256(p: &Profile) -> Result<String, serde_json::Error> {
    if matches!(
        p.subtype,
        Subtype::PbrNormal | Subtype::Normal | Subtype::LandscapeNormal
    ) && p.mips.normal == NormalMips::RenormalizeBake
    {
        let mut q = p.clone();
        q.mips.normal = NormalMips::Renormalize;
        return sha256_json(&q);
    }
    sha256_json(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Target;

    /// "1.2.3" or "1.2.3-alpha.1" as ([1,2,3], is_release). A pre-release sorts below its release.
    fn version_key(v: &str) -> ([u32; 3], bool) {
        let (core, pre) = match v.split_once('-') {
            Some((c, _)) => (c, false),
            None => (v, true),
        };
        let parts: Vec<u32> = core
            .split('.')
            .map(|p| p.parse().expect("numeric version part"))
            .collect();
        (parts.try_into().expect("three version parts"), pre)
    }

    #[test]
    fn every_subtype_has_an_encode_version_no_newer_than_the_engine() {
        let engine = version_key(ENGINE_VERSION);
        for st in Subtype::ALL {
            let v = encode_version(st);
            assert!(
                version_key(v) <= engine,
                "{st:?} = {v} is newer than ENGINE_VERSION {ENGINE_VERSION}"
            );
        }
    }

    /// Note FM9: every sub-type has the one encode version, 2.0.0, except those that changed since (comment below).
    #[test]
    fn every_subtype_has_the_one_encode_version() {
        for st in Subtype::ALL {
            // 3.0.0 changed skin maps, bake mip 0 (HD1) and resized cutout coverage (HR6).
            // 3.1.0 changes kept normal lengths, XY bases and the angular variance bake (LA).
            // 3.1.0 changed BC6H bytes (ISPC TC patch 0004, Note LO); the current version changes them again
            // (patch 0007, Note LT). The per-type BC7 settings move Msn (from 2.0.0) and SkinWet (from 3.0.0) to the
            // current version too (Note LR). Kaiser's taps became the mean over each source texel (Note LX8), which
            // moves every sub-type that can reach Kaiser (sRGB colour through the chain or a down-resize; not the
            // cubemap, whose faces use their own area resize) to the current version.
            // 3.3 changes the verdict of every colour sub-type but the cubemap (FMT-BC6H-SOURCE, Note NC2), and
            // `max` changes `hdr_sky`'s BC6H bytes (the BC6H max levels).
            let want = if matches!(
                st,
                Subtype::PbrEmissive
                    | Subtype::Diffuse
                    | Subtype::PbrAlbedo
                    | Subtype::UiSky
                    | Subtype::SkinAlbedo
                    | Subtype::LandscapeDiffuse
                    | Subtype::Glow
                    | Subtype::SubsurfaceTint
                    | Subtype::BacklightTint
                    | Subtype::PbrSubsurface
                    | Subtype::PbrFuzz
                    | Subtype::HdrSky
            ) {
                ENGINE_VERSION
            } else if matches!(
                st,
                Subtype::Normal
                    | Subtype::LandscapeNormal
                    | Subtype::PbrNormal
                    | Subtype::Rmaos
                    | Subtype::SkinDetail
                    | Subtype::DetailNormal
                    | Subtype::SkinRfaos
                    | Subtype::ComplexMaterial
                    | Subtype::CoatNormal
                    | Subtype::Msn
                    | Subtype::SkinWet
            ) {
                "3.2.0"
            } else {
                "2.0.0"
            };
            assert_eq!(encode_version(st), want, "{st:?}");
        }
    }

    #[test]
    fn the_released_version_is_not_ahead_of_the_engine() {
        assert!(version_key(RELEASED_ENGINE_VERSION) <= version_key(ENGINE_VERSION));
    }

    #[test]
    fn version_key_orders_pre_releases_below_releases() {
        assert!(version_key("1.1.0-alpha.1") < version_key("1.1.0"));
        assert!(version_key("1.0.9") < version_key("1.1.0"));
    }

    #[test]
    fn profile_hash_is_unchanged_by_the_m6_fields() {
        let p = PresetRegistry::builtin()
            .unwrap()
            .profile("cs-quality", Target::Cs, Subtype::Diffuse)
            .unwrap();
        let mut v = serde_json::to_value(&p).unwrap();
        v["resize"] = "none".into();
        v["mips"]["edge"] = "wrap".into();
        let q: Profile = serde_json::from_value(v).unwrap();
        assert_eq!(q, p);
        assert_eq!(profile_sha256(&p).unwrap(), profile_sha256(&q).unwrap());
    }

    /// Note LX: the mip quality opt-ins serialise only when on, so no built-in profile's hash moves. Passes at RED (the
    /// field exists in the stub); the mutation that drops `skip_serializing_if` fails it.
    #[test]
    fn profile_hash_is_unchanged_by_the_mip_quality_fields() {
        let p = PresetRegistry::builtin()
            .unwrap()
            .profile("cs-quality", Target::Cs, Subtype::Diffuse)
            .unwrap();
        let mut v = serde_json::to_value(&p).unwrap();
        assert!(v["mips"].get("anti_ringing").is_none(), "{}", v["mips"]);
        v["mips"]["anti_ringing"] = false.into();
        let q: Profile = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(q, p);
        assert_eq!(profile_sha256(&p).unwrap(), profile_sha256(&q).unwrap());
        v["mips"]["anti_ringing"] = true.into();
        let on: Profile = serde_json::from_value(v).unwrap();
        assert!(on.mips.anti_ringing);
        assert_ne!(profile_sha256(&p).unwrap(), profile_sha256(&on).unwrap());
        // `mips.edge = "auto"` (Note LX5) is a value, not a default: it moves the hash. The explicit "wrap" case is
        // `profile_hash_is_unchanged_by_the_m6_fields`.
        let mut v = serde_json::to_value(&p).unwrap();
        v["mips"]["edge"] = "auto".into();
        let auto: Profile = serde_json::from_value(v).unwrap();
        assert_eq!(auto.mips.edge, crate::config::MipEdge::Auto);
        assert_ne!(profile_sha256(&p).unwrap(), profile_sha256(&auto).unwrap());
        // `mips.coverage_rank` (Note LX6): an explicit "box" is the default and keeps the hash; "tent" moves it.
        let mut v = serde_json::to_value(&p).unwrap();
        assert!(v["mips"].get("coverage_rank").is_none(), "{}", v["mips"]);
        v["mips"]["coverage_rank"] = "box".into();
        let q: Profile = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(q, p);
        assert_eq!(profile_sha256(&p).unwrap(), profile_sha256(&q).unwrap());
        v["mips"]["coverage_rank"] = "tent".into();
        let tent: Profile = serde_json::from_value(v).unwrap();
        assert_eq!(tent.mips.coverage_rank, crate::config::CoverageRank::Tent);
        assert_ne!(profile_sha256(&p).unwrap(), profile_sha256(&tent).unwrap());
    }

    /// Note LX8: `mips.kaiser_width` follows `resize_floor`'s numeric pattern. 3 is the default and never serialised,
    /// so no built-in profile hash moves; an absent key reads as 3, an explicit 3 keeps the hash, 6 moves it. Catches
    /// a field serialised at its default (every profile hash moves) and a default other than 3.
    #[test]
    fn kaiser_width_three_is_the_default_and_not_serialised() {
        let p = PresetRegistry::builtin()
            .unwrap()
            .profile("cs-quality", Target::Cs, Subtype::Diffuse)
            .unwrap();
        assert_eq!(p.mips.kaiser_width, 3);
        let mut v = serde_json::to_value(&p).unwrap();
        assert!(v["mips"].get("kaiser_width").is_none(), "{}", v["mips"]);
        let absent: Profile = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(absent.mips.kaiser_width, 3);
        v["mips"]["kaiser_width"] = 3.into();
        let three: Profile = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(three, p);
        assert_eq!(profile_sha256(&p).unwrap(), profile_sha256(&three).unwrap());
        v["mips"]["kaiser_width"] = 6.into();
        let six: Profile = serde_json::from_value(v).unwrap();
        assert_eq!(six.mips.kaiser_width, 6);
        assert_eq!(
            serde_json::to_value(&six).unwrap()["mips"]["kaiser_width"],
            6
        );
        assert_ne!(profile_sha256(&p).unwrap(), profile_sha256(&six).unwrap());
    }

    /// Note CL40: a `normal`'s `renormalize_bake` (the opt-in gloss bake) hashes as `renormalize`; a `coat_normal`'s
    /// does not (its self-bake changes its bytes).
    #[test]
    fn a_normal_hashes_renormalize_bake_as_renormalize() {
        let reg = PresetRegistry::builtin().unwrap();
        for (st, same) in [(Subtype::Normal, true), (Subtype::CoatNormal, false)] {
            let mut p = reg.profile("cs-quality", Target::Cs, st).unwrap();
            p.mips.normal = NormalMips::Renormalize;
            let mut q = p.clone();
            q.mips.normal = NormalMips::RenormalizeBake;
            assert_eq!(
                profile_sha256(&p).unwrap() == profile_sha256(&q).unwrap(),
                same,
                "{st:?}"
            );
        }
    }

    /// N-13 (Note JS2): a `landscape_normal` that bakes hashes as one that does not, like `normal` and `pbr_normal`.
    #[test]
    fn a_landscape_normals_bake_hashes_as_renormalize() {
        let reg = PresetRegistry::builtin().unwrap();
        let mut p = reg
            .profile("cs-quality", Target::Cs, Subtype::LandscapeNormal)
            .unwrap();
        p.mips.normal = NormalMips::Renormalize;
        let mut q = p.clone();
        q.mips.normal = NormalMips::RenormalizeBake;
        assert_eq!(profile_sha256(&p).unwrap(), profile_sha256(&q).unwrap());
    }
}
