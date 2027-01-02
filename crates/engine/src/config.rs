//! The configuration model (spec §3.2): one set of types for CLI, GUI, presets and the published schema.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

macro_rules! cfg_enum {
    ($(#[$m:meta])* $name:ident, $case:literal { $($(#[$vm:meta])* $v:ident $(= $ren:literal)?),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
        #[serde(rename_all = $case)]
        $(#[$m])*
        pub enum $name { $($(#[$vm])* $(#[serde(rename = $ren)])? $v),+ }
    };
}

pub use crate::type_file::CustomType;

macro_rules! subtype_enum {
    ($(#[$m:meta])* Subtype { $($v:ident = $id:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, JsonSchema)]
        #[schemars(with = "String", extend("pattern" = crate::shader::SetShader::ID_PATTERN))]
        $(#[$m])*
        pub enum Subtype { $($v),+, Custom(CustomType) }

        impl Subtype {
            pub const ALL: [Self; [$(Self::$v),+].len()] = [$(Self::$v),+];

            pub fn id(self) -> &'static str {
                match self { $(Self::$v => $id,)+ Self::Custom(c) => c.id() }
            }

            /// Built-in lookup only. File readers defer installation checks to the command.
            pub fn from_id(id: &str) -> Option<Self> {
                match id { $($id => Some(Self::$v),)+ _ => None }
            }

            fn index(self) -> Option<usize> {
                #[repr(usize)]
                enum Index { $($v),+ }
                match self { $(Self::$v => Some(Index::$v as usize),)+ Self::Custom(_) => None }
            }
        }
    };
}

impl Serialize for Subtype {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.id())
    }
}
impl<'de> Deserialize<'de> for Subtype {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Id;
        impl serde::de::Visitor<'_> for Id {
            type Value = Subtype;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a map type id")
            }
            fn visit_str<E: serde::de::Error>(self, id: &str) -> Result<Subtype, E> {
                Subtype::parse_id(id).ok_or_else(|| E::custom(format!("invalid type id '{id}'")))
            }
        }
        d.deserialize_str(Id)
    }
}

cfg_enum!(Target, "lowercase" { Cs, Vanilla });
cfg_enum!(Category, "snake_case" { Color, Normal, MixedPacked, Grayscale, Hdr });
subtype_enum!(
/// A texture sub-type.
Subtype {
    Diffuse = "diffuse",
    LandscapeDiffuse = "landscape_diffuse",
    PbrAlbedo = "pbr_albedo",
    PbrEmissive = "pbr_emissive",
    Glow = "glow",
    PbrSubsurface = "pbr_subsurface",
    PbrFuzz = "pbr_fuzz",
    SubsurfaceTint = "subsurface_tint",
    BacklightTint = "backlight_tint",
    UiSky = "ui_sky",
    Normal = "normal",
    LandscapeNormal = "landscape_normal",
    PbrNormal = "pbr_normal",
    Msn = "msn",
    CoatNormal = "coat_normal",
    Envmask = "envmask",
    ComplexMaterial = "complex_material",
    Rmaos = "rmaos",
    SkinRfaos = "skin_rfaos",
    Flow = "flow",
    Height = "height",
    MsnSpecular = "msn_specular",
    GenericTwoChannel = "generic_two_channel",
    GenericData = "generic_data",
    HdrSky = "hdr_sky",
    SkinAlbedo = "skin_albedo",
    SkinSk = "skin_sk",
    SkinWet = "skin_wet",
    SkinDetail = "skin_detail",
    // Complex grass (design 2026-10-12): one 1:2 image, top = diffuse + alpha, bottom = normal + specular in alpha.
    // A `//` comment on purpose: a `///` doc on one variant makes schemars emit `oneOf` instead of the flat `enum`,
    // which rewrites every schema.
    ComplexGrass = "complex_grass",
    // A single cubemap (`_e`, cubemap design 2026-10-26): six square faces, BC1/BC3/BC7/RGBA8 UNORM, `cubemap.*` keys.
    Cubemap = "cubemap",
    // XPMF landscape maps (design 2026-10-31): `_noise` is a BC4 projected-noise map, `_detail` (landscape sets only) a detail normal.
    ProjectedNoise = "projected_noise",
    DetailNormal = "detail_normal",
    // A plain grey map (Note FM37): BC4, R8 or L16, read from the red channel unless `channels.grayscale_source` says
    // otherwise. Picked by hand only: no suffix, suggestion or shader mapping.
    Gray = "gray",
    // A hair normal map that carries its flow map (Note PP): normal X/Y in RG, flow X/Y in BA. BC7 or RGBA8 UNORM, cs
    // only. Picked by hand or made by the Hair flow helper: no suffix or suggestion.
    HairNormalFlow = "hair_normal_flow",
});
cfg_enum!(PresetCategory, "snake_case" {Color, Normal, Data});

impl PresetCategory {
    pub const ALL: [Self; 3] = [Self::Color, Self::Normal, Self::Data];
    pub fn id(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Normal => "normal",
            Self::Data => "data",
        }
    }
    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.id() == s)
    }

    pub fn of(st: Subtype) -> PresetCategory {
        match st.category() {
            Category::Color | Category::Hdr => PresetCategory::Color,
            Category::Normal => PresetCategory::Normal,
            Category::Grayscale | Category::MixedPacked => PresetCategory::Data,
        }
    }
}

/// How a `Category::Normal` sub-type stores its vectors (Notes PQ, PR1). Unserialised: never in a profile or schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalFamily {
    /// One tangent-space normal in RGB (or RG with Z rebuilt).
    Tangent(TangentGroup),
    /// One model-space normal in RGB (`msn`).
    ModelSpace,
    /// Two vectors of two stored channels each.
    Dual(DualVector),
}

/// A tangent normal's declared layout: what its alpha means (Note PR1). What a file stores is
/// [`Profile::stored_layout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TangentGroup {
    /// X in alpha, Y in green. Z is rebuilt.
    Ag,
    /// Alpha carries nothing.
    Xyz,
    /// Alpha holds a scalar of this kind.
    XyzA(ChannelKind),
}

/// What a channel holds: a scalar, or one component of a vector (Notes PR1, PR4, PR6). Unserialised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    /// A tangent-space normal's X, Y or Z, DirectX convention, stored code = v * 0.5 + 0.5. A vector's channels are
    /// filtered together by the normal family's domain, never one by one, so these have no mip or bake rule of their
    /// own.
    TangentX,
    TangentY,
    TangentZ,
    Roughness,
    Glossiness,
    Metallic,
    Opacity,
    Height,
    Ao,
    Cavity,
    Curvature,
    Specular,
    EnvMask,
    FuzzMask,
    FuzzWeight,
    SubsurfaceMask,
    SubsurfaceWeight,
    WetMask,
    DetailStrength,
    Noise,
    Gray,
    /// No meaning of its own: `detail_normal` A (not documented), `landscape_diffuse` A and the generic maps.
    Data,
}

/// The kind groups (Notes PR4, PR6): scalars with a treatment of their own, scalar plain data averaged as stored,
/// and vector components, which a caller treating channels as scalars skips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelGroup {
    Treated,
    PlainData,
    VectorComponent,
}

/// How a kind's lower mips average it (Note PR4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MipRule {
    /// The mean of the stored values.
    Plain,
    /// The mean of r², stored as its square root.
    SquaredRoughness,
    /// [`MipRule::SquaredRoughness`] on r = 1 − g, stored as 1 − r.
    InverseSquaredRoughness,
}

/// The normal-variance bake a kind takes when its job carries one (Note PR4; spec §6.2, Note CL40).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BakeRule {
    /// r = `baked_roughness(mean r², add)`.
    Roughness,
    /// g = 1 − `baked_roughness(mean (1 − g)², add)`.
    Gloss,
}

impl ChannelKind {
    pub const fn group(self) -> ChannelGroup {
        use ChannelKind::*;
        match self {
            TangentX | TangentY | TangentZ => ChannelGroup::VectorComponent,
            Roughness | Glossiness | Metallic | Opacity | Height => ChannelGroup::Treated,
            Ao | Cavity | Curvature | Specular | EnvMask | FuzzMask | FuzzWeight
            | SubsurfaceMask | SubsurfaceWeight | WetMask | DetailStrength | Noise | Gray
            | Data => ChannelGroup::PlainData,
        }
    }

    /// The kind `1 − x` turns this one into.
    pub const fn inverse(self) -> Option<ChannelKind> {
        match self {
            ChannelKind::Roughness => Some(ChannelKind::Glossiness),
            ChannelKind::Glossiness => Some(ChannelKind::Roughness),
            _ => None,
        }
    }

    /// Whether 0 and 255 should stay exact (Note LR8): metallic. The guard itself stays a preset field,
    /// `encoder.channel_guard`, with deliberate exceptions (Note PR5); BC7 keeps it best-effort per subset.
    pub const fn keeps_extremes(self) -> bool {
        matches!(self, ChannelKind::Metallic)
    }

    /// How this kind's lower mips average it. A vector's channels are filtered together by its family's domain, so `Plain` on a vector component means "no scalar rule".
    pub const fn mip_rule(self) -> MipRule {
        match self {
            ChannelKind::Roughness => MipRule::SquaredRoughness,
            ChannelKind::Glossiness => MipRule::InverseSquaredRoughness,
            _ => MipRule::Plain,
        }
    }

    /// `None` for a vector component: the bake reads the normal, it never writes one.
    pub const fn bake(self) -> Option<BakeRule> {
        match self {
            ChannelKind::Roughness => Some(BakeRule::Roughness),
            ChannelKind::Glossiness => Some(BakeRule::Gloss),
            _ => None,
        }
    }
}

/// What a tangent normal's output stores, from its format and alpha policy (Note PR2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredLayout {
    Ag,
    Xy,
    Xyz,
    XyzA,
}

/// Two vectors in one map (Note PQ): `first` stored in RG, `second` in BA, each as codes `v * 0.5 + 0.5`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DualVector {
    pub first: Renorm,
    pub second: Renorm,
}

/// How one half of a [`DualVector`] is filtered and renormalised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renorm {
    /// A 3D unit vector whose Z is rebuilt from X and Y and never stored.
    RebuiltZ,
    /// A 2D unit vector; one shorter than the cut-off has no direction.
    Flat,
}

/// `hair_normal_flow`: the normal in RG, the flow in BA (Note PP).
pub const HAIR_DUAL_VECTOR: DualVector = DualVector {
    first: Renorm::RebuiltZ,
    second: Renorm::Flat,
};

