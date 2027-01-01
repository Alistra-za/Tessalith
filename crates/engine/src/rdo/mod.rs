//! Measured RDO settings for resolved texture profiles (Note LP).

use crate::api::usable_preset;
use crate::config::{AlphaPolicy, Bc7Weights, Format, Profile, RdoLevel, Subtype, Target};
use crate::dds::{DdsDesc, DdsError};
use crate::events::Stage;
use crate::pipeline::FileError;
use crate::presets::{chain_doc, default_preset_for, ConfigFile, PresetError, PresetRegistry};
use crate::quantize::EncoderInput;

mod table;

use table::TABLE;

/// Texture groups that share measured RDO levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RdoClass {
    Bc7Colour,
    Bc7ColourAlpha,
    /// BC7 maps scored by colour PSNR: `rmaos` and the other packed or generic data (Note NS).
    Bc7Data,
    /// Every BC7 single-vector normal sub-type, scored by pooled angle (Note NS); a dual-vector normal is unmeasured
    /// (Note PQ3).
    Bc7Normal,
    Bc1Colour,
    Bc3ColourAlpha,
    /// Opaque colour BC1 under `encoder.perceptual` (Note NR2).
    Bc1Perceptual,
    /// An opaque BC1 `rmaos`, plain or `channel` weighted (Note NR2).
    Bc1Data,
}

/// Classify a resolved profile by the format, subtype and alpha semantics used in the measurements.
/// Perceptual has a level only on opaque colour BC1 (Note NR2); the other perceptual exclusions are provisional
/// (RDO-Q5).
pub fn class(p: &Profile) -> Option<RdoClass> {
    use Format::{Bc1, Bc3, Bc7};
    use RdoClass::*;

    // BC5 missed the owner's 10% saving criterion within the angle budget (RDO-C-R16).
    if !matches!(p.format, Bc1 | Bc3 | Bc7)
        || (p.format == Bc7 && !matches!(p.encoder.bc7_weights, None | Some(Bc7Weights::Linear)))
        || p.bc1_one_bit_alpha()
    {
        return None;
    }

    let found = p
        .subtype
        .info()
        .rdo_class(p.format, p.alpha.policy, p.encoder.perceptual);
    found.filter(|&c| !p.encoder.perceptual || c == Bc1Perceptual)
}

impl crate::config::TypeInfo {
    fn rdo_class(self, format: Format, alpha: AlphaPolicy, perceptual: bool) -> Option<RdoClass> {
        use AlphaPolicy::Remove;
        use Format::{Bc1, Bc3, Bc7};
        use RdoClass::*;
        use Subtype::*;

        match self.subtype {
            Diffuse | LandscapeDiffuse | PbrAlbedo | SkinAlbedo | Glow | PbrSubsurface
            | PbrFuzz | PbrEmissive | SubsurfaceTint | BacklightTint | UiSky => {
                match (format, alpha) {
                    (Bc7, Remove) => Some(Bc7Colour),
                    (Bc7, _) => Some(Bc7ColourAlpha),
                    (Bc1, Remove) if perceptual => Some(Bc1Perceptual),
                    (Bc1, Remove) => Some(Bc1Colour),
                    (Bc3, Remove) => None,
                    (Bc3, _) => Some(Bc3ColourAlpha),
                    _ => None,
                }
            }
            // Note NR2 measured only opaque RMAOS on BC1.
            Rmaos if format == Bc1 => (alpha == Remove).then_some(Bc1Data),
            Normal | LandscapeNormal | PbrNormal | DetailNormal | Msn | CoatNormal | SkinWet
            | SkinDetail => (format == Bc7).then_some(Bc7Normal),
            Rmaos | SkinRfaos | Flow | GenericTwoChannel | GenericData => {
                (format == Bc7).then_some(Bc7Data)
            }
            Custom(_) | HairNormalFlow => None, // Unmeasured (Note PP).
            ComplexMaterial => None,            // Exact-zero alpha and margin guard.
            ComplexGrass => None,               // Corner-block guard.
            Cubemap => None,                    // Six faces.
            Envmask | Height | MsnSpecular | SkinSk | ProjectedNoise | Gray | HdrSky => None,
        }
    }
}

/// Why RDO does nothing for a profile. The private variants decide which reasons the run-level RDO-NO-LEVEL note
/// names (Note NR2): the two a later measurement could lift, not the types RDO excludes by design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoLevel {
    Unmeasured,
    ByType,
    ByFormat,
    Perceptual,
    Bc7Weights,
}

impl NoLevel {
    const fn text(self) -> &'static str {
        match self {
            Self::Unmeasured => "no effect: no measured level for this texture type",
            Self::ByType => "no effect: not used for this texture type",
            Self::ByFormat => "no effect: not used for this format",
            Self::Perceptual => "no effect: not used with Perceptual",
            Self::Bc7Weights => "no effect: not used with BC7 weighting",
        }
    }

    const fn is_noted(self) -> bool {
        matches!(self, Self::Unmeasured | Self::Perceptual)
    }
}

