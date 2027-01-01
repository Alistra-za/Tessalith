//! Batch manifest (spec §3.6): one JSON Lines file per output root, last record per output wins.
use crate::api::{record_age, BatchRequest, RecordAge};
use crate::config::{NormalMips, Profile, RawMap, Subtype};
use crate::encode::Bc7Route;
use crate::overrides::absolute_or_same;
use crate::policy::SourceStamp;
use crate::presets::{PresetFile, PresetRegistry, Provenance};
use crate::profile::{self, Stage as Timing};
use crate::publish::{is_reparse_point, judge, Claim, FileLock};
use crate::validate::ValidationSummary;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{self, BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub use crate::events::now_rfc3339;

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The newest released engine version. The release commit sets it to [`ENGINE_VERSION`]; the encode-version guard
/// accepts a changed hash only for an arm bumped in the current, unreleased cycle.
pub const RELEASED_ENGINE_VERSION: &str = "3.8.0";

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
/// branch. In 3.4 `pbr_normal` moves to the current version because BC5 is allowed for it under cs (Note IP). In 3.5 the colour types that can reach Kaiser and `hdr_sky` move
/// because every Kaiser level and resize is footprint-clamped and Kaiser reaches alpha-weighted colour (Note NQ), and `complex_grass` moves because the colour under alpha 0 is filled smoothly (Note NQ11). Also in 3.5 every sub-type but the cubemap moves, because a non-power-of-two source rounded up is enlarged with the resolved mip edge, wrap by default (Note NS17); a mesh edge hint under `mips.edge = auto` needs no arm of its own, because the hint is part of the profile and changes its hash (Note NR9). The cubemap moves with its GGX blur (Note NU6), so every sub-type that shipped before 3.7 was on 3.5.0. 3.6 moves no arm (Note PB2). 3.7 moves the types that bake a normal's variance into roughness (`rmaos`, `skin_rfaos`, `coat_normal` and `complex_material`), which adds 1/κ (Note PS); `coat_normal`'s coat roughness mips also average r² (Note PR7), and its new `hair_normal_flow` starts on 3.7.0 (Note PP). `ui_sky` and `hdr_sky` move too: menu and sky art has no mips, and in a block format its sides are now multiples of 4 (Note RM1). 3.8 moves no arm (Note TI). No `_` arm: a new `Subtype` fails to compile until it gets one.
/// An output whose record names an older arm is kept by `if-changed` unless the run's `--ev` covers it (Note JA).
pub const fn encode_version(st: Subtype) -> &'static str {
    st.info().encode_version()
}

impl crate::config::TypeInfo {
    const fn encode_version(self) -> &'static str {
        match self.subtype {
            // Set with the XE18 arms at the 4.0.0 version change (XI6).
            Subtype::Custom(_) => "3.8.0",
            // 3.5: `cubemap.blur` is a GGX lobe (Note NU6), and a cube mirror or quarter-turn yaw is an exact texel
            // permutation (Note NU7). The cube chain never reaches `enlarge` (its faces are sized by `face_size`).
            Subtype::Cubemap => "3.5.0",
            // 3.5: a non-power-of-two source rounded up to the next power of two is enlarged with the resolved edge, wrap
            // by default (Note NS17). Also 3.5: `encoder.bc1_weights = channel` applies only to `rmaos`, `skin_rfaos`,
            // `complex_material` and `generic_data` (Note NR4).
            Subtype::GenericData
            | Subtype::Envmask
            | Subtype::Flow
            | Subtype::Height
            | Subtype::MsnSpecular
            | Subtype::GenericTwoChannel
            | Subtype::SkinSk
            | Subtype::ProjectedNoise
            | Subtype::Gray => "3.5.0",
            // New in 3.7 (Note PP).
            Subtype::HairNormalFlow => "3.7.0",
            // The built-in BC6H types: ISPC TC patch 0004 changed BC6H bytes (Note LO) and patch 0007 changes them again
            // (Note LT), so they followed the version until 3.2.0 named it. A pbr_emissive written as BC7 is reported as an
            // older encode too (ruling BC6H-Q1); `--ev --property bc6h_uf16` re-encodes only the BC6H outputs.
            // Every sub-type that can write BC6H is on the 3.5.0 arm or a later one (Notes NS17, NU6, RM1), so a
            // format = "bc6h_uf16" from before 3.5 reads as an older encode on all of them.
            // 3.3: MaxPeak uses the L5 base plus Rust peak refinement for HDR sky (Note NG).
            // 3.5: every Kaiser level and resize is footprint-clamped, Mitchell's never (Note NQ3).
            // 3.7: one without mips is written at a multiple of 4 (Note RM1).
            Subtype::HdrSky => "3.7.0",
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
            // 3.5: every Kaiser level and resize is footprint-clamped, Mitchell's never (Note NQ3), and Kaiser on
            // alpha-weighted sRGB colour changes their verdict (Note NQ1).
            Subtype::PbrEmissive
            | Subtype::Diffuse
            | Subtype::PbrAlbedo
            | Subtype::SkinAlbedo
            | Subtype::LandscapeDiffuse
            | Subtype::Glow
            | Subtype::SubsurfaceTint
            | Subtype::BacklightTint
            | Subtype::PbrSubsurface
            | Subtype::PbrFuzz => "3.5.0",
            // As the other colour types until 3.5. 3.7: BC7 without mips, its own default, is written at a multiple of 4
            // (Note RM1).
            Subtype::UiSky => "3.7.0",
            // 3.5: a varying-alpha complex grass is a built-in cutout (X12), and the alpha-0 fill became smooth (Note
            // NQ11).
            Subtype::ComplexGrass => "3.5.0",
            // 3.5: the enlarge move above (Note NS17) reaches these too.
            // 3.2: `sdc-base` gives `msn` and `skin_wet` the per-type BC7 flat tolerance (Note LR, LR8), which changes their
            // profile hash and may change their BC7 bytes. Every other type it sets that for moved in 3.2 as well.
            Subtype::Msn | Subtype::SkinWet => "3.5.0",
            // 3.2: XY-only normal outputs need unit directions even with Keep (Note LA7).
            Subtype::DetailNormal => "3.5.0",
            // 3.2: Advanced Skin detail needs a unit base even with Keep (Note LA6).
            Subtype::SkinDetail => "3.5.0",
            // 3.5: a Vanilla `normal` with alpha removed takes the direction weights (Note NR3b).
            Subtype::Normal => "3.5.0",
            // 3.2: Keep carries authored normal length and bakes angular spread (Note LA), and it gets the per-type BC7
            // settings (Note LR, LR8).
            Subtype::LandscapeNormal => "3.5.0",
            // 3.2: `skin_rfaos` and the complex `_m` get the per-type BC7 settings too (Note LR, LR8).
            // 3.5: with RDO on, an opaque BC1 `rmaos` gains an RDO level (Note NR2).
            // 3.7: the normal-variance bake adds 1/κ (Note PS1).
            Subtype::Rmaos | Subtype::SkinRfaos | Subtype::ComplexMaterial => "3.7.0",
            // 3.5: with RDO on, it takes the stock route instead of the weighted one (Note NR2).
            // 3.7: the mips of coat roughness (data alpha) average r², as `_rmaos` R does (Note PR7), and its self-bake
            // adds 1/κ (Note PS1).
            Subtype::CoatNormal => "3.7.0",
            // 3.4: BC5 is allowed for `pbr_normal` under cs, which changes its verdict (Note IP).
            // 3.5: a PBR Landscape `pbr_normal` takes the direction weights (Note NR3b), and RG8 is allowed as BC5 is
            // (Note NZ1).
            // 3.7 moves its default format to BC5 (Note SG) and leaves this arm: no profile's bytes or verdict moved.
            Subtype::PbrNormal => "3.5.0",
        }
    }
}

/// The `schema` written into every [`ManifestRecord`]. `load` keeps records of a newer schema as raw entries
/// (see [`ManifestEntry::is_newer_schema`]) instead of interpreting them.
pub const MANIFEST_SCHEMA: u32 = 2;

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
    /// bc7e patch 0001's name, compared by name on every format (Note NL4: the part before any `@sha256:`, which
    /// records written before 3.4 carry); `None` in records written before the patch.
    pub bc7e_patch: Option<String>,
    /// The rgbcx patches' name, compared by name on BC1/BC3/BC4/BC5 (Note NL4); `None` before the patch, so
    /// BC3/BC4/BC5 re-encode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rgbcx_patch: Option<String>,
    /// The route this output took and the bc7e revision that last changed that route's bytes: `bc7e-r1-nm`,
    /// `bc7e-r1-pdm`, `bc7e-r1-std` or `bc7e-r2-pdm` (Notes NL4, PC4), compared on BC7 only. A BC7 record with no name of
    /// a known revision (none, or a 3.3 `0005-bc7e-fixes@sha256:…`) reads as an older encode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bc7e_fixes: Option<String>,
    /// The Max BC6H routes this output's mips took, `+`-joined in the order in-range then HDR (`fork-bc6h-r1-ir`,
    /// `fork-bc6h-r1-hdr`), each compared by name with today's name of its route; read only on a BC6H record written at
    /// Max (Note NN). A Max BC6H record without it reads as an older encode once either route is named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bc6h_max: Option<String>,
}

impl EncoderVersions {
    /// The tags a record written today carries, for an output that took `route` (Note NL4: bare names).
    pub fn current(route: Bc7Route) -> Self {
        let v = encoders_sys::versions();
        EncoderVersions {
            bc7enc_rdo: v.bc7enc_rdo.into(),
            ispctc: v.ispctc.into(),
            ispc: v.ispc.into(),
            rgbcx_patch: v.rgbcx_patch.map(Into::into),
            bc7e_patch: v.bc7e_patch.map(Into::into),
            bc7e_fixes: Some(route.name().into()),
            bc6h_max: None,
        }
    }
}

/// Today's names of the two Max BC6H routes, from [`encoders_sys::versions`]: the one source currency compares a
/// record's `bc6h_max` with (Note NN). Build it once per run, not per output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bc6hMaxNames {
    /// The in-range route (MaxValue), `fork-bc6h-rN-ir`.
    pub ir: Option<String>,
    /// The HDR route (MaxPeak), `fork-bc6h-rN-hdr`.
    pub hdr: Option<String>,
}

impl Bc6hMaxNames {
    pub fn current() -> Self {
        let v = encoders_sys::versions();
        Bc6hMaxNames {
            ir: v.bc6h_max_ir.map(Into::into),
            hdr: v.bc6h_max_hdr.map(Into::into),
        }
    }

