//! Resize (spec §5.4 step 6, Note FM29): every texture with mips is written at a power-of-two size ([`pot_dims`]),
//! then `resize = half | quarter | eighth` halves it down to `resize_floor` ([`shrink`]). A texture with
//! `mips.levels = "none"` keeps its own size, at a multiple of 4 in a block format, and still shrinks. A growing axis is
//! first enlarged by linear interpolation ([`enlarge`]); a shrinking one uses the down path, in the content's domain and
//! with the mip filter. Alpha is always the area-exact box; RGB is the box too unless [`mips::effective_filter`] gives tent, Mitchell or
//! Kaiser. A Kaiser down path clamps RGB to each texel's footprint in the grown image before the domain clamp, a
//! Mitchell one never does (Note NQ3). Roughness is resized on r², alpha-weighted colour on area × alpha,
//! exactly as the box chain does. Normals are not renormalised here (that is `base_level`'s job). A dual-vector normal
//! (`Domain::DualVector`) takes its own path, [`crate::dual_vector::resize`].
use crate::config::{MipFilter, MipKeyword, MipLevels, Profile, ResizeMode};
use crate::filter::AxisEdge;
use crate::image::Rgba32F;
use crate::mips;
use crate::ops::{Domain, Work};
use crate::profile::{self, Stage as Timing};
use rayon::prelude::*;
use std::collections::HashMap;

pub use texcore::image::pot_dims;

/// `half`, `quarter` and `eighth` halve both sides (integer division, never below 1) up to 1, 2 or 3 times, each
/// time only while the longer side / 2 stays at or above `floor`, so the shape never changes.
pub fn shrink((mut w, mut h): (u32, u32), mode: ResizeMode, floor: u32) -> (u32, u32) {
    let times = match mode {
        ResizeMode::None => 0,
        ResizeMode::Half => 1,
        ResizeMode::Quarter => 2,
        ResizeMode::Eighth => 3,
    };
    for _ in 0..times {
        if w.max(h) / 2 < floor {
            break;
        }
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
    }
    (w, h)
}

/// A texture that isn't written at a power of two: `mips.levels = "none"` (menu and sky art) skips [`pot_dims`].
pub fn pot_exempt(p: &Profile) -> bool {
    p.mips.levels == MipLevels::Keyword(MipKeyword::None)
}

/// The size Preprocess writes: [`pot_dims`] unless `mips.levels = "none"`, then [`shrink`]. A cube is sized by
/// `cubemap.face_size` (`cube::layout::face_size`), so its source keeps its size here. With a planned
/// `resize_reference` (Note FM44) the map is instead halved, as `shrink` halves, while its longer side is above the
/// reference's longer side after the same power-of-two step and `shrink`; `[0, 0]` (no single map in the slot)
/// falls back to the map's own size, as `self` (ruling T28B-f). In a block format an exempt texture's sides are then
/// rounded up to a multiple of 4, which Direct3D 11 needs to load it (Note RM1).
pub fn target_dims(dims: (u32, u32), p: &Profile) -> (u32, u32) {
    target_dims_with(dims, p, pot_exempt(p))
}

/// [`target_dims`] with `exempt` in place of the profile's own [`pot_exempt`].
pub(crate) fn target_dims_with(dims: (u32, u32), p: &Profile, exempt: bool) -> (u32, u32) {
    let (w, h) = unaligned_dims(dims, p, exempt);
    let up = |side: u32| side.next_multiple_of(4);
    // Only an exempt one: a small texture with mips stays the 2x4 that DIM-SMALL blocks.
    if !exempt || !p.format.is_block() {
        return (w, h);
    }
    if p.subtype.is_cubemap() {
        (w, h)
    } else if p.subtype.is_complex_grass() {
        // `grass::build` sizes each half on its own.
        (up(w), 2 * up(h.div_ceil(2)))
    } else {
        (up(w), up(h))
    }
}

/// Whether Direct3D 11 loads a `dims` texture of `p`'s format (Note RM1). An output of 3.6 or earlier can have another size.
pub(crate) fn loads(dims: (u32, u32), p: &Profile) -> bool {
    !p.format.is_block() || (dims.0 % 4, dims.1 % 4) == (0, 0)
}

/// Whether [`target_dims`] rounds a `dims` source up to the multiple of 4 its block format needs (Note RM1).
pub(crate) fn is_block_aligned(dims: (u32, u32), p: &Profile) -> bool {
    target_dims(dims, p) != unaligned_dims(dims, p, pot_exempt(p))
}

fn unaligned_dims(dims: (u32, u32), p: &Profile, exempt: bool) -> (u32, u32) {
    if p.subtype.is_cubemap() {
        return dims;
    }
    let pot = |d| if exempt { d } else { pot_dims(d) };
    let (mut w, mut h) = pot(dims);
    match p.resize_reference {
        None | Some((0, _) | (_, 0)) => shrink((w, h), p.resize, p.resize_floor),
        Some(r) => {
            let (rw, rh) = shrink(pot(r), p.resize, p.resize_floor);
            while w.max(h) > rw.max(rh) && w.max(h) / 2 >= p.resize_floor {
                (w, h) = ((w / 2).max(1), (h / 2).max(1));
            }
            (w, h)
        }
    }
}

/// A set size reference must actually supply a map in that slot.
pub(crate) fn reference_slot(j: &crate::policy::ResolvedJob) -> Option<u8> {
    j.profile
        .subtype
        .txst_slot()
        .filter(|_| j.offer.extra.is_none() && crate::pack::plan::refused_name(j).is_none())
}

/// Note FM44: sets every job's `resize_reference` from its `resize_relative_to`, once the plan's jobs are final.
/// `source` is a job's source size (a packed or derived job's sources' common size). A slot is read only with a
/// `resize` mode and when it is not the map's own slot (relative to itself is the self rule); with no single map in
/// the slot the reference is `[0, 0]`, the map is resized from its own size and gets RESIZE-NO-REFERENCE. A relative
/// job's DIM-RESIZED is recomputed; a `self` job's warnings are left as `check_profile` made them.
/// `kept` is each set's skipped `.dds` colour member (set key, header size; Note NS19): it is the slot-1 map of a set
/// with no slot-1 job.
pub(crate) fn plan_references(
    jobs: &mut [crate::policy::ResolvedJob],
    kept: impl IntoIterator<Item = (String, Option<(u32, u32)>)>,
    source: impl Fn(&crate::policy::ResolvedJob) -> Option<(u32, u32)>,
) {
    use crate::codes::{Code, Warning};
    use crate::pack::plan::refused_name;
    // A cube is sized by `cubemap.face_size`, as `target_dims` says (ruling FR-c).
    let slot_of = |p: &Profile| {
        p.resize_relative_to.slot().filter(|&n| {
            !p.resize.is_none() && !p.subtype.is_cubemap() && p.subtype.txst_slot() != Some(n)
        })
    };
    let mut in_slot: HashMap<(&str, u8), Vec<&crate::policy::ResolvedJob>> = HashMap::new();
    if jobs.iter().any(|j| slot_of(&j.profile).is_some()) {
        // Note PY7: a recipe that failed writes nothing in its slot, and its job has only the first source's size.
        for j in jobs.iter() {
            if let Some(n) = reference_slot(j) {
                in_slot.entry((&j.set_key, n)).or_default().push(j);
            }
        }
    }
    // By set key: how many kept files stand for slot 1, and the size of the first (read only when it is the only one).
    let mut kept_in: HashMap<String, (usize, Option<(u32, u32)>)> = HashMap::new();
    for (set, dims) in kept {
        kept_in.entry(set).or_insert((0, dims)).0 += 1;
    }
    let refs: Vec<Option<(u32, u32, usize)>> = jobs
        .iter()
        .map(|j| {
            let n = slot_of(&j.profile).filter(|_| refused_name(j).is_none())?;
            let maps = in_slot
                .get(&(j.set_key.as_str(), n))
                .map_or(&[][..], Vec::as_slice);
            // Note NS19: a kept `.dds` colour member stands for slot 1 only when no job is in it, so a PNG beside a
            // kept DDS keeps its own reference.
            let (count, size) = match maps {
                [one] => (1, source(one)),
                [] if n == 1 => kept_in.get(&j.set_key).copied().unwrap_or((0, None)),
                _ => (maps.len(), None),
            };
            let (w, h) = size.filter(|_| count == 1).unwrap_or((0, 0));
            Some((w, h, count))
        })
        .collect();
    for (j, r) in jobs.iter_mut().zip(refs) {
        j.profile.resize_reference = r.map(|(w, h, _)| (w, h));
        let Some((w, h, maps)) = r else {
            continue;
        };
        let n = j.profile.resize_relative_to.slot().unwrap_or(0);
        if (w, h) == (0, 0) {
            let what = match maps {
                0 => "no map".to_string(),
                1 => "a map whose size could not be read".to_string(),
                _ => format!("{maps} maps"),
            };
            j.warnings.push(
                Warning::new(
                    Code::ResizeNoReference,
                    format!(
                        "resize_relative_to = \"slot{n}\": the set has {what} in slot {n}, so this map was resized from its own size"
                    ),
                )
                .with_data(serde_json::json!({ "slot": n, "maps": maps })),
            );
        }
        if let Some(src) = source(j) {
            j.warnings.retain(|w| w.code != Code::DimResized);
            let to = target_dims(src, &j.profile);
            crate::policy::refresh_coverage_notice(&mut j.warnings, src, to, &j.profile);
            j.warnings
                .extend(crate::policy::resized_warning(src, to, &j.profile));
        }
    }
}

