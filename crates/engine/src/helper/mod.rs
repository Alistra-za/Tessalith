//! Helper textures (DECISIONS Note DY): a grey map that fills a channel of another output of its set. This module
//! holds the hand-set roles, the fill targets and the four per-file `helper.*` selectors.
use crate::config::RawMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod plan;
pub mod report;

pub const ROLE_FIELD: &str = "helper.role";
pub const FILLS_FIELD: &str = "helper.fills";
pub const READ_FIELD: &str = "helper.read";
pub const INVERT_FIELD: &str = "helper.invert";

/// The four `helper.*` selectors.
pub const FIELDS: [&str; 4] = [ROLE_FIELD, FILLS_FIELD, READ_FIELD, INVERT_FIELD];

/// The raw-map roles a helper can be given by hand: the file-name roles plus the three no name carries.
const RAW_ROLES: [RawMap; 14] = {
    use RawMap::*;
    [
        Roughness,
        Metallic,
        Ao,
        Specular,
        Glossiness,
        Height,
        Opacity,
        Fuzz,
        Orm,
        Curves,
        Cavity,
        FuzzWeight,
        SubsurfaceWeight,
        HairFlow,
    ]
};

/// What a file is as a helper, when set by hand (`helper.role`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperRole {
    // "none": an ordinary file, converted on its own.
    NotHelper,
    Raw(RawMap),
}

impl HelperRole {
    /// Every role, in menu order: Not a helper, then the raw maps.
    pub fn all() -> Vec<HelperRole> {
        std::iter::once(HelperRole::NotHelper)
            .chain(RAW_ROLES.map(HelperRole::Raw))
            .collect()
    }

    /// The `helper.role` value: `none` or a `RawMap` id.
    pub fn id(&self) -> String {
        match self {
            HelperRole::NotHelper => "none".into(),
            HelperRole::Raw(r) => r.id().to_owned(),
        }
    }

    pub fn parse(s: &str) -> Option<HelperRole> {
        HelperRole::all().into_iter().find(|r| r.id() == s)
    }

    pub fn label(&self) -> String {
        match self {
            HelperRole::NotHelper => "Not a helper".into(),
            HelperRole::Raw(r) => match r {
                RawMap::Fuzz => "Fuzz mask (skin)",
                RawMap::FuzzWeight => "Fuzz weight (PBR)",
                RawMap::SubsurfaceWeight => "Subsurface weight (PBR)",
                RawMap::Roughness => "Roughness",
                RawMap::Metallic => "Metallic",
                RawMap::Ao => "Ambient occlusion",
                RawMap::Specular => "Specular",
                RawMap::Glossiness => "Glossiness",
                RawMap::Height => "Height",
                RawMap::Opacity => "Opacity",
                RawMap::Orm => "ORM (occlusion, roughness, metallic)",
                RawMap::Curves => "Curvature",
                RawMap::Cavity => "Cavity",
                RawMap::Rmaos => "RMAOS",
                RawMap::HairFlow => "Hair flow",
                RawMap::Ingredient => "Group ingredient",
            }
            .into(),
        }
    }
}

/// Which channel of the helper is read (`helper.read`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HelperRead {
    R,
    G,
    B,
    A,
    Luma,
}

impl HelperRead {
    /// The `helper.read` value: `r`, `g`, `b`, `a` or `luma`.
    pub fn id(self) -> &'static str {
        match self {
            HelperRead::R => "r",
            HelperRead::G => "g",
            HelperRead::B => "b",
            HelperRead::A => "a",
            HelperRead::Luma => "luma",
        }
    }

    /// The `ChannelSource::Source.channel` it maps to; luma is [`crate::pack::LUMA_CHANNEL`].
    pub fn channel(self) -> u8 {
        match self {
            HelperRead::R => 0,
            HelperRead::G => 1,
            HelperRead::B => 2,
            HelperRead::A => 3,
            HelperRead::Luma => crate::pack::LUMA_CHANNEL,
        }
    }
}

