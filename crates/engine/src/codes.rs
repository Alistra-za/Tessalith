//! Warning and error codes (spec §10). Codes added by this plan beyond the spec's original catalogue: VAL-MIP-ERROR
//! (§5.8 per-mip error warning), CFG-INVALID (a field value outside its allowed range or an encoder/format
//! mismatch), IN-NONFINITE (NaN or infinite source samples replaced in Preprocess), IN-UNREADABLE (a folder entry
//! discovery could not read; skipped, audit 6) and the four `PACK-*` codes of channel packing (spec §6.4, plan M2.5), and CFG-FILE-UNMATCHED (a
//! `[files]` key of `sdc.toml` that matches no file, M3a) and SET-EDIT-STALE (a GUI set edit that names a file or
//! set that no longer exists, M3b), PACK-RECIPE-CONFLICT and PACK-RECIPE-UNBUILDABLE (a `packing.recipe` the set
//! could not follow, packing-fills Task 1) and
//! FMT-HDR-SOURCE (why `pbr_emissive` is or is not BC6H, O2) and
//! DIM-RESIZED (the power of two or `resize` changed the base size, S-mips-7) and CFG-FILTER-IGNORED (an unscoped
//! or a preset's non-box `mips.filter` a texture cannot use, which then uses box, S-mips-13, Note RC) and
//! CFG-FILTER-RANGE (Kaiser on an HDR format
//! whose source peaks above 1, which then uses tent) and the four `SHADER-*` codes of M6 Track A and
//! CFG-PRESET-SKIPPED (a user preset folder file that failed to load, skipped) and CFG-GREEN-CONFLICT (an explicit
//! `flip_green` that contradicts `green_convention`) (M6 Track D).
//! and the five `GRASS-*` codes and VAL-GRASS-DETECT (complex grass design 2026-10-12 §3.6, §3.7, §4)
//! and IN-ALIAS-INVALID / IN-ALIAS-STALE (an `[inputs]` alias that was refused or matched no file, M6 Track F3b)
//! and ALPHA-PARALLAX-NO-ALPHA (`alpha.parallax` on for a complex `_m` whose source has no alpha, DECISIONS AH2).
//! and PBR-GRASS-DETECT (a PBR grass albedo CS would read as complex grass) (PBR grass design 2026-10-14 §4.4).
//! and the four `CHK-*` codes of the GUI's artist checks, and CHK-LOW-DETAIL of check 3 at convert time (v2 artist checks, DECISIONS Note CL).
//! and ENC-WEIGHTS-IGNORED (an `encoder.bc7_weights` that perceptual or the format overrides, DECISIONS Note CP).
//! and ENC-BC1-WEIGHTS-IGNORED (an `encoder.bc1_weights = channel` on a profile that is not plain BC1 or BC3, DECISIONS Note NF).
//! and the two `GEN-*` codes of generated maps: GEN-REPLACED and GEN-AO (`_generated` files, DECISIONS Notes CO and GV).
//! and CUBE-FACES / CUBE-NO-MIPS of cubemaps (cubemap support v1, DECISIONS Note DS).
//! and ALPHA-BC1-ONE-BIT (BC1 1-bit alpha on a source with soft alpha, DECISIONS Note FM)
//! and PACK-SOURCE-RESIZED (a smaller pack, derive or fill source enlarged to the largest, DECISIONS Note FM30).
//! and FMT-RGB8-ALPHA (a 24-bit RGB output for a texture that keeps its alpha, DECISIONS Note FM38).
//! and FMT-BC6H-SOURCE (BC6H on a colour map from an 8-bit source or one with alpha, DECISIONS Note NC2).
//! and OUT-KEPT-OLDER-ENCODE / OUT-KEPT-LOWER-TARGET (outputs `if-changed` kept, counted per run, DECISIONS Note JA).
//! and PACK-ALPHA-REPLACED (a hair flow packed over a normal's specular mask, DECISIONS Note PP).
//! and CFG-KEY-IGNORED (`mips.anti_ringing`, read from older projects and ignored, DECISIONS Note NQ9).
//! and CFG-SKIPPED (a setting of a settings file that can't be used, `config_clean`, DECISIONS Note PV).
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Blocking,
    Error,
}

