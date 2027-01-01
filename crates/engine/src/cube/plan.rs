//! Batch planning of cube jobs (cubemap support v1, DECISIONS DS8): six face files merge into one job, and a single
//! cross, strip or cube DDS gets its layout or a not-a-cube-source verdict.
use super::{CubeJob, CubeSource, FACES};
use crate::api::SkippedFile;
use crate::codes::{Code, Warning};
use crate::config::{CubeLayout, Subtype};
use crate::group::fold;
use crate::policy::{cube_layout_of, JobStatus, ResolvedJob};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What a cube source is, as the refusal message and the GUI name it (Note GU2).
pub const CUBE_SOURCES: &str = "six faces, a cross or a strip";

/// A trailing face tag (`_posx` .. `_negz`, `_px` .. `_nz`, ASCII case-insensitive): the stem without it and the
/// face index (+X -X +Y -Y +Z -Z).
pub fn face_tag(stem: &str) -> Option<(&str, usize)> {
    const TAGS: [(&str, &str); 6] = [
        ("_posx", "_px"),
        ("_negx", "_nx"),
        ("_posy", "_py"),
        ("_negy", "_ny"),
        ("_posz", "_pz"),
        ("_negz", "_nz"),
    ];
    let bytes = stem.as_bytes();
    TAGS.iter().enumerate().find_map(|(k, (long, short))| {
        [long, short]
            .into_iter()
            .find(|t| {
                bytes.len() > t.len()
                    && bytes[bytes.len() - t.len()..].eq_ignore_ascii_case(t.as_bytes())
            })
            .map(|t| (&stem[..stem.len() - t.len()], k))
    })
}

/// The loaded size and cube-DDS flag of each planned input (from its analysis), by path.
pub type InputFacts = BTreeMap<PathBuf, (u32, u32, bool)>;

/// `Error > Blocked > Unresolved > Ready`, codes, reasons and needs united.
fn merge<'a>(all: impl IntoIterator<Item = &'a JobStatus>) -> JobStatus {
    fn add<T: PartialEq + Clone>(to: &mut Vec<T>, from: &[T]) {
        for x in from {
            if !to.contains(x) {
                to.push(x.clone());
            }
        }
    }
    let (mut err, mut blk, mut why, mut need) =
        (None::<Vec<Code>>, None::<Vec<Code>>, None, vec![]);
    for s in all {
        match s {
            JobStatus::Error { codes } => add(err.get_or_insert_with(Vec::new), codes),
            JobStatus::Blocked { codes } => add(blk.get_or_insert_with(Vec::new), codes),
            JobStatus::Unresolved { reasons, needs } => {
                add(why.get_or_insert_with(Vec::new), reasons);
                add(&mut need, needs);
            }
            _ => {}
        }
    }
    match (err, blk, why) {
        (Some(codes), _, _) => JobStatus::Error { codes },
        (_, Some(codes), _) => JobStatus::Blocked { codes },
        (_, _, Some(reasons)) => JobStatus::Unresolved {
            reasons,
            needs: need,
        },
        _ => JobStatus::Ready,
    }
}

pub(crate) fn plan_single(j: &mut ResolvedJob, layout: Option<CubeLayout>, w: u32, h: u32) {
    let verdict = match layout {
        None => JobStatus::Unresolved {
            reasons: vec![format!(
                "not a cube source: {w}x{h} is not {CUBE_SOURCES}. Change this file's type.{}",
                if w == 2 * h {
                    " 3.0 no longer reads panoramas: convert it to six faces, a cross or a strip first."
                } else {
                    ""
                }
            )],
            needs: vec![crate::policy::Need::CubeLayout],
        },
        Some(l) if !super::layout::fits(l, w, h) => {
            let msg = if l == CubeLayout::Faces {
                "cubemap.layout faces is six separate files, not one image".to_string()
            } else {
                format!(
                    "{} layout does not fit {w}x{h}",
                    format!("{l:?}").to_lowercase()
                )
            };
            j.warnings.push(Warning::new(Code::CubeFaces, msg));
            JobStatus::Error {
                codes: vec![Code::CubeFaces],
            }
        }
        Some(l) => {
            j.cube = Some(CubeJob {
                layout: l,
                sources: vec![CubeSource {
                    path: j.input.clone(),
                    stamp: j.source,
                    face: None,
                }],
            });
            JobStatus::Ready
        }
    };
    j.status = merge([&j.status, &verdict]);
}