cfg_enum!(ColorContent, "lowercase" { Srgb, Linear });
cfg_enum!(ColorTag, "lowercase" { Srgb, Unorm, NotApplicable = "n/a" });
cfg_enum!(AlphaPolicy, "snake_case" { Remove, Cutout, Blend, CutoutBlend, Data });
cfg_enum!(AlphaCompare, "lowercase" { Gt, Ge });
// `//` on purpose, as on `Subtype`: a `///` doc on a variant turns the schema into `oneOf`.
cfg_enum!(GraySource, "lowercase" { R, G, B, A, Luma });
impl GraySource {
    /// The value a grayscale read takes from one texel: the picked channel, or Rec. 709 luma (Note FM36).
    pub fn read(self, q: &[f32; 4]) -> f32 {
        match self {
            GraySource::R => q[0],
            GraySource::G => q[1],
            GraySource::B => q[2],
            GraySource::A => q[3],
            GraySource::Luma => crate::image::luma(q),
        }
    }
    /// The channel as provenance and warnings name it: `R`, `G`, `B`, `A` or `luma`.
    pub fn label(self) -> &'static str {
        match self {
            GraySource::R => "R",
            GraySource::G => "G",
            GraySource::B => "B",
            GraySource::A => "A",
            GraySource::Luma => "luma",
        }
    }
}
cfg_enum!(MipKeyword, "lowercase" { Full, None });
cfg_enum!(MipFilter, "lowercase" { Box, Tent, Mitchell, Kaiser });
cfg_enum!(#[derive(Default)] MipEdge, "lowercase" {
    #[default] Wrap,
    Clamp,
    // automatic per axis from the seam (Note LX)
    Auto
});
cfg_enum!(#[derive(Default)] ResizeMode, "kebab-case" { #[default] None, Half, Quarter, Eighth });
impl MipEdge {
    pub fn is_wrap(&self) -> bool {
        *self == MipEdge::Wrap
    }
}
cfg_enum!(#[derive(Default)] CoverageRank, "lowercase" {
    // the stored box alpha (Note R13)
    #[default] Box,
    // a tent filter of mip 0's alpha, for ranking only (Note LX6)
    Tent
});
cfg_enum!(#[derive(Default)] CoverageTarget, "lowercase" {
    #[default] Texels,
    Sampled
});
impl CoverageTarget {
    fn is_texels(&self) -> bool {
        *self == Self::Texels
    }
}
impl CoverageRank {
    pub fn is_box(&self) -> bool {
        *self == CoverageRank::Box
    }
}
impl ResizeMode {
    pub fn is_none(&self) -> bool {
        *self == ResizeMode::None
    }
}
// What `resize` is measured from (Note FM44): the map's own size, or the source size of the set's map in a texture-set
// slot. `//` on purpose: a `///` doc on a variant turns the schema into `oneOf`.
cfg_enum!(#[derive(Default)] ResizeRelativeTo, "lowercase" {
    #[default] Own = "self", Slot1, Slot2, Slot3, Slot4, Slot5, Slot6, Slot7, Slot8
});
impl ResizeRelativeTo {
    pub fn is_own(&self) -> bool {
        *self == ResizeRelativeTo::Own
    }
    /// The 1-based slot, `None` for the map's own size.
    pub fn slot(self) -> Option<u8> {
        use ResizeRelativeTo::*;
        Some(match self {
            Own => return None,
            Slot1 => 1,
            Slot2 => 2,
            Slot3 => 3,
            Slot4 => 4,
            Slot5 => 5,
            Slot6 => 6,
            Slot7 => 7,
            Slot8 => 8,
        })
    }
}
/// `resize_floor` when nothing sets it.
pub const DEFAULT_RESIZE_FLOOR: u32 = 512;
fn default_resize_floor() -> u32 {
    DEFAULT_RESIZE_FLOOR
}
fn is_default_resize_floor(v: &u32) -> bool {
    *v == DEFAULT_RESIZE_FLOOR
}
/// `mips.kaiser_width` when nothing sets it: NVTT's half-width (Note LX8).
pub const DEFAULT_KAISER_WIDTH: u8 = 3;
fn default_kaiser_width() -> u8 {
    DEFAULT_KAISER_WIDTH
}
fn is_default_kaiser_width(v: &u8) -> bool {
    *v == DEFAULT_KAISER_WIDTH
}
cfg_enum!(#[derive(Default)] ValidationMips, "lowercase" { #[default] All, Smallest });
impl ValidationMips {
    pub fn is_all(&self) -> bool {
        *self == ValidationMips::All
    }
}
cfg_enum!(NormalMips, "snake_case" { Renormalize, RenormalizeBake });
cfg_enum!(NormalBase, "lowercase" { Renormalize, Keep });
cfg_enum!(CoverageMode, "lowercase" { Auto, On, Off });
pub use texcore::dds::{Format, HeaderForm};

pub(crate) fn stores_xyz(format: Format) -> bool {
    match format {
        Format::Bc4 | Format::Bc5 | Format::R8 | Format::L16 | Format::Rg8 => false,
        Format::Bc1
        | Format::Bc3
        | Format::Bc6hUf16
        | Format::Bc7
        | Format::Rgba8
        | Format::Rgb8
        | Format::Rgba16f => true,
    }
}

/// Note NZ1: a format that stores red and green and samples blue 0 (BC5, RG8): what Community Shaders' rebuilt normal Z
/// reads (`Shader::rebuilds_bc5_normal_z`).
pub fn stores_two_channels(format: Format) -> bool {
    matches!(format, Format::Bc5 | Format::Rg8)
}
cfg_enum!(
    /// BC7 and BC6H effort. Legacy values veryfast and basic read as fast.
    /// Veryslow, slowest and slow read as default.
    Effort, "lowercase" {
        Ultrafast,
        #[serde(alias = "veryfast", alias = "basic")]
        Fast,
        #[serde(alias = "veryslow", alias = "slowest", alias = "slow")]
        Default,
        Max,
    }
);
cfg_enum!(
    /// BC3 alpha and BC4/BC5 search. Legacy slowest reads as default.
    SearchRadius, "lowercase" {
        Fast,
        #[serde(alias = "slowest")]
        Default,
        Max,
    }
);
cfg_enum!(
    /// BC1 and BC3 colour search. Fast uses level 12. Default uses level 18 and may be omitted.
    #[derive(Default)]
    Bc1Search, "lowercase" { Fast, #[default] Default }
);
impl Bc1Search {
    pub fn is_default(&self) -> bool {
        *self == Bc1Search::Default
    }
}
// RDO level (Note LP): `off` writes today's bytes; `light`, `balanced` and `strong` run the RDO pass after the
// encode with the measured lambda of the texture's class. BC1 colour at `strong` also pre-filters RGB.
// `//`, not `///`: a variant doc turns the schema into `oneOf`.
cfg_enum!(#[derive(Default)] RdoLevel, "lowercase" { #[default] Off, Light, Balanced, Strong });
impl RdoLevel {
    pub fn is_off(&self) -> bool {
        *self == RdoLevel::Off
    }
}
// BC1 error weights (Note NF2). No `///` on a variant: it would turn the schema into `oneOf`.
cfg_enum!(Bc1Weights, "lowercase" {
    // rgbcx's own equal weights, the plain encode; it overrides an inherited `channel`.
    Linear,
    // Each block's weights from its own channel ranges (`bcenc::bc1::channel`, Note NF1).
    Channel,
});
impl Bc1Weights {
    /// Every value, in order; `all_lists_every_variant` ties it to the enum.
    pub const ALL: [Bc1Weights; 2] = [Bc1Weights::Linear, Bc1Weights::Channel];
}
// BC7 linear error weights for bc7e (DECISIONS Note CP): alpha priority. `linear` is bc7e's own 1,1,1,1 (the plain
// call): it overrides an inherited weighting. On an admitted normal route (Note NL1) the RGB weights are per-block
// direction weights whatever this says, and `alphaN` still sets the alpha weight (NL2).
cfg_enum!(Bc7Weights, "lowercase" { Linear, Alpha2, Alpha4, Alpha8, Alpha16, Alpha32, Alpha64 });
impl Bc7Weights {
    /// Every value, in order; `all_lists_every_variant` ties it to the enum.
    pub const ALL: [Bc7Weights; 7] = [
        Bc7Weights::Linear,
        Bc7Weights::Alpha2,
        Bc7Weights::Alpha4,
        Bc7Weights::Alpha8,
        Bc7Weights::Alpha16,
        Bc7Weights::Alpha32,
        Bc7Weights::Alpha64,
    ];

    /// The R, G, B, A weights bc7e is given.
    pub fn weights(self) -> [u32; 4] {
        match self {
            Bc7Weights::Linear => [1, 1, 1, 1],
            Bc7Weights::Alpha2 => [1, 1, 1, 2],
            Bc7Weights::Alpha4 => [1, 1, 1, 4],
            Bc7Weights::Alpha8 => [1, 1, 1, 8],
            Bc7Weights::Alpha16 => [1, 1, 1, 16],
            Bc7Weights::Alpha32 => [1, 1, 1, 32],
            Bc7Weights::Alpha64 => [1, 1, 1, 64],
        }
    }
}
// The flat tolerance bc7e patch 0005 gets (Note LR, LR3): `default` is the level's own T_d (0.5/255), `data` is T_data
// (2/255) for data maps. `//`, not `///`: a variant doc turns the schema into `oneOf`.
cfg_enum!(#[derive(Default)] Bc7FlatTolerance, "snake_case" { #[default] Default, Data });
impl Bc7FlatTolerance {
    pub fn is_default(&self) -> bool {
        *self == Bc7FlatTolerance::Default
    }
}

/// The channel guard's R, G and B (Note LR): a guarded channel that is 0 on every texel of a subset, or 255 on every
/// texel, decodes exactly wherever bc7e finds such a solution (best effort per subset). Where guarded channels cannot
/// all be kept, the higher one wins: A > G > B > R. A is stored as `alpha.exact_opaque`; a settings table may also
/// write it as `encoder.channel_guard.a`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChannelGuard {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub r: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub g: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub b: bool,
}

impl ChannelGuard {
    /// No channel guarded.
    pub fn is_empty(&self) -> bool {
        !(self.r || self.g || self.b)
    }

    /// bc7e's exact-constants mask: bit 0 R, bit 1 G, bit 2 B (`encoders_sys::Bc7Tune::exact_constants`).
    pub fn mask(self) -> u8 {
        u8::from(self.r) | u8::from(self.g) << 1 | u8::from(self.b) << 2
    }
}
cfg_enum!(GreenConvention, "lowercase" { Directx, Opengl });
// What Preprocess does to a model-space normal (`msn`) to reach Skyrim's layout (Note IA1): `skyrim` nothing,
// `swap_gb` for a Blender object-space bake, `invert_b` for Marmoset right-handed or Substance, `invert_gb` for
// Marmoset left-handed.
cfg_enum!(#[derive(Default)] MsnSource, "snake_case" { #[default] Skyrim, SwapGb, InvertB, InvertGb });
impl MsnSource {
    pub fn is_skyrim(&self) -> bool {
        *self == MsnSource::Skyrim
    }
}

fn yes() -> bool {
    true
}
fn is_true(b: &bool) -> bool {
    *b
}
// `FuzzWeight`, `SubsurfaceWeight` (Note DY) and `HairFlow` (Note PP) come only from a hand-set `helper.role`: no name
// carries them.
cfg_enum!(RawMap, "lowercase" { Roughness, Metallic, Ao, Specular, Glossiness, Height, Opacity, Fuzz, Orm, Curves, Cavity, Rmaos, FuzzWeight, SubsurfaceWeight, HairFlow, Ingredient });

impl RawMap {
    /// The single-channel roles, each with a `packing.fill.<role>`. `Orm` is not one (DECISIONS Note AL), nor are
    /// `Curves` (a 0.5-centred curvature map), `Cavity` and the multi-channel `Rmaos`, read only by Also export
    /// (Note CN).
    pub const ALL: [RawMap; 8] = {
        use RawMap::*;
        [
            Roughness, Metallic, Ao, Specular, Glossiness, Height, Opacity, Fuzz,
        ]
    };

    /// Every raw-map role a file name can carry: [`RawMap::ALL`], the multi-channel `Orm` (Note AL), `Curves` and
    /// `Cavity` (Note CN). Not `Rmaos`: `"rmaos"` is also the §6.1 suffix of a pre-packed file, and callers match
    /// `set.suffixes` on `id()`.
    pub const INPUTS: [RawMap; 11] = {
        use RawMap::*;
        [
            Roughness, Metallic, Ao, Specular, Glossiness, Height, Opacity, Fuzz, Orm, Curves,
            Cavity,
        ]
    };

    /// The role id a raw map counts as after Discover (spec §4.4): `roughness`, `ao`, …
    pub fn id(self) -> &'static str {
        match self {
            RawMap::Roughness => "roughness",
            RawMap::Metallic => "metallic",
            RawMap::Ao => "ao",
            RawMap::Specular => "specular",
            RawMap::Glossiness => "glossiness",
            RawMap::Height => "height",
            RawMap::Opacity => "opacity",
            RawMap::Fuzz => "fuzz",
            RawMap::Orm => "orm",
            RawMap::Curves => "curves",
            RawMap::Cavity => "cavity",
            RawMap::Rmaos => "rmaos",
            RawMap::FuzzWeight => "fuzzweight",
            RawMap::SubsurfaceWeight => "subsurfaceweight",
            RawMap::HairFlow => "hairflow",
            RawMap::Ingredient => "ingredient",
        }
    }

    /// Spec §4.3 item 1, §6.4: an input that starts the cs `_rmaos`/`_rfaos` recipe, so its set is PBR.
    pub fn starts_rmaos(self) -> bool {
        matches!(
            self,
            RawMap::Roughness | RawMap::Glossiness | RawMap::Metallic | RawMap::Ao | RawMap::Orm
        )
    }

    /// The one kind this role holds (Note PR4); `None` for the multi-channel `Orm`, `Rmaos` and `HairFlow`.
    pub const fn kind(self) -> Option<ChannelKind> {
        use ChannelKind as K;
        match self {
            RawMap::Roughness => Some(K::Roughness),
            RawMap::Metallic => Some(K::Metallic),
            RawMap::Ao => Some(K::Ao),
            RawMap::Specular => Some(K::Specular),
            RawMap::Glossiness => Some(K::Glossiness),
            RawMap::Height => Some(K::Height),
            RawMap::Opacity => Some(K::Opacity),
            RawMap::Fuzz => Some(K::FuzzMask),
            RawMap::Curves => Some(K::Curvature),
            RawMap::Cavity => Some(K::Cavity),
            RawMap::FuzzWeight => Some(K::FuzzWeight),
            RawMap::SubsurfaceWeight => Some(K::SubsurfaceWeight),
            RawMap::Orm | RawMap::Rmaos | RawMap::HairFlow | RawMap::Ingredient => None,
        }
    }
}

cfg_enum!(PackPrefer, "lowercase" { Prepacked, Raw });

/// Which cs recipe a set packs (DECISIONS Note R-fills-1): `auto` = `_rfaos` when the set reads a fuzz source as the
/// skin mask, else `_rmaos`; `rfaos`/`rmaos` force one.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum PackRecipe {
    #[default]
    Auto,
    Rmaos,
    Rfaos,
}

impl PackRecipe {
    pub fn id(self) -> &'static str {
        match self {
            PackRecipe::Auto => "auto",
            PackRecipe::Rmaos => "rmaos",
            PackRecipe::Rfaos => "rfaos",
        }
    }

    pub fn is_auto(&self) -> bool {
        *self == PackRecipe::Auto
    }
}

/// Global fill values for packed channels without a source map (spec §6.4, DECISIONS Notes H and M5): an 8-bit
/// code per §4.4 raw-map role, `None` = the neutral default. Unset fills are not serialised.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FillSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ao: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specular: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glossiness: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuzz: Option<u8>,
}

