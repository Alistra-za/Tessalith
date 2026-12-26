//! Track A: turn PBR inputs into vanilla and complex-material maps (DECISIONS Note CN).
pub mod assemble;
pub mod plan;
pub mod recipe;

use crate::config::{GraySource, Subtype};
use crate::manifest::slash;
use crate::pack::ChannelSource;
use crate::policy::SourceStamp;
use crate::shader::Shader;
use recipe::LegacyParams;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Which folder a derive plan writes (Note CN).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeriveMode {
    Vanilla,
    Cm,
}

/// One PBR set to convert, read from the PBR phase's plan (TA11).
#[derive(Debug, Clone, PartialEq)]
pub struct DeriveSet {
    /// The set id relative to the output root (`--set set:<id>` form).
    pub id: String,
    pub shader: Shader,
    /// Every input of the set, so the vanilla plan can drop them.
    pub members: Vec<PathBuf>,
    pub albedo: Option<PathBuf>,
    pub normal: Option<PathBuf>,
    /// The sub-types the PBR export gave the `albedo` and `normal` files: a derived job of another type does not take
    /// their per-file format (Note IP2).
    pub albedo_subtype: Option<Subtype>,
    pub normal_subtype: Option<Subtype>,
    pub rough: ChannelSource,
    pub metal: ChannelSource,
    pub ao: ChannelSource,
    pub height: Option<ChannelSource>,
    pub curves: Option<ChannelSource>,
    pub cavity: Option<ChannelSource>,
    /// The set's `_noise` and `_detail` members (Note GI27): a landscape set's own jobs for them stay in the
    /// Vanilla folder as its `_p` does (O6).
    pub kept_maps: Vec<PathBuf>,
    pub gray: GraySource,
    /// Members the recipe needs that are DDS (never re-encoded, M9): the set is skipped.
    pub dds: Vec<PathBuf>,
}

/// Note PT: the PBR sets the export leaves out on purpose or by rule. An entry for an output one of them would have had
/// is right, so the plan must know those names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeftOut {
    /// The ids of all of them: a set whose every file failed has no member to know it by.
    /// Shared: every request and plan of the export holds a copy.
    pub ids: std::sync::Arc<[String]>,
    /// Empty when no entry is unmatched so far.
    pub sets: Vec<LeftOutSet>,
    /// The export has a CM folder, which would hold the sets' `_m`.
    pub cm: bool,
}

/// The files a left-out set's outputs would be named after, as `DeriveSet::albedo` and `DeriveSet::normal`.
#[derive(Debug, Clone, PartialEq)]
pub struct LeftOutSet {
    pub albedo: Option<PathBuf>,
    pub normal: Option<PathBuf>,
}

/// `BatchRequest::derive`: replace each PBR set's jobs with derived jobs (Note CN).
#[derive(Debug, Clone, PartialEq)]
pub struct DeriveRequest {
    pub mode: DeriveMode,
    pub params: LegacyParams,
    pub sets: Vec<DeriveSet>,
    /// Members of PBR sets left out (C2 opt-out): their jobs are removed as a derived set's are.
    pub drop: Vec<PathBuf>,
    pub left_out: LeftOut,
    /// The mesh votes were read (TA13): tells "no scan" from "no env-map mesh".
    pub scanned: bool,
}

impl DeriveRequest {
    /// O6, Note GI27: the Vanilla folder keeps this derived PBR Landscape set's `_p`, `_noise` and `_detail` jobs.
    pub fn keeps_landscape(&self, s: &DeriveSet) -> bool {
        self.mode == DeriveMode::Vanilla
            && s.shader == Shader::PbrLandscape
            && s.dds.is_empty()
            && (s.albedo.is_some() || s.normal.is_some())
    }
}