macro_rules! codes {
    ($($v:ident = $s:literal => $sev:ident),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
        pub enum Code { $(#[serde(rename = $s)] $v),+ }
        impl Code {
            pub const ALL: &'static [Code] = &[$(Code::$v),+];
            pub fn as_str(self) -> &'static str { match self { $(Code::$v => $s),+ } }
            pub fn severity(self) -> Severity { match self { $(Code::$v => Severity::$sev),+ } }
            pub fn parse(s: &str) -> Option<Code> { match s { $($s => Some(Code::$v),)+ _ => None } }
        }
    };
}

impl Code {
    /// A `--allow` value.
    pub fn parse_allow(s: &str) -> Result<Code, String> {
        Code::parse(s).ok_or_else(|| format!("--allow {s}: unknown code"))
    }

    /// What to do about this code, in one sentence: for every code of severity Warning and above, and the two Info codes
    /// the user acts on. Empty for the rest. The GUI shows it; the CLI's summary starts from it.
    pub fn sentence(self) -> &'static str {
        use Code::*;
        match self {
            LossAlphaData => {
                "This alpha channel carries data the format would drop — choose what it means"
            }
            LossAlphaSwizzle => "The alpha your channel remap makes is not written — set Alpha to Data to keep it",
            LossClampHdr => "Some values are brighter than this format can hold — pick an HDR format or accept the clipping",
            LossReencode => "This DDS would be decoded and encoded again, losing quality — keep its format or use the original image",
            ChanNotGray => "This map should be grey but has colour — replace the file or convert it to grey",
            ChanNormalLength => "This normal map's blue (Z) channel doesn't match its red and green — use Rebuild Z or replace the file",
            FmtTargetForbids => "Choose a format and header the target accepts",
            FmtBc5Normal => "This format can't store this normal map the way it is set up — choose another format",
            FmtCsSkinLoader => "Community Shaders can't load this skin map in this format — choose BC7, BC3, BC1 or RGBA8 (BC5 for a detail map)",
            SkinWetGrey => "Community Shaders no longer reads a grey wet map, so this file is not written — use a normal map with a mask in alpha",
            FmtLandscapeBc1 => "Landscape BC1 needs Alpha set to Remove",
            FmtBc1Alpha => "BC1 can't keep this texture's alpha — choose a format with alpha, remove the alpha, or for see-through alpha turn on 1-bit alpha",
            FmtRgb8Alpha => "RGB8 can't keep this texture's alpha — choose a format with alpha or remove the alpha",
            FmtBc6hSource => "BC6H needs a 16-bit or deeper source without alpha — choose BC7, or use a 16-bit source without alpha",
            FmtPerceptualData => "Perceptual weighting is wrong for a data map — turn it off or change the format",
            AlphaExactOffM => "This map needs exact alpha but it is switched off — turn it on",
            AlphaBc1OneBit => "BC1 1-bit alpha turns this texture's soft alpha edges hard — choose BC7 or BC3 to keep them, or accept",
            AlphaParallaxNoAlpha => "Parallax is on but the source has no alpha — add an alpha channel or turn parallax off",
            TagSrgbVanilla => "This vanilla texture is tagged sRGB but the game reads it as linear — change the colour tag",
            TagSrgbNonpbr => "sRGB is not valid for this texture type — change the colour tag",
            TagUnormPbr => "Linear (UNORM) is not valid for this PBR texture — change the colour tag",
            TagSrgbLod => "LOD textures can't be tagged sRGB — change the colour tag",
            TagContentMismatch => "The colour tag doesn't match what the image holds — check the colour setting",
            CfgUnavailable => "A setting needs something that isn't available here — change the setting",
            CfgInvalid => "A setting has a value that isn't allowed — fix it in the settings",
            CfgSkipped => "Tessalith skipped a setting it can't use.",
            CfgPresetSkipped => "A preset file could not be loaded and was skipped — fix or remove the file",
            CfgGreenConflict => "The green-channel setting contradicts the normal-map convention — pick one of them",
            DimNpot => "Keeps a size that isn't a power of two. That's fine: it has no mips.",
            DimSmall => "This texture is too small for its format — use a bigger image",
            DimFlowSmall => "This flow map is small — use a bigger image, or mark it as intended",
            DimTooLarge => "This texture is larger than the format allows — resize it",
            SetCompanionDds => "A companion file of this set is a DDS and can't be combined — use its original image",
            SetSharedRoughnessNormal => "The sets sharing this roughness map need the same normal for the variance bake.",
            SetBakeRatio => "The maps of this set differ a lot in size — use matching sizes",
            SetSlotBorrowedUnused => "This set borrows a slot and still writes its own file for it.",
            SugLowConfidence => "Tessalith isn't sure what this alpha means — choose what it means",
            SugContradiction => "The file name and the contents point to different types. Set the right one.",
            ValAlphaGuarantee => "The written alpha doesn't keep its guarantee — check the alpha settings",
            ValCoverage => "Cutout coverage drifted across the mips — adjust the threshold or the coverage setting",
            ValMComplexMargin => "The smallest mip's alpha is too low for complex material — change the alpha settings",
            ValMGrayscale => "This metal map isn't grey — use a grey source",
            ValMHeightClip => "Height values in this map are clipped — lower its contrast",
            ValPgpatcher50 => "PGPatcher may read this file's alpha wrongly — check the alpha values",
            ValBc6hPeak => "Bright peaks lose accuracy in BC6H — check the highlights",
            ValHeader => "The written DDS header isn't valid — export again",
            ValMipError => "A mip level strays from its source — check the filter or the source",
            EncWeightsIgnored => "The BC7 weighting has no effect with this format, so it is ignored. The file is fine.",
            EncBc1WeightsIgnored => "Channel weighted (the BC1/BC3 weighting) has no effect here, so it is ignored. The file is fine.",
            InDuplicate => "Two files claim the same slot — remove or rename one",
            InPackingInput => "A packing input is missing or unusable — check the files of this set",
            InDecode => "This image could not be read — replace the file",
            InNonfinite => "This image had broken pixel values that were replaced — re-export the source",
            InNestedTextures => "A nested textures folder leaves some files without their export prefix",
            InUnreadable => "A file in the folder could not be read and was skipped — check it",
            InAliasInvalid => "A name alias was refused — fix it in the preset",
            OutUnknownExisting => "An existing output file isn't ours — move or remove it",
            OutChangedExisting => "An output file is no longer the one Tessalith wrote, so it was kept — move or remove it",
            FillColourUpscaled => "The colour map is enlarged to match its helper and goes soft — use a helper of the colour map's size",
            PackAlphaReplaced => "The flow map replaces the specular mask in this normal map's alpha — untick Helper on the flow to keep the mask, or accept",
            PackDefaulted => "A packed channel had no input and got a default — add the missing map",
            PackMissingSource => "A channel has no source — add the missing image or correct the type file",
            PackAlphaIgnored => "Packing reads only the colour channels of this source",
            PackSizeMismatch => "The packed maps have different aspect ratios — use maps of the same proportions",
            PackConflict => "A packed file collides with another output — remove one of them",
            PackUnusedInput => "A packing input isn't used by this set — remove it, or change the set's shader or the file's type",
            PackRecipeConflict => "The two packed entries name different recipes — clear the recipe",
            PackRecipeUnbuildable => "The written recipe can't be built from this set's maps — clear the recipe",
            ShaderUnavailable => "The chosen shader isn't available — pick another shader",
            ShaderExtraMap => "This set has a map its shader doesn't read — remove it or change the shader",
            ShaderMissingMap => "This set lacks a map its shader needs — add it or change the shader",
            GrassShape => "This grass texture has the wrong layout — use a grass atlas shape",
            GrassTopOpaque => "The tips of this grass texture are fully opaque — check its alpha",
            GrassNormals => "This grass texture's normals look wrong — check or regenerate them",
            GrassDetectSource => "This grass source's corner normal isn't unit length — the written file is renormalised, so Community Shaders still reads it as grass",
            ValGrassDetect => "The grass check failed on the output — check the grass settings",
            PbrGrassDetect => "Community Shaders would read this grass albedo as complex grass — change its alpha or name",
            ChkZSign => "This normal map's blue channel points the wrong way — use Rebuild Z",
            ChkParallax => "The parallax height looks wrong for this map — check the height map",
            ChkParallaxScale => "The parallax scale looks too strong or too weak for this set — adjust it",
            ChkLowDetail => "This texture has little detail for its size — consider Resize: Half",
            DeriveDdsSource => "A DDS source can't be converted to vanilla — use the original image",
            DeriveNoAlbedo => "This set has no albedo so it can't be converted — add the albedo",
            DerivePathConflict => "A converted file lands on another file's output — rename one of them",
            AlsoPhaseFailed => "An extra export step stopped with an error — see Messages and export again",
            CubeFaces => "A cubemap's faces are missing or differ in size — fix the six faces",
            CubeNoMips => "A cubemap without mips sparkles on curved surfaces — turn mips on",
            // Note FC3: the Info results that are rows, since the user acts on them.
            DeriveNifSuggest => "This converted set needs NIF values set by hand — hover the row for them",
            ChkGreenGuess => "This normal map's green channel looks flipped — treat it as OpenGL if its lighting looks inverted",
            // The other Info results: no row, no sentence.
            _ => "",
        }
    }
}

codes! {
    LossAlphaData = "LOSS-ALPHA-DATA" => Blocking,
    LossAlphaSwizzle = "LOSS-ALPHA-SWIZZLE" => Warning,
    LossClampHdr = "LOSS-CLAMP-HDR" => Warning,
    LossReencode = "LOSS-REENCODE" => Warning,
    ChanNotGray = "CHAN-NOT-GRAY" => Warning,
    ChanNormalLength = "CHAN-NORMAL-LENGTH" => Warning,
    FmtTargetForbids = "FMT-TARGET-FORBIDS" => Blocking,
    FmtTargetReplaced = "FMT-TARGET-REPLACED" => Info,
    FmtBc5Normal = "FMT-BC5-NORMAL" => Blocking,
    FmtLandscapeBc1 = "FMT-LANDSCAPE-BC1" => Blocking,
    // Community Shaders' texture loader reads only RGBA8, BGRA8, BC1, BC2, BC3 and BC7 on a skin map.
    FmtCsSkinLoader = "FMT-CS-SKIN-LOADER" => Blocking,
    // CS removed the grey/height wet form (CS 176a0083); a grey `skin_wet` is not written.
    SkinWetGrey = "SKIN-WET-GREY" => Warning,
    FmtBc1Alpha = "FMT-BC1-ALPHA" => Blocking,
    // Note FM38: rgb8 stores no alpha, so a texture whose alpha is kept cannot be written as one.
    FmtRgb8Alpha = "FMT-RGB8-ALPHA" => Blocking,
    // Note NC2: BC6H on a colour map needs a 16-bit or deeper source without alpha.
    FmtBc6hSource = "FMT-BC6H-SOURCE" => Blocking,
    FmtPerceptualData = "FMT-PERCEPTUAL-DATA" => Error,
    FmtHdrSource = "FMT-HDR-SOURCE" => Info,
    FmtBc3AsBc1 = "FMT-BC3-AS-BC1" => Info,
    AlphaExactOffM = "ALPHA-EXACT-OFF-M" => Blocking,
    AlphaParallaxNoAlpha = "ALPHA-PARALLAX-NO-ALPHA" => Warning,
    // Note FM: BC1 1-bit alpha on a source with more than 1 % soft alpha (1..=254).
    AlphaBc1OneBit = "ALPHA-BC1-ONE-BIT" => Warning,
    TagSrgbVanilla = "TAG-SRGB-VANILLA" => Error,
    TagSrgbNonpbr = "TAG-SRGB-NONPBR" => Blocking,
    TagUnormPbr = "TAG-UNORM-PBR" => Blocking,
    TagSrgbLod = "TAG-SRGB-LOD" => Blocking,
    TagContentMismatch = "TAG-CONTENT-MISMATCH" => Warning,
    CfgUnavailable = "CFG-UNAVAILABLE" => Blocking,
    CfgInvalid = "CFG-INVALID" => Error,
    CfgFileUnmatched = "CFG-FILE-UNMATCHED" => Info,
    CfgFilterIgnored = "CFG-FILTER-IGNORED" => Info,
    // A derived job did not take its source file's `format` or `color.tag` (Note NR8), or a normal packed with a hair flow
    // did not take a setting its type refuses (Note PP).
    CfgInheritDropped = "CFG-INHERIT-DROPPED" => Info,
    // Kaiser on an HDR format whose source has an RGB value above 1 (or a non-finite one) uses tent instead.
    CfgFilterRange = "CFG-FILTER-RANGE" => Info,
    // A key this version reads and ignores (Note NQ9).
    CfgKeyIgnored = "CFG-KEY-IGNORED" => Info,
    // RDO is on and some textures have no measured level (Perceptual, a class without one), once per full plan (Note NR2).
    RdoNoLevel = "RDO-NO-LEVEL" => Info,
    // An unknown or unusable setting taken out of a settings file, one for each place (Note PV). `data` is the
    // `config_clean::Skipped`.
    CfgSkipped = "CFG-SKIPPED" => Warning,
    CfgPresetSkipped = "CFG-PRESET-SKIPPED" => Warning,
    CfgGreenConflict = "CFG-GREEN-CONFLICT" => Warning,
    // Note FM29: only a `mips.levels = "none"` texture keeps a size that is no power of two, and it may.
    DimNpot = "DIM-NPOT" => Warning,
    DimSmall = "DIM-SMALL" => Blocking,
    DimFlowSmall = "DIM-FLOW-SMALL" => Warning,
    DimResized = "DIM-RESIZED" => Info,
    DimTooLarge = "DIM-TOO-LARGE" => Error,
    // Note FM44: `resize_relative_to` names a slot the set has no map in, or more than one; the map keeps its size.
    ResizeNoReference = "RESIZE-NO-REFERENCE" => Info,
    SetMissingCompanion = "SET-MISSING-COMPANION" => Info,
    SetCompanionDds = "SET-COMPANION-DDS" => Warning,
    SetSharedRoughnessNormal = "SET-SHARED-ROUGHNESS-NORMAL" => Warning,
    // Never raised since Note HD2; kept so an `allow` list naming it still loads.
    SetBakeRatio = "SET-BAKE-RATIO" => Warning,
    SetEditStale = "SET-EDIT-STALE" => Info,
    // The set still writes its own file for a slot supplied by another set.
    SetSlotBorrowedUnused = "SET-SLOT-BORROWED-UNUSED" => Warning,
    SugLowConfidence = "SUG-LOW-CONFIDENCE" => Blocking,
    SugContradiction = "SUG-CONTRADICTION" => Warning,
    ValAlphaGuarantee = "VAL-ALPHA-GUARANTEE" => Error,
    ValCoverage = "VAL-COVERAGE" => Warning,
    ValMComplexMargin = "VAL-M-COMPLEX-MARGIN" => Warning,
    ValMGrayscale = "VAL-M-GRAYSCALE" => Warning,
    ValMHeightClip = "VAL-M-HEIGHT-CLIP" => Warning,
    ValPgpatcher50 = "VAL-PGPATCHER-50" => Warning,
    ValBc6hPeak = "VAL-BC6H-PEAK" => Warning,
    ValHeader = "VAL-HEADER" => Error,
    ValMipError = "VAL-MIP-ERROR" => Warning,
    EncWeightsIgnored = "ENC-WEIGHTS-IGNORED" => Warning,
    // Notes NF2, NF5: `encoder.bc1_weights = channel` where it does not apply (not plain BC1 or BC3, or perceptual on).
    EncBc1WeightsIgnored = "ENC-BC1-WEIGHTS-IGNORED" => Warning,
    InDuplicate = "IN-DUPLICATE" => Blocking,
    InDdsSkipped = "IN-DDS-SKIPPED" => Info,
    InPackingInput = "IN-PACKING-INPUT" => Warning,
    InGreenUnstated = "IN-GREEN-UNSTATED" => Info,
    InDecode = "IN-DECODE" => Error,
    InNonfinite = "IN-NONFINITE" => Warning,
    InNestedTextures = "IN-NESTED-TEXTURES" => Warning,
    InUnreadable = "IN-UNREADABLE" => Warning,
    InAliasInvalid = "IN-ALIAS-INVALID" => Warning,
    InAliasStale = "IN-ALIAS-STALE" => Info,
    OutUnknownExisting = "OUT-UNKNOWN-EXISTING" => Warning,
    // Note LY: a recorded output whose bytes are no longer what Tessalith wrote (or cannot be shown to be) is kept.
    OutChangedExisting = "OUT-CHANGED-EXISTING" => Warning,
    // Note JA: one run-level line counting the outputs `if-changed` kept although an older encode version wrote them
    // (`--ev` re-encodes them), and one counting those kept at a higher quality target than asked.
    OutKeptOlderEncode = "OUT-KEPT-OLDER-ENCODE" => Info,
    OutKeptLowerTarget = "OUT-KEPT-LOWER-TARGET" => Info,
    PackDefaulted = "PACK-DEFAULTED" => Warning,
    // Note FM30: sources of one aspect ratio but different sizes; the smaller ones are enlarged to the largest.
    PackSourceResized = "PACK-SOURCE-RESIZED" => Info,
    // Note NS18: an assigned fill enlarges the colour target to its helper's size; replaces PACK-SOURCE-RESIZED there.
    FillColourUpscaled = "FILL-COLOUR-UPSCALED" => Warning,
    // Sources of different aspect ratios (Note FM30).
    PackMissingSource = "PACK-MISSING-SOURCE" => Error,
    PackAlphaIgnored = "PACK-ALPHA-IGNORED" => Info,
    PackSizeMismatch = "PACK-SIZE-MISMATCH" => Error,
    // Note PP: a hair flow packed into a normal replaces the specular mask in its alpha.
    PackAlphaReplaced = "PACK-ALPHA-REPLACED" => Warning,
    PackConflict = "PACK-CONFLICT" => Warning,
    PackUnusedInput = "PACK-UNUSED-INPUT" => Warning,
    PackRecipeConflict = "PACK-RECIPE-CONFLICT" => Warning,
    PackRecipeUnbuildable = "PACK-RECIPE-UNBUILDABLE" => Warning,
    ShaderAuto = "SHADER-AUTO" => Info,
    ShaderUnavailable = "SHADER-UNAVAILABLE" => Warning,
    ShaderExtraMap = "SHADER-EXTRA-MAP" => Warning,
    ShaderMissingMap = "SHADER-MISSING-MAP" => Warning,
    GrassShape = "GRASS-SHAPE" => Error,
    GrassTopOpaque = "GRASS-TOP-OPAQUE" => Warning,
    GrassNormals = "GRASS-NORMALS" => Warning,
    GrassDetectSource = "GRASS-DETECT-SOURCE" => Warning,
    ValGrassDetect = "VAL-GRASS-DETECT" => Error,
    PbrGrassDetect = "PBR-GRASS-DETECT" => Warning,
    // v2 artist checks (DECISIONS Note CL): GUI-only check results, never emitted by the engine's plan or run.
    ChkGreenGuess = "CHK-GREEN-GUESS" => Info,
    ChkZSign = "CHK-Z-SIGN" => Warning,
    ChkParallax = "CHK-PARALLAX" => Warning,
    ChkParallaxScale = "CHK-PARALLAX-SCALE" => Warning,
    // Check 3 (fake resolution): the one CHK code the engine emits, during a run whose request sets `low_detail`.
    ChkLowDetail = "CHK-LOW-DETAIL" => Warning,
    // Track A derive step (DECISIONS Note CN): PBR sets converted to vanilla and complex-material maps.
    // Set skipped: a source it needs is DDS (never re-encoded, M9).
    DeriveDdsSource = "DERIVE-DDS-SOURCE" => Warning,
    // No albedo: no diffuse (and no CM diffuse).
    DeriveNoAlbedo = "DERIVE-NO-ALBEDO" => Warning,
    // A derived output lands on another job's output (TA12); the other job is kept.
    DerivePathConflict = "DERIVE-PATH-CONFLICT" => Error,
    // A member with no recipe role (TA11).
    DeriveNotConverted = "DERIVE-NOT-CONVERTED" => Info,
    // Data {glossiness, specular_strength, env_map}: suggested NIF values for the set.
    DeriveNifSuggest = "DERIVE-NIF-SUGGEST" => Info,
    // Track A Also export (Note CN): the Vanilla or CM phase stopped with an engine error; its exit code is kept. A
    // Vanilla run that failed after Vanilla copies were refused lists them in `data.not_written` (`batch_done`'s rows).
    AlsoPhaseFailed = "ALSO-PHASE-FAILED" => Error,
    // A `_generated` file (Note CO, GV) skipped because a real map fills its slot.
    GenReplaced = "GEN-REPLACED" => Info,
    // A packed _rmaos whose B channel is an `_ao_generated` file (Note CO, GV).
    GenAo = "GEN-AO" => Info,
    // Cubemap (DECISIONS Note DS): a cube's faces are missing, not square or not the same size.
    CubeFaces = "CUBE-FACES" => Error,
    // Cubemap: `mips.levels = none` on a cube; curved surfaces sparkle and CS reads the last mip.
    CubeNoMips = "CUBE-NO-MIPS" => Warning,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Warning {
    pub code: Code,
    pub severity: Severity,
    pub message: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

impl Warning {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Warning {
            code,
            severity: code.severity(),
            message: message.into(),
            data: serde_json::Value::Null,
        }
    }
    pub fn with_data(mut self, data: serde_json::Value) -> Self {
        self.data = data;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn severities_follow_spec_section_10() {
        assert_eq!(Code::FmtBc5Normal.severity(), Severity::Blocking);
        assert_eq!(Code::TagSrgbVanilla.severity(), Severity::Error);
        assert_eq!(Code::ValCoverage.severity(), Severity::Warning);
        assert_eq!(Code::ValMipError.severity(), Severity::Warning);
        assert_eq!(Code::CfgInvalid.severity(), Severity::Error);
        assert_eq!(Code::DimResized.severity(), Severity::Info);
        assert_eq!(Code::CfgFilterIgnored.severity(), Severity::Info);
        assert_eq!(Code::CfgFilterRange.severity(), Severity::Info);
        assert_eq!(Code::parse("CFG-FILTER-RANGE"), Some(Code::CfgFilterRange));
        assert_eq!(Code::InPackingInput.severity(), Severity::Warning);
        assert_eq!(Code::InGreenUnstated.severity(), Severity::Info);
        assert_eq!(
            Code::parse("IN-GREEN-UNSTATED"),
            Some(Code::InGreenUnstated)
        );
        assert_eq!(Code::parse("IN-PACKING-INPUT"), Some(Code::InPackingInput));
    }

    #[test]
    fn codes_serialise_as_their_strings_and_are_unique() {
        assert_eq!(
            serde_json::to_string(&Code::LossAlphaData).unwrap(),
            "\"LOSS-ALPHA-DATA\""
        );
        assert_eq!(Code::parse("VAL-PGPATCHER-50"), Some(Code::ValPgpatcher50));
        let names: BTreeSet<_> = Code::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(names.len(), Code::ALL.len());
        assert_eq!(Code::EncWeightsIgnored.severity(), Severity::Warning);
        assert_eq!(Code::GrassShape.severity(), Severity::Error);
        assert_eq!(Code::ValGrassDetect.severity(), Severity::Error);
        assert_eq!(
            Code::parse("GRASS-DETECT-SOURCE"),
            Some(Code::GrassDetectSource)
        );
        assert_eq!(Code::PbrGrassDetect.severity(), Severity::Warning);
        assert_eq!(Code::ChkGreenGuess.severity(), Severity::Info);
        assert_eq!(Code::parse("CHK-Z-SIGN"), Some(Code::ChkZSign));
        assert_eq!(Code::CfgPresetSkipped.severity(), Severity::Warning);
        assert_eq!(
            Code::parse("CFG-GREEN-CONFLICT"),
            Some(Code::CfgGreenConflict)
        );
        assert_eq!(Code::ShaderAuto.severity(), Severity::Info);
        assert_eq!(Code::ShaderMissingMap.severity(), Severity::Warning);
        assert_eq!(Code::parse("SHADER-EXTRA-MAP"), Some(Code::ShaderExtraMap));
    }

    #[test]
    fn codes_count() {
        assert_eq!(Code::ALL.len(), 112);
        assert_eq!(Code::PackMissingSource.severity(), Severity::Error);
        assert_eq!(Code::PackAlphaIgnored.severity(), Severity::Info);
        assert_eq!(
            Code::parse("IN-NESTED-TEXTURES"),
            Some(Code::InNestedTextures)
        );
        assert_eq!(Code::InNestedTextures.severity(), Severity::Warning);
        assert_eq!(Code::parse("CFG-SKIPPED"), Some(Code::CfgSkipped));
        assert_eq!(Code::CfgSkipped.severity(), Severity::Warning);
        assert_eq!(Code::CfgInheritDropped.severity(), Severity::Info);
        assert_eq!(
            Code::parse("CFG-INHERIT-DROPPED"),
            Some(Code::CfgInheritDropped)
        );
        assert_eq!(Code::CfgKeyIgnored.severity(), Severity::Info);
        assert_eq!(Code::parse("CFG-KEY-IGNORED"), Some(Code::CfgKeyIgnored));
        assert_eq!(Code::RdoNoLevel.severity(), Severity::Info);
        assert_eq!(Code::parse("RDO-NO-LEVEL"), Some(Code::RdoNoLevel));
        assert_eq!(Code::EncBc1WeightsIgnored.severity(), Severity::Warning);
        assert_eq!(
            Code::parse("ENC-BC1-WEIGHTS-IGNORED"),
            Some(Code::EncBc1WeightsIgnored)
        );
        assert_eq!(
            Code::parse("OUT-CHANGED-EXISTING"),
            Some(Code::OutChangedExisting)
        );
        assert_eq!(Code::OutChangedExisting.severity(), Severity::Warning);
        assert_eq!(Code::OutKeptOlderEncode.severity(), Severity::Info);
        assert_eq!(Code::OutKeptLowerTarget.severity(), Severity::Info);
        assert_eq!(
            Code::parse("OUT-KEPT-OLDER-ENCODE"),
            Some(Code::OutKeptOlderEncode)
        );
        assert_eq!(Code::ResizeNoReference.severity(), Severity::Info);
        assert_eq!(Code::parse("FMT-RGB8-ALPHA"), Some(Code::FmtRgb8Alpha));
        assert_eq!(Code::FmtRgb8Alpha.severity(), Severity::Blocking);
        assert_eq!(Code::parse("FMT-BC6H-SOURCE"), Some(Code::FmtBc6hSource));
        assert_eq!(Code::FmtBc6hSource.severity(), Severity::Blocking);
        assert_eq!(Code::ALL.last(), Some(&Code::CubeNoMips));
        assert_eq!(Code::CubeFaces.severity(), Severity::Error);
        assert_eq!(Code::parse("CUBE-NO-MIPS"), Some(Code::CubeNoMips));
        assert_eq!(Code::CubeNoMips.severity(), Severity::Warning);
        assert_eq!(Code::AlphaBc1OneBit.severity(), Severity::Warning);
    }
}