impl FillSpec {
    pub fn get(&self, role: RawMap) -> Option<u8> {
        match role {
            RawMap::Roughness => self.roughness,
            RawMap::Metallic => self.metallic,
            RawMap::Ao => self.ao,
            RawMap::Specular => self.specular,
            RawMap::Glossiness => self.glossiness,
            RawMap::Height => self.height,
            RawMap::Opacity => self.opacity,
            RawMap::Fuzz => self.fuzz,
            RawMap::Orm
            | RawMap::Curves
            | RawMap::Cavity
            | RawMap::Rmaos
            | RawMap::FuzzWeight
            | RawMap::SubsurfaceWeight
            | RawMap::HairFlow
            | RawMap::Ingredient => None,
        }
    }
}

/// Channel-packing settings (spec §3.2, §6.4). Fields of the packed output's profile, resolved like any other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackingSpec {
    /// Pack this output's recipe; `false` leaves its raw maps as packing inputs (`IN-PACKING-INPUT`).
    pub enabled: bool,
    /// Neutral roughness (0..=1) for a channel without a roughness or glossiness source.
    pub roughness_default: f64,
    /// Which side wins when the set already holds the packed output as a file (`PACK-CONFLICT`).
    pub prefer: PackPrefer,
    #[serde(default)]
    pub fill: FillSpec,
    /// Which cs recipe this set packs (`auto`, `rmaos`, `rfaos`; DECISIONS Note R-fills-1). Set per set at either packed key,
    /// `[files."<folder/base>_rfaos"]` or `..._rmaos"]`.
    #[serde(default, skip_serializing_if = "PackRecipe::is_auto")]
    pub recipe: PackRecipe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum MipLevels {
    Keyword(MipKeyword),
    Count(u32),
}

/// Immutable, allocation-free map treatment. Only the type is needed, even before a profile exists.
#[derive(Clone, Copy)]
pub struct TypeInfo {
    pub(crate) subtype: Subtype,
}

impl Subtype {
    pub fn parse_id(id: &str) -> Option<Self> {
        Self::from_id(id).or_else(|| {
            crate::shader::SetShader::valid_id(id).then(|| Self::Custom(CustomType::unresolved(id)))
        })
    }

    pub const fn definition(self) -> Option<&'static crate::type_file::TypeDef> {
        match self {
            Self::Custom(c) => c.definition(),
            _ => None,
        }
    }

    pub const fn is_custom(self) -> bool {
        matches!(self, Self::Custom(_))
    }

    pub(crate) fn text_key(self) -> Self {
        match self {
            Self::Custom(c) if c.definition().is_some() => c.text_key(),
            _ => self,
        }
    }

    pub const fn info(self) -> TypeInfo {
        TypeInfo { subtype: self }
    }

    pub fn is_cubemap(self) -> bool {
        self == Self::Cubemap
    }

    pub fn is_complex_grass(self) -> bool {
        self == Self::ComplexGrass
    }

    pub fn is_landscape_diffuse(self) -> bool {
        self == Self::LandscapeDiffuse
    }

    pub fn is_envmask(self) -> bool {
        self == Self::Envmask
    }

    pub fn is_m_map(self) -> bool {
        self.is_envmask() || self.is_complex_material()
    }

    pub fn is_hair_flow(self) -> bool {
        self == Self::Flow
    }

    pub(crate) fn is_plain_diffuse(self) -> bool {
        matches!(self, Self::Diffuse | Self::PbrAlbedo)
    }

    pub(crate) fn is_projected_noise(self) -> bool {
        self == Self::ProjectedNoise
    }

    pub(crate) fn is_pbr_emissive(self) -> bool {
        self == Self::PbrEmissive
    }

    pub fn is_complex_material(self) -> bool {
        self == Self::ComplexMaterial
    }

    pub fn is_skin_detail(self) -> bool {
        self == Self::SkinDetail
    }

    pub fn is_packed_hair(self) -> bool {
        self == Self::HairNormalFlow
    }

    pub fn is_pbr_normal(self) -> bool {
        self == Self::PbrNormal
    }

    /// Skyrim's ordinary _n maps (including landscape and PBR).
    pub fn is_base_normal(self) -> bool {
        matches!(self, Self::Normal | Self::LandscapeNormal | Self::PbrNormal)
    }

    pub fn is_pbr_map(self) -> bool {
        self.is_pbr_color() || matches!(self, Self::PbrNormal | Self::Rmaos | Self::CoatNormal)
    }

    /// The 1-based texture-set slot this sub-type fills (Note FM44): the set editor's slot card where it has one
    /// (`gui::model::sets::slot_kind`, held equal by a gui test), else the vanilla TXST slot. `None` for maps that
    /// fill no slot.
    pub fn txst_slot(self) -> Option<u8> {
        use Subtype::*;
        match self {
            Diffuse | LandscapeDiffuse | PbrAlbedo | SkinAlbedo | ComplexGrass => Some(1),
            Normal | LandscapeNormal | PbrNormal | Msn | HairNormalFlow => Some(2),
            PbrEmissive | Glow | SkinSk | SubsurfaceTint => Some(3),
            Height => Some(4),
            Cubemap => Some(5),
            Envmask | ComplexMaterial | Rmaos | SkinRfaos => Some(6),
            CoatNormal | PbrFuzz => Some(7),
            PbrSubsurface | BacklightTint | MsnSpecular => Some(8),
            UiSky | Flow | GenericTwoChannel | GenericData | HdrSky | SkinWet | SkinDetail
            | ProjectedNoise | DetailNormal | Gray | Custom(_) => None,
        }
    }

    /// PBR colour data: the only sub-types that may carry `_SRGB` (cs only) [D#4, D#5].
    pub fn is_pbr_color(self) -> bool {
        matches!(
            self,
            Subtype::PbrAlbedo | Subtype::PbrEmissive | Subtype::PbrSubsurface | Subtype::PbrFuzz
        )
    }

    /// The type of a file that a game reads in a set's Diffuse slot.
    pub fn is_diffuse(self) -> bool {
        matches!(
            self,
            Subtype::Diffuse
                | Subtype::PbrAlbedo
                | Subtype::LandscapeDiffuse
                | Subtype::SkinAlbedo
                | Subtype::ComplexGrass
        )
    }

    /// An Advanced Skin member's sub-type: a set with a fuzz map and a member of one of these is skin (Fuzz-5). The
    /// engine's `FileScopes::skin_typed` and the GUI's switch predicate (`fuzz_recorded_skin`) read it.
    pub fn is_skin(self) -> bool {
        matches!(
            self,
            Subtype::SkinAlbedo
                | Subtype::SkinRfaos
                | Subtype::SkinSk
                | Subtype::SkinWet
                | Subtype::SkinDetail
        )
    }

    /// Alpha meaning depends on the mesh (NiAlphaProperty), so it is never a high-confidence guess [SC §1].
    pub fn alpha_from_mesh(self) -> bool {
        matches!(
            self,
            Subtype::Diffuse
                | Subtype::PbrAlbedo
                | Subtype::UiSky
                | Subtype::SkinAlbedo
                | Subtype::ComplexGrass
        )
    }

    pub fn category(self) -> Category {
        self.info().category()
    }

    pub const fn normal_family(self) -> Option<NormalFamily> {
        self.info().normal_family()
    }

    pub const fn channel_layout(self) -> [Option<ChannelKind>; 4] {
        self.info().channel_layout()
    }

    pub fn always_unit_base(self, format: Format) -> bool {
        self.info().always_unit_base(format)
    }

    pub fn needs_unit_base(self, format: Format) -> bool {
        self.info().needs_unit_base(format)
    }

    pub fn dual_vector(self) -> Option<DualVector> {
        self.info().dual_vector()
    }

    pub const fn mip_rules(self) -> [MipRule; 4] {
        self.info().mip_rules()
    }

    pub const fn packs_roughness(self) -> bool {
        self.info().packs_roughness()
    }

    pub const fn channel_of(self, kind: ChannelKind) -> Option<usize> {
        self.info().channel_of(kind)
    }

    pub const fn receives_variance(self) -> bool {
        self.info().receives_variance()
    }
}

impl TypeInfo {
    /// Position in the built-in format tables.
    pub fn builtin_index(self) -> Option<usize> {
        self.subtype.index()
    }

    /// Whether this normal output uses unit directions at mip 0 even under Keep. A dual-vector normal is renormalised
    /// by its own path (Note PQ3). `skin_detail` is a named exception on every format: CS normalises its RGB (HB4).
    pub fn always_unit_base(self, format: Format) -> bool {
        self.subtype.is_skin_detail()
            || (matches!(self.normal_family(), Some(NormalFamily::Tangent(_)))
                && (self.subtype.is_custom() || !stores_xyz(format)))
    }

    /// Only these base profiles reject Keep at Resolve (LA1); the GUI's format pick reads it (Note IP3). An explicit
    /// list, not the tangent family: the other tangent types are renormalised by `always_unit_base` instead (Note PR3).
    pub fn needs_unit_base(self, format: Format) -> bool {
        self.subtype.is_base_normal() && !stores_xyz(format)
    }

    pub fn category(self) -> Category {
        use Subtype::*;
        match self.subtype {
            Diffuse | LandscapeDiffuse | PbrAlbedo | PbrEmissive | Glow | PbrSubsurface
            | PbrFuzz | SubsurfaceTint | BacklightTint | UiSky | SkinAlbedo | Cubemap => {
                Category::Color
            }
            Normal | LandscapeNormal | PbrNormal | Msn | CoatNormal | SkinWet | SkinDetail
            | DetailNormal | HairNormalFlow => Category::Normal,
            Envmask | Height | MsnSpecular | SkinSk | ProjectedNoise | Gray => Category::Grayscale,
            ComplexMaterial | Rmaos | SkinRfaos | Flow | GenericTwoChannel | GenericData
            | ComplexGrass => Category::MixedPacked,
            HdrSky => Category::Hdr,
            Custom(c) => c.definition().map_or(Category::MixedPacked, |d| {
                if d.normal_family.is_some() {
                    Category::Normal
                } else {
                    Category::MixedPacked
                }
            }),
        }
    }

    /// The family of a `Category::Normal` sub-type (Notes PQ1, PR1); `None` outside that class.
    pub const fn normal_family(self) -> Option<NormalFamily> {
        use ChannelKind::*;
        use NormalFamily::*;
        use TangentGroup::*;
        match self.subtype {
            Subtype::Custom(c) => match c.definition() {
                Some(d) => d.normal_family,
                None => None,
            },
            Subtype::PbrNormal => Some(Tangent(Xyz)),
            Subtype::Normal | Subtype::LandscapeNormal => Some(Tangent(XyzA(Specular))),
            Subtype::DetailNormal => Some(Tangent(XyzA(Data))),
            Subtype::CoatNormal => Some(Tangent(XyzA(Roughness))),
            Subtype::SkinWet => Some(Tangent(XyzA(WetMask))),
            Subtype::SkinDetail => Some(Tangent(XyzA(DetailStrength))),
            Subtype::Msn => Some(ModelSpace),
            Subtype::HairNormalFlow => Some(Dual(HAIR_DUAL_VECTOR)),
            Subtype::Diffuse
            | Subtype::LandscapeDiffuse
            | Subtype::PbrAlbedo
            | Subtype::PbrEmissive
            | Subtype::Glow
            | Subtype::PbrSubsurface
            | Subtype::PbrFuzz
            | Subtype::SubsurfaceTint
            | Subtype::BacklightTint
            | Subtype::UiSky
            | Subtype::SkinAlbedo
            | Subtype::Cubemap
            | Subtype::Envmask
            | Subtype::Height
            | Subtype::MsnSpecular
            | Subtype::SkinSk
            | Subtype::ProjectedNoise
            | Subtype::Gray
            | Subtype::ComplexMaterial
            | Subtype::Rmaos
            | Subtype::SkinRfaos
            | Subtype::Flow
            | Subtype::GenericTwoChannel
            | Subtype::GenericData
            | Subtype::ComplexGrass
            | Subtype::HdrSky => None,
        }
    }

    /// The two vectors of a dual-vector normal; `None` for every other sub-type.
    pub fn dual_vector(self) -> Option<DualVector> {
        match self.normal_family() {
            Some(NormalFamily::Dual(dv)) => Some(dv),
            _ => None,
        }
    }