/// One axis resampled to `n` texels by linear interpolation, texel-centre aligned; past the ends the taps clamp or
/// wrap by `edge`.
fn lerp_axis(img: &Rgba32F, n: u32, along_x: bool, edge: AxisEdge) -> Rgba32F {
    let (w, h) = (img.width, img.height);
    let len = if along_x { w } else { h };
    if n == len {
        return img.clone();
    }
    let last = f64::from(len - 1);
    let taps: Vec<(u32, u32, f32)> = (0..n)
        .map(|i| {
            let s = (f64::from(i) + 0.5) * f64::from(len) / f64::from(n) - 0.5;
            match edge {
                AxisEdge::Clamp => {
                    let s = s.clamp(0.0, last);
                    let i0 = s.floor() as u32;
                    (i0, (i0 + 1).min(len - 1), (s - f64::from(i0)) as f32)
                }
                AxisEdge::Wrap => {
                    let f = s.floor();
                    let i0 = f.rem_euclid(f64::from(len)) as u32;
                    (i0, (i0 + 1) % len, (s - f) as f32)
                }
            }
        })
        .collect();
    let (ow, oh) = if along_x { (n, h) } else { (w, n) };
    let mut out = Rgba32F::new(ow, oh, [0.0; 4]);
    let rows = out.px.par_chunks_mut(ow as usize).enumerate();
    let interpolate = |(y, row): (usize, &mut [[f32; 4]])| {
        let y = y as u32;
        for (x, o) in (0..ow).zip(row) {
            let (a, b, t) = if along_x {
                let (i0, i1, t) = taps[x as usize];
                (img.at(i0, y), img.at(i1, y), t)
            } else {
                let (i0, i1, t) = taps[y as usize];
                (img.at(x, i0), img.at(x, i1), t)
            };
            *o = std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t);
        }
    };
    profile::for_each_row(rows, Timing::ResizeRows, interpolate);
    out
}

/// `img` enlarged to `to` (each side ≥ the source's) by linear interpolation on all four channels; with `weighted`,
/// RGB is interpolated premultiplied by alpha, and where the interpolated alpha is 0 the plain RGB is kept. `edges`
/// (across, down) say whether each axis clamps or wraps past its ends (Note NS17). Cost: allocates a tap table and
/// one image per axis; no per-texel allocation.
pub(crate) fn enlarge(
    img: &Rgba32F,
    to: (u32, u32),
    weighted: bool,
    edges: (AxisEdge, AxisEdge),
) -> Rgba32F {
    // An axis that keeps its size is skipped: `lerp_axis` would clone the whole image for it.
    let lerp = |src: &Rgba32F| match (to.0 != src.width, to.1 != src.height) {
        (true, true) => lerp_axis(&lerp_axis(src, to.0, true, edges.0), to.1, false, edges.1),
        (true, false) => lerp_axis(src, to.0, true, edges.0),
        (false, true) => lerp_axis(src, to.1, false, edges.1),
        (false, false) => src.clone(),
    };
    if !weighted {
        return lerp(img);
    }
    let mut pm = img.clone();
    for px in &mut pm.px {
        for c in 0..3 {
            px[c] *= px[3];
        }
    }
    let mut out = lerp(&pm);
    let plain = lerp(img);
    for (o, q) in out.px.iter_mut().zip(&plain.px) {
        if o[3] > 0.0 {
            for c in 0..3 {
                o[c] /= o[3];
            }
        } else {
            o[..3].copy_from_slice(&q[..3]);
        }
    }
    out
}

