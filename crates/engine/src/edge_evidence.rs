//! What the scanned meshes say about a texture's sampler clamp mode (Note NR9). The GUI reads it from the scan and
//! sends it on `BatchRequest::edge_evidence`; the planner puts it on the profile of an `mips.edge = auto` output, where
//! `mips::resolve_edges` lets it beat the seam ratio.

use crate::config::{MipEdge, Subtype};
use crate::policy::ResolvedJob;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Per axis: `Some(true)` the meshes wrap it, `Some(false)` they clamp it, `None` they disagree. U is across, V down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeEvidence {
    pub u_wrap: Option<bool>,
    pub v_wrap: Option<bool>,
}

/// An output the evidence may decide: `auto`, not a cubemap (N1: its slot is sampled by direction, never by UV) and
/// not `landscape_diffuse` (always wraps, Note LX5).
pub fn qualifies(job: &ResolvedJob) -> bool {
    job.profile.mips.edge == MipEdge::Auto
        && !matches!(
            job.profile.subtype,
            Subtype::Cubemap | Subtype::LandscapeDiffuse
        )
        && job.cube.is_none()
}

/// The scan key of an output (N2): the game path of its final output path, from the last `textures` folder in it (as
/// `discover::game_path` reads a path with no root below it), with the `.dds` extension, folded per Note BF. Read from
/// the output alone, so an output path the GUI chose under the export folder, or one outside the plan's output root,
/// keys the same in the engine and in the GUI's request filter.
// shortcut: a `textures` folder nested inside the game path keys from the inner one; read the export root if that
// layout shows up.
pub fn edge_key(job: &ResolvedJob) -> Option<String> {
    let name = Path::new(job.output.file_name()?);
    let mut key = crate::discover::game_path(&job.output, name);
    if !key.ends_with(".dds") {
        key = Path::new(&key).with_extension("dds").to_str()?.to_string();
    }
    Some(key)
}

/// The one value that says what the evidence says on both axes, which is all `[files] mips.edge` can hold. `None`
/// when the axes differ or one is undecided.
pub fn recordable(e: &EdgeEvidence) -> Option<MipEdge> {
    match (e.u_wrap, e.v_wrap) {
        (Some(true), Some(true)) => Some(MipEdge::Wrap),
        (Some(false), Some(false)) => Some(MipEdge::Clamp),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CubeLayout, Target};
    use crate::policy::JobStatus;

    fn job(game: &str, out: &str, st: Subtype, edge: MipEdge, cube: bool) -> ResolvedJob {
        let mut profile = crate::presets::PresetRegistry::builtin()
            .unwrap()
            .base_profile(Target::Cs, st);
        profile.mips.edge = edge;
        ResolvedJob {
            input: game.into(),
            output: out.into(),
            game_path: game.into(),
            set_key: String::new(),
            profile,
            provenance: Default::default(),
            suggestions: vec![],
            warnings: vec![],
            status: JobStatus::Ready,
            suffix_alias: None,
            source: None,
            pack: None,
            bake: None,
            derive: None,
            shader: None,
            cube: cube.then(|| crate::cube::CubeJob {
                layout: CubeLayout::Faces,
                sources: vec![],
            }),
            fill: None,
            unknown_suffix: false,
            format_from_preset: false,
            bc1_alpha_before_storage: None,
            read_by_non_pbr: false,
            hdr_source: false,
            opaque_alpha: false,
            data_alpha: false,
            offer: Default::default(),
        }
    }

    #[test]
    fn only_auto_non_cube_non_landscape_outputs_qualify_and_key_by_folded_game_path() {
        // The key is the output's own path (`B/wall_d`, the name the meshes reference), not the source file's.
        let auto = job(
            "textures/A/Wall.png",
            "out/Textures/B/Wall_D.dds",
            Subtype::Diffuse,
            MipEdge::Auto,
            false,
        );
        let wrap = job(
            "textures/A/B.png",
            "b.dds",
            Subtype::Diffuse,
            MipEdge::Wrap,
            false,
        );
        let cube = job(
            "textures/A/B.png",
            "b.dds",
            Subtype::Diffuse,
            MipEdge::Auto,
            true,
        );
        let land = job(
            "textures/A/B.png",
            "b.dds",
            Subtype::LandscapeDiffuse,
            MipEdge::Auto,
            false,
        );
        assert!(qualifies(&auto));
        assert!(!qualifies(&wrap) && !qualifies(&cube) && !qualifies(&land));
        assert_eq!(edge_key(&auto).as_deref(), Some("textures/b/wall_d.dds"));
        let e = |u, v| EdgeEvidence {
            u_wrap: u,
            v_wrap: v,
        };
        assert_eq!(recordable(&e(Some(true), Some(true))), Some(MipEdge::Wrap));
        assert_eq!(
            recordable(&e(Some(false), Some(false))),
            Some(MipEdge::Clamp)
        );
        assert_eq!(recordable(&e(Some(true), Some(false))), None);
        assert_eq!(recordable(&e(Some(true), None)), None);
        assert_eq!(recordable(&e(None, None)), None);
    }
}