    /// The sub-type's declared mapping of channels to kinds, R, G, B, A (Notes PR4, PR6), not what a file stores: a BC5
    /// normal declares X, Y and Z and stores X and Y ([`Profile::stored_layout`]). `None` for colour, model-space and
    /// dual-vector normals, and unused or mirrored channels. A tangent normal names X, Y, Z in R, G, B. A colour alpha
    /// stays policy-driven (`alpha_from_mesh`, coverage), not a kind; `complex_grass` stores two halves, so it has none.
    pub const fn channel_layout(self) -> [Option<ChannelKind>; 4] {
        use ChannelKind::*;
        const fn r(k: ChannelKind) -> [Option<ChannelKind>; 4] {
            [Some(k), None, None, None]
        }
        const fn a(k: ChannelKind) -> [Option<ChannelKind>; 4] {
            [None, None, None, Some(k)]
        }
        const fn xyz(k: ChannelKind) -> [Option<ChannelKind>; 4] {
            [Some(TangentX), Some(TangentY), Some(TangentZ), Some(k)]
        }
        match self.subtype {
            Subtype::Custom(c) => match c.definition() {
                Some(d) => d.channels,
                None => [None; 4],
            },
            Subtype::Rmaos => [Some(Roughness), Some(Metallic), Some(Ao), Some(Specular)],
            Subtype::SkinRfaos => [Some(Roughness), Some(FuzzMask), Some(Ao), Some(Specular)],
            Subtype::ComplexMaterial => [
                Some(EnvMask),
                Some(Glossiness),
                Some(Metallic),
                Some(Height),
            ],
            // `pbr_normal` declares no alpha; a data alpha it keeps is the shared vanilla specular (JS8).
            Subtype::Normal | Subtype::LandscapeNormal | Subtype::PbrNormal => xyz(Specular),
            Subtype::DetailNormal => xyz(Data),
            Subtype::LandscapeDiffuse => a(Data),
            Subtype::CoatNormal => xyz(Roughness),
            Subtype::SkinWet => xyz(WetMask),
            Subtype::SkinDetail => xyz(DetailStrength),
            Subtype::PbrFuzz => a(FuzzWeight),
            // A `_coat` output is a `pbr_subsurface` with coat strength in A (Note PR4).
            Subtype::PbrSubsurface => a(SubsurfaceWeight),
            Subtype::Envmask => r(EnvMask),
            Subtype::MsnSpecular => r(Specular),
            Subtype::Height => r(Height),
            Subtype::SkinSk => r(SubsurfaceMask),
            Subtype::ProjectedNoise => r(Noise),
            Subtype::Gray => r(Gray),
            Subtype::GenericTwoChannel => [Some(Data), Some(Data), None, None],
            Subtype::GenericData => [Some(Data); 4],
            Subtype::Diffuse
            | Subtype::PbrAlbedo
            | Subtype::PbrEmissive
            | Subtype::Glow
            | Subtype::SubsurfaceTint
            | Subtype::BacklightTint
            | Subtype::UiSky
            | Subtype::SkinAlbedo
            | Subtype::Cubemap
            | Subtype::HdrSky
            | Subtype::Msn
            | Subtype::Flow
            | Subtype::HairNormalFlow
            | Subtype::ComplexGrass => [None; 4],
        }
    }

    /// The mip rule each channel of this output takes: its kind's [`ChannelKind::mip_rule`]. `complex_material` G takes
    /// it in every level but the smallest written one, in the stored domain (`mips::complex_gloss_channel`, Note PS3).
    pub const fn mip_rules(self) -> [MipRule; 4] {
        let layout = self.channel_layout();
        let mut rules = [MipRule::Plain; 4];
        let mut c = 0;
        while c < 4 {
            if let Some(k) = layout[c] {
                rules[c] = k.mip_rule();
            }
            c += 1;
        }
        rules
    }

    /// Lanes accumulated in squared space in both resize and mips. Skyrim coat
    /// alpha and complex gloss have mip-only rules (PR7, PS3).
    pub fn scalar_rules(self) -> Option<[MipRule; 4]> {
        if self.subtype.is_custom() || self.packs_roughness() {
            let rules = self.mip_rules();
            if rules != [MipRule::Plain; 4] {
                return Some(rules);
            }
        }
        None
    }

    /// R holds packed roughness (`rmaos`, `skin_rfaos`): the `_n`'s bake companion, constant-255 alpha removal and
    /// R10 read this (Note PR4).
    pub const fn packs_roughness(self) -> bool {
        !self.subtype.is_custom()
            && matches!(self.channel_layout()[0], Some(ChannelKind::Roughness))
    }

    /// A normal's variance bake can write into one of its channels ([`ChannelKind::bake`]): `rmaos`, `skin_rfaos`,
    /// `coat_normal` and `complex_material`, the types `mips.bake_clamp` acts on (Note PS4).
    pub const fn receives_variance(self) -> bool {
        let layout = self.channel_layout();
        let mut c = 0;
        while c < 4 {
            if let Some(k) = layout[c] {
                if k.bake().is_some() {
                    return true;
                }
            }
            c += 1;
        }
        false
    }

    /// The first channel that holds `kind`.
    pub const fn channel_of(self, kind: ChannelKind) -> Option<usize> {
        let layout = self.channel_layout();
        let mut c = 0;
        while c < 4 {
            if let Some(k) = layout[c] {
                if k as u8 == kind as u8 {
                    return Some(c);
                }
            }
            c += 1;
        }
        None
    }

    pub fn normal_ag(self) -> bool {
        matches!(
            self.normal_family(),
            Some(NormalFamily::Tangent(TangentGroup::Ag))
        )
    }

    /// RGB spans independent data, so RGB normal checks cannot read it.
    pub(crate) fn packed_vectors(self) -> bool {
        self.normal_ag() || self.dual_vector().is_some()
    }

    /// The two stored components of a unique normal with implicit Z.
    pub(crate) fn normal_pair(self) -> Option<[usize; 2]> {
        use Renorm::{Flat, RebuiltZ};
        if self.normal_ag() {
            return Some([3, 1]);
        }
        let pair = self.dual_vector()?;
        match (pair.first, pair.second) {
            (RebuiltZ, Flat) => Some([0, 1]),
            (Flat, RebuiltZ) => Some([2, 3]),
            _ => None,
        }
    }

    /// The inspector can read RGB as one normal, including the usual RG export with rebuilt blue.
    pub fn rgb_normal(self) -> bool {
        matches!(
            self.normal_family(),
            Some(
                NormalFamily::Tangent(TangentGroup::Xyz | TangentGroup::XyzA(_))
                    | NormalFamily::ModelSpace
            )
        )
    }

    pub(crate) fn normal_count(self) -> usize {
        match self.normal_family() {
            Some(NormalFamily::Dual(pair)) => {
                usize::from(pair.first == Renorm::RebuiltZ)
                    + usize::from(pair.second == Renorm::RebuiltZ)
            }
            Some(_) => 1,
            None => 0,
        }
    }

    pub fn takes_green(self) -> bool {
        self.normal_count() != 0 && self.normal_family() != Some(NormalFamily::ModelSpace)
    }

    pub fn self_bakes(self) -> bool {
        self.normal_count() == 1 && self.receives_variance()
    }

    pub(crate) fn variance_default(self) -> bool {
        self.subtype.definition().map_or_else(
            || self.receives_variance() && !self.subtype.is_complex_material(),
            |d| d.variance_bake,
        )
    }

    /// Detail and wet normals renormalise every level even under Keep (Note PR3).
    pub(crate) fn retains_lengths(self) -> bool {
        self.subtype.is_base_normal() || (!self.subtype.is_custom() && self.self_bakes())
    }

    pub(crate) fn uses_roughness_default(self) -> bool {
        self.packs_roughness() || self.channel_of(ChannelKind::Glossiness).is_some()
    }

    pub(crate) fn clips_sdr(self) -> bool {
        !self.subtype.is_cubemap()
            && self.channel_of(ChannelKind::Height).is_none()
            && !self.receives_variance()
    }

    /// Flow Y is part of a vector even for opaque input (Note PP).
    pub fn requires_data_alpha(self) -> bool {
        if self.subtype.is_custom() {
            return self.channel_layout()[3].is_some();
        }
        self.dual_vector().is_some()
    }

    pub(crate) fn requires_straight_exr(self) -> bool {
        self.subtype.is_custom() || self.requires_data_alpha()
    }

    pub(crate) fn can_drop_white_alpha(self) -> bool {
        !self.subtype.is_custom()
            && !self.subtype.is_complex_material()
            && !self.requires_data_alpha()
    }

    pub(crate) fn can_substitute_bc1(self) -> bool {
        !self.subtype.is_custom()
            && !self.subtype.is_complex_grass()
            && self.subtype != Subtype::Gray
    }

    /// BC1 channel weights and BC7 signed partitions both cover the packed RGB maps (NR4, PC4).
    pub(crate) fn packed_rgb(self) -> bool {
        !self.subtype.is_custom()
            && self.category() == Category::MixedPacked
            && self.channel_layout()[2].is_some()
    }

    /// Generic data takes Std unless the signed estimate applies (PC4).
    pub(crate) fn bc7_pdm(self) -> bool {
        self.packed_rgb() && self.subtype != Subtype::GenericData
    }

    pub(crate) fn signed_rg(self) -> bool {
        self.subtype.is_hair_flow()
    }

    pub(crate) fn checks_detail(self) -> bool {
        !self.packed_vectors() && !self.subtype.is_complex_grass() && !self.subtype.is_cubemap()
    }