/// The output whose alpha a helper fills: the diffuse, `_n`, `_f`, `_s` or `_cnr`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AlphaTarget {
    Diffuse,
    N,
    F,
    S,
    Cnr,
}

impl AlphaTarget {
    pub(crate) const ALL: [AlphaTarget; 5] = [
        AlphaTarget::Diffuse,
        AlphaTarget::N,
        AlphaTarget::F,
        AlphaTarget::S,
        AlphaTarget::Cnr,
    ];

    /// The output's suffix; `None` for the diffuse.
    fn suffix(self) -> Option<&'static str> {
        match self {
            AlphaTarget::Diffuse => None,
            AlphaTarget::N => Some("n"),
            AlphaTarget::F => Some("f"),
            AlphaTarget::S => Some("s"),
            AlphaTarget::Cnr => Some("cnr"),
        }
    }
}

/// A channel a helper fills (`helper.fills`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillTarget {
    Alpha(AlphaTarget),
    // Blue and alpha of the set's `_n` (Note PP), which then is a `hair_normal_flow`.
    NormalFlow,
    Packed { suffix: &'static str, channel: u8 },
}

/// The packed outputs and how many channels a helper may fill in each (`_p` has only R).
const PACKED: [(&str, u8); 4] = [("rmaos", 4), ("rfaos", 4), ("m", 4), ("p", 1)];
const CHANNELS: [&str; 4] = ["r", "g", "b", "a"];

impl FillTarget {
    fn each() -> impl Iterator<Item = FillTarget> {
        let packed = PACKED.into_iter().flat_map(|(suffix, n)| {
            (0..n).map(move |channel| FillTarget::Packed { suffix, channel })
        });
        AlphaTarget::ALL
            .map(FillTarget::Alpha)
            .into_iter()
            .chain([FillTarget::NormalFlow])
            .chain(packed)
    }

    pub fn all() -> Vec<FillTarget> {
        FillTarget::each().collect()
    }

    /// The two halves of [`Self::id`].
    fn id_parts(&self) -> (&'static str, &'static str) {
        match self {
            FillTarget::Alpha(a) => (a.suffix().unwrap_or("diffuse"), "a"),
            FillTarget::NormalFlow => ("n", "ba"),
            FillTarget::Packed { suffix, channel } => (suffix, CHANNELS[usize::from(*channel)]),
        }
    }

    /// `diffuse.a`, `n.a`, `n.ba`, `rmaos.r`, …
    pub fn id(&self) -> String {
        let (map, channels) = self.id_parts();
        format!("{map}.{channels}")
    }

    pub fn parse(s: &str) -> Option<FillTarget> {
        let id = s.split_once('.')?;
        FillTarget::each().find(|t| t.id_parts() == id)
    }

    /// The same target under the name of the cs packed output `_<suffix>` (Note PY1): `_rmaos` and `_rfaos` hold the same
    /// R, B and A. Green, any other target and any other `suffix` leave it as it is.
    pub fn named_for(self, suffix: &'static str) -> FillTarget {
        let pair = |s: &str| matches!(s, "rmaos" | "rfaos");
        match self {
            FillTarget::Packed { suffix: s, channel }
                if channel != 1 && pair(s) && pair(suffix) =>
            {
                FillTarget::Packed { suffix, channel }
            }
            t => t,
        }
    }

    /// "rock alpha", "rock_n alpha", "rock_n blue + alpha", "rock_rmaos R" for the set `set_base`.
    pub fn label(&self, set_base: &str) -> String {
        match self {
            FillTarget::Alpha(a) => match a.suffix() {
                None => format!("{set_base} alpha"),
                Some(s) => format!("{set_base}_{s} alpha"),
            },
            FillTarget::NormalFlow => format!("{set_base}_n blue + alpha"),
            FillTarget::Packed { suffix, channel } => format!(
                "{set_base}_{suffix} {}",
                CHANNELS[usize::from(*channel)].to_uppercase()
            ),
        }
    }
}

/// What a file's `helper.*` selectors hand-set. `Default` = nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HelperSel {
    pub role: Option<HelperRole>,
    pub fills: Option<Vec<FillTarget>>,
    pub read: Option<HelperRead>,
    pub invert: bool,
}