/// How many trailing components of a path mirror `game_path` and sit below a `textures/pbr/` fold (TA12), or
/// `None` when the game path has no `pbr` folder directly below `textures/`.
fn pbr_depth(game_path: &str) -> Option<usize> {
    let tail: Vec<&str> = game_path.split('/').collect();
    (tail.len() > 2
        && tail[0].eq_ignore_ascii_case("textures")
        && tail[1].eq_ignore_ascii_case("pbr"))
    .then(|| tail.len() - 1)
}

/// TA12: `rel` without the `pbr` folder directly below its own leading `textures/`. One that starts elsewhere (it ends with
/// the game path's tail, such as an output) loses the `pbr` that sits below the game path's `textures/`. Else unchanged: a
/// deeper `pbr` is part of the name (Note RL4). ASCII case-insensitive.
pub fn vanilla_rel(rel: &Path, game_path: &str) -> PathBuf {
    let comps: Vec<Component> = rel.components().collect();
    let is = |i: usize, name: &str| {
        let part = comps.get(i).map(|c| c.as_os_str().to_string_lossy());
        part.is_some_and(|p| p.eq_ignore_ascii_case(name))
    };
    let at = match is(0, "textures") {
        true => (comps.len() > 2).then_some(1),
        false => pbr_depth(game_path).and_then(|n| comps.len().checked_sub(n)),
    };
    match at.filter(|&i| is(i, "pbr")) {
        Some(cut) => comps
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != cut)
            .map(|(_, c)| c.as_os_str())
            .collect(),
        _ => rel.to_path_buf(),
    }
}

/// TA12 on a `/` game path: `textures/pbr/arm/steel` → `textures/arm/steel`.
pub fn vanilla_game_path(game_path: &str) -> String {
    match pbr_depth(game_path) {
        Some(_) => {
            let (head, rest) = game_path.split_at("textures/".len());
            format!("{head}{}", &rest["pbr/".len()..])
        }
        None => game_path.to_string(),
    }
}

/// The game path a mesh names the Vanilla folder's file at `rel` by, a path below the export folder after [`vanilla_rel`]:
/// `rel` itself where it starts at `textures`, else the source's `game_path`, folded.
pub fn vanilla_file_path(rel: &Path, game_path: &str) -> String {
    let own = slash(rel);
    let head = own.get(.."textures/".len());
    match head.is_some_and(|h| h.eq_ignore_ascii_case("textures/")) {
        true => own,
        false => vanilla_game_path(game_path),
    }
}

/// What a derived job writes (Note CN11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeriveKind {
    // The vanilla diffuse, `<base>.dds`.
    VanillaDiffuse,
    // The complex-material diffuse (keep metal brightness), `<base>.dds` in the CM folder.
    CmDiffuse,
    // The vanilla `_n`: the normal's RGB, the specular mask in alpha.
    LegacyN,
    // The complex-material `_m`.
    CmM,
    // The vanilla env mask `_m`.
    EnvM,
    // Complex grass: the diffuse on top, the `_n` below.
    GrassStack,
}

impl DeriveKind {
    /// Every kind, in declaration order.
    pub const ALL: [DeriveKind; 6] = [
        DeriveKind::VanillaDiffuse,
        DeriveKind::CmDiffuse,
        DeriveKind::LegacyN,
        DeriveKind::CmM,
        DeriveKind::EnvM,
        DeriveKind::GrassStack,
    ];

