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

/// The scan key of an output (N2): the game path of its final output path, with the `.dds` extension, folded per Note
/// BF. Read from the output's path and the job's game path, so an output path the GUI chose under the export folder, or
/// one outside the plan's output root, keys the same in the engine and in the GUI's request filter. Of several
/// `textures` folders it starts at the one the job's game path starts at (Note SD5), counted from the file up, so a
/// `textures` folder above the export folder is never counted; a path with fewer of them keys from its last.
pub fn edge_key(job: &ResolvedJob) -> Option<String> {
    let textures = |c: &str| c.eq_ignore_ascii_case("textures");
    let nested = job.game_path.split('/').filter(|c| textures(c)).count();
    let start = (job.output.components().rev())
        .enumerate()
        .filter(|(_, c)| c.as_os_str().to_str().is_some_and(textures))
        .nth(nested.saturating_sub(1));
    let mut key = match start {
        Some((from_end, _)) => {
            let skip = job.output.components().count() - from_end - 1;
            let tail: std::path::PathBuf = job.output.components().skip(skip).collect();
            tail.to_str()?.replace('\\', "/").to_ascii_lowercase()
        }
        None => crate::discover::game_path(&job.output, Path::new(job.output.file_name()?)),
    };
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

    /// L222: with two `textures` folders, the key starts at the one the path in the game starts at.
    #[test]
    fn a_nested_textures_folder_keys_as_the_path_in_the_game_does() {
        let key = |game: &str, out: &str| {
            edge_key(&job(game, out, Subtype::Diffuse, MipEdge::Auto, false)).unwrap()
        };
        assert_eq!(
            key(
                "textures/mod/textures/a/wall.png",
                "out/Textures/mod/Textures/a/wall.dds"
            ),
            "textures/mod/textures/a/wall.dds"
        );
        // A `textures` folder above the export folder is not counted.
        assert_eq!(
            key("textures/a/wall.png", "x/textures/out/textures/a/wall.dds"),
            "textures/a/wall.dds"
        );
        // An output path the user chose with fewer of them keys from its last.
        assert_eq!(
            key(
                "textures/mod/textures/a/wall.png",
                "out/textures/b/wall.dds"
            ),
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