fn no_level(p: &Profile) -> Option<NoLevel> {
    use crate::config::Category;

    if let Some(class) = class(p) {
        return [RdoLevel::Light, RdoLevel::Balanced, RdoLevel::Strong]
            .iter()
            .all(|&level| predicted(class, level).is_none())
            .then_some(NoLevel::Unmeasured);
    }
    let category = p.subtype.category();
    if matches!(category, Category::Grayscale | Category::Hdr)
        || p.subtype.is_custom()
        || p.subtype.is_complex_material()
        || p.subtype.is_complex_grass()
        || p.subtype.is_cubemap()
    {
        return Some(NoLevel::ByType);
    }
    if p.subtype.info().dual_vector().is_some() {
        return Some(NoLevel::Unmeasured);
    }
    let supported_format = match p.format {
        Format::Bc7 => true,
        Format::Bc1 => {
            category == Category::Color
                && p.alpha.policy == AlphaPolicy::Remove
                && !p.bc1_one_bit_alpha()
        }
        Format::Bc3 => category == Category::Color && p.alpha.policy != AlphaPolicy::Remove,
        _ => false,
    };
    Some(if !supported_format {
        NoLevel::ByFormat
    } else if p.encoder.perceptual {
        NoLevel::Perceptual
    } else if p.format == Format::Bc7
        && !matches!(p.encoder.bc7_weights, None | Some(Bc7Weights::Linear))
    {
        NoLevel::Bc7Weights
    } else {
        NoLevel::ByFormat
    })
}

/// Why `encoder.rdo` changes nothing for `p`, in the words the GUI shows beside the field; `None` when RDO applies.
/// A class without a measured level reads "no measured level for this texture type" (Note NR2).
pub fn no_level_reason(p: &Profile) -> Option<&'static str> {
    no_level(p).map(NoLevel::text)
}

/// The reason RDO-NO-LEVEL names for `p`: [`no_level_reason`] when a later measurement could lift it (Perceptual, a
/// class with no level), `None` for a type RDO excludes by design, so an RDO run does not print it for every file.
pub(crate) fn noted_no_level_reason(p: &Profile) -> Option<&'static str> {
    no_level(p)
        .filter(|reason| reason.is_noted())
        .map(NoLevel::text)
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Level {
    pub lambda: f32,
    pub loss_db: f32,
    pub saving_pct: f32,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub class: RdoClass,
    pub levels: [Option<Level>; 3],
}

fn level_in(rows: &[Row], class: RdoClass, index: usize) -> Option<Level> {
    rows.iter().find(|row| row.class == class)?.levels[index]
}

fn level_index(level: RdoLevel) -> Option<usize> {
    match level {
        RdoLevel::Off => None,
        RdoLevel::Light => Some(0),
        RdoLevel::Balanced => Some(1),
        RdoLevel::Strong => Some(2),
    }
}

#[doc(hidden)]
pub const TABLE_SHA256: &str = table::TABLE_SHA256;

/// Note LP: names the bytes RDO writes for a given profile: the method and its parameters, the stream unit, the
/// table revision and the pricing. Move it in the commit that changes the RDO pass, a guard, the stream unit,
/// `table.rs` in a way that alters RDO output (a lambda's bits or a level's presence), the vendored liblz4
/// (`lz4f::liblz4_version()`, Note IJ), its frame settings in `lz4f`'s shim (level 10 with `favorDecSpeed` since t6,
/// Note PO) or Pack's rule (`lz4f::INDEPENDENT_ABOVE`, IK10); `rdo_outputs_are_pinned_or_the_rdo_id_moved` fails
/// otherwise, except for the frame settings, which no pin field holds.
pub const RDO_ENCODE_ID: &str = "lz4n-u64k-r64k-s2048-t6";

/// Every shipped class and non-Off level, including absent levels.
#[doc(hidden)]
pub fn table_lambda_bits() -> Vec<(RdoClass, RdoLevel, Option<u32>)> {
    TABLE
        .iter()
        .flat_map(|row| {
            [RdoLevel::Light, RdoLevel::Balanced, RdoLevel::Strong]
                .into_iter()
                .zip(row.levels)
                .map(move |(level, entry)| (row.class, level, entry.map(|e| e.lambda.to_bits())))
        })
        .collect()
}

/// Note LP: the predicted loss (dB: colour PSNR, RGBA PSNR for `Bc7Data`, pooled angle-dB for `Bc7Normal`) and typical BSA saving
/// (%) from the measured table. Off and levels missing from the class give no prediction.
pub fn predicted(class: RdoClass, level: RdoLevel) -> Option<(f32, f32)> {
    let entry = level_in(&TABLE, class, level_index(level)?)?;
    Some((entry.loss_db, entry.saving_pct))
}

fn lambda_in(rows: &[Row], p: &Profile) -> Option<(RdoClass, f32)> {
    let index = level_index(p.encoder.rdo)?;
    let class = class(p)?;
    Some((class, level_in(rows, class, index)?.lambda))
}

#[cfg(feature = "test-hooks")]
static TEST_TABLE: std::sync::OnceLock<&'static [Row; TABLE.len()]> = std::sync::OnceLock::new();

/// Install one process-wide replacement table for hook tests.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn set_test_table(rows: &'static [Row; TABLE.len()]) {
    assert!(std::ptr::eq(*TEST_TABLE.get_or_init(|| rows), rows));
}

fn active_table() -> &'static [Row] {
    #[cfg(feature = "test-hooks")]
    if let Some(rows) = TEST_TABLE.get() {
        return *rows;
    }
    &TABLE
}

/// The lambda and class for the resolved profile, if its chosen RDO level has a measurement.
pub fn lambda(p: &Profile) -> Option<(RdoClass, f32)> {
    lambda_in(active_table(), p)
}