    pub fn id(self) -> &'static str {
        match self {
            DeriveKind::VanillaDiffuse => "vanilla_diffuse",
            DeriveKind::CmDiffuse => "cm_diffuse",
            DeriveKind::LegacyN => "legacy_n",
            DeriveKind::CmM => "cm_m",
            DeriveKind::EnvM => "env_m",
            DeriveKind::GrassStack => "grass_stack",
        }
    }

    /// The output's suffix; `None` writes `<base>.dds`.
    pub fn suffix(self) -> Option<&'static str> {
        match self {
            DeriveKind::LegacyN => Some("n"),
            DeriveKind::CmM | DeriveKind::EnvM => Some("m"),
            DeriveKind::VanillaDiffuse | DeriveKind::CmDiffuse | DeriveKind::GrassStack => None,
        }
    }

    /// The sub-type the output is encoded as.
    pub fn subtype(self, landscape: bool) -> Subtype {
        match (self, landscape) {
            (DeriveKind::VanillaDiffuse | DeriveKind::CmDiffuse, false) => Subtype::Diffuse,
            (DeriveKind::VanillaDiffuse | DeriveKind::CmDiffuse, true) => Subtype::LandscapeDiffuse,
            (DeriveKind::LegacyN, false) => Subtype::Normal,
            (DeriveKind::LegacyN, true) => Subtype::LandscapeNormal,
            (DeriveKind::CmM, _) => Subtype::ComplexMaterial,
            (DeriveKind::EnvM, _) => Subtype::Envmask,
            (DeriveKind::GrassStack, _) => Subtype::ComplexGrass,
        }
    }
}

/// One file a derived job reads, with the slots it fills (`rough+metal+ao` for an `_rmaos` feeding all three) and
/// its stamp when planning read it. `PackSource` can't hold it: its role is a `RawMap`, which has no albedo or normal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DeriveSource {
    pub path: PathBuf,
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stamp: Option<SourceStamp>,
}

/// How a derived output is built (`ResolvedJob::derive`, Note CN11). `sources[0].path` is the job's `input`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DeriveJob {
    pub kind: DeriveKind,
    pub landscape: bool,
    pub albedo: Option<PathBuf>,
    pub normal: Option<PathBuf>,
    pub rough: ChannelSource,
    pub metal: ChannelSource,
    pub ao: ChannelSource,
    /// The `_p` R.
    pub height: Option<ChannelSource>,
    pub curves: Option<ChannelSource>,
    pub cavity: Option<ChannelSource>,
    pub gray: GraySource,
    pub params: LegacyParams,
    /// Every file read, each once, in slot order.
    pub sources: Vec<DeriveSource>,
}

impl DeriveJob {
    /// SHA-256 of the job without its sources' stamps or paths: every setting, slot and role (Note CN12). Recorded on
    /// each source (`SourceRef::derive`), so `if-changed` re-encodes when any changes; a moved project does not.
    pub fn identity_sha256(&self) -> String {
        let mut j = self.clone();
        for s in &mut j.sources {
            s.stamp = None;
            s.path.clear();
        }
        j.albedo = j.albedo.map(|_| PathBuf::new());
        j.normal = j.normal.map(|_| PathBuf::new());
        let chans = [&mut j.rough, &mut j.metal, &mut j.ao].into_iter();
        for c in chans.chain(
            [&mut j.height, &mut j.curves, &mut j.cavity]
                .into_iter()
                .flatten(),
        ) {
            if let ChannelSource::Source { path, .. } = c {
                path.clear();
            }
        }
        crate::manifest::sha256_json(&j).expect("a DeriveJob serialises")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pin: `ALL` lists every variant once. The exhaustive `match` stops compiling when a variant is added, which
    /// is the cue to extend `ALL`.
    #[test]
    fn derive_kind_all_lists_every_variant_once() {
        let index = |k: DeriveKind| match k {
            DeriveKind::VanillaDiffuse => 0,
            DeriveKind::CmDiffuse => 1,
            DeriveKind::LegacyN => 2,
            DeriveKind::CmM => 3,
            DeriveKind::EnvM => 4,
            DeriveKind::GrassStack => 5,
        };
        assert_eq!(DeriveKind::ALL.map(index), [0, 1, 2, 3, 4, 5]);
        assert_eq!(
            DeriveKind::ALL.map(DeriveKind::id),
            [
                "vanilla_diffuse",
                "cm_diffuse",
                "legacy_n",
                "cm_m",
                "env_m",
                "grass_stack"
            ]
        );
    }
}