/// The '/'-separated game path `p` with the face tag cut from its file stem (the extension kept).
fn untagged(p: &str) -> String {
    let (dir, name) = p.split_at(p.rfind('/').map_or(0, |i| i + 1));
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    match face_tag(stem) {
        Some((base, _)) if ext.is_empty() => format!("{dir}{base}"),
        Some((base, _)) => format!("{dir}{base}.{ext}"),
        None => p.to_string(),
    }
}

/// Merge each set of six `Cubemap` face files (`x_posx` .. `x_negz`, same output folder) into one job, give each
/// other `Cubemap` job its one-file layout, and skip (IN-DUPLICATE) a merged cube whose output another job writes.
/// Runs after pass 1 and the 6c re-resolve, before packing. `lost` gets the cube's path for each face skipped with its
/// cube, since the skip has the face's own output, which its events are keyed by.
pub fn plan_cubes(
    facts: &InputFacts,
    jobs: &mut Vec<ResolvedJob>,
    skipped: &mut Vec<SkippedFile>,
    mut lost: Option<&mut BTreeMap<PathBuf, PathBuf>>,
) {
    let size = |j: &ResolvedJob| facts.get(&j.input).copied().unwrap_or((0, 0, false));
    let mut groups: BTreeMap<(String, String), Vec<(usize, usize)>> = BTreeMap::new();
    let mut singles = vec![];
    for (i, j) in jobs.iter().enumerate() {
        if j.profile.subtype != Subtype::Cubemap {
            continue;
        }
        let (w, h, dds_cube) = size(j);
        let tags = j
            .shader
            .as_ref()
            .is_none_or(|p| p.shader.builtin().is_some());
        let layout = cube_layout_of(&j.profile, tags.then_some(&j.input), dds_cube, (w, h));
        let stem = tags.then(|| j.output.file_stem()?.to_str()).flatten();
        match (layout, stem.and_then(face_tag)) {
            (Some(CubeLayout::Faces), Some((base, face))) => {
                let dir = fold(j.output.parent().unwrap_or(Path::new("")));
                groups
                    .entry((dir, base.to_lowercase()))
                    .or_default()
                    .push((i, face));
            }
            _ => singles.push((i, layout)),
        }
    }
    for (i, layout) in singles {
        let j = &mut jobs[i];
        let (w, h, _) = size(j);
        plan_single(j, layout, w, h);
    }

    // One merged job per face group, at the place of its first member; the group's inputs, for a skip.
    let mut merged: BTreeMap<usize, (ResolvedJob, Vec<usize>)> = BTreeMap::new();
    let mut members: BTreeSet<usize> = BTreeSet::new();
    for group in groups.into_values() {
        let first = group[0].0;
        let mut by_face: [Vec<usize>; 6] = Default::default();
        for &(i, f) in &group {
            by_face[f].push(i);
        }
        let missing: Vec<&str> = (0..6)
            .filter(|&f| by_face[f].is_empty())
            .map(|f| FACES[f])
            .collect();
        let fault = if let Some(f) = (0..6).find(|&f| by_face[f].len() > 1) {
            Some(format!("two files for {}", FACES[f]))
        } else if !missing.is_empty() {
            Some(format!("missing {}", missing.join(", ")))
        } else {
            let one: [usize; 6] = std::array::from_fn(|f| by_face[f][0]);
            let dims = one.map(|i| size(&jobs[i]));
            // Note SD2: which faces a tag turned is no setting.
            let sha = |i: usize| {
                let mut p = jobs[i].profile.clone();
                p.source_reread = false;
                crate::manifest::profile_sha256(&p).ok()
            };
            if let Some(f) = (0..6).find(|&f| dims[f].0 != dims[f].1) {
                let (w, h, _) = dims[f];
                Some(format!("{} is not square ({w}x{h})", FACES[f]))
            } else if dims.iter().any(|d| d.0 != dims[0].0) {
                Some("faces differ in size".to_string())
            } else if one.iter().any(|&i| sha(i) != sha(one[0])) {
                Some("faces resolve to different settings".to_string())
            } else {
                None
            }
        };
        let base = match &fault {
            None => by_face[0][0],
            Some(_) => first,
        };
        let mut job = jobs[base].clone();
        job.profile.source_reread = false;
        if let Some((stem, _)) = job
            .output
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(face_tag)
        {
            job.output.set_file_name(format!("{stem}.dds"));
        }
        job.game_path = untagged(&job.game_path);
        let mut ids: Vec<usize> = group.iter().map(|g| g.0).collect();
        members.extend(&ids);
        match fault {
            Some(msg) => {
                job.warnings.push(Warning::new(Code::CubeFaces, msg));
                job.status = JobStatus::Error {
                    codes: vec![Code::CubeFaces],
                };
                // Each other face ends here, so every discovered file gets a terminal event.
                let lead = jobs[first]
                    .input
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                for &i in &ids[1..] {
                    skipped.push(SkippedFile {
                        path: jobs[i].input.clone(),
                        output: jobs[i].output.clone(),
                        set: Some(jobs[i].set_key.clone()),
                        code: Some(Code::CubeFaces),
                        reason: format!("part of {lead}'s cube set"),
                    });
                }
                ids.truncate(1);
                // The lead file only, so the run reports it consumed into the cube's (untagged) output.
                job.cube = Some(CubeJob {
                    layout: CubeLayout::Faces,
                    sources: vec![CubeSource {
                        path: job.input.clone(),
                        stamp: job.source,
                        face: Some(group[0].1),
                    }],
                });
            }
            None => {
                job.status = merge(by_face.iter().map(|v| &jobs[v[0]].status));
                // The other faces' warnings that explain a merged Error or Blocked code.
                if let JobStatus::Error { codes } | JobStatus::Blocked { codes } = &job.status {
                    for v in &by_face[1..] {
                        for w in &jobs[v[0]].warnings {
                            if codes.contains(&w.code) && !job.warnings.contains(w) {
                                job.warnings.push(w.clone());
                            }
                        }
                    }
                }
                // Note SD4: a swizzled alpha that any face loses is lost in the cube.
                let lost = |w: &&Warning| w.code == Code::LossAlphaSwizzle;
                if !job.warnings.iter().any(|w| lost(&w)) {
                    let any = by_face
                        .iter()
                        .find_map(|v| jobs[v[0]].warnings.iter().find(lost));
                    job.warnings.extend(any.cloned());
                }
                job.cube = Some(CubeJob {
                    layout: CubeLayout::Faces,
                    sources: (0..6)
                        .map(|f| CubeSource {
                            path: jobs[by_face[f][0]].input.clone(),
                            stamp: jobs[by_face[f][0]].source,
                            face: Some(f),
                        })
                        .collect(),
                });
            }
        }
        merged.insert(first, (job, ids));
    }
    if merged.is_empty() {
        return;
    }

    // A merged output was never a discovered file, so `duplicate_outputs_with` could not see it collide.
    let mut cubes = BTreeMap::new();
    let mut clash = BTreeSet::new();
    for (&i, (j, _)) in &merged {
        if let Some(other) = cubes.insert(fold(&j.output), i) {
            clash.extend([other, i]);
        }
    }
    for (i, j) in jobs.iter().enumerate() {
        if !members.contains(&i) {
            if let Some(&other) = cubes.get(&fold(&j.output)) {
                clash.extend([other, i]);
            }
        }
    }
    // Skips follow job order, then face discovery order. Each names the file's own output.
    for &i in &clash {
        let (job, ids, cube) = match merged.get(&i) {
            Some((j, ids)) => (j, ids.as_slice(), true),
            None => (&jobs[i], std::slice::from_ref(&i), false),
        };
        for &k in ids {
            let f = &jobs[k];
            if let (true, Some(lost)) = (cube, lost.as_deref_mut()) {
                lost.insert(f.input.clone(), job.output.clone());
            }
            skipped.push(SkippedFile {
                path: f.input.clone(),
                output: f.output.clone(),
                set: Some(job.set_key.clone()),
                code: Some(Code::InDuplicate),
                reason: "two inputs map to one output; exclude one".into(),
            });
        }
    }
    *jobs = std::mem::take(jobs)
        .into_iter()
        .enumerate()
        .filter_map(|(i, j)| {
            if clash.contains(&i) {
                None
            } else if let Some((m, _)) = merged.remove(&i) {
                Some(m)
            } else {
                (!members.contains(&i)).then_some(j)
            }
        })
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untagged_cuts_the_stem_tag_only() {
        assert_eq!(
            untagged("textures/a/chrome_e_posx.png"),
            "textures/a/chrome_e.png"
        );
        assert_eq!(untagged("sky_NZ"), "sky");
        assert_eq!(untagged("a_px/x.png"), "a_px/x.png");
    }

    #[test]
    fn merge_ranks_error_blocked_unresolved() {
        let u = JobStatus::Unresolved {
            reasons: vec!["r".into()],
            needs: vec![],
        };
        let b = JobStatus::Blocked {
            codes: vec![Code::DimNpot],
        };
        assert_eq!(merge([&JobStatus::Ready, &u, &u]), u);
        assert_eq!(merge([&u, &b]), b);
        assert_eq!(merge([&JobStatus::Ready]), JobStatus::Ready);
    }
}