    /// The `bc6h_max` of a record whose mips took MaxValue (`ir`) and MaxPeak (`hdr`): those routes' names, `+`-joined
    /// in-range first, skipping an unnamed route; `None` when no name is left.
    pub fn record_tag(&self, ir: bool, hdr: bool) -> Option<String> {
        let mut tag: Option<String> = None;
        for name in [(ir, &self.ir), (hdr, &self.hdr)]
            .into_iter()
            .filter_map(|(took, name)| name.as_deref().filter(|_| took))
        {
            match &mut tag {
                Some(t) => {
                    t.push('+');
                    t.push_str(name);
                }
                None => tag = Some(name.to_owned()),
            }
        }
        tag
    }
}

/// Whether a Max BC6H record's `bc6h_max` (`rec`) names an older encode than `names` (Note NN). Without the field it is
/// older once either route is named. With it, the field is split on `+` first and each item is compared by name
/// ([`tag_name`]) with today's name of the route its suffix names (`-ir`, `-hdr`); an item with another suffix, for an
/// unnamed route, or with another name is older. Only the routes the record lists are compared.
pub fn bc6h_max_older(rec: Option<&str>, names: &Bc6hMaxNames) -> bool {
    let Some(rec) = rec else {
        return names.ir.is_some() || names.hdr.is_some();
    };
    rec.split('+').any(|item| {
        let item = tag_name(item);
        let today = if item.ends_with("-ir") {
            &names.ir
        } else if item.ends_with("-hdr") {
            &names.hdr
        } else {
            return true;
        };
        today.as_deref().map(tag_name) != Some(item)
    })
}

/// An encoder tag's name: the text before any `@sha256:` (Note NL4). Records written before 3.4 carry
/// `<name>@sha256:<digest>`; currency ignores the digest.
pub fn tag_name(tag: &str) -> &str {
    tag.split_once("@sha256:").map_or(tag, |(name, _)| name)
}

/// How a record's `bc7e_fixes` tag reads (Note PC4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordedRoute {
    /// No name, or one of no known kernel revision (a 3.3 `0005-bc7e-fixes`, or a later engine's): an older encode.
    Older,
    /// A known revision with a route it never had: no engine wrote it, so the output is stale.
    Invalid,
    Is(Bc7Route),
}

/// The route a `bc7e_fixes` tag names, by name only ([`tag_name`]).
pub fn recorded_route(tag: Option<&str>) -> RecordedRoute {
    let Some(name) = tag.map(tag_name) else {
        return RecordedRoute::Older;
    };
    if let Some(route) = Bc7Route::ALL.into_iter().find(|r| r.name() == name) {
        RecordedRoute::Is(route)
    } else if name.starts_with("bc7e-r1-") || name.starts_with("bc7e-r2-") {
        RecordedRoute::Invalid
    } else {
        RecordedRoute::Older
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
    /// The bake identity (`BakeJob::identity_sha256`) on the normal and any helper affecting its canvas or directions.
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
    /// Note DY: a helper filling this output's or its baked normal's alpha (`FillJob::identity`, `a:r`, `a:luma:inv`;
    /// a hair flow fills blue and alpha, `ba:rg`, Note PP), or a packed
    /// source's explicit `helper.read` (`read:g`) and the channels it feeds (`ch:ba`, `pack::source_fill`), with the
    /// inverted ones when only some are (`ch:ra,inv:r`, Note HS3). Absent on every other source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
}

impl SourceRef {
    /// `path` ('/'-separated, as the record's `source`) and its SHA-256; no role.
    pub fn of(path: &Path) -> io::Result<SourceRef> {
        Ok(SourceRef::hashed(path, sha256_file(path)?))
    }

    fn hashed(path: &Path, sha256: String) -> SourceRef {
        SourceRef {
            path: path.to_string_lossy().replace('\\', "/"),
            sha256,
            role: None,
            invert: false,
            bake: None,
            derive: None,
            derive_role: None,
            cube_face: None,
            fill: None,
        }
    }
}

/// Every recorded source of `job`, in record order: the pack sources, a derived job's sources, a six-file cube's
/// faces, the baked `_n` and its contributing helper, then the output's own helper. `process_file` records this list
/// and `if-changed` compares against it (`api::sources_unchanged`), so the two never drift. Empty for an ordinary file; the error is
/// `"<path>: <error>"` for the first source that cannot be hashed, or whose bake identity cannot be read.
/// `input_sha256` is the SHA-256 of `job.input`, which most recipes list again and which is not read a second time.
pub(crate) fn recorded_sources(
    job: &crate::policy::ResolvedJob,
    input_sha256: &str,
) -> Result<Vec<SourceRef>, String> {
    let of = |p: &Path| {
        if p == job.input {
            return Ok(SourceRef::hashed(p, input_sha256.into()));
        }
        SourceRef::of(p).map_err(|e| format!("{}: {e}", p.display()))
    };
    // Spec §6.4 "Provenance": a packed output records every source (its first source is `job.input`, Note M8).
    let mut sources = match &job.pack {
        Some(pk) => pk
            .sources
            .iter()
            .map(|s| {
                Ok(SourceRef {
                    role: Some(s.role),
                    invert: crate::pack::invert_of(pk, &s.path),
                    fill: Some(crate::pack::source_fill(pk, s)),
                    ..of(&s.path)?
                })
            })
            .collect::<Result<Vec<_>, String>>()?,
        None => vec![],
    };
    // Note CN12: a derived output records every file it read, with its slots and the job's identity.
    if let Some(dj) = &job.derive {
        let identity = dj.identity_sha256();
        for s in &dj.sources {
            sources.push(SourceRef {
                derive: Some(identity.clone()),
                derive_role: Some(s.role.clone()),
                ..of(&s.path)?
            });
        }
    }
    // DECISIONS DS8: a six-file cube records every face, in face order (`source_sha256` covers a one-file cube).
    for s in job
        .cube
        .iter()
        .filter(|c| c.sources.len() > 1)
        .flat_map(|c| &c.sources)
    {
        sources.push(SourceRef {
            cube_face: Some(crate::cube::FACES[s.face.unwrap_or(0)].into()),
            ..of(&s.path)?
        });
    }
    if let Some(b) = &job.bake {
        let (id, fill) = b.identity_and_fill()?;
        // Both references must be excluded from the pack's channel roles (Note TT2).
        let helper = fill.map(|f| (f, id.clone()));
        sources.push(SourceRef {
            bake: Some(id),
            ..of(&b.normal)?
        });
        if let Some((f, id)) = helper {
            sources.push(SourceRef {
                bake: Some(id),
                fill: Some(f.identity()),
                ..of(&f.source.path)?
            });
        }
    }
    // Note DY: the helper that fills the alpha, with its read and invert, so `if-changed` re-encodes on either.
    if let Some(f) = &job.fill {
        sources.push(SourceRef {
            fill: Some(f.identity()),
            ..of(&f.source.path)?
        });
    }
    Ok(sources)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ManifestSpelling {
    Exact,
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
    /// The root-relative output path with slash separators.
    pub output: String,
    /// Exact path spelling in new records. Legacy records omit this field and store a lowercased path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spelling: Option<ManifestSpelling>,
    pub validation: ValidationSummary,
    /// The BC1 target ([`BC1_ENCODE_ID`]) that rgbcx encoded the BC1 colour blocks for (BC1 and BC3). 1.x records hold
    /// the decoder model the batch chose; `None` in records written before the field existed.
    #[serde(default)]
    pub bc1_model: Option<String>,
    /// Note LP: [`crate::rdo::RDO_ENCODE_ID`] when RDO ran on this output (class and level set); absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdo: Option<String>,
    /// The set's shader and why (M6 spec §4.4); `None` in records written before shaders existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<crate::shader::ShaderPick>,
    /// Size and mtime of the output as written (audit 5, DECISIONS Note Y1); `None` in records written before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_stamp: Option<crate::policy::SourceStamp>,
    /// SHA-256 of the bytes written (Note LY): what makes the file on disk Tessalith's. `None` in records written
    /// before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_sha256: Option<String>,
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
#[derive(Debug, Clone)]
pub struct ManifestEntry {
    pub schema: u32,
    /// The root-relative output path with slash separators, preserving its spelling. An output outside the root has its
    /// absolute path (`normalize_spelling`).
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
    pub rdo: Option<String>,
    pub output_stamp: Option<crate::policy::SourceStamp>,
    /// `ManifestRecord::output_sha256`.
    pub output_sha256: Option<String>,
    /// `ManifestRecord::copied_from`.
    pub copied_from: Option<crate::policy::SourceStamp>,
    pub raw: serde_json::Value,
    pub(crate) raw_line: Box<[u8]>,
}

impl PartialEq for ManifestEntry {
    fn eq(&self, other: &Self) -> bool {
        // Compaction can change the line's serialization without changing the parsed record.
        self.schema == other.schema
            && self.output == other.output
            && self.source_sha256 == other.source_sha256
            && self.sources == other.sources
            && self.profile_sha256 == other.profile_sha256
            && self.engine_version == other.engine_version
            && self.encode_version == other.encode_version
            && self.encoders == other.encoders
            && self.preset == other.preset
            && self.bc1_model == other.bc1_model
            && self.rdo == other.rdo
            && self.output_stamp == other.output_stamp
            && self.output_sha256 == other.output_sha256
            && self.copied_from == other.copied_from
            && self.raw == other.raw
    }
}

impl ManifestEntry {
    /// Written by a newer engine: only `raw` and `output` are dependable, so a caller should treat the record as
    /// not comparable (and warn) rather than as up to date.
    pub fn is_newer_schema(&self) -> bool {
        self.schema > MANIFEST_SCHEMA
    }

    /// The recorded `profile.subtype` as an id, independent of the current installation.
    pub fn subtype(&self) -> Option<Subtype> {
        Subtype::parse_id(self.raw.get("profile")?.get("subtype")?.as_str()?)
    }

    /// Not known to be of an encode by 3.7.0 or later: a version that can't be read counts too.
    pub(crate) fn is_through_3_6(&self) -> bool {
        record_age(&self.engine_version, [3, 6, u32::MAX]) != RecordAge::New
    }

    /// Whether the record vouches for the file at `output`, whose bytes hash to `sha256` (Note P1's rule).
    pub(crate) fn wrote(&self, output: &Path, sha256: &str) -> bool {
        let claim = Claim {
            recorded_sha256: self.output_sha256.as_deref(),
            legacy_stamp: self.output_stamp.filter(|_| self.output_sha256.is_none()),
            ..Claim::default()
        };
        judge(output, sha256, &claim).is_ok()
    }

    fn uses_legacy_spelling(&self) -> bool {
        // A spelling mode this reader does not understand must never grant a folded match.
        self.raw.get("spelling").is_none()
    }

    /// `None` when the line is not a manifest record (no string `output`, no integer `schema`).
    fn from_value(raw: serde_json::Value, line: &[u8]) -> Option<Self> {
        let get = |k: &str| raw.get(k);
        let text = |k: &str| {
            get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        fn lenient<T: serde::de::DeserializeOwned>(raw: &serde_json::Value, k: &str) -> Option<T> {
            T::deserialize(raw.get(k)?).ok()
        }
        let schema = get("schema")?.as_u64()?.try_into().unwrap_or(u32::MAX);
        let output = normalize_spelling(get("output")?.as_str()?);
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
            rdo: lenient(&raw, "rdo"),
            output_stamp: lenient(&raw, "output_stamp"),
            output_sha256: lenient(&raw, "output_sha256"),
            copied_from: lenient(&raw, "copied_from"),
            raw,
            raw_line: line.into(),
        })
    }
}

/// `path` with / separators and no empty or `.` part. One or two separators in front stay: they alone tell the root of a
/// Unix path and a share (`//server`) from a relative path, and only one of the three may own a file (Note PX24). A
/// manifest from before this rule has them stripped, and such a record reads as relative (see [`may_name_two`]).
fn normalize_spelling(path: &str) -> String {
    let front = path.bytes().take_while(|b| matches!(b, b'\\' | b'/'));
    let mut out = "/".repeat(front.take(2).count());
    let parts = path.split(['\\', '/']);
    for (i, part) in parts.filter(|p| !p.is_empty() && *p != ".").enumerate() {
        if i > 0 {
            out.push('/');
        }
        out.push_str(part);
    }
    out
}

/// A path with / separators, its spelling kept.
pub(crate) fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The folded job key for `output` under `output_root`: root-relative, `/` separators, no leading `./`, and
/// Unicode lower case. An output outside the root keeps its whole normalised path.
pub fn output_key(output_root: &Path, output: &Path) -> String {
    let root = normalize_spelling(&output_root.to_string_lossy()).to_lowercase();
    let out = normalize_spelling(&output.to_string_lossy()).to_lowercase();
    if root.is_empty() {
        return out;
    }
    match out.strip_prefix(root.trim_end_matches('/')) {
        Some(rest) if rest.starts_with('/') => rest[1..].to_string(),
        _ => out,
    }
}

/// `ManifestRecord::output`: relative to the output root, and absolute for an output outside it.
pub(crate) fn record_path(output_root: &Path, output: &Path) -> String {
    match output.strip_prefix(output_root) {
        Ok(relative) => normalize_spelling(&relative.to_string_lossy()),
        Err(_) => normalize_spelling(&absolute_or_same(output).to_string_lossy()),
    }
}

/// LY19: match exact paths and fall back to the 3.2 lowercase key for legacy records. Whether the record may own the file
/// is [`own_record`]'s to say.
pub(crate) fn output_record<'a>(
    entries: &'a BTreeMap<String, ManifestEntry>,
    output_root: &Path,
    output: &Path,
) -> Option<&'a ManifestEntry> {
    let relative = output.strip_prefix(output_root).ok()?.to_str()?;
    if relative.contains('\u{fffd}') {
        return None;
    }
    let spelling = normalize_spelling(relative);
    entries.get(&spelling).or_else(|| {
        entries
            .get(&spelling.to_lowercase())
            .filter(|entry| entry.uses_legacy_spelling())
    })
}