/// Bound the heap used by the search units for the largest mip without building a DDS layout.
pub(crate) fn search_scratch_bytes(p: &Profile, (mut w, mut h): (u32, u32), workers: usize) -> u64 {
    if workers == 0 || w < 4 || h < 4 {
        return 0;
    }
    let Some((class, lambda)) = lambda(p) else {
        return 0;
    };
    let format = spec(p, class, lambda).format;
    let bytes = |w: u32, h: u32| {
        u64::from(w.div_ceil(4)) * u64::from(h.div_ceil(4)) * format.block_bytes() as u64
    };
    let largest = bytes(w, h);
    let cutoff = lz4f::INDEPENDENT_ABOVE as u64;
    // Use the larger DX10 header for the cutoff and stop as soon as the chain crosses it.
    let mut entry = 148 + largest;
    for _ in 1..crate::mips::level_count(w, h, &p.mips.levels) {
        if entry > cutoff {
            break;
        }
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
        entry += bytes(w, h);
    }
    bcrdo::core::search_scratch_bytes(format, largest, entry > cutoff, workers)
}

/// Note LP: whether the preset chain and user config resolve an RDO value above Off for any subtype.
/// The project config can select the preset as it does in planning.
pub fn set_below_project(
    registry: &PresetRegistry,
    target: Target,
    project: Option<&ConfigFile>,
    user: Option<&ConfigFile>,
) -> Result<bool, PresetError> {
    let chosen = usable_preset(registry, None, project, user);
    let chain = registry.chain(
        chosen
            .as_deref()
            .unwrap_or_else(|| default_preset_for(target)),
    )?;
    Ok(Subtype::ALL.iter().any(|&subtype| {
        chain_doc(&chain, user.as_slice(), subtype)
            .pointer("/encoder/rdo")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|value| value != "off")
    }))
}

/// Where each level sits in the full DDS the export writes.
pub(crate) struct Layout {
    header_len: usize,
    entry_len: usize,
    offsets: Vec<usize>,
}

