//! What the scanned meshes say about a texture's sampler clamp mode (Note NR9). The GUI reads it from the scan and
//! sends it on `BatchRequest::edge_evidence`; the planner puts it on the profile of an `mips.edge = auto` output, where
//! `mips::resolve_edges` lets it beat the seam ratio.

use crate::config::{MipEdge, Subtype};
use crate::policy::ResolvedJob;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Per axis: `Some(true)` the meshes wrap it, `Some(false)` they clamp it, `None` they disagree. U is across, V down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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

/// The scan key of an output (N2): the game path of its final output path, with the `.dds` extension, folded per Note
/// BF. `discover::game_path` reads it with `export`, the export folder, as the root, so it picks the `textures` folder
/// as discovery picks a source's: the first below the export folder, else the last one (Note SD5). The engine and the
/// GUI's request filter both key with this.
pub fn edge_key(job: &ResolvedJob, export: &Path) -> Option<String> {
    let name = Path::new(job.output.file_name()?);
    let below = job.output.strip_prefix(export).unwrap_or(name);
    let mut key = crate::discover::game_path(&job.output, below);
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

    fn job(game: &str, out: &str, st: Subtype, edge: MipEdge, cube: bool) -> ResolvedJob {
        let mut profile = crate::presets::PresetRegistry::builtin()
            .unwrap()
            .base_profile(Target::Cs, st);
        profile.mips.edge = edge;
        ResolvedJob {
            cube: cube.then(|| crate::cube::CubeJob {
                layout: CubeLayout::Faces,
                sources: vec![],
            }),
            ..ResolvedJob::ready_job(game, out, game, "", profile)
        }
    }

    /// L222: the key is the output's path below the export folder, its `textures` folder picked as discovery picks a
    /// source's. A rename can add a `textures` folder or take one away; for a path with a `textures` folder below the export
    /// folder, one above it never counts.
    #[test]
    fn the_key_reads_the_output_below_the_export_folder() {
        let key = |game: &str, out: &str| {
            edge_key(
                &job(game, out, Subtype::Diffuse, MipEdge::Auto, false),
                Path::new("D:/textures/export"),
            )
            .unwrap()
        };
        assert_eq!(
            key(
                "textures/a/wall.png",
                "D:/textures/export/Textures/mod/Textures/a/wall.dds"
            ),
            "textures/mod/textures/a/wall.dds"
        );
        assert_eq!(
            key(
                "textures/pbr/mod/textures/a/wall.png",
                "D:/textures/export/textures/pbr/b/wall.dds"
            ),
            "textures/pbr/b/wall.dds"
        );
        // Outside the export folder, as a path alone: from the last one.
        assert_eq!(
            key("textures/a/wall.png", "E:/textures/x/textures/b/wall.dds"),
            "textures/b/wall.dds"
        );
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
        assert_eq!(
            edge_key(&auto, Path::new("out")).as_deref(),
            Some("textures/b/wall_d.dds")
        );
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