/// [`output_record`], less a record that may be the one of a file beside `output_root` (Note RL8). `below_export`: the root
/// lies below its export folder, so a file can be beside it.
fn own_record<'a>(
    entries: &'a BTreeMap<String, ManifestEntry>,
    output_root: &Path,
    output: &Path,
    below_export: bool,
) -> Option<&'a ManifestEntry> {
    output_record(entries, output_root, output)
        .filter(|entry| !(below_export && may_name_two(entry)))
}

/// Whether the path of `entry` can be the one an engine through 3.6 recorded for a file beside its output root: that path
/// as typed, from the working directory, or a share's or Unix path without its first separators. Such a file was put at a
/// game path below the export folder, so its record has a `textures` folder. What the export folder is called now says
/// nothing: it can have moved since. Nor does the source's path, which can repeat the export folder's names.
// shortcut: a copy (Notes NL5, RE) keeps the engine version of the record it came from, so its path reads as an old one;
// and an old output root that is now an export folder itself isn't recognised. Record how the path was written if either
// shows up.
fn may_name_two(entry: &ManifestEntry) -> bool {
    let mut parts = entry.output.split('/');
    entry.is_through_3_6() && parts.any(|part| part.eq_ignore_ascii_case("textures"))
}

/// The record `record_path` stored by its full path, for an `output` outside `root`. Its exact spelling alone counts.
fn outside_record<'a>(
    entries: &'a BTreeMap<String, ManifestEntry>,
    root: &Path,
    output: &Path,
) -> Option<&'a ManifestEntry> {
    if output.starts_with(root) {
        return None;
    }
    let key = record_path(root, output);
    (Path::new(&key).is_absolute() && !key.contains('\u{fffd}')).then(|| entries.get(&key))?
}

/// [`own_record`] for an output `req` plans. One can lie beside the output root and still in the export folder, as
/// the PBR files of a project opened inside `textures` do (Note PX24); its record has the full path.
pub(crate) fn planned_record<'a>(
    entries: &'a BTreeMap<String, ManifestEntry>,
    req: &BatchRequest,
    output: &Path,
) -> Option<&'a ManifestEntry> {
    let normal = |c| matches!(c, std::path::Component::Normal(_));
    let below_export = req.export_root.is_some();
    own_record(entries, &req.output_root, output, below_export).or_else(|| {
        let below = output.strip_prefix(req.export_root.as_ref()?).ok()?;
        (below.components().all(normal))
            .then(|| outside_record(entries, &req.output_root, output))?
    })
}