impl HelperSel {
    /// A helper role (other than Not a helper) or fills was set by hand.
    pub fn assigned(&self) -> bool {
        self.role.is_some_and(|r| r != HelperRole::NotHelper) || self.fills.is_some()
    }
}

/// How a helper fills its target's alpha (Note DY): the source, the channel read (`None` = R, Ruling 9), whether it
/// is inverted, and whether it was hand-set (assigned replaces any alpha; suggested fills only an empty one). A hair
/// flow fills two channels ([`FillJob::two_channel`]) and has neither read nor invert.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FillJob {
    pub source: crate::pack::PackSource,
    pub read: Option<HelperRead>,
    pub invert: bool,
    pub assigned: bool,
}

impl FillJob {
    pub(crate) fn canvas(&self, have: (u32, u32), sized: (u32, u32)) -> Result<(u32, u32), String> {
        // Only an assigned fill plans with sizes that differ (Note FM30): the smaller of the two is enlarged to the
        // other's size. A suggested one needs equal sizes, so a change since planning stays an error.
        let to =
            crate::pack::common_size(&[have, sized]).filter(|_| self.assigned || have == sized);
        let Some(to) = to else {
            return Err(format!(
                "{}: size changed since planning; re-run",
                self.source.path.display()
            ));
        };
        Ok(to)
    }

    /// Note PP: a hair flow's R and G go into the target's blue and alpha; every other role fills the alpha alone.
    pub fn two_channel(&self) -> bool {
        self.source.role == RawMap::HairFlow
    }

    /// `a:<read>` plus `:inv` when inverted, or `ba:rg` for a hair flow: what the fill adds to its output's identity.
    pub fn identity(&self) -> String {
        if self.two_channel() {
            return "ba:rg".into();
        }
        let read = self.read.unwrap_or(HelperRead::R).id();
        format!("a:{read}{}", if self.invert { ":inv" } else { "" })
    }
}

/// Writes the helper's channel into `img`'s alpha (Note DY), or packs a hair flow into its blue and alpha (Note PP, see
/// [`pack_flow`]): the plan analyses and the run encodes the same filled image (Note M6). `info` keeps the target's bit
/// depth and float-ness (Ruling 10). Returns how many broken samples (NaN or infinite) the packing replaced; an alpha fill
/// leaves them to Preprocess.
pub fn apply_fill(
    img: &mut crate::image::Rgba32F,
    info: &mut crate::image::SourceInfo,
    f: &FillJob,
    p: &crate::config::Profile,
) -> Result<u64, String> {
    // An EXR flow's alpha is no opacity, so its codes are never divided by it (Note PP).
    let flow = f.two_channel();
    let (mut src, _) =
        crate::load::load_image_as(&f.source.path, flow).map_err(|e| e.to_string())?;
    let (have, sized) = ((img.width, img.height), (src.width, src.height));
    let to = f.canvas(have, sized)?;
    if flow {
        let has_blue = info.channels >= 3 && !p.channels.reconstruct_z;
        let replaced = pack_flow(img, src, has_blue, to, p);
        info.has_alpha = true;
        info.channels = 4;
        return Ok(replaced);
    }
    // Note NS17: both images grow with the edges the target resolves, so the plan and the run agree.
    let edges = crate::mips::resolve_edges(img, p);
    if sized != to {
        src = crate::resize::enlarge(&src, to, false, edges);
    }
    if have != to {
        // The target's alpha is replaced just below, so its colour is interpolated plain.
        *img = crate::resize::enlarge(img, to, false, edges);
    }
    let k = f.read.unwrap_or(HelperRead::R).channel();
    for (o, q) in img.px.iter_mut().zip(&src.px) {
        let v = match k {
            crate::pack::LUMA_CHANNEL => crate::image::luma(q),
            k => q[usize::from(k)],
        };
        o[3] = (if f.invert { 1.0 - v } else { v }).clamp(0.0, 1.0);
    }
    info.has_alpha = true;
    info.channels = 4;
    Ok(0)
}