    pub(crate) fn checked_height(self) -> Option<usize> {
        // Both _m types share the analysis hint even though envmask declares no height (PR4).
        if self.subtype.is_custom() {
            None
        } else if self.subtype.is_envmask() {
            Subtype::ComplexMaterial
                .info()
                .channel_of(ChannelKind::Height)
        } else {
            self.channel_of(ChannelKind::Height)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ColorSpec {
    pub content: ColorContent,
    pub tag: ColorTag,
}

/// The allowed `alpha.threshold` values (owner O2): a NIF threshold is clamped into it, a preset value outside it is
/// CFG-INVALID.
pub const ALPHA_THRESHOLD: std::ops::RangeInclusive<u8> = 1..=254;

/// ALPHA-BC1-ONE-BIT fires when more than this share of source texels has alpha 1..=254 (Note FM).
pub const BC1_SOFT_ALPHA_SHARE: f64 = 0.01;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AlphaSpec {
    pub policy: AlphaPolicy,
    /// 8-bit alpha-test threshold, per texture; allowed 1..=254 (checked in policy).
    pub threshold: u8,
    pub compare: AlphaCompare,
    pub exact_opaque: bool,
    /// `complex_material` only (DECISIONS AH2): `false` writes alpha 0 at every mip (complex material on, parallax
    /// off); `true` keeps the source alpha as height. Resolve sets it from the source alpha; `None` elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallax: Option<bool>,
    /// An OpenEXR source with alpha is straight alpha, read as stored: no un-premultiply on load (trace-debug #30,
    /// Note BQ15). Off: RGB / A, as OpenEXR stores premultiplied colour. Read only for an `.exr` source with alpha.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exr_straight: bool,
    /// Keep the source colour under alpha 0 on cutout, blend and cutout_blend textures.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_hidden_color: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChannelSpec {
    /// Four characters from r, g, b, a, 0, 1 (e.g. "bgra", "rrr1"); None = identity.
    #[serde(default)]
    pub swizzle: Option<String>,
    pub flip_green: bool,
    pub reconstruct_z: bool,
    pub grayscale_source: GraySource,
    /// Green (Y) convention of a normal source (spec §3.2, §4.4, DECISIONS Note H); None = unstated.
    /// `opengl` makes Resolve set `flip_green`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_convention: Option<GreenConvention>,
    /// The baker a model-space normal came from (Note IA1); read only by `msn`.
    #[serde(default, skip_serializing_if = "MsnSource::is_skyrim")]
    pub msn_source: MsnSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MipSpec {
    pub levels: MipLevels,
    pub filter: MipFilter,
    /// Edge handling: read by tent, Mitchell and Kaiser, by the tent that ranks the coverage fit (`coverage_rank = tent`), and by every enlargement in ordinary resizing and in helper fills, whatever the filter. Sources that a pack or a derived map brings to a common size clamp, and a cubemap has its own face resampling and mip levels.
    #[serde(default, skip_serializing_if = "MipEdge::is_wrap")]
    pub edge: MipEdge,
    /// Ignored since 3.5 (Note NQ9): Kaiser levels and resizes are always clamped to each texel's source footprint,
    /// Mitchell's never. Kept so older projects load.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub anti_ringing: bool,
    /// Kaiser filter half-width in destination texels, 3 to 8. 3 matches NVTT. In 1-D tests wider kept more fine
    /// detail and passed less false pattern, with halos that reach further. Other
    /// filters ignore it.
    #[serde(
        default = "default_kaiser_width",
        skip_serializing_if = "is_default_kaiser_width"
    )]
    #[schemars(range(min = 3, max = 8))]
    pub kaiser_width: u8,
    /// Ignored since 3.7 (Note PU) and kept so older files load: `variance_bake`, on the texture the bake writes into,
    /// is the switch.
    pub normal: NormalMips,
    /// Normal length after resizing. `renormalize` (default) stores unit vectors.
    /// Advanced Skin detail normals and tangent-space normal outputs in formats that drop Z always start from unit length.
    /// For other normal maps, `keep` preserves mip 0 as authored.
    /// On XYZ tangent-space base normals and coat normals, lower mips carry the mean authored length,
    /// up to what XYZ can hold. Other normal maps renormalize lower mips.
    #[serde(default = "default_normal_base")]
    pub normal_base: NormalBase,
    /// Clamp `t` of the variance bake (spec §6.2, DECISIONS Note E): the added variance is at most `t²`. 0.25;
    /// allowed (0, 1]. Read from the profile the bake writes into: a roughness member, or a `_cnr`.
    #[serde(default = "default_bake_clamp")]
    pub bake_clamp: f64,
    /// The variance bake: in the smaller mips, bumps of the normal map that are averaged away raise this texture's
    /// roughness (or lower its gloss). It reads the set's normal map, or a `coat_normal`'s own directions. Set on the
    /// texture that is baked into. Unset: on for `rmaos`, `skin_rfaos` and `coat_normal`, off for `complex_material`.
    /// No effect on any other type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variance_bake: Option<bool>,
    /// Coverage preservation (spec §5.5). It only ever applies to the alpha-tested policies `cutout` and
    /// `cutout_blend`: `auto` and `on` both enable it there, `off` disables it, and on any other policy (`blend`,
    /// `data`, `remove`) every mode is a no-op, because blended alpha must keep box-averaged opacity.
    pub coverage: CoverageMode,
    /// Which alpha decides the partly transparent texels a coverage-preserving level lets through: `box` (the stored
    /// box alpha) or `tent` (a tent filter of mip 0's alpha, for ranking only). The stored alpha is the box alpha
    /// remapped either way.
    #[serde(default, skip_serializing_if = "CoverageRank::is_box")]
    pub coverage_rank: CoverageRank,
    /// A mip filter per alpha policy, read after the policy is decided: the entry for the texture's `alpha.policy`
    /// replaces `mips.filter`, unless a later layer sets `mips.filter`. For presets and config tables.
    #[serde(default, skip_serializing_if = "AlphaFilters::is_empty")]
    pub alpha_filter: AlphaFilters,
    /// Match the share passing the alpha test at texel centres (texels) or on a 4x4 bilinear grid per texel (sampled).
    #[serde(default, skip_serializing_if = "CoverageTarget::is_texels")]
    pub coverage_target: CoverageTarget,
}

/// `mips.alpha_filter` (Note NQ5): one optional filter for each alpha policy that keeps alpha.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AlphaFilters {
    /// The filter for `alpha.policy = cutout`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutout: Option<MipFilter>,
    /// The filter for `alpha.policy = blend`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<MipFilter>,
    /// The filter for `alpha.policy = cutout_blend`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutout_blend: Option<MipFilter>,
}

impl AlphaFilters {
    /// The entry for `policy`; `remove` and `data` have none.
    pub fn get(&self, policy: AlphaPolicy) -> Option<MipFilter> {
        match policy {
            AlphaPolicy::Cutout => self.cutout,
            AlphaPolicy::Blend => self.blend,
            AlphaPolicy::CutoutBlend => self.cutout_blend,
            AlphaPolicy::Remove | AlphaPolicy::Data => None,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

fn default_normal_base() -> NormalBase {
    NormalBase::Renormalize
}

fn default_bake_clamp() -> f64 {
    0.25
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EncoderSpec {
    pub effort: Effort,
    // Perceptual colour error: bc7e's own weights for BC7, Rec.709 luma weights in rgbcx for BC1 and BC3 colour (FM42).
    pub perceptual: bool,
    /// BC7 linear error weights (bc7e only; ignored when `perceptual` is on). Not serialised when unset, so existing
    /// profile hashes hold (DECISIONS Note CP). On an admitted normal-map route (Note NL1) the RGB weights are
    /// per-block direction weights even under `linear` or `alphaN`; `alphaN` still sets the alpha weight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bc7_weights: Option<Bc7Weights>,
    /// BC7 only: the flat tolerance bc7e spreads a channel past (Note LR): `data` keeps near-constant channels of data
    /// maps flat. It applies under `perceptual` too (a defect threshold, not a weighting). Not serialised at `default`,
    /// so profiles that do not set it keep their hash.
    #[serde(default, skip_serializing_if = "Bc7FlatTolerance::is_default")]
    pub bc7_flat_tolerance: Bc7FlatTolerance,
    /// BC7 only: the channel guard's R, G and B (Note LR): bc7e keeps a guarded channel that is 0 or 255 across a
    /// subset exact, best effort, the higher channel first (A > G > B > R). It applies under `perceptual` too (a
    /// constraint, not a weighting); other formats ignore it. A is `alpha.exact_opaque`. Not serialised when no channel
    /// is guarded.
    #[serde(default, skip_serializing_if = "ChannelGuard::is_empty")]
    pub channel_guard: ChannelGuard,
    /// BC1 with 1-bit alpha (DECISIONS Note FM): texels below the alpha-test cutoff become transparent black. Off by
    /// default and never set automatically; not serialised when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bc1_alpha: bool,
    pub bc45_search_radius: SearchRadius,
    /// BC1 search depth: `default` is rgbcx level 18, `fast` the fast level. It reaches BC1, BC3's colour half and the
    /// fully opaque blocks of one-bit-alpha BC1; every other format ignores it. Not serialised at `default`, so existing
    /// profile hashes hold (Note HY17).
    #[serde(default, skip_serializing_if = "Bc1Search::is_default")]
    pub bc1_search: Bc1Search,
    /// Archive size (Note LP): the RDO pass after the encode, priced as Pack stores the file, at the class's measured
    /// lambda. Not serialised at `off`, so existing profile hashes hold.
    #[serde(default, skip_serializing_if = "RdoLevel::is_off")]
    pub rdo: RdoLevel,
    /// Plain BC1 and BC3's colour half (Notes NF2, NF3, NF5): `channel` weights each block's colour error by its own
    /// channel ranges, for packed maps of three or more channels (Note NR4: `rmaos`, `skin_rfaos`, `complex_material`
    /// and `generic_data`; other types ignore it with ENC-BC1-WEIGHTS-IGNORED). BC1 with 1-bit alpha and other formats ignore it, and `perceptual` wins over it.
    /// Not serialised when unset, so existing profile hashes hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bc1_weights: Option<Bc1Weights>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidationSpec {
    /// M6 Track D (DECISIONS Notes T5, Y6): `smallest` runs the per-mip PSNR check on the smallest mip only and the
    /// coverage check on every level (`fast-preview`). Not serialised at its default.
    #[serde(default, skip_serializing_if = "ValidationMips::is_all")]
    pub mips: ValidationMips,
}

// Cubemap styles (DECISIONS DS4): each fills `face_size`, `format`, `blur` (and `vanilla_metal` `saturation`) where
// no explicit layer set them.
cfg_enum!(CubeStyle, "snake_case" { VanillaMetal, Room, Eye, Hd });
// How a cubemap source is laid out; unset = from the aspect ratio. 3.0 removed equirect, mirror_ball, angular, photo.
cfg_enum!(CubeLayout, "snake_case" { Faces, Hcross, Vcross, Hstrip, Vstrip });
cfg_enum!(#[derive(Default)] FaceFlip, "lowercase" { #[default] None, H, V });
fn is_zero(v: &f64) -> bool {
    *v == 0.0
}
fn one() -> f64 {
    1.0
}
fn is_one(v: &f64) -> bool {
    *v == 1.0
}
fn is_zeros(v: &[u16; 6]) -> bool {
    *v == [0; 6]
}
fn no_flips(v: &[FaceFlip; 6]) -> bool {
    *v == [FaceFlip::None; 6]
}

/// The `cubemap` profile section (cubemap design 2026-10-26, "Settings"). Read only by `Subtype::Cubemap`; every key
/// is skipped at its default, so 2D profile hashes hold (DECISIONS DS4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CubemapSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<CubeStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<CubeLayout>,
    /// Face edge in pixels: a power of two in 4..=4096; unset = from the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_size: Option<u32>,
    /// Turn about world up in degrees, -360..=360; positive is clockwise seen from above (Skyrim's heading).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw: f64,
    /// Swap world east and west.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mirror: bool,
    /// Per-face rotation in degrees (0, 90, 180, 270), in +X, -X, +Y, -Y, +Z, -Z order.
    #[serde(default, skip_serializing_if = "is_zeros")]
    pub face_rotate: [u16; 6],
    #[serde(default, skip_serializing_if = "no_flips")]
    pub face_flip: [FaceFlip; 6],
    /// A vertical cross stores -Z upside down; rotate it back.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub vcross_negz_rotate: bool,
    /// Blur amount, 0..=1: the roughness of a GGX lobe, `sqrt(0.12 x amount)`; unset = none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur: Option<f64>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub exposure: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub brightness: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub contrast: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub midtones: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub saturation: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<[u8; 3]>,
    /// Highlights above this (linear) are clamped; at least 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight_clamp: Option<f64>,
}

impl Default for CubemapSpec {
    fn default() -> Self {
        CubemapSpec {
            style: None,
            layout: None,
            face_size: None,
            yaw: 0.0,
            mirror: false,
            face_rotate: [0; 6],
            face_flip: [FaceFlip::None; 6],
            vcross_negz_rotate: true,
            blur: None,
            exposure: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            midtones: 1.0,
            saturation: 1.0,
            tint: None,
            highlight_clamp: None,
        }
    }
}

impl CubemapSpec {
    pub fn is_default(&self) -> bool {
        *self == CubemapSpec::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub target: Target,
    pub category: Category,
    pub subtype: Subtype,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_sha256: Option<String>,
    pub color: ColorSpec,
    pub alpha: AlphaSpec,
    pub channels: ChannelSpec,
    pub mips: MipSpec,
    pub format: Format,
    /// The authored format when the planner stores its colour blocks in another format (Note NH).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_requested: Option<Format>,
    pub header: HeaderForm,
    /// Preprocess step 6 (spec §5.4): `half`, `quarter` and `eighth` halve both sides up to 1, 2 or 3 times, each time
    /// only while the longer side stays at or above `resize_floor`. The power-of-two step before it is automatic.
    #[serde(default, skip_serializing_if = "ResizeMode::is_none")]
    pub resize: ResizeMode,
    /// The longer side `resize` never halves below, in pixels (Note FM29).
    #[serde(
        default = "default_resize_floor",
        skip_serializing_if = "is_default_resize_floor"
    )]
    #[schemars(range(min = 1, max = 16384))]
    pub resize_floor: u32,
    /// What `resize` is measured from (Note FM44): `self`, the map's own size, or `slot1` … `slot8`, the source size
    /// of the set's map in that texture-set slot. The map is halved while its longer side is above that size halved
    /// by `resize`; it is never enlarged. Read only when `resize` is not `none`.
    #[serde(default, skip_serializing_if = "ResizeRelativeTo::is_own")]
    pub resize_relative_to: ResizeRelativeTo,
    /// Written by the planner, not a setting (left out of the config and preset schemas): a config value is refused
    /// or replaced. The source size of the map `resize_relative_to` names, or `[0, 0]` when the set has no single map
    /// in that slot (the map is then resized from its own size).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resize_reference: Option<(u32, u32)>,
    /// Written by the planner, not a setting (left out of the config and preset schemas; a config value is refused):
    /// what the scanned meshes say about this output's clamp mode, read by `mips.edge = auto` (Note NR9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_evidence: Option<crate::edge_evidence::EdgeEvidence>,
    /// The planner sets this when a source now honours orientation or associated alpha (SD2), or reads both
    /// bytes of L16 DDS samples (VW4). The changed profile hash prevents keeping or copying an old output.
    /// Configs and presets cannot set it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub source_reread: bool,
    pub encoder: EncoderSpec,
    #[serde(default)]
    pub validation: ValidationSpec,
    pub packing: PackingSpec,
    /// Cubemap settings; read only by `Subtype::Cubemap`, reset for every other sub-type.
    #[serde(default, skip_serializing_if = "CubemapSpec::is_default")]
    pub cubemap: CubemapSpec,
}

impl Profile {
    /// The planned BC1 output uses BC3's four-colour blocks (Note NH).
    pub fn stores_bc3_colour_as_bc1(&self) -> bool {
        self.format == Format::Bc1
            && self.format_requested == Some(Format::Bc3)
            && self.alpha.policy == AlphaPolicy::Remove
    }

    /// BC1 blocks must be four-colour: BC3's colour half, and a direct landscape BC1 (Note NR5), whose three-colour
    /// index 3 decodes as alpha 0 into the alpha the landscape shader reads.
    pub fn bc1_four_colour_only(&self) -> bool {
        self.stores_bc3_colour_as_bc1()
            || (self.subtype.is_landscape_diffuse()
                && self.format == Format::Bc1
                && !self.encoder.bc1_alpha)
    }

    /// Whether `encoder.bc1_weights = channel` shapes this BC1/BC3 encode (Notes NF2, NF5, NR4): packed maps of three
    /// or more channels only (an explicit list, because `MixedPacked` also holds the two-channel `Flow` and
    /// `GenericTwoChannel`), not perceptual, and on BC1 only without 1-bit alpha.
    pub fn bc1_channel_applies(&self) -> bool {
        self.encoder.bc1_weights == Some(Bc1Weights::Channel)
            && !self.encoder.perceptual
            && (self.format == Format::Bc3
                || (self.format == Format::Bc1 && !self.encoder.bc1_alpha))
            && self.bc1_channel_subtype()
    }

    /// Note NR4: a packed map of three or more channels.
    pub fn bc1_channel_subtype(&self) -> bool {
        self.subtype.info().packed_rgb()
    }

    /// The normal-variance bake is on for this texture (`mips.variance_bake`, Note PU): unset, every type that can
    /// receive it but `complex_material`. The one reader of the field, because its default depends on the type.
    pub fn bakes_variance(&self) -> bool {
        let info = self.subtype.info();
        match self.mips.variance_bake {
            Some(on) => on && info.receives_variance(),
            None => info.variance_default(),
        }
    }

    /// Coverage preservation: on for `cutout` and `cutout_blend` unless `mips.coverage = off` (DECISIONS Note E).
    /// Never on for other policies, even with `mips.coverage = on` (spec §5.5: blended alpha keeps box-averaged
    /// opacity), except `blend` on a BC1 with `encoder.bc1_alpha`: its 1-bit alpha is a cutout (Note FM).
    pub fn coverage_enabled(&self) -> bool {
        self.mips.coverage != CoverageMode::Off && self.alpha_tested()
    }
    /// The alpha is a cutout: `cutout` and `cutout_blend`, and `blend` on a BC1 with 1-bit alpha (Note FM).
    pub fn alpha_tested(&self) -> bool {
        match self.alpha.policy {
            AlphaPolicy::Cutout | AlphaPolicy::CutoutBlend => true,
            AlphaPolicy::Blend => self.bc1_one_bit_alpha(),
            AlphaPolicy::Data | AlphaPolicy::Remove => false,
        }
    }
    /// What a tangent normal's output stores (Note PR2): `Xy` on BC5/RG8; `XyzA` when the alpha policy is `data` and
    /// the format keeps alpha (BC1 does not); else `Xyz`. `None` off the tangent family and on one-channel formats
    /// (BC4, R8, L16). Not the unit-base test: that stays `!stores_xyz`.
    pub fn stored_layout(&self) -> Option<StoredLayout> {
        if !matches!(self.subtype.normal_family(), Some(NormalFamily::Tangent(_)))
            || matches!(self.format, Format::Bc4 | Format::R8 | Format::L16)
        {
            None
        } else if self.subtype.info().normal_ag() {
            Some(StoredLayout::Ag)
        } else if stores_two_channels(self.format) {
            Some(StoredLayout::Xy)
        } else if self.alpha.policy == AlphaPolicy::Data && crate::policy::stores_alpha(self) {
            Some(StoredLayout::XyzA)
        } else {
            Some(StoredLayout::Xyz)
        }
    }
    /// BC1 output with `encoder.bc1_alpha` on: the alpha is cut to 0 or 255 before encoding (Note FM).
    pub fn bc1_one_bit_alpha(&self) -> bool {
        self.format == Format::Bc1 && self.encoder.bc1_alpha
    }
    pub(crate) fn dilates_under_zero_alpha(&self) -> bool {
        self.alpha_weighted_mips() && (self.subtype.is_cubemap() || !self.alpha.keep_hidden_color)
    }
    pub fn alpha_weighted_mips(&self) -> bool {
        matches!(
            self.alpha.policy,
            AlphaPolicy::Cutout | AlphaPolicy::Blend | AlphaPolicy::CutoutBlend
        )
    }
    pub fn srgb_tag(&self) -> bool {
        self.color.tag == ColorTag::Srgb
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Note LH4: each variant's `id()` is the name serde writes for it. The schema lists every serde name; each is read
    /// back and its `id()` compared, so a variant the match spells differently fails.
    #[test]
    fn ids_are_the_serde_names_of_every_variant() {
        fn check<T: serde::de::DeserializeOwned + schemars::JsonSchema>(
            id: impl Fn(T) -> &'static str,
        ) {
            let schema = serde_json::to_value(schemars::schema_for!(T)).unwrap();
            let names = schema["enum"]
                .as_array()
                .expect("a unit enum's schema lists its names");
            assert!(!names.is_empty());
            for n in names {
                let v: T = serde_json::from_value(n.clone()).unwrap();
                assert_eq!(id(v), n.as_str().unwrap());
            }
        }
        check::<RawMap>(RawMap::id);
        let schema = schemars::schema_for!(Subtype);
        assert_eq!(
            schema.get("pattern").unwrap(),
            crate::shader::SetShader::ID_PATTERN
        );
        for st in Subtype::ALL {
            assert!(crate::shader::SetShader::valid_id(st.id()));
            let json = serde_json::to_value(st).unwrap();
            assert_eq!(json, st.id());
            assert_eq!(serde_json::from_value::<Subtype>(json).unwrap(), st);
        }
        check::<Format>(Format::id);
    }

    /// Note CP: `Bc7Weights::ALL` lists every variant once, in schema order (a new variant fails here until added).
    #[test]
    fn all_lists_every_variant() {
        let schema = serde_json::to_value(schemars::schema_for!(Bc7Weights)).unwrap();
        let names: Vec<_> = Bc7Weights::ALL
            .iter()
            .map(|w| serde_json::to_value(w).unwrap())
            .collect();
        assert_eq!(schema["enum"], serde_json::Value::Array(names));
        // Note NF2: the BC1 weights the same way.
        let schema = serde_json::to_value(schemars::schema_for!(Bc1Weights)).unwrap();
        assert_eq!(schema["enum"], serde_json::json!(["linear", "channel"]));
        let names: Vec<_> = Bc1Weights::ALL
            .iter()
            .map(|w| serde_json::to_value(w).unwrap())
            .collect();
        assert_eq!(schema["enum"], serde_json::Value::Array(names));
    }

    /// Note NF2: an encoder table without `bc1_weights` reads as unset and writes no key; a set value round-trips.
    #[test]
    fn bc1_weights_is_unset_by_default_and_written_only_when_set() {
        let toml_spec = "effort = \"fast\"\nperceptual = false\nbc45_search_radius = \"default\"\n";
        let spec: EncoderSpec = toml::from_str(toml_spec).unwrap();
        assert_eq!(spec.bc1_weights, None);
        let v = serde_json::to_value(&spec).unwrap();
        assert!(v.get("bc1_weights").is_none(), "{v}");
        for (name, want) in [
            ("linear", Bc1Weights::Linear),
            ("channel", Bc1Weights::Channel),
        ] {
            let spec: EncoderSpec =
                toml::from_str(&format!("{toml_spec}bc1_weights = \"{name}\"\n")).unwrap();
            assert_eq!(spec.bc1_weights, Some(want), "{name}");
            assert_eq!(serde_json::to_value(&spec).unwrap()["bc1_weights"], name);
        }
    }

    /// Note LR: the per-type BC7 settings' serde names, the guard's mask bits (R 0, G 1, B 2), and neither field
    /// serialised at its default.
    #[test]
    fn bc7_settings_serde_names_and_guard_mask() {
        let schema = serde_json::to_value(schemars::schema_for!(Bc7FlatTolerance)).unwrap();
        assert_eq!(schema["enum"], serde_json::json!(["default", "data"]));
        assert_eq!(
            serde_json::to_value(Bc7FlatTolerance::Data).unwrap(),
            "data"
        );
        assert!(Bc7FlatTolerance::default().is_default());
        let g = |r, g, b| ChannelGuard { r, g, b };
        for (guard, mask) in [
            (g(false, false, false), 0),
            (g(true, false, false), 1),
            (g(false, true, false), 2),
            (g(false, false, true), 4),
            (g(true, true, true), 7),
        ] {
            assert_eq!(guard.mask(), mask, "{guard:?}");
            assert_eq!(guard.is_empty(), mask == 0, "{guard:?}");
        }
        assert_eq!(
            serde_json::to_value(g(false, true, false)).unwrap(),
            serde_json::json!({ "g": true })
        );
        let back: ChannelGuard = serde_json::from_value(serde_json::json!({ "b": true })).unwrap();
        assert_eq!(back, g(false, false, true));
        assert!(serde_json::from_value::<ChannelGuard>(serde_json::json!({ "a": true })).is_err());
        let spec: EncoderSpec = serde_json::from_value(serde_json::json!({
            "effort": "veryslow", "perceptual": false, "bc45_search_radius": "default"
        }))
        .unwrap();
        let v = serde_json::to_value(&spec).unwrap();
        assert!(
            v.get("bc7_flat_tolerance").is_none() && v.get("channel_guard").is_none(),
            "{v}"
        );
    }

    /// `from_id` reads back every `id`, and a removed id (`rfaos`, now `skin_rfaos`) is none.
    #[test]
    fn subtype_from_id_round_trips_id() {
        for st in Subtype::ALL {
            assert_eq!(Subtype::from_id(st.id()), Some(st), "{st:?}");
        }
        assert_eq!(Subtype::from_id("rfaos"), None);
    }

    #[test]
    fn serde_names_match_the_spec() {
        assert_eq!(
            serde_json::to_string(&Format::Bc6hUf16).unwrap(),
            "\"bc6h_uf16\""
        );
        assert_eq!(
            serde_json::to_string(&ColorTag::NotApplicable).unwrap(),
            "\"n/a\""
        );
        assert_eq!(
            serde_json::to_string(&AlphaPolicy::CutoutBlend).unwrap(),
            "\"cutout_blend\""
        );
        assert_eq!(
            serde_json::to_string(&Subtype::MsnSpecular).unwrap(),
            "\"msn_specular\""
        );
        assert_eq!(
            serde_json::from_str::<MipLevels>("\"full\"").unwrap(),
            MipLevels::Keyword(MipKeyword::Full)
        );
        assert_eq!(
            serde_json::from_str::<MipLevels>("3").unwrap(),
            MipLevels::Count(3)
        );
    }

    #[test]
    fn subtypes_map_to_the_categories_of_section_4_1() {
        assert_eq!(Subtype::ComplexGrass.id(), "complex_grass");
        assert_eq!(Subtype::ComplexGrass.category(), Category::MixedPacked);
        assert_eq!(Subtype::HairNormalFlow.category(), Category::Normal);
        assert_eq!(Subtype::PbrEmissive.category(), Category::Color);
        assert_eq!(Subtype::Msn.category(), Category::Normal);
        assert_eq!(Subtype::Envmask.category(), Category::Grayscale);
        assert_eq!(Subtype::Flow.category(), Category::MixedPacked);
        assert_eq!(Subtype::HdrSky.category(), Category::Hdr);
        assert!(Subtype::PbrFuzz.is_pbr_color());
        assert!(!Subtype::Glow.is_pbr_color());
        assert_eq!(Subtype::ComplexMaterial.id(), "complex_material");
    }

    /// Notes PQ1, PR1: the family is defined exactly on the Normal class, with the owner's placements; hair is the one
    /// dual member and msn the one model-space member.
    #[test]
    fn normal_families() {
        use ChannelKind::*;
        use NormalFamily::*;
        use TangentGroup::*;
        assert_eq!(
            Subtype::HairNormalFlow.normal_family(),
            Some(Dual(DualVector {
                first: Renorm::RebuiltZ,
                second: Renorm::Flat
            }))
        );
        for (st, want) in [
            (Subtype::PbrNormal, Tangent(Xyz)),
            (Subtype::Normal, Tangent(XyzA(Specular))),
            (Subtype::LandscapeNormal, Tangent(XyzA(Specular))),
            (Subtype::DetailNormal, Tangent(XyzA(Data))),
            (Subtype::CoatNormal, Tangent(XyzA(Roughness))),
            (Subtype::SkinWet, Tangent(XyzA(WetMask))),
            (Subtype::SkinDetail, Tangent(XyzA(DetailStrength))),
            (Subtype::Msn, ModelSpace),
        ] {
            assert_eq!(st.normal_family(), Some(want), "{st:?}");
        }
        assert_eq!(Subtype::Flow.normal_family(), None);
        for st in Subtype::ALL {
            assert_eq!(
                st.normal_family().is_some(),
                st.category() == Category::Normal,
                "{st:?}"
            );
            assert_eq!(st.dual_vector().is_some(), st == Subtype::HairNormalFlow);
        }
    }

    /// Note PR4: the placement table, one row per sub-type (review section 1 and Rulings 2, 3). Catches a channel put
    /// on the wrong index (complex gloss in R), rfaos G read as metallic, coat A as plain data, a colour alpha given a
    /// kind, and a new sub-type left out (the table must list all 35).
    #[test]
    fn channel_layout_places_every_sub_type() {
        use ChannelKind::*;
        use Subtype as S;
        let n = None;
        let r = |k| [Some(k), n, n, n];
        let a = |k| [n, n, n, Some(k)];
        let xyz = |k| [Some(TangentX), Some(TangentY), Some(TangentZ), Some(k)];
        let table: [(Subtype, [Option<ChannelKind>; 4]); 35] = [
            (
                S::Rmaos,
                [Some(Roughness), Some(Metallic), Some(Ao), Some(Specular)],
            ),
            (
                S::SkinRfaos,
                [Some(Roughness), Some(FuzzMask), Some(Ao), Some(Specular)],
            ),
            (
                S::ComplexMaterial,
                [
                    Some(EnvMask),
                    Some(Glossiness),
                    Some(Metallic),
                    Some(Height),
                ],
            ),
            (S::Normal, xyz(Specular)),
            (S::LandscapeNormal, xyz(Specular)),
            (S::PbrNormal, xyz(Specular)),
            (S::DetailNormal, xyz(Data)),
            (S::CoatNormal, xyz(Roughness)),
            (S::SkinWet, xyz(WetMask)),
            (S::SkinDetail, xyz(DetailStrength)),
            (S::Envmask, r(EnvMask)),
            (S::MsnSpecular, r(Specular)),
            (S::Height, r(Height)),
            (S::SkinSk, r(SubsurfaceMask)),
            (S::ProjectedNoise, r(Noise)),
            (S::Gray, r(Gray)),
            (S::PbrFuzz, a(FuzzWeight)),
            (S::PbrSubsurface, a(SubsurfaceWeight)),
            (S::LandscapeDiffuse, a(Data)),
            (S::GenericTwoChannel, [Some(Data), Some(Data), n, n]),
            (S::GenericData, [Some(Data); 4]),
            (S::Msn, [n; 4]),
            (S::Flow, [n; 4]),
            (S::HairNormalFlow, [n; 4]),
            (S::ComplexGrass, [n; 4]),
            (S::Diffuse, [n; 4]),
            (S::PbrAlbedo, [n; 4]),
            (S::PbrEmissive, [n; 4]),
            (S::Glow, [n; 4]),
            (S::SubsurfaceTint, [n; 4]),
            (S::BacklightTint, [n; 4]),
            (S::UiSky, [n; 4]),
            (S::SkinAlbedo, [n; 4]),
            (S::Cubemap, [n; 4]),
            (S::HdrSky, [n; 4]),
        ];
        for st in Subtype::ALL {
            let want = table
                .iter()
                .find(|(s, _)| *s == st)
                .unwrap_or_else(|| panic!("{st:?} has no row"))
                .1;
            assert_eq!(st.channel_layout(), want, "{st:?}");
            // A declared XYZ + A normal holds its group's kind in A.
            if let Some(NormalFamily::Tangent(TangentGroup::XyzA(k))) = st.normal_family() {
                assert_eq!(want[3], Some(k), "{st:?}");
            }
        }
    }

    /// Note PR6: every tangent-family sub-type names X, Y, Z in R, G, B, no other channel or sub-type holds a vector
    /// component, and no scalar rule reaches one. Catches a tangent type left unmapped, `msn` or hair given tangent
    /// components, components swapped (Y in R), one put in A, and a vector channel given r² filtering or a bake.
    #[test]
    fn tangent_normals_name_their_components_and_scalar_rules_skip_them() {
        use ChannelKind::*;
        let mut vector_channels = 0;
        for st in Subtype::ALL {
            let layout = st.channel_layout();
            let tangent = matches!(st.normal_family(), Some(NormalFamily::Tangent(_)));
            if tangent {
                assert_eq!(
                    layout[..3],
                    [Some(TangentX), Some(TangentY), Some(TangentZ)],
                    "{st:?}"
                );
            }
            for (c, k) in layout.into_iter().enumerate() {
                let Some(k) = k.filter(|k| k.group() == ChannelGroup::VectorComponent) else {
                    continue;
                };
                vector_channels += 1;
                assert!(tangent && c < 3, "{st:?} channel {c} holds {k:?}");
                assert_eq!(st.mip_rules()[c], MipRule::Plain, "{st:?} {c}");
                assert_eq!(
                    (k.bake(), k.inverse(), k.keeps_extremes()),
                    (None, None, false),
                    "{k:?}"
                );
            }
            assert_eq!(st.channel_of(TangentX).is_some(), tangent, "{st:?}");
        }
        assert_eq!(
            vector_channels,
            7 * 3,
            "seven tangent sub-types, three each"
        );
    }

    /// Notes PR4, PR7: the kind properties and the separate roughness predicates. Catches coat A left on the plain mean
    /// or given to resize as an r² channel, complex G given the r² rule, a Roughness-anywhere predicate standing in for
    /// packed roughness, and a group, inverse or guard property moved to the wrong kind.
    #[test]
    fn kinds_carry_their_rules() {
        use ChannelKind::*;
        let all = [
            Roughness,
            Glossiness,
            Metallic,
            Opacity,
            Height,
            Ao,
            Cavity,
            Curvature,
            Specular,
            EnvMask,
            FuzzMask,
            FuzzWeight,
            SubsurfaceMask,
            SubsurfaceWeight,
            WetMask,
            DetailStrength,
            Noise,
            Gray,
            Data,
            TangentX,
            TangentY,
            TangentZ,
        ];
        for k in all {
            let group = match k {
                Roughness | Glossiness | Metallic | Opacity | Height => ChannelGroup::Treated,
                TangentX | TangentY | TangentZ => ChannelGroup::VectorComponent,
                _ => ChannelGroup::PlainData,
            };
            assert_eq!(k.group(), group, "{k:?}");
            assert_eq!(k.keeps_extremes(), k == Metallic, "{k:?}");
            let (inverse, rule, bake) = match k {
                Roughness => (
                    Some(Glossiness),
                    MipRule::SquaredRoughness,
                    Some(BakeRule::Roughness),
                ),
                Glossiness => (
                    Some(Roughness),
                    MipRule::InverseSquaredRoughness,
                    Some(BakeRule::Gloss),
                ),
                _ => (None, MipRule::Plain, None),
            };
            assert_eq!(
                (k.inverse(), k.mip_rule(), k.bake()),
                (inverse, rule, bake),
                "{k:?}"
            );
        }
        for st in Subtype::ALL {
            let packed = matches!(st, Subtype::Rmaos | Subtype::SkinRfaos);
            assert_eq!(st.packs_roughness(), packed, "{st:?}");
            let baked = packed || matches!(st, Subtype::CoatNormal | Subtype::ComplexMaterial);
            assert_eq!(st.receives_variance(), baked, "{st:?}");
            assert_eq!(
                st.info().scalar_rules(),
                packed.then_some(crate::mips::RED_ROUGHNESS),
                "{st:?}"
            );
            let want = std::array::from_fn(|c| match (st, c) {
                (Subtype::Rmaos | Subtype::SkinRfaos, 0) | (Subtype::CoatNormal, 3) => {
                    MipRule::SquaredRoughness
                }
                (Subtype::ComplexMaterial, 1) => MipRule::InverseSquaredRoughness,
                _ => MipRule::Plain,
            });
            assert_eq!(st.mip_rules(), want, "{st:?}");
        }
        assert_eq!(Subtype::ComplexMaterial.channel_of(Glossiness), Some(1));
        assert_eq!(Subtype::ComplexMaterial.channel_of(Height), Some(3));
        assert_eq!(Subtype::Height.channel_of(Height), Some(0));
        assert_eq!(Subtype::CoatNormal.channel_of(Roughness), Some(3));
        assert_eq!(Subtype::Envmask.channel_of(Height), None);
    }

    /// Note PR4: every one of the 15 raw-map roles (not only `RawMap::ALL`'s eight). Catches fuzz read as weight,
    /// curves as cavity, and a multi-channel role given one kind.
    #[test]
    fn raw_maps_name_their_kind() {
        use ChannelKind as K;
        for (role, want) in [
            (RawMap::Roughness, Some(K::Roughness)),
            (RawMap::Metallic, Some(K::Metallic)),
            (RawMap::Ao, Some(K::Ao)),
            (RawMap::Specular, Some(K::Specular)),
            (RawMap::Glossiness, Some(K::Glossiness)),
            (RawMap::Height, Some(K::Height)),
            (RawMap::Opacity, Some(K::Opacity)),
            (RawMap::Fuzz, Some(K::FuzzMask)),
            (RawMap::Orm, None),
            (RawMap::Curves, Some(K::Curvature)),
            (RawMap::Cavity, Some(K::Cavity)),
            (RawMap::Rmaos, None),
            (RawMap::FuzzWeight, Some(K::FuzzWeight)),
            (RawMap::SubsurfaceWeight, Some(K::SubsurfaceWeight)),
            (RawMap::HairFlow, None),
            (RawMap::Ingredient, None),
        ] {
            assert_eq!(role.kind(), want, "{role:?}");
        }
    }

    /// Note PR2: the stored layout follows format and alpha policy, not the declared group. Catches BC1 counted as
    /// keeping data alpha, `remove` or `blend` read as data, BC4/R8 called XYZ, and a non-tangent normal given a layout.
    #[test]
    fn stored_layout_reads_format_and_alpha_policy() {
        use StoredLayout::*;
        let reg = crate::presets::PresetRegistry::builtin().unwrap();
        let layout = |st, format, policy| {
            let mut p = reg.base_profile(Target::Cs, st);
            p.format = format;
            p.alpha.policy = policy;
            p.stored_layout()
        };
        // pbr_normal is declared XYZ, yet stores its alpha when the policy is data (JS8).
        for (format, policy, want) in [
            (Format::Bc7, AlphaPolicy::Data, Some(XyzA)),
            (Format::Rgba8, AlphaPolicy::Data, Some(XyzA)),
            (Format::Bc3, AlphaPolicy::Data, Some(XyzA)),
            (Format::Bc7, AlphaPolicy::Remove, Some(Xyz)),
            (Format::Bc7, AlphaPolicy::Blend, Some(Xyz)),
            (Format::Bc1, AlphaPolicy::Data, Some(Xyz)),
            (Format::Rgb8, AlphaPolicy::Data, Some(Xyz)),
            (Format::Bc5, AlphaPolicy::Data, Some(Xy)),
            (Format::Rg8, AlphaPolicy::Remove, Some(Xy)),
            (Format::Bc4, AlphaPolicy::Data, None),
            (Format::R8, AlphaPolicy::Remove, None),
            (Format::L16, AlphaPolicy::Remove, None),
        ] {
            assert_eq!(
                layout(Subtype::PbrNormal, format, policy),
                want,
                "{format:?} {policy:?}"
            );
        }
        assert_eq!(
            layout(Subtype::Normal, Format::Bc7, AlphaPolicy::Data),
            Some(XyzA)
        );
        for st in [Subtype::Msn, Subtype::HairNormalFlow, Subtype::Diffuse] {
            assert_eq!(layout(st, Format::Bc7, AlphaPolicy::Data), None, "{st:?}");
        }
    }

    #[test]
    fn subtype_all_order() {
        assert_eq!(Subtype::ALL.len(), 35);
        assert_eq!(
            Subtype::ALL[Subtype::ALL.len() - 4..],
            [
                Subtype::ProjectedNoise,
                Subtype::DetailNormal,
                Subtype::Gray,
                Subtype::HairNormalFlow
            ]
        );
        assert_eq!(Subtype::ALL[Subtype::ALL.len() - 5], Subtype::Cubemap);
        assert_eq!(Subtype::Cubemap.id(), "cubemap");
        assert_eq!(Subtype::Cubemap.category(), Category::Color);
    }

    #[test]
    fn gray_is_a_grayscale_bc4_read_from_red() {
        use crate::presets::PresetRegistry;
        assert_eq!(Subtype::Gray.id(), "gray");
        assert_eq!(Subtype::Gray.category(), Category::Grayscale);
        let p = PresetRegistry::builtin()
            .unwrap()
            .profile("sdc-base", Target::Cs, Subtype::Gray)
            .unwrap();
        assert_eq!(p.format, Format::Bc4);
        assert_eq!(p.color.tag, ColorTag::Unorm);
        assert_eq!(p.color.content, ColorContent::Linear);
        assert_eq!(p.alpha.policy, AlphaPolicy::Remove);
        assert_eq!(p.channels.grayscale_source, GraySource::R);
    }

    #[test]
    fn projected_noise_is_grayscale_bc4() {
        use crate::presets::PresetRegistry;
        assert_eq!(Subtype::ProjectedNoise.id(), "projected_noise");
        assert_eq!(Subtype::ProjectedNoise.category(), Category::Grayscale);
        let p = PresetRegistry::builtin()
            .unwrap()
            .profile("sdc-base", Target::Cs, Subtype::ProjectedNoise)
            .unwrap();
        assert_eq!(p.format, Format::Bc4);
        assert_eq!(p.color.tag, ColorTag::Unorm);
        assert_eq!(p.color.content, ColorContent::Linear);
        assert_eq!(crate::dds::dxgi_format(Format::Bc4, false), 80);
    }

    #[test]
    fn detail_normal_is_a_non_base_normal() {
        use crate::presets::PresetRegistry;
        assert_eq!(Subtype::DetailNormal.id(), "detail_normal");
        assert_eq!(Subtype::DetailNormal.category(), Category::Normal);
        let r = PresetRegistry::builtin().unwrap();
        for target in [Target::Cs, Target::Vanilla] {
            let d = r
                .profile("sdc-base", target, Subtype::DetailNormal)
                .unwrap();
            let mut l = r
                .profile("sdc-base", target, Subtype::LandscapeNormal)
                .unwrap();
            l.subtype = Subtype::DetailNormal;
            assert_eq!(d, l, "{target:?}");
        }
    }

    #[test]
    fn mip_spec_defaults_the_m4_fields() {
        let m: MipSpec = serde_json::from_str(
            r#"{"levels":"full","filter":"box","normal":"renormalize","coverage":"auto"}"#,
        )
        .unwrap();
        assert_eq!(
            (m.normal_base, m.bake_clamp),
            (NormalBase::Renormalize, 0.25)
        );
        assert_eq!(
            serde_json::to_string(&NormalBase::Keep).unwrap(),
            "\"keep\""
        );
    }

    #[test]
    fn schema_lists_enum_values() {
        let s = serde_json::to_string(&schemars::schema_for!(Profile)).unwrap();
        for needle in [
            "bc6h_uf16",
            "n/a",
            "cutout_blend",
            "renormalize_bake",
            "normal_base",
            "keep",
            "rgba16f",
        ] {
            assert!(s.contains(needle), "{needle} missing from schema");
        }
    }

    #[test]
    fn subtype_ids_are_unique_and_round_trip() {
        let mut ids: Vec<&str> = Subtype::ALL.iter().map(|s| s.id()).collect();
        for s in Subtype::ALL {
            let back: Subtype = serde_json::from_str(&format!("\"{}\"", s.id())).unwrap();
            assert_eq!(back, s);
        }
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), Subtype::ALL.len());
    }

    /// M6: coverage preservation only ever applies to alpha-tested policies; `on` cannot force it onto blended
    /// or data alpha (spec §5.5: blended alpha keeps box-averaged opacity).
    #[test]
    fn coverage_applies_only_to_cutout_policies() {
        let reg = crate::presets::PresetRegistry::builtin().unwrap();
        let mut p = reg.base_profile(Target::Cs, Subtype::Diffuse);
        for (mode, policy, want) in [
            (CoverageMode::On, AlphaPolicy::Blend, false),
            (CoverageMode::On, AlphaPolicy::Data, false),
            (CoverageMode::On, AlphaPolicy::Remove, false),
            (CoverageMode::On, AlphaPolicy::Cutout, true),
            (CoverageMode::On, AlphaPolicy::CutoutBlend, true),
            (CoverageMode::Auto, AlphaPolicy::Cutout, true),
            (CoverageMode::Auto, AlphaPolicy::CutoutBlend, true),
            (CoverageMode::Auto, AlphaPolicy::Blend, false),
            (CoverageMode::Off, AlphaPolicy::Cutout, false),
            (CoverageMode::Off, AlphaPolicy::CutoutBlend, false),
        ] {
            p.mips.coverage = mode;
            p.alpha.policy = policy;
            assert_eq!(p.coverage_enabled(), want, "{mode:?} {policy:?}");
        }
        // Note FM: BC1 1-bit alpha is a cutout whatever the policy, so `blend` preserves coverage there too.
        p.format = Format::Bc1;
        p.encoder.bc1_alpha = true;
        for (mode, policy, want) in [
            (CoverageMode::Auto, AlphaPolicy::Blend, true),
            (CoverageMode::Off, AlphaPolicy::Blend, false),
            (CoverageMode::Auto, AlphaPolicy::Data, false),
        ] {
            p.mips.coverage = mode;
            p.alpha.policy = policy;
            assert_eq!(p.coverage_enabled(), want, "bc1_alpha {mode:?} {policy:?}");
        }
        p.format = Format::Bc7;
        p.alpha.policy = AlphaPolicy::Blend;
        assert!(!p.coverage_enabled(), "bc1_alpha is inert on BC7");
    }

    /// Pin: the alpha is tested for `cutout` and `cutout_blend` always, for `blend` only on a BC1 with 1-bit alpha, and
    /// never for `data` and `remove`; `coverage_enabled` adds only the coverage mode. Every policy x `bc1_alpha` x
    /// {BC1, BC7} combination, so a `bc1_alpha` requirement on `cutout`, or a missing one on `blend`, fails.
    #[test]
    fn alpha_tested_over_the_whole_policy_flag_format_product() {
        let reg = crate::presets::PresetRegistry::builtin().unwrap();
        let mut p = reg.base_profile(Target::Cs, Subtype::Diffuse);
        let mut cases = 0;
        for policy in [
            AlphaPolicy::Cutout,
            AlphaPolicy::CutoutBlend,
            AlphaPolicy::Blend,
            AlphaPolicy::Data,
            AlphaPolicy::Remove,
        ] {
            for bc1_alpha in [false, true] {
                for format in [Format::Bc1, Format::Bc7] {
                    let want = match policy {
                        AlphaPolicy::Cutout | AlphaPolicy::CutoutBlend => true,
                        AlphaPolicy::Blend => bc1_alpha && format == Format::Bc1,
                        AlphaPolicy::Data | AlphaPolicy::Remove => false,
                    };
                    p.alpha.policy = policy;
                    p.encoder.bc1_alpha = bc1_alpha;
                    p.format = format;
                    assert_eq!(p.alpha_tested(), want, "{policy:?} {bc1_alpha} {format:?}");
                    for mode in [CoverageMode::On, CoverageMode::Auto, CoverageMode::Off] {
                        p.mips.coverage = mode;
                        assert_eq!(
                            p.coverage_enabled(),
                            mode != CoverageMode::Off && want,
                            "{policy:?} {bc1_alpha} {format:?} {mode:?}"
                        );
                    }
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 20);
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let err = serde_json::from_str::<ColorSpec>(r#"{"content":"srgb","tag":"srgb","extra":1}"#);
        assert!(err.is_err());
        assert_eq!(Format::Bc7.block_bytes(), Some(16));
        assert_eq!(Format::Bc4.block_bytes(), Some(8));
        assert_eq!(Format::Rgba8.block_bytes(), None);
        assert!(!Format::Bc5.has_alpha());
    }

    #[test]
    fn uncompressed_formats_serialise_and_classify() {
        for (f, id) in [
            (Format::Rgba8, "rgba8"),
            (Format::Rgb8, "rgb8"),
            (Format::R8, "r8"),
            (Format::L16, "l16"),
            (Format::Rg8, "rg8"),
            (Format::Rgba16f, "rgba16f"),
        ] {
            assert_eq!(f.id(), id);
            assert!(!f.is_block());
        }
        assert!(Format::Rgba16f.is_hdr() && Format::Bc6hUf16.is_hdr() && !Format::Rgba8.is_hdr());
        assert!(
            Format::Rgba8.has_alpha() && Format::Rgba16f.has_alpha() && !Format::R8.has_alpha()
        );
        assert_eq!(
            (
                Format::Rgba8.bytes_per_pixel(),
                Format::Rgba16f.bytes_per_pixel()
            ),
            (4, 8)
        );
        // Note FM38: 24-bit RGB stores no alpha and packs three bytes a texel.
        assert!(!Format::Rgb8.has_alpha() && !Format::Rgb8.is_hdr());
        assert_eq!(Format::Rgb8.bytes_per_pixel(), 3);
    }

    #[test]
    fn m6_mip_and_resize_ids_match_the_spec() {
        for (f, id) in [
            (MipFilter::Box, "box"),
            (MipFilter::Tent, "tent"),
            (MipFilter::Mitchell, "mitchell"),
            (MipFilter::Kaiser, "kaiser"),
        ] {
            assert_eq!(serde_json::to_value(f).unwrap(), id);
        }
        assert_eq!(serde_json::to_value(MipEdge::Clamp).unwrap(), "clamp");
        assert_eq!(
            serde_json::to_value(ResizeMode::Quarter).unwrap(),
            "quarter"
        );
        assert_eq!(serde_json::to_value(ResizeMode::None).unwrap(), "none");
    }

    #[test]
    fn default_edge_and_resize_are_not_serialised() {
        // S-mips-9: profile_sha256 must not change for unchanged settings.
        let p = crate::presets::PresetRegistry::builtin()
            .unwrap()
            .profile("cs-quality", Target::Cs, Subtype::Diffuse)
            .unwrap();
        assert_eq!((p.mips.edge, p.resize), (MipEdge::Wrap, ResizeMode::None));
        let v = serde_json::to_value(&p).unwrap();
        assert!(
            v.get("resize").is_none()
                && v.get("resize_floor").is_none()
                && v["mips"].get("edge").is_none(),
            "{v}"
        );
        let mut q = p.clone();
        q.resize = ResizeMode::Eighth;
        q.resize_floor = 256;
        q.mips.edge = MipEdge::Clamp;
        let v = serde_json::to_value(&q).unwrap();
        assert_eq!(
            (
                v["resize"].as_str(),
                v["resize_floor"].as_u64(),
                v["mips"]["edge"].as_str()
            ),
            (Some("eighth"), Some(256), Some("clamp"))
        );
        assert_eq!(serde_json::from_value::<Profile>(v).unwrap(), q);
    }

    fn quality_profile() -> Profile {
        crate::presets::PresetRegistry::builtin()
            .unwrap()
            .profile("cs-quality", Target::Cs, Subtype::Diffuse)
            .unwrap()
    }

    /// `encoder.bc1_search` is not serialised at `default`: a profile written before the field existed reads as
    /// `Default` and hashes as the in-code profile does.
    #[test]
    fn old_profiles_keep_their_hash() {
        let p = quality_profile();
        let v = serde_json::to_value(&p).unwrap();
        assert!(v["encoder"].get("bc1_search").is_none(), "{v}");
        let old: Profile = serde_json::from_value(v).unwrap();
        assert_eq!(old.encoder.bc1_search, Bc1Search::Default);
        assert_eq!(
            crate::manifest::profile_sha256(&old).unwrap(),
            crate::manifest::profile_sha256(&p).unwrap()
        );
        let mut fast = p.clone();
        fast.encoder.bc1_search = Bc1Search::Fast;
        assert_ne!(
            crate::manifest::profile_sha256(&fast).unwrap(),
            crate::manifest::profile_sha256(&p).unwrap()
        );
        let v = serde_json::to_value(&fast).unwrap();
        assert_eq!(v["encoder"]["bc1_search"], "fast");
    }

    #[test]
    fn an_explicit_default_is_not_written() {
        let spec: EncoderSpec = toml::from_str(
            "effort = \"fast\"\nperceptual = false\nbc45_search_radius = \"default\"\nbc1_search = \"default\"\n",
        )
        .unwrap();
        assert_eq!(spec.bc1_search, Bc1Search::Default);
        assert!(serde_json::to_value(&spec)
            .unwrap()
            .get("bc1_search")
            .is_none());
    }

    #[test]
    fn rdo_is_not_serialised_when_off() {
        let mut json = serde_json::to_value(quality_profile()).unwrap();
        json["encoder"].as_object_mut().unwrap().remove("rdo");
        let mut old: Profile = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(old.encoder.rdo, RdoLevel::Off);

        let pins: serde_json::Value =
            serde_json::from_str(include_str!("../tests/encode_versions/profile_hashes.json"))
                .unwrap();
        let old_hash = pins["cs-quality/cs/diffuse"]["sha256"].as_str().unwrap();
        assert_eq!(crate::manifest::profile_sha256(&old).unwrap(), old_hash);
        assert!(serde_json::to_value(&old).unwrap()["encoder"]
            .get("rdo")
            .is_none());

        json["encoder"]["rdo"] = "off".into();
        let explicit_off: Profile = serde_json::from_value(json).unwrap();
        assert_eq!(explicit_off, old);
        assert_eq!(
            crate::manifest::profile_sha256(&explicit_off).unwrap(),
            old_hash
        );

        old.encoder.rdo = RdoLevel::Balanced;
        assert_eq!(
            serde_json::to_value(&old).unwrap()["encoder"]["rdo"],
            "balanced"
        );
        assert_ne!(crate::manifest::profile_sha256(&old).unwrap(), old_hash);
    }

    #[test]
    fn an_unknown_value_names_the_choices() {
        let e = toml::from_str::<EncoderSpec>(
            "effort = \"fast\"\nperceptual = false\nbc45_search_radius = \"default\"\nbc1_search = \"slow\"\n",
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("`default`") && e.contains("`fast`"), "{e}");
    }
}