/// Resize `work.img` to [`target_dims`] (a no-op when the size already fits): growing axes are enlarged first,
/// shrinking ones then take the down path.
pub fn resize_work(work: &mut Work, p: &Profile) {
    let (w, h) = (work.img.width, work.img.height);
    let to = target_dims((w, h), p);
    if to == (w, h) {
        return;
    }
    if let Domain::DualVector(dv) = work.domain {
        let edges = mips::resolve_edges(&work.img, p);
        work.img = crate::dual_vector::resize(&work.img, to, edges, dv);
        return;
    }
    // Resolve auto edges separately. The scalar pair must not see the normal's
    // seam, and the normal must see XYZ, including its reconstructed Z.
    let normal = p.subtype.info().normal_ag().then(|| {
        let normals = crate::dual_vector::ag_normals(&work.img);
        for px in &mut work.img.px {
            px[1] = 0.;
            px[3] = 1.;
        }
        let edges = mips::resolve_edges(&normals, p);
        crate::dual_vector::resize_vector(&normals, to, edges)
    });
    let weighted = mips::weighted_rgb(work, p);
    let filt = mips::effective_filter(work, p);
    match work.squared_roughness {
        Some(mips::RED_ROUGHNESS) => {
            for px in &mut work.img.px {
                px[0] *= px[0];
            }
        }
        Some(rules) => {
            for px in &mut work.img.px {
                *px = mips::square_lanes(*px, rules);
            }
        }
        None => {}
    }
    let grown = (to.0.max(w), to.1.max(h));
    if grown != (w, h) {
        // Note NS17: the source's own edges; the down path resolves the grown image's again (LX5).
        let edges = mips::resolve_edges(&work.img, p);
        work.img = enlarge(&work.img, grown, weighted, edges);
    }
    let down = grown != to;
    if down {
        // Alpha (and RGB for box) is the area-exact box; `filt` is box, tent or Kaiser while `weighted`.
        let mut out = mips::area_resample(&work.img, to, weighted);
        if filt != MipFilter::Box {
            // Note LX5: the edges of the grown image the filter reads, resolved once per resize.
            let edges = mips::resolve_edges(&work.img, p);
            let direct = mips::resample_direct(&work.img, to, filt, p, weighted, edges);
            // Note LX4: bounds of the grown, pre-downsample image; the domain clamp below runs after this one.
            if mips::anti_ringing(filt) {
                let (lo, hi) =
                    mips::footprint_bounds(&work.img, to, weighted && p.alpha.keep_hidden_color);
                for (i, (px, d)) in out.px.iter_mut().zip(&direct.px).enumerate() {
                    px[..3].copy_from_slice(&d[..3]);
                    mips::clamp_to_footprint(px, &lo.px[i], &hi.px[i]);
                }
            } else {
                for (px, d) in out.px.iter_mut().zip(&direct.px) {
                    px[..3].copy_from_slice(&d[..3]);
                }
            }
        }
        work.img = out;
    }
    match work.squared_roughness {
        Some(mips::RED_ROUGHNESS) => {
            for px in &mut work.img.px {
                px[0] = px[0].max(0.).sqrt();
            }
        }
        Some(rules) => {
            for px in &mut work.img.px {
                mips::restore_lanes(px, rules, 0.);
            }
        }
        None => {}
    }
    // Only the polyphase pass overshoots (M8).
    if down && filt != MipFilter::Box {
        for px in &mut work.img.px {
            mips::clamp_rgb_filtered(px, work.domain, filt);
        }
    }
    if let Some(n) = normal {
        crate::dual_vector::write_ag(&mut work.img, &n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::*;
    use crate::image::Rgba32F;
    use crate::mips::tests::footprint_clamped;
    use crate::mips::{area_resample, build_chain};
    use crate::ops::preprocess;
    use crate::test_support::{profile, rnd_image, work};

    fn close(a: f32, b: f64) -> bool {
        (f64::from(a) - b).abs() < 1e-6
    }
    /// A half-size job of set `set` measured from `rel`, with the warnings `check_profile` would leave.
    fn relative_job(set: &str, st: Subtype, rel: ResizeRelativeTo) -> crate::policy::ResolvedJob {
        use crate::codes::{Code, Warning};
        let mut profile = profile(st);
        profile.resize = ResizeMode::Half;
        profile.resize_floor = 16;
        profile.resize_relative_to = rel;
        let input = crate::discover::InputFile {
            path: "a.png".into(),
            rel: "a.png".into(),
            game_path: "a".into(),
            output: "a.dds".into(),
            kind: crate::discover::InputKind::Image,
            real_rel: None,
        };
        let status = crate::policy::JobStatus::Ready;
        crate::policy::ResolvedJob {
            warnings: vec![
                Warning::new(Code::DimResized, "from check_profile"),
                Warning::new(Code::DimNpot, "after it"),
            ],
            ..crate::policy::ResolvedJob::from_input(&input, set, profile, status)
        }
    }

    /// Note NS19 at project size: each kept `.dds` is read once for the plan, however many jobs are measured from slot
    /// 1, and each set gets its own file's size. Two kept files in a set, or one whose size is unknown, give none.
    #[test]
    fn kept_references_are_read_once_per_plan() {
        const SETS: u32 = 1000;
        let slot1 = ResizeRelativeTo::Slot1;
        let mut jobs: Vec<_> = (0..SETS)
            .flat_map(|i| {
                let set = format!("x/{i}");
                [Subtype::Normal, Subtype::Rmaos].map(|st| relative_job(&set, st, slot1))
            })
            .collect();
        let reads = std::cell::Cell::new(0);
        let side = |i: u32| 64 + i;
        let kept = (0..SETS)
            .map(|i| (format!("x/{i}"), (i != 7).then(|| (side(i), side(i)))))
            .chain([("x/8".to_string(), Some((32, 32)))])
            .inspect(|_| reads.set(reads.get() + 1));
        let sizes = std::cell::Cell::new(0);
        plan_references(&mut jobs, kept, |_| {
            sizes.set(sizes.get() + 1);
            Some((2048, 2048))
        });
        assert_eq!(reads.get(), SETS + 1);
        assert_eq!(sizes.get(), jobs.len(), "each job's own size, once");
        for (n, j) in jobs.iter().enumerate() {
            let i = n as u32 / 2;
            let want = if i == 7 || i == 8 { 0 } else { side(i) };
            let got = j.profile.resize_reference;
            assert_eq!(got, Some((want, want)), "{}", j.set_key);
            let none = (j.warnings.iter())
                .find(|w| w.code == crate::codes::Code::ResizeNoReference)
                .map(|w| w.data["maps"].clone());
            let maps = (want == 0).then(|| serde_json::json!(i - 6));
            assert_eq!(none, maps, "{}", j.set_key);
        }
    }

    /// Note FM44: `plan_references` leaves a `self` job's warnings alone, even when its source size (a packed job's
    /// common size, a cube's cell) differs from what `check_profile` measured; only a relative job's DIM-RESIZED is
    /// recomputed.
    #[test]
    fn a_self_jobs_dim_resized_is_left_alone() {
        use crate::codes::Code;
        let mut jobs = vec![
            relative_job("x/a", Subtype::Rmaos, ResizeRelativeTo::Own),
            relative_job("x/a", Subtype::Normal, ResizeRelativeTo::Slot6),
        ];
        let before = jobs[0].warnings.clone();
        plan_references(&mut jobs, [], |_| Some((2048, 2048)));
        assert_eq!(jobs[0].warnings, before);
        assert_eq!(jobs[0].profile.resize_reference, None);
        // The relative job in the same pass is recomputed: its DIM-RESIZED now names the source size.
        assert_eq!(jobs[1].profile.resize_reference, Some((2048, 2048)));
        let dim: Vec<_> = jobs[1]
            .warnings
            .iter()
            .filter(|w| w.code == Code::DimResized)
            .collect();
        assert_eq!(dim.len(), 1);
        assert_ne!(dim[0].message, "from check_profile");
    }

    #[test]
    fn sampled_warning_tracks_the_final_relative_size() {
        use crate::codes::{Code, Warning};
        let mut jobs = [
            relative_job("hair", Subtype::Diffuse, ResizeRelativeTo::Slot2),
            relative_job("hair", Subtype::Normal, ResizeRelativeTo::Own),
        ];
        let p = &mut jobs[0].profile;
        p.alpha.policy = AlphaPolicy::Cutout;
        p.mips.levels = MipLevels::Keyword(MipKeyword::None);
        p.mips.coverage_target = CoverageTarget::Sampled;
        let other = Warning::new(Code::CfgKeyIgnored, "other key");
        jobs[0].warnings.push(other.clone());
        for size in [1024, 1024, 512] {
            plan_references(&mut jobs, [], |j| {
                let n = if j.profile.subtype == Subtype::Normal {
                    size
                } else {
                    512
                };
                Some((n, n))
            });
            assert!(jobs[0].warnings.contains(&other));
            let count = jobs[0]
                .warnings
                .iter()
                .filter(|w| {
                    w.code == Code::CfgKeyIgnored && w.message.contains("mips.coverage_target")
                })
                .count();
            assert_eq!(count, usize::from(size == 1024));
        }
    }

    #[test]
    fn shrink_respects_the_floor() {
        for (mode, out) in [
            (ResizeMode::Half, 2048),
            (ResizeMode::Quarter, 1024),
            (ResizeMode::Eighth, 512),
        ] {
            assert_eq!(shrink((4096, 4096), mode, 512).0, out);
            assert_eq!(shrink((1024, 1024), mode, 512).0, 512);
        }
        assert_eq!(shrink((512, 512), ResizeMode::Half, 256).0, 256);
        assert_eq!(shrink((512, 256), ResizeMode::Eighth, 512), (512, 256));
        assert_eq!(shrink((2048, 1), ResizeMode::Quarter, 512), (512, 1));
        assert_eq!(shrink((4096, 4096), ResizeMode::None, 1), (4096, 4096));
    }

    /// Menu and sky art (`mips.levels = "none"`) keeps its own size, and still shrinks; a cube source is never resized
    /// here (its face size decides).
    #[test]
    fn no_mip_textures_keep_their_size() {
        let mut p = profile(Subtype::Diffuse);
        p.mips.levels = MipLevels::Keyword(MipKeyword::None);
        assert_eq!(target_dims((1000, 600), &p), (1000, 600));
        p.resize = ResizeMode::Half;
        p.resize_floor = 256;
        assert_eq!(target_dims((1000, 600), &p), (500, 300));
        assert_eq!(
            target_dims((1000, 600), &profile(Subtype::Diffuse)),
            (1024, 512)
        );
        assert_eq!(
            target_dims((384, 64), &profile(Subtype::Cubemap)),
            (384, 64)
        );
    }

    /// Note RM1. A size with mips stays the power of two that DIM-SMALL judges, 2x4 included.
    #[test]
    fn a_no_mip_block_texture_is_written_at_a_multiple_of_4() {
        let mut p = profile(Subtype::UiSky);
        assert_eq!((p.format, pot_exempt(&p)), (Format::Bc7, true), "premise");
        assert_eq!(target_dims((1002, 602), &p), (1004, 604));
        assert_eq!(target_dims((1000, 600), &p), (1000, 600));
        p.resize = ResizeMode::Half;
        p.resize_floor = 256;
        assert_eq!(target_dims((1000, 604), &p), (500, 304));
        p.resize_reference = Some((500, 302));
        p.resize = ResizeMode::None;
        assert_eq!(target_dims((1000, 604), &p), (500, 304), "a slot's size");
        p.resize_reference = None;
        p.format = Format::Rgba8;
        assert_eq!(target_dims((1002, 602), &p), (1002, 602));
        assert_eq!(target_dims((3, 5), &profile(Subtype::Diffuse)), (2, 4));
    }

    const CLAMP: (AxisEdge, AxisEdge) = (AxisEdge::Clamp, AxisEdge::Clamp);
    const WRAP: (AxisEdge, AxisEdge) = (AxisEdge::Wrap, AxisEdge::Wrap);

    #[test]
    fn enlarge_keeps_a_constant_image_constant() {
        let c = [0.25, 0.5, 0.75, 0.4];
        let img = Rgba32F::new(5, 3, c);
        assert!(enlarge(&img, (8, 4), false, CLAMP)
            .px
            .iter()
            .all(|p| *p == c));
        for p in &enlarge(&img, (8, 4), true, CLAMP).px {
            assert!(p.iter().zip(c).all(|(a, b)| (a - b).abs() < 1e-6), "{p:?}");
        }
        // One axis grows, the other shrinks: 31x20 is written 32x16, still constant.
        let mut w = work(Rgba32F::new(31, 20, c), Domain::LinearLight, true);
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Blend;
        resize_work(&mut w, &p);
        assert_eq!((w.img.width, w.img.height), (32, 16));
        for px in &w.img.px {
            assert!(
                px.iter().zip(c).all(|(a, b)| (a - b).abs() < 1e-5),
                "{px:?}"
            );
        }
    }

    /// Enlarging one axis only gives the same texels as running both axes (the unchanged one is the identity), for
    /// plain and weighted, with zero-alpha texels and both edge treatments.
    #[test]
    fn enlarging_one_axis_matches_the_two_axis_pass() {
        let mut img = rnd_image(5, 3, 11);
        img.px[2][3] = 0.0;
        img.px[7][3] = 0.0;
        for edges in [CLAMP, WRAP] {
            for weighted in [false, true] {
                for to in [(8, 3), (5, 6), (8, 6)] {
                    let both = |src: &Rgba32F| {
                        lerp_axis(&lerp_axis(src, to.0, true, edges.0), to.1, false, edges.1)
                    };
                    let mut want = both(&img);
                    if weighted {
                        let mut pm = img.clone();
                        for px in &mut pm.px {
                            for c in 0..3 {
                                px[c] *= px[3];
                            }
                        }
                        want = both(&pm);
                        for (o, q) in want.px.iter_mut().zip(&both(&img).px) {
                            if o[3] > 0.0 {
                                for c in 0..3 {
                                    o[c] /= o[3];
                                }
                            } else {
                                o[..3].copy_from_slice(&q[..3]);
                            }
                        }
                    }
                    let got = enlarge(&img, to, weighted, edges);
                    assert_eq!((got.width, got.height), (to.0, to.1));
                    let bits = |i: &Rgba32F| -> Vec<[u32; 4]> {
                        i.px.iter().map(|p| p.map(f32::to_bits)).collect()
                    };
                    assert_eq!(bits(&got), bits(&want), "{to:?} weighted {weighted}");
                }
            }
        }
    }

    /// Texel-centre aligned with clamped edges: 0, 1 becomes 0, 0.25, 0.75, 1. Weighted, a transparent texel's colour
    /// does not bleed, and where every tap is transparent the plain colour is kept.
    #[test]
    fn enlarge_is_linear_and_weighted_by_alpha() {
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[1] = [1.0, 1.0, 1.0, 1.0];
        let out = enlarge(&img, (4, 1), false, CLAMP);
        let r: Vec<f32> = out.px.iter().map(|p| p[0]).collect();
        assert_eq!(r, [0.0, 0.25, 0.75, 1.0]);
        img.px[1] = [1.0, 1.0, 1.0, 0.0];
        let out = enlarge(&img, (4, 1), true, CLAMP);
        assert!(out.px[..3].iter().all(|p| p[0] == 0.0), "{:?}", out.px);
        assert_eq!(out.px[3], [1.0, 1.0, 1.0, 0.0]);
        assert!(close(out.px[1][3], 0.75));
    }

    /// Note NS17: Wrap blends the far edge in. Texel 0 sits 0.25 texels before texel 0's centre, so it is three
    /// quarters of the way from texel 1 (wrapped) to texel 0: 1 + (0 - 1) * 0.75 = 0.25; Clamp gives 0.0. The same
    /// holds down a column, where only the down edge shows.
    #[test]
    fn enlarge_with_wrap_blends_the_far_edge() {
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[1] = [1.0, 1.0, 1.0, 1.0];
        let r = |e| -> Vec<f32> {
            enlarge(&img, (4, 1), false, e)
                .px
                .iter()
                .map(|p| p[0])
                .collect()
        };
        assert_eq!(r(WRAP), [0.25, 0.25, 0.75, 0.75]);
        assert_eq!(r(CLAMP)[0], 0.0);
        // Each axis takes its own edge; the image has one row, so only the across edge shows.
        assert_eq!(r((AxisEdge::Wrap, AxisEdge::Clamp)), r(WRAP));
        assert_eq!(r((AxisEdge::Clamp, AxisEdge::Wrap)), r(CLAMP));
        let mut col = Rgba32F::new(1, 2, [0.0, 0.0, 0.0, 1.0]);
        col.px[1] = [1.0, 1.0, 1.0, 1.0];
        let c = |e| -> Vec<f32> {
            enlarge(&col, (1, 4), false, e)
                .px
                .iter()
                .map(|p| p[0])
                .collect()
        };
        assert_eq!(
            c((AxisEdge::Clamp, AxisEdge::Wrap)),
            [0.25, 0.25, 0.75, 0.75]
        );
        assert_eq!(c((AxisEdge::Wrap, AxisEdge::Clamp)), [0.0, 0.25, 0.75, 1.0]);
    }

    /// A guard: a clamped enlarge keeps the bytes it had before it took edges (hash taken on the old code).
    #[test]
    fn enlarge_with_clamp_is_unchanged() {
        let out = enlarge(&rnd_image(3, 2, 7), (5, 4), false, CLAMP);
        let hash = out
            .px
            .iter()
            .flatten()
            .fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
                (h ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3)
            });
        assert_eq!(hash, 5_910_494_635_672_167_307);
    }

    /// Note NS17: a 31x31 gradient written at 32x32 with `mips.edge = wrap` is enlarged with wrapped edges, so output
    /// column 0 blends in the source's last column, as the hand reference does: texel 0 sits 1/64 texel before the
    /// first centre, so it is 63/64 of the way from column 30 (1.0) to column 0 (0.0).
    #[test]
    fn a_rounded_up_wrap_source_blends_its_far_edge() {
        let mut img = Rgba32F::new(31, 31, [0.0, 0.0, 0.0, 1.0]);
        for (i, px) in img.px.iter_mut().enumerate() {
            px[..3].fill((i % 31) as f32 / 30.0);
        }
        let run = |edge| {
            let mut p = profile(Subtype::GenericData);
            p.mips.edge = edge;
            assert_eq!(target_dims((31, 31), &p), (32, 32));
            let mut w = work(img.clone(), Domain::Stored, false);
            resize_work(&mut w, &p);
            w.img
        };
        let (wrap, clamp) = (run(MipEdge::Wrap), run(MipEdge::Clamp));
        assert_eq!(clamp.at(0, 5)[0], 0.0);
        for y in [0, 5, 31] {
            assert!(
                close(wrap.at(0, y)[0], 1.0 - 63.0 / 64.0),
                "{:?}",
                wrap.at(0, y)
            );
        }
        // The inner texels do not depend on the far edge.
        assert_eq!(wrap.at(10, 5)[0], clamp.at(10, 5)[0]);
    }

    #[test]
    fn box_resize_is_area_exact() {
        // 6x1 -> 4x1, data content: each output covers 1.5 source texels.
        let mut img = Rgba32F::new(6, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[2][0] = 1.0;
        img.px[3][0] = 1.0;
        let mut w = work(img, Domain::Stored, false);
        resize_work(&mut w, &profile(Subtype::GenericData));
        assert_eq!((w.img.width, w.img.height), (4, 1));
        // [0, 0 | 0.5 of 0] = 0; [0.5 of 0, 1] = 1/1.5; [1, 0.5 of 0] = 1/1.5; [0.5 of 0, 0] = 0.
        let want = [0.0, 2.0 / 3.0, 2.0 / 3.0, 0.0];
        for (px, e) in w.img.px.iter().zip(want) {
            assert!(close(px[0], e) && px[3] == 1.0, "{:?}", w.img.px);
        }
    }

    /// A power-of-two source keeps every bit: with no `resize`, and when the floor stops the halving (8 / 2 < 8).
    /// With floor 1 the same `eighth` does act, so the second case is the floor's doing.
    #[test]
    fn power_of_two_sources_are_untouched_bit_for_bit() {
        let img = rnd_image(8, 8, 11);
        let p = profile(Subtype::Diffuse);
        for (mode, floor) in [(ResizeMode::None, 1), (ResizeMode::Eighth, 8)] {
            let mut q = p.clone();
            (q.resize, q.resize_floor) = (mode, floor);
            let mut w = work(img.clone(), Domain::LinearLight, true);
            resize_work(&mut w, &q);
            assert_eq!(w.img, img, "{mode:?} floor {floor}");
        }
        let mut q = p.clone();
        (q.resize, q.resize_floor) = (ResizeMode::Eighth, 1);
        let mut w = work(img, Domain::LinearLight, true);
        resize_work(&mut w, &q);
        assert_eq!((w.img.width, w.img.height), (1, 1));
    }

    #[test]
    fn alpha_is_area_box_even_with_kaiser() {
        let img = rnd_image(12, 12, 3);
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Data;
        p.mips.filter = MipFilter::Kaiser;
        let mut w = work(img.clone(), Domain::LinearLight, true);
        assert_eq!(mips::effective_filter(&w, &p), MipFilter::Kaiser);
        resize_work(&mut w, &p);
        let area = area_resample(&img, (8, 8), false);
        assert_eq!((w.img.width, w.img.height), (8, 8));
        assert!(w.img.px.iter().zip(&area.px).all(|(a, b)| a[3] == b[3]));
        assert!(w.img.px.iter().zip(&area.px).any(|(a, b)| a[0] != b[0])); // RGB is Kaiser
    }

    #[test]
    fn kaiser_resize_honours_the_clamp_edge() {
        let img = rnd_image(12, 12, 5);
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Kaiser;
        p.mips.edge = MipEdge::Clamp;
        let mut w = work(img.clone(), Domain::LinearLight, false);
        resize_work(&mut w, &p);
        let kaiser = |edge| {
            let raw = crate::filter::resample_rgb(&img, (8, 8), MipFilter::Kaiser, edge);
            footprint_clamped(&img, raw)
        };
        let (clamp, wrap) = (kaiser(AxisEdge::Clamp), kaiser(AxisEdge::Wrap));
        for (a, b) in w.img.px.iter().zip(&clamp.px) {
            for c in 0..3 {
                assert_eq!(a[c], b[c].clamp(0.0, 1.0));
            }
        }
        assert!(w
            .img
            .px
            .iter()
            .zip(&wrap.px)
            .any(|(a, b)| a[0] != b[0].clamp(0.0, 1.0)));
    }

    /// Note LX8: `mips.kaiser_width` reaches a down resize, 12x12 to 8x8: at width 6 the RGB is the width-6 resample
    /// after the footprint and domain clamps (Note NQ3), bit for bit, and differs from width 3. Catches a resize that drops the width.
    #[test]
    fn kaiser_width_reaches_a_down_resize() {
        let img = rnd_image(12, 12, 23);
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Kaiser;
        let resized = |p: &Profile| {
            let mut w = work(img.clone(), Domain::LinearLight, false);
            resize_work(&mut w, p);
            assert_eq!((w.img.width, w.img.height), (8, 8));
            w.img
        };
        let three = resized(&p);
        p.mips.kaiser_width = 6;
        let six = resized(&p);
        let wrap = AxisEdge::Wrap;
        let want = footprint_clamped(
            &img,
            crate::filter::resample_rgb_xy(&img, (8, 8), MipFilter::Kaiser, 6, wrap, wrap),
        );
        for (got, mut d) in six.px.iter().zip(want.px) {
            mips::clamp_rgb(&mut d, Domain::LinearLight);
            assert!(
                (0..3).all(|c| got[c].to_bits() == d[c].to_bits()),
                "{got:?} vs {d:?}"
            );
        }
        assert_ne!(six.px, three.px);
    }

    /// Note LX5: under `auto` a polyphase resize resolves its edges from the image it filters. 12x12 to 8x8: R is the
    /// atlas ramp `x/12` across (seam ratio 11, clamp), G tiles down (ratio about 1.2, wrap), B is flat.
    #[test]
    fn a_kaiser_resize_resolves_auto_from_the_source() {
        let mut img = Rgba32F::new(12, 12, [0.0, 0.0, 0.5, 1.0]);
        for y in 0..12 {
            for x in 0..12 {
                let g = 0.5 + 0.25 * (2.0 * std::f64::consts::PI * f64::from(y) / 12.0).sin();
                let px = img.at_mut(x, y);
                (px[0], px[1]) = (x as f32 / 12.0, g as f32);
            }
        }
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Kaiser;
        p.mips.edge = MipEdge::Auto;
        assert_eq!(target_dims((12, 12), &p), (8, 8));
        let mut w = work(img.clone(), Domain::LinearLight, false);
        resize_work(&mut w, &p);
        assert_eq!((w.img.width, w.img.height), (8, 8));
        let explicit = |ex, ey| {
            let w = p.mips.kaiser_width;
            let raw = crate::filter::resample_rgb_xy(&img, (8, 8), MipFilter::Kaiser, w, ex, ey);
            let mut o = footprint_clamped(&img, raw);
            for px in &mut o.px {
                mips::clamp_rgb(px, Domain::LinearLight);
            }
            o
        };
        let rgb = |o: &Rgba32F| -> Vec<[u32; 3]> {
            o.px.iter()
                .map(|px| [0, 1, 2].map(|c| px[c].to_bits()))
                .collect()
        };
        assert_eq!(rgb(&w.img), rgb(&explicit(AxisEdge::Clamp, AxisEdge::Wrap)));
        // Either axis on the other edge gives other bytes.
        assert_ne!(
            rgb(&w.img),
            rgb(&explicit(AxisEdge::Clamp, AxisEdge::Clamp))
        );
        assert_ne!(rgb(&w.img), rgb(&explicit(AxisEdge::Wrap, AxisEdge::Wrap)));
    }

    /// Note LX5: the edges are resolved from the image after enlargement. 31x20 to 32x16 grows X first, which smooths
    /// the last row's alternation: Y's seam ratio is 3 on the source (clamp) and 1.505859375 on the grown image (wrap).
    #[test]
    fn a_mixed_resize_resolves_auto_after_enlarging() {
        let mut img = Rgba32F::new(31, 20, [0.5, 0.5, 0.5, 1.0]);
        for x in 0..31u32 {
            let odd = x % 2 == 1;
            let (last, penult) = if odd { (0.125, 0.25) } else { (0.875, 1.0) };
            for (y, v) in [(1, 0.625), (18, penult), (19, last)] {
                img.at_mut(x, y)[..3].fill(v);
            }
        }
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Kaiser;
        p.mips.edge = MipEdge::Auto;
        assert_eq!(target_dims((31, 20), &p), (32, 16));
        let grown = enlarge(&img, (32, 20), false, CLAMP);
        assert_eq!(mips::seam_ratio(&img, false), 3.0);
        assert_eq!(mips::seam_ratio(&grown, false), 1.505859375);
        let (ex, ey) = mips::resolve_edges(&grown, &p);
        assert_eq!(ey, AxisEdge::Wrap);
        assert_eq!(mips::resolve_edges(&img, &p).1, AxisEdge::Clamp);
        let mut w = work(img, Domain::LinearLight, false);
        resize_work(&mut w, &p);
        assert_eq!((w.img.width, w.img.height), (32, 16));
        let explicit = |ex, ey| {
            let w = p.mips.kaiser_width;
            let raw =
                crate::filter::resample_rgb_xy(&grown, (32, 16), MipFilter::Kaiser, w, ex, ey);
            let mut o = footprint_clamped(&grown, raw);
            for px in &mut o.px {
                mips::clamp_rgb(px, Domain::LinearLight);
            }
            o
        };
        let rgb = |o: &Rgba32F| -> Vec<[u32; 3]> {
            o.px.iter()
                .map(|px| [0, 1, 2].map(|c| px[c].to_bits()))
                .collect()
        };
        assert_eq!(rgb(&w.img), rgb(&explicit(ex, ey)));
        assert_ne!(rgb(&w.img), rgb(&explicit(ex, AxisEdge::Clamp)));
    }

    /// Task 4 review: an axis already a power of two is not filtered (one identity tap), so every output row is the
    /// 1-D Mitchell resample of its source row alone.
    #[test]
    fn mitchell_resize_leaves_a_power_of_two_axis_unfiltered() {
        let img = rnd_image(300, 512, 7);
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Mitchell;
        let mut w = work(img.clone(), Domain::LinearLight, false);
        assert_eq!(mips::effective_filter(&w, &p), MipFilter::Mitchell);
        resize_work(&mut w, &p);
        assert_eq!((w.img.width, w.img.height), (256, 512));
        for y in 0..512 {
            let mut row = Rgba32F::new(300, 1, [0.0; 4]);
            row.px.copy_from_slice(&img.px[y * 300..(y + 1) * 300]);
            let want = crate::filter::resample_rgb(
                &row,
                (256, 1),
                MipFilter::Mitchell,
                mips::resolve_edges(&row, &p).0,
            );
            for (a, b) in w.img.px[y * 256..(y + 1) * 256].iter().zip(&want.px) {
                for c in 0..3 {
                    assert_eq!(a[c], b[c].clamp(0.0, 1.0), "row {y}");
                }
            }
        }
    }

    /// Pin of existing behaviour (Note LX4, the keyless guard): a polyphase resize's RGB is the frozen resample of the
    /// source after the domain clamp, and its alpha the box resize's, bit for bit. Tent and Mitchell only: Kaiser's
    /// taps became the mean over each source texel on purpose (Note LX8, ruling MQ-C12).
    #[test]
    fn polyphase_resizes_keep_their_bits() {
        use crate::filter::tests::{frozen_resample_rgb, guard_image, EDGE_PAIRS};
        let img = guard_image(37, 23, 0x7a11);
        let mut bx = profile(Subtype::Diffuse);
        bx.alpha.policy = AlphaPolicy::Remove;
        (bx.resize, bx.resize_floor) = (ResizeMode::Half, 1);
        assert_eq!(target_dims((37, 23), &bx), (16, 8));
        let mut boxed = work(img.clone(), Domain::LinearLight, false);
        resize_work(&mut boxed, &bx);
        for (edge, fe) in EDGE_PAIRS {
            for f in [MipFilter::Tent, MipFilter::Mitchell] {
                let mut p = bx.clone();
                (p.mips.filter, p.mips.edge) = (f, edge.into());
                let mut w = work(img.clone(), Domain::LinearLight, false);
                resize_work(&mut w, &p);
                let want = frozen_resample_rgb(&img, (16, 8), f, fe);
                assert_eq!(w.img.px.len(), want.px.len());
                for ((got, mut d), b) in w.img.px.iter().zip(want.px).zip(&boxed.img.px) {
                    mips::clamp_rgb(&mut d, Domain::LinearLight);
                    let same = (0..3).all(|c| got[c].to_bits() == d[c].to_bits());
                    assert!(same, "{f:?} {edge:?}: {got:?} vs {d:?}");
                    assert_eq!(got[3].to_bits(), b[3].to_bits(), "{f:?} {edge:?}");
                }
            }
        }
    }

    /// Pin (passes at RED; the mutation `KAISER_SAMPLES` 32 -> 16 makes it fail): a Kaiser resize of a 48x24 noise
    /// source to 32x16 (no enlarge step, so the source is the resampled image) has RGB equal to the self-contained
    /// frozen Kaiser resample after the footprint and domain clamps (Note NQ3), bit for bit. Catches a resize that changes any Kaiser bit.
    #[test]
    fn kaiser_resizes_keep_their_bits() {
        use crate::filter::tests::{frozen_kaiser_resample, FrozenEdge};
        let img = rnd_image(48, 24, 11);
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        (p.mips.filter, p.mips.edge) = (MipFilter::Kaiser, MipEdge::Wrap);
        assert_eq!(target_dims((48, 24), &p), (32, 16));
        let mut w = work(img.clone(), Domain::LinearLight, false);
        resize_work(&mut w, &p);
        let want = footprint_clamped(
            &img,
            frozen_kaiser_resample(
                &img,
                (32, 16),
                p.mips.kaiser_width,
                FrozenEdge::Wrap,
                FrozenEdge::Wrap,
            ),
        );
        assert_eq!(p.mips.kaiser_width, 3, "the default width");
        assert_eq!((w.img.width, w.img.height), (32, 16));
        assert_eq!(w.img.px.len(), want.px.len());
        for (got, mut d) in w.img.px.iter().zip(want.px) {
            mips::clamp_rgb(&mut d, Domain::LinearLight);
            let same = (0..3).all(|c| got[c].to_bits() == d[c].to_bits());
            assert!(same, "{got:?} vs {d:?}");
        }
    }

    fn kaiser_key(key: bool) -> Profile {
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Kaiser;
        p.mips.anti_ringing = key;
        p
    }

    /// Whether any RGB value of `img` lies outside `b` by more than `tol`.
    fn outside(img: &Rgba32F, b: &crate::mip_metrics::Bounds, tol: f64) -> bool {
        img.px.iter().enumerate().any(|(i, px)| {
            px[..3].iter().enumerate().any(|(c, &v)| {
                let v = f64::from(v);
                v < b.min[i][c] - tol || v > b.max[i][c] + tol
            })
        })
    }

    /// Note NQ3: a Kaiser resize is clamped to its footprint with the key off or on, and a Mitchell resize never is.
    /// Premise for Mitchell: its resample rings outside the bounds. Catches a clamp that still reads the key (the
    /// key-off Kaiser resize rings; the key-on Mitchell resize is clamped).
    #[test]
    fn the_resize_clamps_kaiser_and_never_mitchell() {
        let source = rnd_image(12, 12, 17);
        let b = crate::mip_metrics::footprint_bounds(&source, (8, 8));
        let run = |f: MipFilter, key: bool| {
            let mut p = kaiser_key(key);
            p.mips.filter = f;
            let mut w = work(source.clone(), Domain::LinearLight, false);
            resize_work(&mut w, &p);
            assert_eq!((w.img.width, w.img.height), (8, 8));
            w.img
        };
        let (off, on) = (run(MipFilter::Kaiser, false), run(MipFilter::Kaiser, true));
        assert!(!outside(&off, &b, 1e-7), "the key-off Kaiser resize rings");
        assert_eq!(off.px, on.px);
        let (m_off, m_on) = (
            run(MipFilter::Mitchell, false),
            run(MipFilter::Mitchell, true),
        );
        assert!(
            outside(&m_off, &b, 1e-4),
            "the Mitchell premise: it must ring"
        );
        assert_eq!(m_off.px, m_on.px);
    }

    /// Passes without the key too (a pin of the exact value): the resize twin of
    /// `mips::tests::anti_ringing_keeps_alternating_columns_at_their_mean`, 16x16 halved to 8x8. Catches a clamp that
    /// replaces every RGB with its footprint minimum (0.25) and one that reaches alpha (the bounds' 0 instead of the
    /// box 0.5).
    #[test]
    fn anti_ringing_keeps_alternating_columns_at_their_mean_in_a_resize() {
        let mut img = Rgba32F::new(16, 16, [0.0; 4]);
        for y in 0..16 {
            for x in 0..16 {
                let even = x % 2 == 0;
                let v = if even { 0.25 } else { 0.75 };
                *img.at_mut(x, y) = [v, v, v, if even { 0.0 } else { 1.0 }];
            }
        }
        for f in [MipFilter::Mitchell, MipFilter::Kaiser] {
            let mut p = kaiser_key(false);
            (p.mips.filter, p.mips.edge) = (f, MipEdge::Wrap);
            (p.resize, p.resize_floor) = (ResizeMode::Half, 1);
            let mut w = work(img.clone(), Domain::LinearLight, false);
            resize_work(&mut w, &p);
            assert_eq!((w.img.width, w.img.height), (8, 8));
            for px in &w.img.px {
                assert!(px.iter().all(|&v| (v - 0.5).abs() < 1e-6), "{f:?}: {px:?}");
            }
        }
    }

    /// A mixed resize, 31x20 written 32x16: x grows to 32 (enlarged first), y shrinks 20 to 16. The expected value is
    /// an independent clamped resample of the 32x20 intermediate. R follows a ramp in x and steps in y at row 9, so
    /// the enlarged columns hold values the 31 original columns do not: bounds taken from the original image
    /// (before the enlarge) sit at other column values and move every clamped texel near the step by about 0.01.
    #[test]
    fn anti_ringing_bounds_come_from_the_grown_image() {
        let mut img = Rgba32F::new(31, 20, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..20 {
            for x in 0..31 {
                let ramp = 0.1 + 0.5 * x as f32 / 30.0;
                let px = img.at_mut(x, y);
                px[0] = if y < 9 { ramp } else { ramp + 0.3 };
                px[1] = if y < 9 { 0.2 } else { 0.8 };
                px[2] = 0.5;
            }
        }
        let mut p = kaiser_key(false);
        p.mips.edge = MipEdge::Clamp;
        assert_eq!(target_dims((31, 20), &p), (32, 16));
        let mut w = work(img.clone(), Domain::LinearLight, false);
        resize_work(&mut w, &p);
        assert_eq!((w.img.width, w.img.height), (32, 16));
        let grown = enlarge(&img, (32, 20), false, CLAMP);
        let b = crate::mip_metrics::footprint_bounds(&grown, (32, 16));
        let plain = crate::filter::resample_rgb(
            &grown,
            (32, 16),
            MipFilter::Kaiser,
            mips::resolve_edges(&grown, &p).0,
        );
        let mut clamped = 0;
        for (i, (got, raw)) in w.img.px.iter().zip(&plain.px).enumerate() {
            for c in 0..3 {
                let want = f64::from(raw[c])
                    .clamp(b.min[i][c], b.max[i][c])
                    .clamp(0.0, 1.0);
                assert!(
                    (f64::from(got[c]) - want).abs() < 1e-6,
                    "texel {i} channel {c}: {} vs {want}",
                    got[c]
                );
                clamped += usize::from((f64::from(raw[c]) - want).abs() > 1e-4);
            }
        }
        assert!(clamped > 0, "the fixture must ring");
    }

    /// Passes at RED (`clamp_rgb` alone already gives 1.0); catches a reversed clamp order once footprint clamping
    /// exists: the footprint clamp of an all-2.0 source would put 2.0 back after the domain clamp.
    #[test]
    fn the_domain_clamp_runs_after_the_footprint_clamp() {
        let mut w = work(
            Rgba32F::new(12, 12, [2.0, 2.0, 2.0, 1.0]),
            Domain::LinearLight,
            false,
        );
        resize_work(&mut w, &kaiser_key(false));
        assert_eq!((w.img.width, w.img.height), (8, 8));
        for px in &w.img.px {
            assert_eq!(&px[..3], &[1.0, 1.0, 1.0], "{px:?}");
        }
    }

    /// KF-C18: an Hdr-domain Kaiser down resize of an in-range 0/1 step ends in [0, 1] although the raw resample rings
    /// above 1; the output is the raw resample clamped, so the clamp runs after resampling. Catches the
    /// output clamp missing from the resize (the ringing stays) and a clamp applied to the source only (the source is
    /// already in range, so nothing would change and the ringing would stay).
    #[test]
    fn an_hdr_kaiser_resize_of_an_in_range_step_is_clamped_after_resampling() {
        let mut p = profile(Subtype::Glow);
        p.format = Format::Bc6hUf16;
        p.color.tag = ColorTag::NotApplicable;
        p.alpha.policy = AlphaPolicy::Remove;
        p.resize = ResizeMode::Half;
        p.resize_floor = 4;
        p.mips.filter = MipFilter::Kaiser;
        let mut img = Rgba32F::new(12, 12, [0.0, 0.0, 0.0, 1.0]);
        for (i, px) in img.px.iter_mut().enumerate() {
            if i % 12 >= 5 {
                px[..3].copy_from_slice(&[1.0; 3]);
            }
        }
        let mut w = work(img.clone(), Domain::Hdr, false);
        assert_eq!(mips::effective_filter(&w, &p), MipFilter::Kaiser);
        resize_work(&mut w, &p);
        assert_eq!((w.img.width, w.img.height), (4, 4));
        let raw = crate::filter::resample_rgb(
            &img,
            (4, 4),
            MipFilter::Kaiser,
            mips::resolve_edges(&img, &p).0,
        );
        assert!(
            raw.px.iter().any(|q| q[..3].iter().any(|&v| v > 1.0)),
            "the fixture must ring above 1: {:?}",
            raw.px
        );
        let clamped = footprint_clamped(&img, raw.clone());
        for (got, raw) in w.img.px.iter().zip(&clamped.px) {
            for c in 0..3 {
                assert_eq!(got[c], raw[c].clamp(0.0, 1.0), "{got:?} vs clamped {raw:?}");
            }
        }
    }

    /// KF-C18: an Hdr-domain Kaiser down resize clamps to [0, 1] like sRGB; a tent one on the same image keeps the 4.
    /// Catches the clamp applied to tent as well (and, with the 0/1 test above, one missing from Kaiser).
    #[test]
    fn an_hdr_kaiser_resize_clamps_at_1_and_tent_does_not() {
        let mut p = profile(Subtype::Glow);
        p.format = Format::Bc6hUf16;
        p.color.tag = ColorTag::NotApplicable;
        p.alpha.policy = AlphaPolicy::Remove;
        p.resize = ResizeMode::Half;
        p.resize_floor = 4;
        let run = |f: MipFilter| {
            let mut p = p.clone();
            p.mips.filter = f;
            let mut w = work(
                Rgba32F::new(12, 12, [4.0, 4.0, 4.0, 1.0]),
                Domain::Hdr,
                false,
            );
            assert_eq!(mips::effective_filter(&w, &p), f);
            resize_work(&mut w, &p);
            assert_eq!((w.img.width, w.img.height), (4, 4));
            w.img.px[0]
        };
        assert_eq!(&run(MipFilter::Kaiser)[..3], &[1.0, 1.0, 1.0]);
        assert!(run(MipFilter::Tent)[0] > 3.9);
    }

    /// M8: the box resize itself is area-exact. XE18 clips SDR inputs in Preprocess.
    #[test]
    fn box_resize_keeps_linear_light_values_above_one() {
        let img = Rgba32F::new(6, 1, [1.5, 1.5, 1.5, 1.0]);
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        let mut w = work(img, Domain::LinearLight, false);
        assert_eq!(mips::effective_filter(&w, &p), MipFilter::Box);
        resize_work(&mut w, &p);
        assert_eq!((w.img.width, w.img.height), (4, 1));
        assert!(w.img.px.iter().all(|px| px[0] > 1.0), "{:?}", w.img.px);
    }

    #[test]
    fn roughness_is_resized_on_r_squared() {
        // 3x1, R = [0, 1, 0] -> 2x1: each output covers texel 0 or 2 whole plus half of texel 1.
        let mut img = Rgba32F::new(3, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[1][0] = 1.0;
        let w = preprocess(img, &profile(Subtype::Rmaos));
        assert_eq!(w.squared_roughness, Some(Subtype::Rmaos.mip_rules()));
        assert_eq!((w.img.width, w.img.height), (2, 1));
        // mean r² = (1 * 0 + 0.5 * 1) / 1.5 = 1/3, R = √(1/3); the area mean of r would be 1/3.
        let want = (1.0f64 / 3.0).sqrt();
        assert!(
            close(w.img.px[0][0], want) && close(w.img.px[1][0], want),
            "{:?}",
            w.img.px
        );
    }

    #[test]
    fn weighted_colour_resize_ignores_invisible_colour() {
        // [red a=1, green a=0, blue a=1] -> 2x1: output 0 weights red by 1 * 1, green by 0.5 * 0.
        let mut img = Rgba32F::new(3, 1, [0.0; 4]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        img.px[1] = [0.0, 1.0, 0.0, 0.0];
        img.px[2] = [0.0, 0.0, 1.0, 1.0];
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Cutout;
        let mut w = work(img, Domain::LinearLight, true);
        resize_work(&mut w, &p);
        let (o0, o1) = (w.img.px[0], w.img.px[1]);
        assert!(
            close(o0[0], 1.0) && close(o0[1], 0.0) && close(o0[2], 0.0),
            "{o0:?}"
        );
        assert!(
            close(o1[0], 0.0) && close(o1[1], 0.0) && close(o1[2], 1.0),
            "{o1:?}"
        );
        assert!(close(o0[3], 1.0 / 1.5) && close(o1[3], 1.0 / 1.5));
    }

    /// Note FM28: a weighted tent resize keeps the area-exact box alpha and ignores transparent colour.
    #[test]
    fn weighted_tent_resize_keeps_box_alpha_and_ignores_invisible_colour() {
        let mut img = Rgba32F::new(6, 1, [0.0, 1.0, 0.0, 1.0]);
        img.px[1] = [1.0, 0.0, 0.0, 0.0];
        img.px[4] = [1.0, 0.0, 0.0, 0.0];
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Cutout;
        p.mips.filter = MipFilter::Tent;
        let mut w = work(img.clone(), Domain::LinearLight, true);
        assert_eq!(mips::effective_filter(&w, &p), MipFilter::Tent);
        resize_work(&mut w, &p);
        let boxed = area_resample(&img, (4, 1), true);
        assert_eq!(w.img.px.len(), 4);
        for (a, b) in w.img.px.iter().zip(&boxed.px) {
            assert_eq!(a[3], b[3]);
            assert!(
                close(a[0], 0.0) && close(a[1], 1.0) && close(a[2], 0.0),
                "{a:?}"
            );
        }
    }

    /// Notes NQ1, NQ3: a weighted Kaiser resize keeps the area-exact box alpha, stays inside the footprint bounds of
    /// the grown image (both fixtures only shrink, so it is the source), and ignores transparent colour. Catches a
    /// resize that barred Kaiser (the box RGB), one that writes alpha, and one that skips the clamp.
    #[test]
    fn weighted_kaiser_resize_keeps_box_alpha_and_stays_in_the_footprint() {
        let mut thin = Rgba32F::new(6, 1, [0.0, 1.0, 0.0, 1.0]);
        thin.px[1] = [1.0, 0.0, 0.0, 0.0];
        thin.px[4] = [1.0, 0.0, 0.0, 0.0];
        let seeded = rnd_image(40, 24, 31);
        for (img, to, thin_fixture) in [(thin, (4, 1), true), (seeded, (32, 16), false)] {
            let mut p = profile(Subtype::Diffuse);
            p.alpha.policy = AlphaPolicy::Cutout;
            p.mips.filter = MipFilter::Kaiser;
            let mut w = work(img.clone(), Domain::LinearLight, true);
            assert_eq!(mips::effective_filter(&w, &p), MipFilter::Kaiser);
            assert_eq!(target_dims((img.width, img.height), &p), to);
            resize_work(&mut w, &p);
            assert_eq!((w.img.width, w.img.height), to);
            let boxed = area_resample(&img, to, true);
            let b = crate::mip_metrics::footprint_bounds(&img, to);
            assert!(!outside(&w.img, &b, 1e-7), "outside its footprint");
            for (a, bx) in w.img.px.iter().zip(&boxed.px) {
                assert_eq!(a[3].to_bits(), bx[3].to_bits());
                if thin_fixture {
                    assert!(
                        close(a[0], 0.0) && close(a[1], 1.0) && close(a[2], 0.0),
                        "{a:?}"
                    );
                }
            }
            // The thin fixture's box RGB is the same green, so only the noisy one tells Kaiser from box.
            assert!(
                thin_fixture
                    || w.img
                        .px
                        .iter()
                        .zip(&boxed.px)
                        .any(|(a, bx)| a[..3] != bx[..3]),
                "RGB equals the box"
            );
        }
    }

    #[test]
    fn resized_normals_are_unit_length_at_mip_0_by_default() {
        let mut img = Rgba32F::new(6, 6, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..6 {
            for x in 0..6 {
                let nx = 0.6 * (x as f32 * 1.3 + y as f32 * 0.7).sin();
                let ny = 0.6 * (x as f32 * 0.9 - y as f32 * 1.1).cos();
                let nz = (1.0 - nx * nx - ny * ny).sqrt();
                *img.at_mut(x, y) = [nx * 0.5 + 0.5, ny * 0.5 + 0.5, nz * 0.5 + 0.5, 1.0];
            }
        }
        let p = profile(Subtype::Normal);
        let w = preprocess(img, &p);
        let c = build_chain(&w, &p);
        assert_eq!((c[0].width, c[0].height), (4, 4));
        for v in &c[0].px {
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-5, "{len}");
        }
    }
}