/// Note PP: `img` becomes a working image of hair's `Domain::DualVector` at size `to`: the X and Y of its normal in RG,
/// `flow`'s R and G in BA. With `has_blue` the normal is scaled to unit length first, since blue is stored no more; an
/// image without blue, or with one the user has rebuilt (`channels.reconstruct_z`), keeps its X and Y, clamped to
/// [0, 1]. Each is enlarged as the vector it is, with the edges the normal's X and Y resolve. Returns the count of
/// broken samples it replaced, among those it reads: they are replaced as Preprocess does, but before the arithmetic
/// here.
fn pack_flow(
    img: &mut crate::image::Rgba32F,
    mut flow: crate::image::Rgba32F,
    has_blue: bool,
    to: (u32, u32),
    p: &crate::config::Profile,
) -> u64 {
    let mut replaced = crate::ops::sanitize_non_finite(img, false, false);
    let grows = (img.width, img.height) != to;
    for px in &mut img.px {
        if has_blue {
            let mut n = px.map(|c| c * 2.0 - 1.0);
            // As Preprocess reads a plain normal: a Z below the surface is on it.
            n[2] = n[2].max(0.0);
            crate::mips::normalize_vector(&mut n, crate::ops::Domain::Normal);
            *px = n.map(|c| c * 0.5 + 0.5);
        } else if grows {
            // The enlarge reads the codes as a vector before Preprocess clamps them. At its own size the image keeps its
            // range, which LOSS-CLAMP-HDR reads.
            px[0] = px[0].clamp(0.0, 1.0);
            px[1] = px[1].clamp(0.0, 1.0);
        }
        // The half the other image fills: no direction.
        px[2..].fill(0.5);
    }
    for px in &mut flow.px {
        *px = [0.5, 0.5, px[0], px[1]];
    }
    replaced += crate::ops::sanitize_non_finite(&mut flow, false, true);
    for px in &mut flow.px {
        let [x, y] = [px[2], px[3]].map(|c| c.clamp(0.0, 1.0));
        px[2..].copy_from_slice(&crate::dual_vector::working_flow(x, y));
    }
    let edges = crate::mips::resolve_edges(img, p);
    // Planning can pass the plain normal's profile (a `Single` group), so the packed type's vectors are named here.
    let hair = crate::config::HAIR_DUAL_VECTOR;
    for i in [&mut *img, &mut flow] {
        if (i.width, i.height) != to {
            *i = crate::dual_vector::resize(i, to, edges, hair);
        }
    }
    for (o, q) in img.px.iter_mut().zip(&flow.px) {
        o[2..].copy_from_slice(&q[2..]);
    }
    replaced
}

/// `helper.fills`'s value: a list of target ids.
pub fn fills_value(v: &Value) -> Option<Vec<FillTarget>> {
    v.as_array()?
        .iter()
        .map(|t| FillTarget::parse(t.as_str()?))
        .collect()
}

/// Why `v` is no valid value of the `helper.*` selector `field`; `None` when it is valid or `field` is no helper key.
pub fn value_error(field: &str, v: &Value) -> Option<String> {
    let ok = match field {
        ROLE_FIELD => v.as_str().and_then(HelperRole::parse).is_some(),
        FILLS_FIELD => fills_value(v).is_some(),
        READ_FIELD => serde_json::from_value::<HelperRead>(v.clone()).is_ok(),
        INVERT_FIELD => v.is_boolean(),
        _ => return None,
    };
    (!ok).then(|| match field {
        ROLE_FIELD => {
            let ids: Vec<String> = HelperRole::all().iter().map(|r| r.id()).collect();
            format!("helper.role takes one of: {}", ids.join(", "))
        }
        FILLS_FIELD => {
            let ids: Vec<String> = FillTarget::all().iter().map(|t| t.id()).collect();
            format!("helper.fills takes a list of: {}", ids.join(", "))
        }
        READ_FIELD => "helper.read takes r, g, b, a or luma".into(),
        _ => "helper.invert takes true or false".into(),
    })
}