/// Note PP: the sub-type of the file at `output`, when it is the very file `entries` (the manifest under `root`)
/// records writing there: its bytes hash to the recorded `output_sha256`. `None` for a missing, edited or unrecorded
/// file, a record without a hash, and a sub-type this version does not know. `Err`: the file could not be read.
/// An `output` outside `root` is looked up by its full path, as `record_path` stores it; which folders count is the
/// caller's to check.
pub fn written_subtype(
    entries: &BTreeMap<String, ManifestEntry>,
    root: &Path,
    output: &Path,
) -> io::Result<Option<Subtype>> {
    // Only `root` is known here, and one below its export folder has a `textures` folder in its path.
    let below_export = root.iter().any(|f| f.eq_ignore_ascii_case("textures"));
    let Some((st, sha)) = own_record(entries, root, output, below_export)
        .or_else(|| outside_record(entries, root, output))
        .and_then(|e| Some((e.subtype()?, e.output_sha256.as_deref()?)))
    else {
        return Ok(None);
    };
    match sha256_file(output) {
        Ok(now) => Ok((now == sha).then_some(st)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Audit EC-5 (Note BJ): `load` compacts a manifest bigger than this whose record lines number over 3x its entries;
/// foreign lines do not count (FS-C20, `Manifest::compact`).
pub const COMPACT_MIN_BYTES: u64 = 32 << 20;

/// Serialises appends and compaction from every `Manifest` in the process, so two values on one root cannot
/// interleave either; taken only through [`with_locks`], before the cross-process `_sdc/manifest.lock`.
static APPEND_LOCK: Mutex<()> = Mutex::new(());

/// How long an append waits for another process's hold on `_sdc/manifest.lock`.
#[cfg(test)]
const APPEND_WAIT: Duration = Duration::from_millis(200);
#[cfg(not(test))]
const APPEND_WAIT: Duration = Duration::from_secs(5);

pub struct Manifest {
    path: PathBuf,
}

impl Manifest {
    /// A manual run has no authority over a project export (and vice versa).
    pub(crate) fn for_request(req: &BatchRequest) -> Self {
        if req.manual.is_some() {
            Self {
                path: req.output_root.join("_sdc/manual.jsonl"),
            }
        } else {
            Self::at(&req.output_root)
        }
    }

    pub fn at(output_root: &Path) -> Self {
        Manifest {
            path: output_root.join("_sdc").join("manifest.jsonl"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The folder holding the manifest and its lock file.
    fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new(""))
    }

    pub(crate) fn checked_metadata(&self) -> io::Result<Option<std::fs::Metadata>> {
        if checked_entry(self.dir(), true)?.is_none() {
            return Ok(None);
        }
        checked_entry(&self.path, false)
    }

    /// Appends one line. Safe to call from several worker threads and processes: the whole line goes out in one write
    /// under `with_locks`, which waits up to `APPEND_WAIT` for another process's hold and then fails with "manifest
    /// is locked by another Tessalith". If an earlier crashed writer left the file without a final newline, a newline
    /// is written first so the torn line cannot swallow this record.
    pub fn append(&self, r: &ManifestRecord) -> io::Result<()> {
        self.append_line(serde_json::to_vec(r).map_err(io::Error::other)?)
    }

    /// Append a record patch while preserving the fields supplied by the original writer.
    pub(crate) fn append_raw(
        &self,
        entry: &ManifestEntry,
        fields: &serde_json::Map<String, serde_json::Value>,
    ) -> io::Result<()> {
        let mut line = Vec::with_capacity(entry.raw_line.len());
        write_raw_record(&mut line, entry, fields).map_err(io::Error::other)?;
        self.append_line(line)
    }

    fn append_line(&self, mut line: Vec<u8>) -> io::Result<()> {
        self.checked_metadata()?;
        line.push(b'\n');
        with_locks(self.dir(), APPEND_WAIT, || {
            self.checked_metadata()?;
            // On Windows the lock created the folder; elsewhere the lock is a no-op.
            #[cfg(not(windows))]
            std::fs::create_dir_all(self.dir())?;
            let open = || {
                std::fs::OpenOptions::new()
                    .create(true)
                    .read(true)
                    .append(true)
                    .open(&self.path)
            };
            let mut f = open()?;
            // Note SK: a hard-linked copy of the export folder shares this file, and its records are not this folder's.
            if crate::publish::link_count(&f)? > 1 {
                drop(f);
                self.unshare()?;
                f = open()?;
            }
            if f.metadata()?.len() > 0 {
                let mut last = [0u8; 1];
                f.seek(SeekFrom::End(-1))?;
                f.read_exact(&mut last)?;
                if last[0] != b'\n' {
                    line.insert(0, b'\n');
                }
            }
            f.write_all(&line)
        })?
        .unwrap_or_else(|| {
            Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "manifest is locked by another Tessalith",
            ))
        })
    }

    /// Puts a copy of its own at the manifest's name; the file's other names keep the old bytes. Caller holds
    /// [`with_locks`].
    fn unshare(&self) -> io::Result<()> {
        let mut f = std::fs::File::open(&self.path)?;
        let stamp = SourceStamp::of_metadata(&f.metadata()?);
        let mut bytes = vec![];
        f.read_to_end(&mut bytes)?;
        drop(f);
        match stamp {
            Some(stamp) if crate::publish::replace_if_unchanged(&self.path, &bytes, stamp)? => {
                Ok(())
            }
            _ => Err(io::Error::other(format!(
                "{} is shared with another folder, and no copy of it could be put here",
                self.path.file_name().unwrap_or_default().to_string_lossy()
            ))),
        }
    }

    /// The latest entry per output path, keyed by exact spelling for new records and lowercase for legacy records.
    /// Lines that are not a manifest record (torn, foreign, not UTF-8) are skipped. Records of a newer schema are kept (see
    /// [`ManifestEntry::is_newer_schema`]). A file past
    /// [`COMPACT_MIN_BYTES`] may be compacted first (`Manifest::compact`).
    pub fn load(&self) -> io::Result<BTreeMap<String, ManifestEntry>> {
        self.load_above(COMPACT_MIN_BYTES)
    }

    /// `Err`: no record could be appended here (the lock file's place holds a folder, or a file that can't be opened
    /// for writing), so nothing must be published into this folder (Note SK2). Asked by what is about to publish and
    /// by the inventory and before optional compaction. It creates nothing, and a lock another process holds passes.
    pub(crate) fn check_appendable(&self) -> io::Result<()> {
        let lock = self.dir().join("manifest.lock");
        let why = match std::fs::symlink_metadata(&lock) {
            Ok(m) if m.is_dir() => "is a folder".to_string(),
            // Without `create`: a look, which changes neither the file nor its date.
            Ok(_) => match std::fs::OpenOptions::new().write(true).open(&lock) {
                Err(e) if !crate::publish::sharing_violation(&e) => e.to_string(),
                _ => return Ok(()),
            },
            Err(e)
                if e.kind() == io::ErrorKind::NotFound || crate::publish::sharing_violation(&e) =>
            {
                return Ok(())
            }
            Err(e) => e.to_string(),
        };
        let why = format!("{}: {why}; no record can be written", lock.display());
        Err(io::Error::new(io::ErrorKind::InvalidInput, why))
    }

    /// [`Manifest::load`] with the compaction threshold as an argument, so a test needs no 32 MiB file.
    fn load_above(&self, min: u64) -> io::Result<BTreeMap<String, ManifestEntry>> {
        self.scan(Some(min))
    }

    /// [`Manifest::load`] without the compaction rewrite: for a reader that writes nothing (a dry run, `inspect`),
    /// which must not rewrite a manifest another process may be appending to (trace-debug #22, Note BQ).
    pub fn read(&self) -> io::Result<BTreeMap<String, ManifestEntry>> {
        self.scan(None)
    }

    fn scan(&self, compact_above: Option<u64>) -> io::Result<BTreeMap<String, ManifestEntry>> {
        crate::publish::reading(&self.path);
        let Some(metadata) = self.checked_metadata()? else {
            return Ok(BTreeMap::new());
        };
        // A lock that is not free at once, or cannot be taken at all, skips compaction this time: a plain read follows.
        // Loading can precede the run's work queue. Check before even trying to create the
        // compaction lock: following a dangling file link with create could make its target.
        if compact_above.is_some_and(|min| metadata.len() > min) && self.check_appendable().is_ok()
        {
            if let Ok(Some(map)) = with_locks(self.dir(), Duration::ZERO, || self.compact()) {
                return map;
            }
        }
        let Some(f) = self.open()? else {
            return Ok(BTreeMap::new());
        };
        Ok(records(f, None)?.0)
    }

    /// The manifest opened for reading; `None` when it is gone.
    fn open(&self) -> io::Result<Option<std::fs::File>> {
        if self.checked_metadata()?.is_none() {
            return Ok(None);
        }
        match std::fs::File::open(&self.path) {
            Ok(f) => Ok(Some(f)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Audit EC-5 (Note BJ): reads the manifest and, when it has more than 3 record lines per entry (FS-C20: foreign
    /// lines never count, so a file with no record, or with no record to drop, is never rewritten), rewrites it as
    /// the latest records followed by every line it does not recognise, byte for byte in their order with the
    /// delimiter each was read with. Runs under [`with_locks`] from the read through the rename, so no cooperating
    /// append lands in between; the rewrite is staged first and skipped when the stamp changed since the read.
    fn compact(&self) -> io::Result<BTreeMap<String, ManifestEntry>> {
        let Some(f) = self.open()? else {
            return Ok(BTreeMap::new());
        };
        let stamp = SourceStamp::of_metadata(&f.metadata()?);
        let mut foreign = vec![];
        let (map, record_lines) = records(f, Some(&mut foreign))?;
        let Some(stamp) = stamp.filter(|_| record_lines > 3 * map.len()) else {
            return Ok(map);
        };
        let mut bytes = vec![];
        for e in map.values() {
            write_raw_record(
                &mut bytes,
                e,
                e.raw.as_object().expect("a parsed manifest record"),
            )
            .map_err(io::Error::other)?;
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(&foreign);
        self.checked_metadata()?;
        // A failed rewrite leaves the old file whole; the next load tries again.
        let _ = crate::publish::replace_if_unchanged(&self.path, &bytes, stamp);
        Ok(map)
    }
}

fn write_raw_record(
    line: &mut Vec<u8>,
    entry: &ManifestEntry,
    fields: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Result<()> {
    let profile_members = wire_profile_members(&entry.raw_line)?;
    line.push(b'{');
    for (i, (key, value)) in fields.iter().enumerate() {
        if i != 0 {
            line.push(b',');
        }
        let original = match key.as_str() {
            "profile" => profile_members[0],
            "profile_sha256" => profile_members[1],
            _ => None,
        };
        // Note NK9: only while the caller passes the value the stored bytes hold.
        let original = original.filter(|_| entry.raw.get(key) == Some(value));
        if let Some(member) = original {
            line.extend_from_slice(member);
        } else {
            serde_json::to_writer(&mut *line, key)?;
            line.push(b':');
            serde_json::to_writer(&mut *line, value)?;
        }
    }
    line.push(b'}');
    Ok(())
}

/// Collect the original top-level profile members from a line already accepted by serde_json.
fn wire_profile_members(line: &[u8]) -> serde_json::Result<[Option<&[u8]>; 2]> {
    let mut remaining = line
        .trim_ascii_start()
        .strip_prefix(b"{")
        .unwrap_or_default();
    let mut members = [None; 2];
    loop {
        let member = remaining.trim_ascii_start();
        if member.is_empty() || member.starts_with(b"}") {
            break;
        }
        let mut keys = serde_json::Deserializer::from_slice(member).into_iter::<String>();
        let key = keys.next().expect("a parsed record key")?;
        let after_key = &member[keys.byte_offset()..];
        let value = after_key
            .trim_ascii_start()
            .strip_prefix(b":")
            .expect("a parsed record colon");
        let mut values =
            serde_json::Deserializer::from_slice(value).into_iter::<serde::de::IgnoredAny>();
        values.next().expect("a parsed record value")?;
        let rest = &value[values.byte_offset()..];
        let raw = &member[..member.len() - rest.len()];
        match key.as_str() {
            "profile" => members[0] = Some(raw),
            "profile_sha256" => members[1] = Some(raw),
            _ => {}
        }
        let Some(next) = rest.trim_ascii_start().strip_prefix(b",") else {
            break;
        };
        remaining = next;
    }
    Ok(members)
}

fn checked_entry(path: &Path, directory: bool) -> io::Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if !is_reparse_point(&m) && if directory { m.is_dir() } else { m.is_file() } => {
            Ok(Some(m))
        }
        Ok(_) => {
            let kind = if directory { "directory" } else { "file" };
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} must be a regular {kind}", path.display()),
            ))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The latest entry per key in `f`, and how many of its lines are records. With `foreign`, every line that is not a
/// record is copied to it with the delimiter read (none for an unterminated last line).
fn records(
    f: std::fs::File,
    mut foreign: Option<&mut Vec<u8>>,
) -> io::Result<(BTreeMap<String, ManifestEntry>, usize)> {
    let mut map = BTreeMap::new();
    let mut legacy = BTreeMap::new();
    let mut record_lines = 0usize;
    let mut r = io::BufReader::new(f);
    let mut line = vec![];
    loop {
        line.clear();
        if r.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let body = line.strip_suffix(b"\n").unwrap_or(&line);
        let entry = serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|value| ManifestEntry::from_value(value, body));
        match (entry, foreign.as_deref_mut()) {
            (Some(e), _) => {
                record_lines += 1;
                if e.uses_legacy_spelling() {
                    legacy.insert(e.output.to_lowercase(), e);
                } else {
                    map.insert(e.output.clone(), e);
                }
            }
            (None, Some(keep)) => keep.extend_from_slice(&line),
            (None, None) => {}
        }
    }
    if !legacy.is_empty() {
        // An exact record supersedes the old claim for its folded spelling (LY19).
        for spelling in map.keys() {
            legacy.remove(&spelling.to_lowercase());
        }
        map.append(&mut legacy);
    }
    Ok((map, record_lines))
}

/// Runs `f` holding the process's [`APPEND_LOCK`], then `dir`'s cross-process `manifest.lock`: the one place either
/// lock is taken, so every path takes them in that order. `None` when the file lock stayed held past `wait`.
fn with_locks<T>(dir: &Path, wait: Duration, f: impl FnOnce() -> T) -> io::Result<Option<T>> {
    let locks = {
        let _span = profile::span(Timing::ManifestWait);
        let process = APPEND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        checked_entry(dir, true)?;
        // Fields drop in order: the file lock is released before the mutex, so a thread woken by the mutex never meets
        // this process's own handle on the lock file and waits out a retry while holding the mutex.
        FileLock::take(&dir.join("manifest.lock"), wait)?.map(|file| (file, process))
    };
    Ok(locks.map(|_held| f()))
}

pub fn sha256_file(path: &Path) -> io::Result<String> {
    crate::publish::hashing(path);
    crate::publish::hash_reader(std::fs::File::open(path)?)
}

/// SHA-256 of the value's compact JSON. Struct fields serialise in declaration order and maps are ordered, so the
/// hash is stable for equal values.
pub fn sha256_json<T: Serialize>(v: &T) -> Result<String, serde_json::Error> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(v)?)))
}

/// The manifest's `profile_sha256` for an output written with `p` (spec §8 `if-changed`), over [`profile_json`].
pub fn profile_sha256(p: &Profile) -> Result<String, serde_json::Error> {
    Ok(crate::publish::sha256_hex(profile_json(p)?.as_bytes()))
}

/// The normalized compact Profile in struct order, shared by current and historic hashes (Note PU). `mips.variance_bake`
/// is never in it, and the retired `mips.normal` is `renormalize` whatever the profile holds, except on a `coat_normal`
/// that bakes: a bake from another file is told by the record's bake source, but a coat bakes into itself, so its hash
/// says it, as `renormalize_bake`.
pub(crate) fn profile_json(p: &Profile) -> Result<String, serde_json::Error> {
    let normal = if p.subtype.info().self_bakes() && p.bakes_variance() {
        NormalMips::RenormalizeBake
    } else {
        NormalMips::Renormalize
    };
    if p.mips.normal == normal && p.mips.variance_bake.is_none() {
        return serde_json::to_string(p);
    }
    let mut q = p.clone();
    q.mips.normal = normal;
    q.mips.variance_bake = None;
    serde_json::to_string(&q)
}

#[cfg(test)]
mod tests {
    #[test]
    fn unknown_type_keeps_ownership() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("test.dds");
        std::fs::write(&out, b"test").unwrap();
        let hash = crate::publish::sha256_hex(b"test");
        let raw = serde_json::json!({"schema":1,"output":"test.dds","profile":{"subtype":"lost-pack"},"output_sha256":hash});
        let entry = super::ManifestEntry::from_value(raw, b"").unwrap();
        assert_eq!(entry.subtype().unwrap().id(), "lost-pack");
        assert!(entry.wrote(&out, &hash));
    }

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

    /// Note NN7: a record names only the routes its mips took that have a name today, in-range first.
    #[test]
    fn a_bc6h_max_tag_names_the_taken_routes_with_a_name() {
        let names = |ir: Option<&str>, hdr: Option<&str>| Bc6hMaxNames {
            ir: ir.map(Into::into),
            hdr: hdr.map(Into::into),
        };
        let both = names(Some("fork-bc6h-r2-ir"), Some("fork-bc6h-r1-hdr"));
        let tag = |n: &Bc6hMaxNames, ir, hdr| n.record_tag(ir, hdr);
        assert_eq!(
            tag(&both, true, true).as_deref(),
            Some("fork-bc6h-r2-ir+fork-bc6h-r1-hdr")
        );
        assert_eq!(tag(&both, true, false).as_deref(), Some("fork-bc6h-r2-ir"));
        assert_eq!(tag(&both, false, true).as_deref(), Some("fork-bc6h-r1-hdr"));
        assert_eq!(tag(&both, false, false), None);
        let hdr_only = names(None, Some("fork-bc6h-r1-hdr"));
        assert_eq!(
            tag(&hdr_only, true, true).as_deref(),
            Some("fork-bc6h-r1-hdr")
        );
        assert_eq!(tag(&hdr_only, true, false), None);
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

    /// Note PB2: 3.6 moves no mark. 3.7 moves the four types that bake a normal's variance (Note PS2), and
    /// `hair_normal_flow` is new in it (Note PP), and the two of menu and sky art, which has no mips (Note RM1); every
    /// other sub-type stays on 3.5.0. The RDO ID is separate: 3.7 moves it, so an RDO output of 3.6 is an older encode.
    #[test]
    fn the_baked_types_and_hair_normal_flow_are_marked_3_7_0() {
        use Subtype::*;
        for st in Subtype::ALL {
            let want = if matches!(
                st,
                HairNormalFlow | CoatNormal | Rmaos | SkinRfaos | ComplexMaterial | UiSky | HdrSky
            ) {
                "3.7.0"
            } else {
                "3.5.0"
            };
            assert_eq!(encode_version(st), want, "{st:?}");
        }
        assert_eq!(ENGINE_VERSION, "3.8.0");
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

    /// Note NR9: no hint is no key (no built-in hash moves); a hint is hashed, and each axis's value counts.
    #[test]
    fn profile_hash_moves_only_with_the_mesh_clamp_hint() {
        use crate::edge_evidence::EdgeEvidence;
        let p = PresetRegistry::builtin()
            .unwrap()
            .profile("cs-quality", Target::Cs, Subtype::Diffuse)
            .unwrap();
        assert!(p.edge_evidence.is_none());
        assert!(serde_json::to_value(&p)
            .unwrap()
            .get("edge_evidence")
            .is_none());
        let hashed = |u, v| {
            let mut q = p.clone();
            q.edge_evidence = Some(EdgeEvidence {
                u_wrap: u,
                v_wrap: v,
            });
            profile_sha256(&q).unwrap()
        };
        let base = profile_sha256(&p).unwrap();
        let (wrap_u, clamp_u) = (hashed(Some(true), None), hashed(Some(false), None));
        assert_ne!(wrap_u, base);
        assert_ne!(wrap_u, clamp_u);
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
        let mut v = serde_json::to_value(&p).unwrap();
        assert!(v["mips"].get("coverage_target").is_none());
        v["mips"]["coverage_target"] = "texels".into();
        let explicit: Profile = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(
            profile_sha256(&p).unwrap(),
            profile_sha256(&explicit).unwrap()
        );
        v["mips"]["coverage_target"] = "sampled".into();
        let sampled: Profile = serde_json::from_value(v).unwrap();
        assert_ne!(
            profile_sha256(&p).unwrap(),
            profile_sha256(&sampled).unwrap()
        );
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

    /// Note PU: the retired `mips.normal` is in no type's hash, and `mips.variance_bake` only in a `coat_normal`'s, whose
    /// bake no recorded source tells; there a value equal to the default hashes as an unset one.
    #[test]
    fn only_a_coats_hash_tells_whether_it_bakes() {
        let reg = PresetRegistry::builtin().unwrap();
        for st in Subtype::ALL {
            let mut p = reg.profile("cs-quality", Target::Cs, st).unwrap();
            let unset = profile_sha256(&p).unwrap();
            for switch in [None, Some(true), Some(false)] {
                for normal in [NormalMips::Renormalize, NormalMips::RenormalizeBake] {
                    p.mips.normal = normal;
                    p.mips.variance_bake = switch;
                    let differs = st == Subtype::CoatNormal && switch == Some(false);
                    assert_eq!(
                        profile_sha256(&p).unwrap() != unset,
                        differs,
                        "{st:?} {switch:?} {normal:?}"
                    );
                }
            }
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

    #[cfg(windows)]
    fn record(output: &str) -> ManifestRecord {
        let reg = PresetRegistry::builtin().unwrap();
        let profile = reg
            .profile("cs-quality", Target::Cs, Subtype::Diffuse)
            .unwrap();
        ManifestRecord {
            schema: MANIFEST_SCHEMA,
            ts: crate::events::now_rfc3339(),
            engine_version: ENGINE_VERSION.into(),
            encode_version: Some(encode_version(profile.subtype).into()),
            engine_commit: engine_commit().into(),
            encoders: EncoderVersions::current(crate::encode::Bc7Route::Std),
            isa: dispatched_isa().into(),
            preset: PresetRef::for_preset(&reg, "cs-quality", None).unwrap(),
            profile_sha256: profile_sha256(&profile).unwrap(),
            profile,
            provenance: Default::default(),
            source: "in/x.png".into(),
            source_sha256: "s".into(),
            sources: vec![],
            output: output.into(),
            spelling: Some(ManifestSpelling::Exact),
            validation: Default::default(),
            bc1_model: None,
            rdo: None,
            shader: None,
            output_stamp: None,
            output_sha256: None,
            copied_from: None,
        }
    }

    /// The compaction threshold the tests load with, through `load_above`.
    const TEST_MIN: u64 = 1024;

    #[test]
    fn the_production_compaction_threshold_is_32_mib() {
        assert_eq!(COMPACT_MIN_BYTES, 32 << 20);
    }

    /// The record line for `r<i>.dds`, padded with spaces to 64 bytes so a file past `TEST_MIN` has few lines.
    fn padded_record(i: usize) -> Vec<u8> {
        let mut line = format!(r#"{{"schema":1,"output":"r{i}.dds"}}"#).into_bytes();
        line.resize(1 << 6, b' ');
        line.push(b'\n');
        line
    }

    /// Four records repeated until the file is past `TEST_MIN`, with `between` after the first half. Each output
    /// gets `n` records, and compaction needs more than three per output (`n` is 4 at these sizes).
    fn compactable(between: &[u8]) -> Vec<u8> {
        let block: Vec<u8> = (0..4).flat_map(padded_record).collect();
        let n = TEST_MIN as usize / block.len() + 1;
        assert!(n > 3, "the fixture would not compact");
        let mut bytes = block.repeat(n / 2);
        bytes.extend_from_slice(between);
        bytes.extend(block.repeat(n - n / 2));
        bytes
    }

    fn write_manifest(m: &Manifest, bytes: &[u8]) {
        std::fs::create_dir_all(m.path().parent().unwrap()).unwrap();
        std::fs::write(m.path(), bytes).unwrap();
    }

    /// `write_manifest` with the file's mtime set to a fixed old time, which a rewrite would change; returns it.
    fn write_aged(m: &Manifest, bytes: &[u8]) -> std::time::SystemTime {
        write_manifest(m, bytes);
        let t = std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        let f = std::fs::File::options().write(true).open(m.path()).unwrap();
        f.set_modified(t).unwrap();
        t
    }

    fn mtime(m: &Manifest) -> std::time::SystemTime {
        std::fs::metadata(m.path()).unwrap().modified().unwrap()
    }

    #[cfg(windows)]
    fn link_manifest(manifest: &Manifest, target: &Manifest) -> PathBuf {
        std::fs::create_dir_all(manifest.dir()).unwrap();
        match std::os::windows::fs::symlink_file(target.path(), manifest.path()) {
            Ok(()) => return manifest.path().to_owned(),
            Err(e) => assert_eq!(
                e.raw_os_error(),
                Some(1314),
                "cannot create file symlink: {e}"
            ),
        };
        std::fs::remove_dir(manifest.dir()).unwrap();
        let junction = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(manifest.dir())
            .arg(target.dir())
            .output();
        assert!(
            junction.as_ref().is_ok_and(|o| o.status.success()),
            "mklink /J failed: {junction:?}"
        );
        manifest.dir().to_owned()
    }

    #[test]
    fn exact_record_retires_the_legacy_unicode_lowercase_claim() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let m = Manifest::at(root);
        let exact = "\u{130}/wall.dds";
        let lower = "i\u{307}/wall.dds";
        let legacy = serde_json::json!({"schema": MANIFEST_SCHEMA, "output": lower});
        write_manifest(&m, format!("{legacy}\n").as_bytes());
        let entries = m.read().unwrap();
        assert_eq!(
            output_record(&entries, root, &root.join(exact))
                .unwrap()
                .output,
            lower
        );

        let upgraded = serde_json::json!({
            "schema": MANIFEST_SCHEMA, "output": exact, "spelling": "exact"
        });
        let legacy_lines = format!("{legacy}\n").repeat(4);
        let lines = format!("{legacy_lines}{upgraded}\n");
        write_manifest(&m, lines.as_bytes());
        let entries = m.compact().unwrap();
        assert_eq!(entries.len(), 1, "keys: {:?}", entries.keys());
        assert_eq!(
            std::fs::read_to_string(m.path()).unwrap(),
            format!("{upgraded}\n")
        );
        assert_eq!(m.read().unwrap(), entries);
        assert!(output_record(&entries, root, &root.join(lower)).is_none());
        assert_eq!(
            output_record(&entries, root, &root.join(exact))
                .unwrap()
                .raw,
            upgraded
        );
    }

    /// Note PP: only the very bytes recorded, under the output's exact spelling or a legacy lower-case one, give a type.
    #[test]
    fn written_subtype_needs_the_recorded_bytes() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let sha = crate::publish::sha256_hex(b"ours");
        let line = |output: &str, exact: bool, st: &str, sha: Option<&str>| {
            let mut v = serde_json::json!({
                "schema": MANIFEST_SCHEMA, "output": output, "profile": {"subtype": st}
            });
            if exact {
                v["spelling"] = "exact".into();
            }
            if let Some(sha) = sha {
                v["output_sha256"] = sha.into();
            }
            format!("{v}\n")
        };
        let (packed, flow) = ("hair_normal_flow", "flow");
        let m = Manifest::at(root);
        let text = [
            line("Hair/Ours_n.dds", true, packed, Some(&sha)),
            line("hair/legacy_flow.dds", false, flow, Some(&sha)),
            line("hair/edited_n.dds", true, packed, Some(&sha)),
            line("hair/gone_n.dds", true, packed, Some(&sha)),
            line("hair/nohash_n.dds", true, packed, None),
            line("hair/newer_n.dds", true, "not_a_type_yet", Some(&sha)),
        ]
        .concat();
        write_manifest(&m, text.as_bytes());
        std::fs::create_dir(root.join("Hair")).unwrap();
        for (name, bytes) in [
            ("Ours_n", "ours"),
            ("Legacy_flow", "ours"),
            ("edited_n", "edited"),
            ("nohash_n", "ours"),
            ("newer_n", "ours"),
            ("unrecorded_n", "ours"),
        ] {
            std::fs::write(root.join(format!("Hair/{name}.dds")), bytes).unwrap();
        }
        let entries = m.read().unwrap();
        for (output, want) in [
            ("Hair/Ours_n.dds", Some(Subtype::HairNormalFlow)),
            ("Hair/Legacy_flow.dds", Some(Subtype::Flow)),
            ("hair/edited_n.dds", None),
            ("hair/gone_n.dds", None),
            ("hair/nohash_n.dds", None),
            (
                "hair/newer_n.dds",
                Some(Subtype::parse_id("not_a_type_yet").unwrap()),
            ),
            ("hair/unrecorded_n.dds", None),
        ] {
            let got = written_subtype(&entries, root, &root.join(output)).unwrap();
            assert_eq!(got, want, "{output}");
        }
    }

    /// Note NK9: the stored bytes of `profile` and `profile_sha256` stand while the caller passes them unchanged, a number
    /// spelled its own way included; a member the caller changed is written as passed.
    #[test]
    fn a_raw_append_writes_a_changed_profile_member() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        let line =
            r#"{"schema":2,"output":"a.dds","profile": {"t":1.50e0},"profile_sha256": "old"}"#;
        write_manifest(&m, format!("{line}\n").as_bytes());
        let last = || {
            let text = std::fs::read_to_string(m.path()).unwrap();
            text.lines().last().unwrap().to_owned()
        };
        let entry = m.read().unwrap().remove("a.dds").unwrap();
        let mut fields = entry.raw.as_object().unwrap().clone();
        fields.insert("ts".into(), "now".into());
        m.append_raw(&entry, &fields).unwrap();
        let kept = [r#""profile": {"t":1.50e0}"#, r#""profile_sha256": "old""#];
        assert!(kept.iter().all(|part| last().contains(part)), "{}", last());

        fields.insert("profile".into(), serde_json::json!({"t": 2.0}));
        m.append_raw(&entry, &fields).unwrap();
        assert!(last().contains(r#""profile":{"t":2.0}"#), "{}", last());
        assert!(last().contains(kept[1]), "{}", last());

        fields.insert("profile_sha256".into(), "new".into());
        m.append_raw(&entry, &fields).unwrap();
        assert!(last().contains(r#""profile_sha256":"new""#), "{}", last());
    }

    /// Note PX24: only a planned output in the export folder is found by its full path, in the spelling recorded.
    #[test]
    fn a_planned_output_beside_the_output_root_is_found_in_the_export_folder_only() {
        let d = tempfile::tempdir().unwrap();
        let export = d.path().join("out");
        let input = d.path().join("textures/armor");
        std::fs::create_dir_all(&input).unwrap();
        let mut req = BatchRequest::new(vec![input], export.clone(), Target::Cs);
        assert_eq!(req.output_root, export.join("textures/armor"), "guard");
        let find = |req: &BatchRequest, recorded: &Path, output: &Path| {
            let record = record_path(&req.output_root, recorded);
            let line = serde_json::json!({
                "schema": MANIFEST_SCHEMA, "output": record, "spelling": "exact"
            });
            let entry = ManifestEntry::from_value(line, b"").unwrap();
            let entries = [(record, entry)].into();
            planned_record(&entries, req, output).is_some()
        };
        let pbr = export.join("textures/pbr/Iron.dds");
        assert!(find(&req, &pbr, &pbr));
        assert!(!find(&req, &pbr, &export.join("textures/pbr/iron.dds")));
        assert!(!find(&req, &pbr, &export.join("textures/pbr/other.dds")));
        let inside = req.output_root.join("Iron.dds");
        assert!(find(&req, &inside, &inside));
        for beside in [
            d.path().join("other/Iron.dds"),
            export.join("../other/Iron.dds"),
        ] {
            assert!(!find(&req, &beside, &beside), "{beside:?}");
        }
        req.export_root = None;
        assert!(!find(&req, &pbr, &pbr), "the output root is the folder");
    }

    /// Note PX24: a path relative to the output root, one on a drive and one on a share can have the same components. The
    /// file of one is never owned by the record of another, in a manifest read from disk.
    #[test]
    fn a_record_of_another_kind_of_path_owns_nothing() {
        const REST: &str = "textures/pbr/armor/Iron.dds";
        // The export folder; the text an unmarked record of its file has; whether that text still says what it is.
        let cases: &[(&str, &str, bool)] = match cfg!(windows) {
            true => &[
                (r"\\nas\mods", "nas/mods", false),
                (r"\\?\UNC\nas\mods\out", "?/UNC/nas/mods/out", false),
                (r"\\?\D:\mods", "?/D:/mods", false),
                (r"D:\mods", "D:/mods", true),
                ("mods", "mods", false),
            ],
            false => &[("/srv/mods", "srv/mods", false), ("mods", "mods", false)],
        };
        let line_of = |engine: &str, output: &str| {
            let v = serde_json::json!({
                "schema": MANIFEST_SCHEMA, "output": output, "spelling": "exact",
                "engine_version": engine, "profile": {"subtype": "normal"}, "output_sha256": "x",
            });
            format!("{v}\n")
        };
        let line = |output: &str| line_of(ENGINE_VERSION, output);
        let mut wrong = vec![];
        for &(export, unmarked, told) in cases {
            let d = tempfile::tempdir().unwrap();
            let m = Manifest::at(d.path());
            let export = Path::new(export);
            let root = export.join("textures").join("armor");
            let mut req = BatchRequest::new(vec![], root.clone(), Target::Cs);
            req.export_root = Some(export.to_path_buf());
            let (outside, inside) = (export.join(REST), root.join(unmarked).join(REST));
            let owner = |text: &str, output: &Path| {
                write_manifest(&m, text.as_bytes());
                let e = m.read().unwrap();
                let planned = planned_record(&e, &req, output).map(|e| e.output.clone());
                let any = own_record(&e, &root, output, true)
                    .or_else(|| outside_record(&e, &root, output));
                assert_eq!(any.map(|e| e.output.clone()), planned, "both lookups agree");
                planned
            };
            let old = line_of("3.6.0", &format!("{unmarked}/{REST}"));
            if owner(&old, &outside).is_some() != told {
                wrong.push(format!("{export:?}: the unmarked record"));
            }
            let own = record_path(&root, &outside);
            if owner(&line(&own), &outside) != Some(own.clone()) {
                wrong.push(format!("{export:?}: its own record {own}"));
            }
            // A drive's name can't be a folder's, so no file lies there.
            if !told {
                if owner(&old, &inside).is_some() {
                    wrong.push(format!("{export:?}: the unmarked record, inside"));
                }
                let relative = record_path(&root, &inside);
                let both = line(&relative) + &line(&own);
                if owner(&both, &inside).as_ref() != Some(&relative)
                    || owner(&both, &outside).as_ref() != Some(&own)
                    || owner(&line(&own), &inside).is_some()
                {
                    wrong.push(format!("{export:?}: {relative} and {own}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Note RL8: an old record whose path has a `textures` folder is still its own file's where nothing can lie beside the
    /// output root.
    #[test]
    fn an_old_record_only_its_own_file_can_have_still_owns_it() {
        let d = tempfile::tempdir().unwrap();
        let export = d.path().join("textures/out");
        let mut req = BatchRequest::new(vec![], export.clone(), Target::Cs);
        let output = "a/textures/pbr/arch/x.dds";
        let owns = |req: &BatchRequest| {
            let line = serde_json::json!({
                "schema": MANIFEST_SCHEMA, "output": output, "spelling": "exact", "engine_version": "3.6.0",
            });
            let entry = ManifestEntry::from_value(line, b"").unwrap();
            let entries = [(output.to_owned(), entry)].into();
            planned_record(&entries, req, &req.output_root.join(output)).is_some()
        };
        assert!(owns(&req), "a folder of mods");
        req.output_root = export.join("textures/all");
        req.export_root = Some(export);
        assert!(!owns(&req));
    }

    /// Note PP: `record_path` stores an output outside `root` by its full path, and `written_subtype` finds it there.
    /// `output_record` alone does not, because it can't tell which folders count.
    #[test]
    fn written_subtype_finds_an_output_outside_the_manifest_root() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures/armor");
        let output = d.path().join("textures/pbr/Iron_n.dds");
        std::fs::create_dir_all(output.parent().unwrap()).unwrap();
        std::fs::write(&output, b"ours").unwrap();
        let m = Manifest::at(&root);
        let line = serde_json::json!({
            "schema": MANIFEST_SCHEMA, "output": record_path(&root, &output), "spelling": "exact",
            "profile": {"subtype": "normal"}, "output_sha256": crate::publish::sha256_hex(b"ours"),
        });
        write_manifest(&m, format!("{line}\n").as_bytes());
        let entries = m.read().unwrap();
        let got = written_subtype(&entries, &root, &output).unwrap();
        assert_eq!(got, Some(Subtype::Normal));
        let other = output.with_file_name("other_n.dds");
        assert_eq!(written_subtype(&entries, &root, &other).unwrap(), None);
        assert!(output_record(&entries, &root, &output).is_none());
        std::fs::write(&output, b"edited").unwrap();
        assert_eq!(written_subtype(&entries, &root, &output).unwrap(), None);
    }

    #[cfg(windows)]
    #[test]
    fn manifest_append_refuses_a_link() {
        let d = tempfile::tempdir().unwrap();
        let manifest = Manifest::at(&d.path().join("out"));
        let target = Manifest::at(&d.path().join("other"));
        let bytes = b"{\"user\":\"keep\"}\n";
        write_manifest(&target, bytes);
        let link = link_manifest(&manifest, &target);
        let linked_to = std::fs::read_link(&link).unwrap();

        let result = manifest.append(&record("wall.dds"));
        assert!(
            result.is_err(),
            "append through {link:?} returned {result:?}"
        );
        assert_eq!(std::fs::read(target.path()).unwrap(), bytes);
        assert_eq!(std::fs::read_link(&link).unwrap(), linked_to);
        assert!(!target.dir().join("manifest.lock").exists());
    }

    #[cfg(windows)]
    #[test]
    fn manifest_compaction_refuses_a_link() {
        let d = tempfile::tempdir().unwrap();
        let manifest = Manifest::at(&d.path().join("out"));
        let target = Manifest::at(&d.path().join("other"));
        let bytes = compactable(b"");
        write_manifest(&target, &bytes);
        let link = link_manifest(&manifest, &target);
        let linked_to = std::fs::read_link(&link).unwrap();

        assert!(
            manifest.load_above(TEST_MIN).is_err(),
            "loaded a compactable manifest through {link:?}"
        );
        assert_eq!(std::fs::read_link(&link).unwrap(), linked_to);
        assert!(
            std::fs::read(target.path()).unwrap() == bytes,
            "target changed"
        );
        assert!(!target.dir().join("manifest.lock").exists());
    }

    /// A big file with no record is never compacted: compaction would leave nothing of it, and rewriting the same
    /// bytes is a needless write (the mtime shows it).
    #[test]
    fn a_big_file_of_foreign_lines_is_never_emptied() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        let line = b"not a record\n";
        let t = write_aged(&m, &line.repeat(2 * TEST_MIN as usize / line.len()));
        let before = std::fs::metadata(m.path()).unwrap().len();
        assert!(m.load_above(TEST_MIN).unwrap().is_empty());
        assert_eq!(std::fs::metadata(m.path()).unwrap().len(), before);
        assert_eq!(mtime(&m), t, "rewritten");
    }

    /// FS-C20: only record lines compaction would drop count toward its trigger. A big file of mostly foreign lines
    /// with a few unique records has none to drop, so loads read it and never rewrite it.
    #[test]
    fn a_big_file_of_mostly_foreign_lines_is_not_rewritten() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        let line = b"not a record\n";
        let half = line.repeat(TEST_MIN as usize / line.len());
        let mut bytes = half.clone();
        for i in 0..3 {
            bytes.extend(format!("{{\"schema\":1,\"output\":\"r{i}.dds\"}}\n").bytes());
        }
        bytes.extend_from_slice(&half);
        let t = write_aged(&m, &bytes);
        for _ in 0..2 {
            assert_eq!(m.load_above(TEST_MIN).unwrap().len(), 3);
        }
        assert!(std::fs::read(m.path()).unwrap() == bytes, "rewritten");
        assert_eq!(mtime(&m), t, "rewritten");
    }

    /// Compaction copies each foreign line with the delimiter it was read with: an unterminated final fragment (not
    /// UTF-8 either) stays unterminated.
    #[test]
    fn compaction_keeps_an_unterminated_foreign_fragment_as_it_is() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        let tail = b"\xff\xfe torn";
        let mut bytes = compactable(b"");
        bytes.extend_from_slice(tail);
        write_manifest(&m, &bytes);
        assert_eq!(m.load_above(TEST_MIN).unwrap().len(), 4);
        let after = std::fs::read(m.path()).unwrap();
        assert!(
            after.len() < TEST_MIN as usize,
            "{} bytes left",
            after.len()
        );
        let (head, end) = after.split_at(after.len() - tail.len());
        assert_eq!(end, tail);
        let lines: Vec<&[u8]> = head.split(|&b| b == b'\n').collect();
        assert_eq!(lines.len(), 5, "{:?}", String::from_utf8_lossy(&after));
        for (i, line) in lines[..4].iter().enumerate() {
            let v: serde_json::Value = serde_json::from_slice(line).unwrap();
            assert_eq!(v["output"], format!("r{i}.dds"));
        }
    }

    /// FS-T1 R1: the stamp is compared after the compacted file is staged and flushed, right before the rename. An
    /// append that lands after staging survives, the compaction is skipped, and its staged file is removed.
    #[test]
    fn an_append_after_staging_survives_compaction() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        let bytes = compactable(b"");
        write_manifest(&m, &bytes);
        let late = b"{\"other\":\"late\"}\n";
        let path = m.path().to_path_buf();
        let _hook = crate::publish::on_before_swap(m.path(), move || {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(late).unwrap();
        });
        assert_eq!(m.load_above(TEST_MIN).unwrap().len(), 4);
        let mut want = bytes;
        want.extend_from_slice(late);
        assert!(
            std::fs::read(m.path()).unwrap() == want,
            "the late append was not kept as the only change"
        );
        let mut names: Vec<String> = std::fs::read_dir(m.path().parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let lock = if cfg!(windows) {
            vec!["manifest.lock"]
        } else {
            vec![]
        };
        assert_eq!(names, [vec!["manifest.jsonl"], lock].concat());
    }

    /// FS-T1 R1, Windows: tempfile's `persist` clears the staged file's TEMPORARY attribute before its move, a filesystem
    /// call after the stamp check. The staged file's attributes are final when the before-swap hook runs, so only the
    /// swap follows the check, and a foreign append made there survives. Catches `persist` after the check.
    #[cfg(windows)]
    #[test]
    fn nothing_but_the_swap_follows_the_stamp_check() {
        use std::os::windows::fs::MetadataExt;
        const TEMPORARY: u32 = 0x100;
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        let bytes = compactable(b"");
        write_manifest(&m, &bytes);
        let late = b"{\"other\":\"late\"}\n";
        let path = m.path().to_path_buf();
        let dir = path.parent().unwrap().to_path_buf();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let s = seen.clone();
        let _hook = crate::publish::on_before_swap(m.path(), move || {
            for e in std::fs::read_dir(&dir).unwrap() {
                let e = e.unwrap();
                if e.file_name().to_string_lossy().starts_with(".sdc-") {
                    s.lock()
                        .unwrap()
                        .push(e.metadata().unwrap().file_attributes());
                }
            }
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(late).unwrap();
        });
        assert_eq!(m.load_above(TEST_MIN).unwrap().len(), 4);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "one staged file at the hook");
        assert_eq!(
            seen[0] & TEMPORARY,
            0,
            "the staged file was still TEMPORARY"
        );
        let mut want = bytes;
        want.extend_from_slice(late);
        assert!(std::fs::read(m.path()).unwrap() == want);
    }

    #[cfg(windows)]
    #[test]
    fn a_dangling_lock_refuses_publication() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        std::fs::create_dir_all(m.dir()).unwrap();
        let lock = m.dir().join("manifest.lock");
        // A junction needs no symlink privilege.
        let missing = d.path().join("absent");
        let link = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&lock)
            .arg(&missing)
            .output()
            .unwrap();
        assert!(link.status.success(), "{link:?}");
        assert!(std::fs::symlink_metadata(&lock).is_ok());
        assert!(std::fs::metadata(&lock).is_err());
        assert!(m.check_appendable().is_err());
        let bytes = compactable(b"");
        write_manifest(&m, &bytes);
        assert_eq!(m.load_above(TEST_MIN).unwrap().len(), 4);
        assert_eq!(std::fs::read(m.path()).unwrap(), bytes);
        assert!(!missing.exists());
    }

    /// FS-C21: a lock file that cannot be opened at all (a folder at its path) is not contention. `load` skips the
    /// compaction and reads normally; `append` returns the I/O error and writes nothing.
    #[cfg(windows)]
    #[test]
    fn an_unopenable_lock_skips_compaction_and_fails_an_append() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        let bytes = compactable(b"");
        let t = write_aged(&m, &bytes);
        std::fs::create_dir(m.path().with_file_name("manifest.lock")).unwrap();
        assert_eq!(m.load_above(TEST_MIN).unwrap().len(), 4);
        let e = m.append(&record("b.dds")).unwrap_err();
        assert!(
            e.kind() != io::ErrorKind::ResourceBusy && e.raw_os_error().is_some(),
            "not the lock file's own error: {e:?}"
        );
        assert!(std::fs::read(m.path()).unwrap() == bytes, "rewritten");
        assert_eq!(mtime(&m), t, "rewritten");
    }

    /// An export folder made as a hard-linked copy shares the manifest, and an append goes to this folder alone, one
    /// line each, behind what was there byte for byte. The copy is put in place whole: at the swap the manifest reads.
    #[test]
    fn an_append_leaves_the_other_names_of_a_hard_linked_manifest_alone() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(&d.path().join("this"));
        m.append(&record("a.dds")).unwrap();
        // A line an earlier writer left torn.
        let mut before = std::fs::read(m.path()).unwrap();
        before.extend_from_slice(b"{\"torn");
        std::fs::write(m.path(), &before).unwrap();
        let other = d.path().join("other.jsonl");
        std::fs::hard_link(m.path(), &other).unwrap();
        let swaps = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (n, path, whole) = (swaps.clone(), m.path().to_path_buf(), before.clone());
        let _hook = crate::publish::on_before_swap(m.path(), move || {
            assert!(std::fs::read(&path).unwrap() == whole);
            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let (b, c) = (record("b.dds"), record("c.dds"));
        m.append(&b).unwrap();
        m.append(&c).unwrap();
        assert!(
            std::fs::read(&other).unwrap() == before,
            "the other folder's"
        );
        let mut want = before;
        for r in [&b, &c] {
            if !want.ends_with(b"\n") {
                want.push(b'\n');
            }
            want.extend(serde_json::to_vec(r).unwrap());
            want.push(b'\n');
        }
        assert_eq!(
            String::from_utf8_lossy(&std::fs::read(m.path()).unwrap()),
            String::from_utf8_lossy(&want)
        );
        assert_eq!(
            swaps.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "copied once"
        );
    }

    /// When the copy can't be put in place, nothing is appended to the shared file.
    #[test]
    fn a_failed_copy_of_a_hard_linked_manifest_appends_nothing() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(&d.path().join("this"));
        m.append(&record("a.dds")).unwrap();
        let mut before = std::fs::read(m.path()).unwrap();
        let other = d.path().join("other.jsonl");
        std::fs::hard_link(m.path(), &other).unwrap();
        // Another writer between the read and the swap.
        let path = m.path().to_path_buf();
        let _hook = crate::publish::on_before_swap(m.path(), move || {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(b"late\n").unwrap();
        });
        m.append(&record("b.dds")).unwrap_err();
        before.extend_from_slice(b"late\n");
        assert!(std::fs::read(m.path()).unwrap() == before);
        assert!(std::fs::read(&other).unwrap() == before);
    }

    /// Note SK2: a reader appends nothing, so a folder at the lock path keeps it from no record.
    #[test]
    fn a_folder_at_the_lock_path_keeps_no_reader_from_the_records() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        m.append(&record("a.dds")).unwrap();
        let lock = m.path().with_file_name("manifest.lock");
        let _ = std::fs::remove_file(&lock);
        std::fs::create_dir(&lock).unwrap();
        assert_eq!(m.read().unwrap().len(), 1);
        assert_eq!(m.load().unwrap().len(), 1);
    }

    /// Compaction writes the latest records, then every line it does not recognise, byte for byte and in order.
    #[test]
    fn compaction_keeps_unrecognised_lines() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        let mut bytes = b"{\"other\":1}\n".to_vec();
        bytes.extend(compactable(b"{\"other\": 2}\n"));
        write_manifest(&m, &bytes);
        assert_eq!(m.load_above(TEST_MIN).unwrap().len(), 4);
        let after = std::fs::read(m.path()).unwrap();
        assert!(
            after.len() < TEST_MIN as usize,
            "{} bytes left",
            after.len()
        );
        let lines: Vec<&[u8]> = after.split(|&b| b == b'\n').collect();
        assert_eq!(lines.len(), 7, "{}", String::from_utf8_lossy(&after));
        for (i, line) in lines[..4].iter().enumerate() {
            let v: serde_json::Value = serde_json::from_slice(line).unwrap();
            assert_eq!(v["output"], format!("r{i}.dds"));
        }
        assert_eq!(lines[4..], [&b"{\"other\":1}"[..], b"{\"other\": 2}", b""]);
    }

    /// Compaction takes the cross-process lock only at once; held by another process, the file is left as it is.
    #[cfg(windows)]
    #[test]
    fn compaction_skips_when_another_process_holds_the_lock() {
        use crate::publish::test_support::LockChild;
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        let bytes = compactable(b"");
        write_manifest(&m, &bytes);
        let child = LockChild::spawn(
            "publish::tests::lock_child",
            &m.path().with_file_name("manifest.lock"),
        );
        assert_eq!(m.load_above(TEST_MIN).unwrap().len(), 4);
        assert!(
            std::fs::read(m.path()).unwrap() == bytes,
            "compacted under another process's lock"
        );
        child.release();
        m.load_above(TEST_MIN).unwrap();
        assert!(std::fs::metadata(m.path()).unwrap().len() < TEST_MIN);
    }

    /// An append waits `APPEND_WAIT` for the cross-process lock, then fails and writes nothing; once the other
    /// process lets go, it appends.
    #[cfg(windows)]
    #[test]
    fn an_append_fails_while_another_process_holds_the_lock() {
        use crate::publish::test_support::LockChild;
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        m.append(&record("a.dds")).unwrap();
        let before = std::fs::read(m.path()).unwrap();
        let child = LockChild::spawn(
            "publish::tests::lock_child",
            &m.path().with_file_name("manifest.lock"),
        );
        let start = std::time::Instant::now();
        let e = m.append(&record("b.dds")).unwrap_err();
        assert!(
            start.elapsed() >= APPEND_WAIT,
            "gave up after {:?}",
            start.elapsed()
        );
        assert!(e.to_string().contains("locked"), "{e}");
        assert!(
            std::fs::read(m.path()).unwrap() == before,
            "appended under another process's lock"
        );
        child.release();
        m.append(&record("b.dds")).unwrap();
        assert!(m.load().unwrap().contains_key("b.dds"));
    }

    /// Each optional field is read on its own: a field of the wrong shape is `None` (or empty `sources`) and costs
    /// the others nothing, a line without `spelling` is legacy (keyed lowercase) and keeps its other fields, and `raw`
    /// is the line's value untouched.
    #[test]
    fn a_record_reads_each_field_on_its_own() {
        let d = tempfile::tempdir().unwrap();
        let m = Manifest::at(d.path());
        let enc =
            serde_json::to_value(EncoderVersions::current(crate::encode::Bc7Route::Std)).unwrap();
        let stamp = serde_json::json!({"size": 7, "mtime_ns": 99, "extra": true});
        let preset = serde_json::json!({"id": "p", "version": "1", "sha256": "h"});
        let src = serde_json::json!({"path": "in/a.png", "sha256": "s1", "invert": true});
        let lines = [
            serde_json::json!({"schema": 2, "output": "good\\.\\A.dds", "spelling": "exact",
                "source_sha256": "ss", "profile_sha256": "pp", "engine_version": "3.5.0",
                "encode_version": "3.5.0", "sources": [src], "encoders": enc, "preset": preset,
                "bc1_model": "dual", "rdo": "r1", "output_stamp": stamp,
                "output_sha256": "abc", "copied_from": {"size": 1, "mtime_ns": 2}}),
            serde_json::json!({"schema": 2, "output": "bad.dds", "spelling": "exact",
                "encode_version": 3, "sources": [src, 5], "encoders": {"ispc": "x"},
                "preset": "p", "bc1_model": 4, "rdo": null, "output_stamp": "now",
                "output_sha256": 12, "copied_from": {"size": 1}}),
            serde_json::json!({"schema": 2, "output": "half.dds", "spelling": "exact",
                "sources": "in/a.png", "output_stamp": {"size": -1, "mtime_ns": 2},
                "copied_from": {"size": 1.5, "mtime_ns": 2}, "output_sha256": "ok"}),
            serde_json::json!({"schema": 99999999999u64, "output": "./Legacy\\Old.DDS",
                "source_sha256": "z", "output_stamp": {"size": 3, "mtime_ns": 4}}),
            serde_json::json!({"schema": "2", "output": "notarecord.dds"}),
            serde_json::json!({"schema": 2, "output": 5}),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        write_manifest(&m, text.as_bytes());
        let e = m.read().unwrap();
        assert_eq!(
            e.keys().collect::<Vec<_>>(),
            ["bad.dds", "good/A.dds", "half.dds", "legacy/old.dds"]
        );
        let good = &e["good/A.dds"];
        assert_eq!(good.raw, lines[0]);
        assert_eq!(good.encode_version.as_deref(), Some("3.5.0"));
        assert_eq!(good.sources.len(), 1);
        assert!(good.sources[0].invert);
        assert_eq!(good.encoders.as_ref().unwrap().ispc, enc["ispc"]);
        assert_eq!(good.preset.as_ref().unwrap().id, "p");
        assert_eq!(good.bc1_model.as_deref(), Some("dual"));
        assert_eq!(good.rdo.as_deref(), Some("r1"));
        let st = |size, mtime_ns| Some(crate::policy::SourceStamp { size, mtime_ns });
        assert_eq!(good.output_stamp, st(7, 99));
        assert_eq!(good.output_sha256.as_deref(), Some("abc"));
        assert_eq!(good.copied_from, st(1, 2));
        assert_eq!(
            (good.source_sha256.as_str(), good.profile_sha256.as_str()),
            ("ss", "pp")
        );

        let bad = &e["bad.dds"];
        assert!(bad.sources.is_empty(), "one bad source drops the list");
        assert_eq!(bad.encode_version, None);
        assert!(bad.encoders.is_none() && bad.preset.is_none());
        assert!(bad.bc1_model.is_none() && bad.rdo.is_none());
        assert!(bad.output_stamp.is_none() && bad.output_sha256.is_none());
        assert!(bad.copied_from.is_none());
        assert_eq!(bad.raw, lines[1]);

        let half = &e["half.dds"];
        assert!(half.sources.is_empty());
        assert!(half.output_stamp.is_none() && half.copied_from.is_none());
        assert_eq!(half.output_sha256.as_deref(), Some("ok"));

        let old = &e["legacy/old.dds"];
        assert_eq!(old.schema, u32::MAX);
        assert!(old.is_newer_schema() && old.uses_legacy_spelling());
        assert_eq!(old.output, "Legacy/Old.DDS");
        assert_eq!(old.output_stamp, st(3, 4));
        assert!(old.output_sha256.is_none() && old.sources.is_empty());
    }
}