pub(crate) fn layout(desc: &DdsDesc, dims: &[(u32, u32)], p: &Profile) -> Result<Layout, DdsError> {
    let header_len = texcore::dds::header_bytes_with(desc, dims.len() as u32, false)?.len();
    let mut entry_len = header_len;
    let mut offsets = Vec::with_capacity(dims.len());
    for (level, &(width, height)) in dims.iter().enumerate() {
        offsets.push(entry_len);
        entry_len = crate::dds::checked_level_size(p.format, width, height)
            .and_then(|len| entry_len.checked_add(len))
            .ok_or(DdsError::SizeOverflow {
                level,
                width,
                height,
            })?;
    }
    Ok(Layout {
        header_len,
        entry_len,
        offsets,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum Decision {
    Rdo,
    Original,
    Unchanged,
}

#[derive(Debug)]
pub(crate) enum RdoError {
    Cancelled,
    Compress(lz4f::Error),
}

impl From<RdoError> for FileError {
    fn from(error: RdoError) -> Self {
        match error {
            RdoError::Cancelled => Self::Cancelled,
            RdoError::Compress(error) => Self::Failed(Stage::Compress, error.to_string()),
        }
    }
}

pub(crate) fn spec(p: &Profile, class: RdoClass, lambda: f32) -> bcrdo::Spec {
    let format = match p.format {
        Format::Bc1 => bcrdo::Format::Bc1,
        Format::Bc3 => bcrdo::Format::Bc3,
        Format::Bc7 => bcrdo::Format::Bc7,
        _ => unreachable!("only formats with a shipped RDO class reach the pass"),
    };
    let bc7 = format == bcrdo::Format::Bc7;
    bcrdo::Spec {
        format,
        lambda,
        opaque_alpha_min: bc7.then_some(if p.alpha.exact_opaque { 255 } else { 254 }),
        cut: matches!(
            p.alpha.policy,
            AlphaPolicy::Cutout | AlphaPolicy::CutoutBlend
        )
        .then(|| crate::encode::alpha_cut(&p.alpha)),
        exact_mask: if bc7 {
            p.encoder.channel_guard.mask() | (u8::from(p.alpha.exact_opaque) << 3)
        } else {
            0
        },
        exact_alpha: p.alpha.policy == AlphaPolicy::Data
            && matches!(
                class,
                RdoClass::Bc7ColourAlpha
                    | RdoClass::Bc3ColourAlpha
                    | RdoClass::Bc7Data
                    | RdoClass::Bc7Normal
            ),
    }
}

struct Guarded {
    original_frame: usize,
    rdo_frame: usize,
    keep: bool,
}

fn guard(
    original: &[u8],
    candidate: &[u8],
    frame: &mut Vec<u8>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Guarded, RdoError> {
    let original_frame = lz4f::compress_entry(original, frame).map_err(RdoError::Compress)?;
    #[cfg(feature = "test-hooks")]
    probe::priced();
    if cancelled() {
        return Err(RdoError::Cancelled);
    }
    frame.clear();
    let rdo_frame = lz4f::compress_entry(candidate, frame).map_err(RdoError::Compress)?;
    #[cfg(feature = "test-hooks")]
    probe::priced();
    Ok(Guarded {
        original_frame,
        rdo_frame,
        keep: rdo_frame < original_frame,
    })
}

/// Apply the search to one mip and replace its bytes only if its LZ4 frame shrinks (Note LP).
#[allow(
    clippy::too_many_arguments,
    reason = "the level and its location in the full chain"
)]
pub(crate) fn apply_level(
    level: &mut Vec<u8>,
    input: &EncoderInput,
    w: u32,
    h: u32,
    index: usize,
    layout: &Layout,
    spec: &bcrdo::Spec,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Decision, RdoError> {
    let EncoderInput::Ldr(px) = input else {
        unreachable!("BC6H and RGBA16F have no RDO class");
    };
    let offset = layout.offsets[index];
    debug_assert!(offset >= layout.header_len);
    let place = bcrdo::Place {
        offset,
        independent: layout.entry_len > lz4f::INDEPENDENT_ABOVE,
    };
    let mut candidate = level.clone();
    bcrdo::apply_level(&mut candidate, px, w, h, place, spec, cancelled)
        .map_err(|_| RdoError::Cancelled)?;
    let (decision, original_frame, rdo_frame) = if candidate == *level {
        (Decision::Unchanged, 0, 0)
    } else {
        let guarded = guard(level, &candidate, &mut Vec::new(), cancelled)?;
        let decision = if guarded.keep {
            Decision::Rdo
        } else {
            Decision::Original
        };
        (decision, guarded.original_frame, guarded.rdo_frame)
    };
    if cancelled() {
        return Err(RdoError::Cancelled);
    }
    #[cfg(feature = "test-hooks")]
    probe::record(&probe::ProbeRecord {
        index,
        place,
        candidate: &candidate,
        original_frame,
        rdo_frame,
        decision,
    });
    #[cfg(not(feature = "test-hooks"))]
    let _ = (original_frame, rdo_frame);
    if decision == Decision::Rdo {
        *level = candidate;
    }
    Ok(decision)
}

/// The pre-guard bytes and pricing, for the Task 10 confirmation.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub mod probe {
    use super::Decision;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    pub struct ProbeRecord<'a> {
        pub index: usize,
        pub place: bcrdo::Place,
        pub candidate: &'a [u8],
        pub original_frame: usize,
        pub rdo_frame: usize,
        pub decision: Decision,
    }

    type Hook = Arc<dyn Fn(&ProbeRecord<'_>) + Send + Sync>;
    type PriceHook = Arc<dyn Fn() + Send + Sync>;
    static ENABLED: AtomicBool = AtomicBool::new(false);
    static HOOK: Mutex<Option<Hook>> = Mutex::new(None);
    static PRICE_HOOK: Mutex<Option<PriceHook>> = Mutex::new(None);

    pub fn set_price_hook(hook: Option<PriceHook>) {
        *crate::api::lock(&PRICE_HOOK) = hook;
    }

    pub(super) fn priced() {
        let hook = crate::api::lock(&PRICE_HOOK).clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    pub fn set(hook: Option<Hook>) {
        let mut slot = crate::api::lock(&HOOK);
        *slot = hook;
        ENABLED.store(slot.is_some(), Ordering::Release);
    }

    pub(super) fn record(record: &ProbeRecord<'_>) {
        if ENABLED.load(Ordering::Acquire) {
            let hook = crate::api::lock(&HOOK).clone();
            if let Some(hook) = hook {
                hook(record);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::chosen_preset;
    use crate::config::{ColorTag, CoverageMode, HeaderForm, MipFilter};
    use crate::encode::{encode_level, EncodeCtx};
    use crate::pipeline::dds_desc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const LEVELS: [RdoLevel; 3] = [RdoLevel::Light, RdoLevel::Balanced, RdoLevel::Strong];

    fn profile(subtype: Subtype) -> Profile {
        PresetRegistry::builtin()
            .unwrap()
            .profile("sdc-base", Target::Cs, subtype)
            .unwrap()
    }

    #[test]
    fn table_lambdas_are_the_confirmed_bits() {
        let strong = level_in(&TABLE, RdoClass::Bc1Colour, 2).unwrap();
        assert_eq!(strong.lambda.to_bits(), 0x404787ed);
        assert_eq!((strong.loss_db, strong.saving_pct), (1.91507, 23.26));
    }

    #[test]
    fn predicted_reads_the_table_row() {
        for row in TABLE {
            assert_eq!(predicted(row.class, RdoLevel::Off), None);
            for (level, entry) in LEVELS.into_iter().zip(row.levels) {
                assert_eq!(
                    predicted(row.class, level),
                    entry.map(|v| (v.loss_db, v.saving_pct))
                );
            }
        }
    }

    #[test]
    fn class_table_is_the_spec_table() {
        use AlphaPolicy::*;
        use RdoClass::*;
        use Subtype::*;
        let colour = [
            Diffuse,
            LandscapeDiffuse,
            PbrAlbedo,
            SkinAlbedo,
            Glow,
            PbrSubsurface,
            PbrFuzz,
            PbrEmissive,
            SubsurfaceTint,
            BacklightTint,
            UiSky,
        ];
        let normal = [
            Normal,
            LandscapeNormal,
            PbrNormal,
            DetailNormal,
            Msn,
            CoatNormal,
            SkinWet,
            SkinDetail,
        ];
        let data = [Rmaos, SkinRfaos, Flow, GenericTwoChannel, GenericData];
        let excluded = [
            ComplexMaterial,
            ComplexGrass,
            Cubemap,
            Envmask,
            Height,
            MsnSpecular,
            SkinSk,
            ProjectedNoise,
            Gray,
            HdrSky,
            HairNormalFlow,
        ];
        assert_eq!(
            colour.len() + normal.len() + data.len() + excluded.len(),
            Subtype::ALL.len()
        );
        let mut p = profile(Diffuse);
        p.encoder.perceptual = false;
        p.encoder.bc7_weights = None;
        p.encoder.bc1_alpha = false;
        for (subtypes, expected) in [
            (
                colour.as_slice(),
                [
                    [Some(Bc1Colour), None, None, Some(Bc7Colour)],
                    [None, Some(Bc3ColourAlpha), None, Some(Bc7ColourAlpha)],
                ],
            ),
            (normal.as_slice(), [[None, None, None, Some(Bc7Normal)]; 2]),
            (data.as_slice(), [[None, None, None, Some(Bc7Data)]; 2]),
            (excluded.as_slice(), [[None; 4]; 2]),
        ] {
            for &subtype in subtypes {
                p.subtype = subtype;
                for policy in [Remove, Cutout, CutoutBlend, Data, Blend] {
                    p.alpha.policy = policy;
                    for (format, want) in [Format::Bc1, Format::Bc3, Format::Bc5, Format::Bc7]
                        .into_iter()
                        .zip(expected[usize::from(policy != Remove)])
                    {
                        p.format = format;
                        // Note NR2: the opaque BC1 `rmaos` is the one data map with a BC1 class.
                        let want = if (subtype, format, policy) == (Rmaos, Format::Bc1, Remove) {
                            Some(Bc1Data)
                        } else {
                            want
                        };
                        assert_eq!(class(&p), want, "{subtype:?} {policy:?} {format:?}");
                    }
                }
            }
        }
        for subtype in colour.into_iter().chain([HdrSky]) {
            p.subtype = subtype;
            for format in [Format::Bc6hUf16, Format::Rgba16f] {
                p.format = format;
                for filter in [MipFilter::Box, MipFilter::Tent, MipFilter::Kaiser] {
                    p.mips.filter = filter;
                    assert_eq!(class(&p), None, "{subtype:?} {format:?} {filter:?}");
                }
            }
        }
        p.subtype = Diffuse;
        p.alpha.policy = Remove;
        p.format = Format::Bc1;
        p.encoder.bc1_alpha = true;
        assert_eq!(class(&p), None);
        p.encoder.bc1_alpha = false;
        p.encoder.bc7_weights = Some(Bc7Weights::Alpha4);
        assert_eq!(class(&p), Some(Bc1Colour));
        p.format = Format::Bc7;
        assert_eq!(class(&p), None);
        p.encoder.bc7_weights = Some(Bc7Weights::Linear);
        assert_eq!(class(&p), Some(Bc7Colour));
        // Note NR2: Perceptual has a level only on opaque colour BC1.
        p.encoder.perceptual = true;
        for format in [Format::Bc1, Format::Bc3, Format::Bc7] {
            p.format = format;
            p.alpha.policy = if format == Format::Bc3 { Blend } else { Remove };
            assert_eq!(
                class(&p),
                (format == Format::Bc1).then_some(Bc1Perceptual),
                "{format:?}"
            );
        }
        p.format = Format::Bc1;
        p.alpha.policy = Blend;
        assert_eq!(class(&p), None);
        p.alpha.policy = Remove;
        p.subtype = Rmaos;
        assert_eq!(class(&p), None);
    }

    /// Note NR2: the two BC1 classes Task 10 measured take their rows' lambdas at every level.
    fn assert_takes_its_measured_lambda(p: &mut Profile, class_: RdoClass, bits: [u32; 3]) {
        assert_eq!(class(p), Some(class_));
        for (level, bits) in LEVELS.into_iter().zip(bits) {
            p.encoder.rdo = level;
            let (got, lambda) = lambda_in(&TABLE, p).unwrap();
            assert_eq!((got, lambda.to_bits()), (class_, bits), "{level:?}");
        }
    }

    #[test]
    fn bc1_perceptual_takes_its_measured_lambda() {
        let mut p = profile(Subtype::PbrAlbedo);
        p.format = Format::Bc1;
        p.alpha.policy = AlphaPolicy::Remove;
        p.encoder.perceptual = true;
        p.encoder.bc1_alpha = false;
        assert_takes_its_measured_lambda(
            &mut p,
            RdoClass::Bc1Perceptual,
            [0x3f2767cf, 0x3ffe3308, 0x40858656],
        );
    }

    #[test]
    fn bc1_data_takes_its_measured_lambda() {
        let mut p = profile(Subtype::Rmaos);
        p.format = Format::Bc1;
        p.alpha.policy = AlphaPolicy::Remove;
        p.encoder.perceptual = false;
        p.encoder.bc1_alpha = false;
        for weights in [None, Some(crate::config::Bc1Weights::Channel)] {
            p.encoder.bc1_weights = weights;
            assert_takes_its_measured_lambda(
                &mut p,
                RdoClass::Bc1Data,
                [0x3f00e7cc, 0x3f8046d0, 0x400c9562],
            );
        }
    }

    /// Note NS: every BC7 data sub-type takes the PSNR row and every BC7 single-vector normal the angle row; Light and
    /// Balanced are the shipped bits for both.
    #[test]
    fn bc7_data_and_normal_take_their_own_lambdas() {
        let mut p = profile(Subtype::Diffuse);
        p.format = Format::Bc7;
        p.alpha.policy = AlphaPolicy::Remove;
        p.encoder.perceptual = false;
        p.encoder.bc7_weights = None;
        for (subtypes, strong) in [
            (
                [
                    Subtype::Normal,
                    Subtype::LandscapeNormal,
                    Subtype::PbrNormal,
                    Subtype::DetailNormal,
                    Subtype::Msn,
                    Subtype::CoatNormal,
                    Subtype::SkinWet,
                    Subtype::SkinDetail,
                ]
                .as_slice(),
                0x3f316b0c_u32,
            ),
            (
                [
                    Subtype::Rmaos,
                    Subtype::SkinRfaos,
                    Subtype::Flow,
                    Subtype::GenericTwoChannel,
                    Subtype::GenericData,
                ]
                .as_slice(),
                0x3ecccccd,
            ),
        ] {
            for &subtype in subtypes {
                p.subtype = subtype;
                for (level, bits) in LEVELS.into_iter().zip([0x3d927136, 0x3e05aac3, strong]) {
                    p.encoder.rdo = level;
                    let (_, lambda) = lambda_in(&TABLE, &p).unwrap();
                    assert_eq!(lambda.to_bits(), bits, "{subtype:?} {level:?}");
                }
            }
        }
    }

    /// The reasons RDO-NO-LEVEL names are the two a later measurement could lift; the by-design ones stay silent.
    #[test]
    fn only_the_liftable_reasons_are_noted() {
        let mut p = profile(Subtype::Diffuse);
        p.format = Format::Bc7;
        p.alpha.policy = AlphaPolicy::Remove;
        p.encoder.perceptual = true;
        assert_eq!(
            noted_no_level_reason(&p),
            Some("no effect: not used with Perceptual")
        );
        for (subtype, format) in [
            (Subtype::Gray, Format::Bc4),
            (Subtype::HdrSky, Format::Bc6hUf16),
            (Subtype::Normal, Format::Bc5),
            (Subtype::Cubemap, Format::Bc7),
            (Subtype::ComplexMaterial, Format::Bc7),
            (Subtype::ComplexGrass, Format::Bc7),
        ] {
            p.subtype = subtype;
            p.format = format;
            assert!(no_level_reason(&p).is_some(), "{subtype:?} {format:?}");
            assert_eq!(noted_no_level_reason(&p), None, "{subtype:?} {format:?}");
        }
        p.subtype = Subtype::Diffuse;
        p.format = Format::Bc7;
        p.encoder.perceptual = false;
        p.encoder.bc7_weights = Some(Bc7Weights::Alpha4);
        assert_eq!(
            no_level_reason(&p),
            Some("no effect: not used with BC7 weighting")
        );
        assert_eq!(noted_no_level_reason(&p), None);
        p.encoder.bc7_weights = None;
        assert_eq!(no_level_reason(&p), None);
    }

    fn registry_with_rdo_preset() -> PresetRegistry {
        let mut registry = PresetRegistry::builtin().unwrap();
        registry.add_toml(
            "schema_version = 1\nid = \"my-rdo\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[subtypes.normal.encoder]\nrdo = \"balanced\"\n",
        ).unwrap();
        registry
    }

    #[test]
    fn set_below_project_sees_defaults_subtypes_and_the_user_config() {
        let registry = registry_with_rdo_preset();
        let project = |preset: &str| ConfigFile {
            preset: Some(preset.to_owned()),
            ..ConfigFile::default()
        };
        for target in [Target::Cs, Target::Vanilla] {
            assert!(!set_below_project(&registry, target, None, None).unwrap());
        }
        assert!(set_below_project(&registry, Target::Cs, Some(&project("my-rdo")), None).unwrap());
        for (value, expected) in [("light", true), ("off", false)] {
            let user = ConfigFile {
                defaults: serde_json::json!({"encoder": {"rdo": value}}),
                ..ConfigFile::default()
            };
            assert_eq!(
                set_below_project(&registry, Target::Cs, None, Some(&user)).unwrap(),
                expected
            );
            assert!(!set_below_project(&registry, Target::Cs, Some(&user), None).unwrap());
        }
    }

    #[test]
    fn set_below_project_picks_the_preset_as_planning_does() {
        let registry = registry_with_rdo_preset();
        let user = ConfigFile {
            preset: Some("my-rdo".into()),
            ..ConfigFile::default()
        };
        let project = ConfigFile {
            preset: Some("cs-quality".into()),
            ..ConfigFile::default()
        };
        assert!(set_below_project(
            &registry,
            Target::Cs,
            Some(&ConfigFile::default()),
            Some(&user)
        )
        .unwrap());
        assert!(!set_below_project(&registry, Target::Cs, Some(&project), Some(&user)).unwrap());
        assert!(!set_below_project(&registry, Target::Cs, None, None).unwrap());
        // One that isn't there falls back to the target's default, not to the next one named.
        let ghost = ConfigFile {
            preset: Some("ghost".into()),
            ..ConfigFile::default()
        };
        assert!(!set_below_project(&registry, Target::Cs, Some(&ghost), Some(&user)).unwrap());
    }

    #[test]
    fn chosen_preset_order() {
        let project = ConfigFile {
            preset: Some("project".into()),
            ..ConfigFile::default()
        };
        let user = ConfigFile {
            preset: Some("user".into()),
            ..ConfigFile::default()
        };
        assert_eq!(
            chosen_preset(Some("request"), Some(&project), Some(&user)).as_deref(),
            Some("request")
        );
        assert_eq!(
            chosen_preset(None, Some(&project), Some(&user)).as_deref(),
            Some("project")
        );
        assert_eq!(
            chosen_preset(None, None, Some(&user)).as_deref(),
            Some("user")
        );
        assert_eq!(chosen_preset(None, None, None), None);
    }

    #[test]
    fn cut_follows_the_alpha_policy_not_coverage() {
        use AlphaPolicy::*;
        for (subtype, format, class, data_keeps_alpha) in [
            (
                Subtype::Diffuse,
                Format::Bc3,
                RdoClass::Bc3ColourAlpha,
                true,
            ),
            (
                Subtype::Diffuse,
                Format::Bc7,
                RdoClass::Bc7ColourAlpha,
                true,
            ),
            (Subtype::Normal, Format::Bc7, RdoClass::Bc7Normal, true),
            (Subtype::Rmaos, Format::Bc7, RdoClass::Bc7Data, true),
            (Subtype::Diffuse, Format::Bc1, RdoClass::Bc1Colour, false),
            (Subtype::Diffuse, Format::Bc7, RdoClass::Bc7Colour, false),
        ] {
            let mut p = profile(subtype);
            p.format = format;
            for coverage in [CoverageMode::On, CoverageMode::Off] {
                p.mips.coverage = coverage;
                for policy in [Cutout, CutoutBlend, Remove, Blend, Data] {
                    p.alpha.policy = policy;
                    let spec = spec(&p, class, 1.0);
                    let want = matches!(policy, Cutout | CutoutBlend)
                        .then(|| crate::encode::alpha_cut(&p.alpha));
                    assert_eq!(spec.cut, want, "{policy:?} {coverage:?}");
                    assert_eq!(
                        spec.exact_alpha,
                        data_keeps_alpha && policy == Data,
                        "{class:?} {policy:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn spec_carries_the_channel_guard() {
        let mut p = profile(Subtype::Rmaos);
        p.format = Format::Bc7;
        p.alpha.exact_opaque = false;
        let data = spec(&p, RdoClass::Bc7Data, 1.0);
        assert_eq!(data.exact_mask, 0b0010); // Hand value: bit 1 is G.
        assert_eq!(data.opaque_alpha_min, Some(254));
        p.alpha.exact_opaque = true;
        let data = spec(&p, RdoClass::Bc7Data, 1.0);
        assert_eq!(data.exact_mask, 0b1010); // Hand value: bit 3 is A.
        assert_eq!(data.opaque_alpha_min, Some(255));
        for (format, class) in [
            (Format::Bc1, RdoClass::Bc1Colour),
            (Format::Bc3, RdoClass::Bc3ColourAlpha),
        ] {
            p.format = format;
            let spec = spec(&p, class, 1.0);
            assert_eq!(spec.exact_mask, 0);
            assert_eq!(spec.opaque_alpha_min, None);
        }
    }

    #[test]
    fn layout_matches_dds_bytes() {
        let mut p = profile(Subtype::Diffuse);
        p.color.tag = ColorTag::Unorm;
        let dims: Vec<_> = (0..=9).rev().map(|i| (1 << i, 1 << i)).collect();
        for (format, header, header_len, entry_len) in [
            (Format::Bc1, HeaderForm::Legacy, 128, 174_904),
            (Format::Bc7, HeaderForm::Dx10, 148, 349_700),
        ] {
            p.format = format;
            p.header = header;
            let desc = dds_desc(&p, 512, 512);
            let layout = layout(&desc, &dims, &p).unwrap();
            let levels: Vec<_> = dims
                .iter()
                .enumerate()
                .map(|(i, &(w, h))| vec![i as u8; crate::dds::level_size(format, w, h)])
                .collect();
            let bytes = crate::dds::dds_bytes(&desc, &levels).unwrap();
            let read = crate::dds::read_dds(&bytes).unwrap();
            assert_eq!(
                (layout.header_len, layout.entry_len),
                (header_len, entry_len)
            ); // Hand values.
            assert_eq!(layout.entry_len, bytes.len());
            for (index, (_, _, range)) in read.levels.into_iter().enumerate() {
                assert_eq!(layout.offsets[index], header_len + range.start);
                assert_eq!(
                    &bytes[layout.offsets[index]..header_len + range.end],
                    levels[index]
                );
            }
        }
    }

    #[test]
    fn layout_returns_the_dds_error() {
        let p = profile(Subtype::Diffuse);
        let desc = dds_desc(&p, 0, 16);
        assert_eq!(
            layout(&desc, &[(0, 16)], &p).err(),
            Some(DdsError::ZeroDimension {
                width: 0,
                height: 16
            })
        );
    }

    fn entropy(state: &mut u32) -> u8 {
        *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*state >> 24) as u8
    }

    #[test]
    fn guard_prices_each_level_alone() {
        let mut p = profile(Subtype::Diffuse);
        p.format = Format::Bc7;
        let dims: Vec<_> = (0..=9).rev().map(|i| (1 << i, 1 << i)).collect();
        let layout = layout(&dds_desc(&p, 512, 512), &dims, &p).unwrap();
        assert!(layout.entry_len > lz4f::INDEPENDENT_ABOVE);
        let mut state = 4367;
        let tile: Vec<_> = (0..48 * 1024).map(|_| entropy(&mut state)).collect();
        let original: Vec<_> = tile.iter().copied().cycle().take(262_144).collect();
        let mut candidate = original.clone();
        candidate[48 * 1024..64 * 1024].fill(0);
        let mut frame = Vec::new();
        let result = guard(&original, &candidate, &mut frame, &|| false).unwrap();
        for (bytes, size) in [
            (&original, result.original_frame),
            (&candidate, result.rdo_frame),
        ] {
            assert_eq!(size, lz4f::compress_frame(bytes, &mut frame).unwrap());
            assert_ne!(
                size,
                lz4f::compress_frame_independent(bytes, &mut frame).unwrap()
            );
        }
    }

    #[test]
    fn strictly_smaller_wins() {
        let mut state = 1720;
        let varied: Vec<_> = (0..4096).map(|_| entropy(&mut state)).collect();
        let mut frame = Vec::new();
        let tie = guard(&varied, &varied, &mut frame, &|| false).unwrap();
        assert_eq!(tie.original_frame, tie.rdo_frame);
        assert!(!tie.keep);
        frame.clear();
        let shrunk = guard(&varied, &vec![0; varied.len()], &mut frame, &|| false).unwrap();
        assert!(shrunk.rdo_frame < shrunk.original_frame);
        assert!(shrunk.keep);
    }

    #[test]
    fn prices_share_one_frame_allocation() {
        let mut state = 1720;
        let original: Vec<_> = (0..4096).map(|_| entropy(&mut state)).collect();
        let candidate = vec![0; original.len()];
        let mut frame = Vec::new();
        lz4f::compress_entry(&original, &mut frame).unwrap();
        let one_frame = frame.capacity();
        frame.clear();

        assert!(
            guard(&original, &candidate, &mut frame, &|| false)
                .unwrap()
                .keep
        );
        assert_eq!(
            frame.capacity(),
            one_frame,
            "the second price grew the buffer"
        );
    }

    #[test]
    fn guard_keeps_the_original_when_rdo_grows() {
        let mut p = profile(Subtype::Diffuse);
        p.format = Format::Bc3;
        p.alpha.policy = AlphaPolicy::Blend;
        let (w, h) = (32u32, 32u32);
        let layout = layout(&dds_desc(&p, w, h), &[(w, h)], &p).unwrap();
        let place = bcrdo::Place {
            offset: layout.header_len,
            independent: false,
        };
        // The baseline alternates two BC3 blocks, so Pack can copy the repetition.
        // A few even positions score better as the odd block, breaking that pattern.
        let tiles: [[[u8; 4]; 16]; 2] = [0, 31].map(|shift| {
            std::array::from_fn(|i| {
                let t = i as u8;
                [
                    45 + t * 4 + shift,
                    63 + t * 5 + shift,
                    80 + t * 3 + shift,
                    96 + t,
                ]
            })
        });
        let encoded = tiles.each_ref().map(|tile| {
            encode_level(
                &EncoderInput::Ldr(tile.to_vec()),
                4,
                4,
                &p,
                &EncodeCtx::default(),
            )
            .unwrap()
        });
        let cols = (w / 4) as usize;
        let original: Vec<_> = (0..cols * (h / 4) as usize)
            .flat_map(|i| encoded[i % 2].iter().copied())
            .collect();
        let px: Vec<_> = (0..(w * h) as usize)
            .map(|i| {
                let (x, y) = (i % w as usize, i / w as usize);
                let block = y / 4 * cols + x / 4;
                let odd_tile = block % 2 == 1 || (block > 4 && block % 7 <= 2);
                tiles[usize::from(odd_tile)][y % 4 * 4 + x % 4]
            })
            .collect();
        let spec = spec(&p, RdoClass::Bc3ColourAlpha, 0.06);
        let mut candidate = original.clone();
        bcrdo::apply_level(&mut candidate, &px, w, h, place, &spec, &|| false).unwrap();
        let mut frame = Vec::new();
        let original_size = lz4f::compress_entry(&original, &mut frame).unwrap();
        let candidate_size = lz4f::compress_entry(&candidate, &mut frame).unwrap();
        assert!(
            candidate_size > original_size,
            "BC3 fixture frames {original_size} and {candidate_size}"
        );
        println!("BC3 growth fixture frames {original_size} and {candidate_size}");
        let input = EncoderInput::Ldr(px);
        let mut level = original.clone();
        assert_eq!(
            apply_level(&mut level, &input, w, h, 0, &layout, &spec, &|| false).unwrap(),
            Decision::Original
        );
        assert_eq!(level, original);
    }

    #[test]
    fn rdo_error_maps_to_the_right_file_error() {
        assert_eq!(FileError::from(RdoError::Cancelled), FileError::Cancelled);
        let error = RdoError::Compress(lz4f::Error::Compress("fixture".into()));
        assert_eq!(
            FileError::from(error),
            FileError::Failed(
                Stage::Compress,
                "lz4 frame compression failed: fixture".into()
            )
        );
    }

    #[test]
    fn lambda_reads_the_given_table() {
        let mut rows = TABLE;
        let mut p = profile(Subtype::Diffuse);
        p.format = Format::Bc7;
        p.alpha.policy = AlphaPolicy::Remove;
        p.encoder.perceptual = false;
        p.encoder.bc7_weights = None;
        p.encoder.rdo = RdoLevel::Balanced;
        let given = Level {
            lambda: 9.875,
            loss_db: 0.0,
            saving_pct: 0.0,
        };
        rows[0].levels[1] = Some(given);
        assert_eq!(
            lambda_in(&rows, &p),
            Some((RdoClass::Bc7Colour, given.lambda))
        );
        rows[0].levels[1] = None;
        assert_eq!(lambda_in(&rows, &p), None);
        p.encoder.rdo = RdoLevel::Off;
        assert_eq!(lambda_in(&rows, &p), None);
        p.encoder.rdo = RdoLevel::Light;
        p.format = Format::Bc4;
        assert_eq!(lambda_in(&rows, &p), None);
    }

    #[test]
    fn apply_stops_on_the_cancel_closure() {
        let mut p = profile(Subtype::Diffuse);
        p.format = Format::Bc7;
        let (w, h) = (1024, 1024);
        let layout = layout(&dds_desc(&p, w, h), &[(w, h)], &p).unwrap();
        let input = EncoderInput::Ldr(vec![[83, 124, 197, 255]; (w * h) as usize]);
        let mut level = vec![0x40; (w * h) as usize];
        let original = level.clone();
        let calls = AtomicUsize::new(0);
        let spec = spec(&p, RdoClass::Bc7Colour, 1.0);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let result = pool.install(|| {
            apply_level(&mut level, &input, w, h, 0, &layout, &spec, &|| {
                calls.fetch_add(1, Ordering::Relaxed) >= 2
            })
        });
        assert!(matches!(result, Err(RdoError::Cancelled)));
        assert_eq!(level, original);
        assert!(calls.load(Ordering::Relaxed) >= 3);
    }
}
