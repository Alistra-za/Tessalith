//! Test-only measurement tools of the faster-Kaiser plan (Task 1). [`diff_trees`] compares two DDS output trees on
//! decoded values; two `#[ignore]` runners are called by name from the release lib test exe by the plan's run-root
//! scripts: `dds_tree_diff` writes [`diff_trees`] as JSON, and `kaiser_mip_step_breakdown` times the parts of the
//! Kaiser mip step. Task 6 adds `hdr_kaiser_matches_srgb_kaiser`, which writes the K3 comparison ([`k3`]). The JSON
//! field names and the harness's `pool` and `t1_sum` lines are fixed by those scripts (`check-criteria.py`,
//! `time-block.ps1`); do not rename them.
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Differences between two decoded files, or summed over a tree.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Counts {
    /// RGB values (one per channel and texel) that differ at levels 1 and above.
    rgb_changed_l1: u64,
    /// RGB values (three per texel) at levels 1 and above.
    rgb_values_l1: u64,
    /// The largest decoded code difference in R, G and B, over every level.
    max_code_diff: [u8; 3],
    /// Alpha values that differ, over every level.
    alpha_changed: u64,
    /// RGBA values (one per channel and texel) that differ at level 0.
    level0_changed: u64,
    /// BC7 16-byte blocks that differ, one count per level; 0 at every level of any other format.
    bc7_blocks_changed: Vec<u64>,
}

/// One file present in both trees.
#[derive(Debug, Serialize)]
pub(crate) struct FileDiff {
    #[serde(flatten)]
    counts: Counts,
    /// `[[width, height] base, [width, height] candidate]`.
    dims: [[u32; 2]; 2],
    /// `[base, candidate]` header mip counts.
    mips: [u32; 2],
}

/// Two trees compared. `contract` is "PASS" only when every DDS file has a partner with the same dimensions, mip
/// count and format, every level decodes to RGBA8, and the trees hold at least one DDS file.
#[derive(Debug, Serialize)]
pub(crate) struct TreeDiff {
    contract: &'static str,
    reasons: Vec<String>,
    /// Canonical keys found in one tree only.
    one_side_only: Vec<String>,
    decode_errors: Vec<String>,
    total: Counts,
    /// Keyed by the canonical key (`manifest::output_key`: `/` separators, lower case).
    files: BTreeMap<String, FileDiff>,
}

impl Counts {
    fn add(&mut self, o: &Counts) {
        self.rgb_changed_l1 += o.rgb_changed_l1;
        self.rgb_values_l1 += o.rgb_values_l1;
        for (m, v) in self.max_code_diff.iter_mut().zip(o.max_code_diff) {
            *m = (*m).max(v);
        }
        self.alpha_changed += o.alpha_changed;
        self.level0_changed += o.level0_changed;
        if self.bc7_blocks_changed.len() < o.bc7_blocks_changed.len() {
            self.bc7_blocks_changed
                .resize(o.bc7_blocks_changed.len(), 0);
        }
        for (t, v) in self
            .bc7_blocks_changed
            .iter_mut()
            .zip(&o.bc7_blocks_changed)
        {
            *t += v;
        }
    }
}

/// Every `.dds` file under `root` (any depth, extension in any case), by canonical key. Two files with one key are
/// a reason.
fn dds_files(root: &Path, side: &str, reasons: &mut Vec<String>) -> BTreeMap<String, PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let p = e.path();
            if e.file_type()?.is_dir() {
                walk(&p, out)?;
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dds")) {
                out.push(p);
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    if let Err(e) = walk(root, &mut found) {
        reasons.push(format!("{side}: cannot read {}: {e}", root.display()));
    }
    let mut keys = BTreeMap::new();
    for p in found {
        let key = crate::manifest::output_key(root, &p);
        if let Some(prev) = keys.insert(key.clone(), p) {
            reasons.push(format!("{side}: duplicate key {key} ({})", prev.display()));
        }
    }
    keys
}

/// One side's file: the parsed DDS, or the reason it cannot be read.
fn read(path: &Path) -> Result<crate::dds::DdsFile, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    crate::dds::read_dds(&bytes).map_err(|e| e.to_string())
}

/// Compares two files of equal dimensions, mip count and format, level by level on decoded RGBA8.
fn diff_levels(a: &crate::dds::DdsFile, b: &crate::dds::DdsFile) -> Result<Counts, String> {
    use crate::decode::{decode_level, Decoded};
    let bc7 = matches!(a.format, crate::dds::DdsPixelFormat::Bc7 { .. });
    let mut c = Counts::default();
    if a.levels.len() != a.mip_count as usize || b.levels.len() != b.mip_count as usize {
        return Err(format!(
            "{} and {} levels for header mip counts {} and {}",
            a.levels.len(),
            b.levels.len(),
            a.mip_count,
            b.mip_count
        ));
    }
    for (i, ((w, h, ra), (_, _, rb))) in a.levels.iter().zip(&b.levels).enumerate() {
        let (da, db) = (&a.data[ra.clone()], &b.data[rb.clone()]);
        let decode = |d: &[u8]| match decode_level(a.format, *w, *h, d) {
            Ok(Decoded::Ldr(px)) => Ok(px),
            Ok(Decoded::Hdr(_)) => Err(format!("level {i}: HDR, not compared")),
            Err(e) => Err(format!("level {i}: {e}")),
        };
        let (pa, pb) = (decode(da)?, decode(db)?);
        if pa.len() != pb.len() {
            return Err(format!("level {i}: {} and {} texels", pa.len(), pb.len()));
        }
        if i >= 1 {
            c.rgb_values_l1 += 3 * pa.len() as u64;
        }
        for (x, y) in pa.iter().zip(&pb) {
            for ch in 0..3 {
                if x[ch] != y[ch] {
                    if i >= 1 {
                        c.rgb_changed_l1 += 1;
                    }
                    c.max_code_diff[ch] = c.max_code_diff[ch].max(x[ch].abs_diff(y[ch]));
                }
            }
            if x[3] != y[3] {
                c.alpha_changed += 1;
            }
            if i == 0 {
                c.level0_changed += (0..4).filter(|&ch| x[ch] != y[ch]).count() as u64;
            }
        }
        let blocks = if bc7 {
            da.chunks(16)
                .zip(db.chunks(16))
                .filter(|(x, y)| x != y)
                .count() as u64
        } else {
            0
        };
        c.bc7_blocks_changed.push(blocks);
    }
    Ok(c)
}

/// Compares every DDS file of `base` with its partner in `cand` on decoded values (`decode::decode_level`, RGBA8;
/// sRGB tags not applied). Files pair by canonical key. Fail closed: a file on one side only, a dimension, mip count
/// or format that differs, a file or level that does not decode to RGBA8, a cubemap or an array (the corpus is 2D), a
/// duplicate key, or two trees without any DDS file make the contract FAIL with the reason; such a pair is not counted as equal.
pub(crate) fn diff_trees(base: &Path, cand: &Path) -> TreeDiff {
    let mut reasons = Vec::new();
    let a = dds_files(base, "base", &mut reasons);
    let b = dds_files(cand, "cand", &mut reasons);
    if a.is_empty() && b.is_empty() {
        reasons.push("no DDS files in either tree".to_owned());
    }
    let mut one_side_only = Vec::new();
    for (key, side) in a
        .keys()
        .filter(|k| !b.contains_key(*k))
        .map(|k| (k, "base"))
        .chain(
            b.keys()
                .filter(|k| !a.contains_key(*k))
                .map(|k| (k, "cand")),
        )
    {
        reasons.push(format!("one side only: {key} ({side})"));
        one_side_only.push(key.clone());
    }
    let (mut decode_errors, mut total, mut files) =
        (Vec::new(), Counts::default(), BTreeMap::new());
    for (key, pa) in &a {
        let Some(pb) = b.get(key) else { continue };
        let (fa, fb) = match (read(pa), read(pb)) {
            (Ok(fa), Ok(fb)) => (fa, fb),
            (ra, rb) => {
                for (side, r) in [("base", ra.err()), ("cand", rb.err())] {
                    if let Some(e) = r {
                        decode_errors.push(format!("{key} ({side}): {e}"));
                    }
                }
                reasons.push(format!("does not parse: {key}"));
                continue;
            }
        };
        let dims = [[fa.width, fa.height], [fb.width, fb.height]];
        let mips = [fa.mip_count, fb.mip_count];
        let mut counts = Counts::default();
        // `DdsFile::levels` describes face 0 and slice 0 only, so a later surface would pass unseen.
        if [&fa, &fb]
            .iter()
            .any(|f| f.is_cubemap || f.dx10.is_some_and(|d| d.array_size > 1))
        {
            reasons.push(format!("cubemap or array, only 2D is compared: {key}"));
        } else if dims[0] != dims[1] {
            reasons.push(format!(
                "dims differ: {key} {:?} and {:?}",
                dims[0], dims[1]
            ));
        } else if mips[0] != mips[1] {
            reasons.push(format!("mips differ: {key} {} and {}", mips[0], mips[1]));
        } else if fa.format != fb.format {
            reasons.push(format!(
                "formats differ: {key} {:?} and {:?}",
                fa.format, fb.format
            ));
        } else {
            match diff_levels(&fa, &fb) {
                Ok(c) => counts = c,
                Err(e) => {
                    decode_errors.push(format!("{key}: {e}"));
                    reasons.push(format!("not compared: {key}"));
                }
            }
        }
        total.add(&counts);
        files.insert(key.clone(), FileDiff { counts, dims, mips });
    }
    TreeDiff {
        contract: if reasons.is_empty() { "PASS" } else { "FAIL" },
        reasons,
        one_side_only,
        decode_errors,
        total,
        files,
    }
}

/// The paths in `names`, or `None` when any is unset or empty.
fn env_paths<const N: usize>(names: [&str; N]) -> Option<[PathBuf; N]> {
    let mut out: [PathBuf; N] = std::array::from_fn(|_| PathBuf::new());
    for (o, n) in out.iter_mut().zip(names) {
        *o = std::env::var_os(n).filter(|v| !v.is_empty())?.into();
    }
    Some(out)
}

/// A new file at `path`; never replaces one.
fn create_new(path: &Path) -> std::fs::File {
    std::fs::File::create_new(path)
        .unwrap_or_else(|e| panic!("{}: {e} (the output must be a new file)", path.display()))
}

/// Writes [`diff_trees`] of `SDC_KAISER_DIFF_BASE` against `SDC_KAISER_DIFF_CAND` to the new file
/// `SDC_KAISER_DIFF_OUT` as JSON, then fails when the contract is FAIL.
#[test]
#[ignore = "needs SDC_KAISER_DIFF_BASE, SDC_KAISER_DIFF_CAND and SDC_KAISER_DIFF_OUT"]
fn dds_tree_diff() {
    use std::io::Write;
    let names = [
        "SDC_KAISER_DIFF_BASE",
        "SDC_KAISER_DIFF_CAND",
        "SDC_KAISER_DIFF_OUT",
    ];
    let Some([base, cand, out]) = env_paths(names) else {
        eprintln!(
            "skipped: set SDC_KAISER_DIFF_BASE, SDC_KAISER_DIFF_CAND and SDC_KAISER_DIFF_OUT"
        );
        return;
    };
    let mut file = create_new(&out);
    let diff = diff_trees(&base, &cand);
    serde_json::to_writer_pretty(&mut file, &diff).unwrap();
    file.write_all(b"\n").unwrap();
    file.sync_all().unwrap();
    assert_eq!(diff.contract, "PASS", "{:?}", diff.reasons);
}

/// K3 of the faster-Kaiser plan (KF-C3, Task 6): the HDR path's Kaiser chain, clamped at 1, against the sRGB path's
/// Kaiser chain from the same linear mip 0. The JSON field names are read by `check-criteria.py`; do not rename them.
pub(crate) mod k3 {
    use crate::config::{Format, MipFilter};
    use crate::image::Rgba32F;
    use crate::ops::Domain;
    use crate::policy::{JobStatus, ResolvedJob};
    use serde::Serialize;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    /// One level >= 1 of a compared pair.
    #[derive(Debug, Serialize)]
    pub(crate) struct Level {
        pub level: usize,
        pub width: u32,
        pub height: u32,
        /// Texels compared: every texel of the level.
        pub texels: u64,
        /// Texels with an RGB lane where `hdr == srgb` fails as an f32 comparison (a NaN on either side fails it).
        pub differing: u64,
        /// Texels with an RGB lane above 1 in the HDR chain (0 once the HDR Kaiser path clamps at 1, KF-C18).
        pub above_one: u64,
        /// The largest RGB value of the HDR level; `None` when it has no finite value.
        pub max_hdr: Option<f64>,
    }

    #[derive(Debug, Serialize)]
    pub(crate) struct File {
        pub levels: Vec<Level>,
    }

    /// A pair not compared, and why.
    #[derive(Debug, Serialize)]
    pub(crate) struct Skip {
        pub output: String,
        pub reason: String,
    }

    #[derive(Debug, Default, Serialize)]
    pub(crate) struct Totals {
        pub differing: u64,
        pub above_one: u64,
        pub max_hdr: Option<f64>,
    }

    #[derive(Debug, Default, Serialize)]
    pub(crate) struct Report {
        /// Job pairs compared.
        pub pairs: usize,
        pub skipped: Vec<Skip>,
        /// By canonical output key (`manifest::output_key`).
        pub files: BTreeMap<String, File>,
        pub totals: Totals,
    }

    fn max_opt(a: Option<f64>, b: Option<f64>) -> Option<f64> {
        match (a, b) {
            (Some(x), Some(y)) => Some(x.max(y)),
            (x, None) => x,
            (None, y) => y,
        }
    }

    /// Levels >= 1 of the two chains compared, or why they cannot be: both must have the same levels and sizes and
    /// mip 0 equal in value in every RGB lane. Alpha is not compared.
    pub(crate) fn compare(hdr: &[Rgba32F], srgb: &[Rgba32F]) -> Result<Vec<Level>, String> {
        if hdr.len() != srgb.len() {
            return Err(format!(
                "chain lengths differ: {} and {}",
                hdr.len(),
                srgb.len()
            ));
        }
        let same_size = |a: &Rgba32F, b: &Rgba32F| (a.width, a.height) == (b.width, b.height);
        // A short buffer is an error: `zip` below stops at the shorter one and would count fewer texels.
        for (side, chain) in [("hdr", hdr), ("srgb", srgb)] {
            for (k, l) in chain.iter().enumerate() {
                let want = u64::from(l.width) * u64::from(l.height);
                if l.px.len() as u64 != want {
                    return Err(format!(
                        "{side} level {k} holds {} texels, not {}x{}",
                        l.px.len(),
                        l.width,
                        l.height
                    ));
                }
            }
        }
        let (h0, s0) = (&hdr[0], &srgb[0]);
        if !same_size(h0, s0)
            || !h0
                .px
                .iter()
                .zip(&s0.px)
                .all(|(a, b)| (0..3).all(|c| a[c] == b[c]))
        {
            return Err("mip 0 differs".into());
        }
        let mut levels = vec![];
        for (k, (h, s)) in hdr.iter().zip(srgb).enumerate().skip(1) {
            if !same_size(h, s) {
                return Err(format!("level {k} sizes differ"));
            }
            let mut l = Level {
                level: k,
                width: h.width,
                height: h.height,
                texels: h.px.len() as u64,
                differing: 0,
                above_one: 0,
                max_hdr: None,
            };
            for (a, b) in h.px.iter().zip(&s.px) {
                // An f32 value comparison: -0.0 equals 0.0 and a NaN equals nothing.
                let differs = (0..3).any(|c| a[c] != b[c]);
                l.differing += u64::from(differs);
                l.above_one += u64::from(a[..3].iter().any(|&v| v > 1.0));
                for &v in a[..3].iter().filter(|v| v.is_finite()) {
                    l.max_hdr = max_opt(l.max_hdr, Some(f64::from(v)));
                }
            }
            levels.push(l);
        }
        Ok(levels)
    }

    /// The BC6H and the BC7 job of one output compared, or why not.
    fn pair(h: &ResolvedJob, s: &ResolvedJob) -> Result<Vec<Level>, String> {
        for (side, j, formats) in [
            ("bc6h", h, &[Format::Bc6hUf16, Format::Rgba16f][..]),
            ("bc7", s, &[Format::Bc7][..]),
        ] {
            if !formats.contains(&j.profile.format) {
                return Err(format!(
                    "the {side} job resolved format {:?}",
                    j.profile.format
                ));
            }
            if !matches!(j.status, JobStatus::Ready) {
                return Err(format!("the {side} job is not ready: {:?}", j.status));
            }
            if j.profile.mips.filter != MipFilter::Kaiser {
                return Err(format!(
                    "the {side} job resolved mips.filter {:?}",
                    j.profile.mips.filter
                ));
            }
        }
        let prep = |side: &str, j: &ResolvedJob| {
            crate::mip_quality::prepare_job(j).map_err(|e| format!("{side} prepare error: {e}"))
        };
        let (ph, ps) = (prep("bc6h", h)?, prep("bc7", s)?);
        // Both HDR storages filter linear values (Note NC3): `HdrSrgb` for glow and the diffuses, `Hdr` for emissive.
        if !ph.domain.is_hdr() || ps.domain != Domain::LinearLight {
            return Err(format!(
                "the chains are in {:?} and {:?}, not an HDR domain and LinearLight",
                ph.domain, ps.domain
            ));
        }
        compare(&ph.chain, &ps.chain)
    }

    /// Plans `input` as BC6H and as BC7, both with Kaiser, and compares each output's pair (one pair prepared at a
    /// time). The BC7 side sets no blanket tag: `glow`, `diffuse` and `landscape_diffuse` keep their `unorm`, and
    /// `pbr_emissive` takes `srgb`, the only tag BC7 allows it; the chain's domain follows `color.content`, `srgb` for all.
    pub(crate) fn report(input: &Path) -> Report {
        report_with(input, HDR, SRGB)
    }

    const HDR: &str = "format=bc6h_uf16;color.tag=n/a;alpha.policy=remove;mips.filter=kaiser";
    const SRGB: &str =
        "format=bc7;alpha.policy=remove;mips.filter=kaiser;subtype:pbr_emissive.color.tag=srgb";

    /// [`report`] with the two plans' set strings given (a test passes a wrong pair).
    pub(super) fn report_with(input: &Path, hdr_sets: &str, srgb_sets: &str) -> Report {
        let scratch = tempfile::tempdir().unwrap();
        let side = |sets: &str, name: &str| {
            let plan = crate::mip_quality::plan(input, &scratch.path().join(name), sets);
            let root = plan.request.output_root.clone();
            plan.jobs
                .into_iter()
                .map(|j| (crate::manifest::output_key(&root, &j.output), j))
                .collect::<BTreeMap<_, _>>()
        };
        let (hdr, srgb) = (side(hdr_sets, "bc6h"), side(srgb_sets, "bc7"));
        let mut r = Report::default();
        let keys: BTreeSet<&String> = hdr.keys().chain(srgb.keys()).collect();
        for key in keys {
            let outcome = match (hdr.get(key), srgb.get(key)) {
                (Some(h), Some(s)) => pair(h, s),
                _ => Err("unmatched key".into()),
            };
            match outcome {
                Ok(levels) => {
                    r.pairs += 1;
                    for l in &levels {
                        r.totals.differing += l.differing;
                        r.totals.above_one += l.above_one;
                        r.totals.max_hdr = max_opt(r.totals.max_hdr, l.max_hdr);
                    }
                    r.files.insert(key.clone(), File { levels });
                }
                Err(reason) => r.skipped.push(Skip {
                    output: key.clone(),
                    reason,
                }),
            }
        }
        r
    }
}

/// Writes [`k3::report`] of `SDC_KAISER_K3_INPUT` to the new file `SDC_KAISER_K3_OUT` as JSON.
#[test]
#[ignore = "needs SDC_KAISER_K3_INPUT and SDC_KAISER_K3_OUT"]
fn hdr_kaiser_matches_srgb_kaiser() {
    use std::io::Write;
    let Some([input, out]) = env_paths(["SDC_KAISER_K3_INPUT", "SDC_KAISER_K3_OUT"]) else {
        eprintln!("skipped: set SDC_KAISER_K3_INPUT and SDC_KAISER_K3_OUT");
        return;
    };
    let mut file = create_new(&out);
    let report = k3::report(&input);
    serde_json::to_writer_pretty(&mut file, &report).unwrap();
    file.write_all(b"\n").unwrap();
    file.sync_all().unwrap();
    eprintln!(
        "{} pairs, {} skipped, {} differing texels; {}",
        report.pairs,
        report.skipped.len(),
        report.totals.differing,
        out.display()
    );
}

mod breakdown {
    //! `kaiser_mip_step_breakdown`: per texture and level, the median of 5 timings of each part of the Kaiser mip
    //! step, in a 1-thread pool (the CPU cost a full batch pays) and on the global pool (the wall).
    use super::create_new;
    use crate::config::{MipFilter, Profile, DEFAULT_KAISER_WIDTH};
    use crate::filter::pass_marks::{self, Part};
    use crate::image::Rgba32F;
    use crate::mips::{
        base_level, build_chain_for_output, clamp_rgb_filtered, downsample, effective_filter,
        finalize, footprint_bounds, level_count, resample_direct, resolve_edges, weighted_rgb,
    };
    use crate::ops::{Domain, Work};
    use std::collections::{BTreeMap, BTreeSet};
    use std::fmt::Write as _;
    use std::hint::black_box;
    use std::path::Path;
    use std::time::{Duration, Instant};

    const FOUR: [Part; 4] = [Part::TapsX, Part::TapsY, Part::Horizontal, Part::Vertical];
    /// The pool names `time-block.ps1` reads.
    const POOLS: [&str; 2] = ["1thread", "global"];
    /// The whole-chain configurations of measure (g); `chain_kaiser` is Kaiser width 3, T1's measure.
    const CHAINS: [&str; 4] = [
        "chain_box",
        "chain_kaiser",
        "chain_kaiser_ar",
        "chain_kaiser_w6",
    ];

    fn part_name(p: Part) -> &'static str {
        match p {
            Part::TapsX => "taps_x",
            Part::TapsY => "taps_y",
            Part::Horizontal => "horizontal",
            Part::Vertical => "vertical",
        }
    }

    struct Row {
        texture: String,
        level: Option<usize>,
        part: &'static str,
        pool: &'static str,
        ns: u128,
    }

    fn median5(mut f: impl FnMut() -> Duration) -> Duration {
        let mut v = [Duration::ZERO; 5];
        for d in &mut v {
            *d = f();
        }
        v.sort_unstable();
        v[2]
    }

    /// `f` in the 1-thread pool, or on a worker of the global pool (as a batch runs a chain), with its thread count.
    fn on_pool<T: Send>(
        pool: Option<&rayon::ThreadPool>,
        f: impl FnOnce() -> T + Send,
    ) -> (T, usize) {
        let g = || (f(), rayon::current_num_threads());
        match pool {
            Some(p) => p.install(g),
            None => rayon::scope(|_| g()),
        }
    }

    fn with(p: &Profile, filter: MipFilter, width: u8, anti_ringing: bool) -> Profile {
        let mut q = p.clone();
        q.mips.filter = filter;
        q.mips.kaiser_width = width;
        q.mips.anti_ringing = anti_ringing;
        q
    }

    /// The profiles one planned job is timed under: `pk`, the width-3 chain `chain_kaiser` (T1's measure), and the whole
    /// chains of measure (g). Each carries the filter the planner resolved for the job (`p.mips.filter`), so an
    /// above-range HDR job that the range rule sent to tent (Note LZ2) is timed as tent, never as a Kaiser chain
    /// production would not run.
    fn job_profiles(p: &Profile, only_kaiser: bool) -> (Profile, Vec<(&'static str, Profile)>) {
        let filter = p.mips.filter;
        let pk = with(p, filter, DEFAULT_KAISER_WIDTH, false);
        let configs = if only_kaiser {
            vec![(CHAINS[1], pk.clone())]
        } else {
            vec![
                (
                    CHAINS[0],
                    with(p, MipFilter::Box, DEFAULT_KAISER_WIDTH, false),
                ),
                (CHAINS[1], pk.clone()),
                // shortcut: since Note NQ3 every Kaiser chain is clamped, so this row repeats chain_kaiser; drop it when the harness runs again
                (CHAINS[2], with(p, filter, DEFAULT_KAISER_WIDTH, true)),
                (CHAINS[3], with(p, filter, 6, false)),
            ]
        };
        (pk, configs)
    }

    /// Measure (g): the whole `build_chain_for_output` of each configuration in `chains`, without recording.
    fn chains(
        work: &Work,
        configs: &[(&'static str, Profile)],
        capture_mip1: bool,
        row: &mut impl FnMut(Option<usize>, &'static str, Duration),
    ) {
        for (name, p) in configs {
            let d = median5(|| {
                let t = Instant::now();
                let c = build_chain_for_output(work, p, None, p.subtype);
                let d = t.elapsed();
                if *name == CHAINS[1] && capture_mip1 {
                    *MIP1_OF_KAISER_CHAIN.lock().unwrap() = c.get(1).cloned();
                }
                black_box(c);
                d
            });
            row(None, name, d);
        }
    }

    /// Mip 1 of the last `chain_kaiser` chain `chains` timed when `capture_mip1` was asked for (the entry-point test only; the harness keeps no chain beyond its sample): what the entry-point test
    /// reads to see which filter the timed chain really used.
    static MIP1_OF_KAISER_CHAIN: std::sync::Mutex<Option<Rgba32F>> = std::sync::Mutex::new(None);

    /// What `build_chain_for_output`'s first downsample reads: the squared roughness, a vector chain's written mip 0
    /// (`out[0]`, [`base_level`]), else `work.img`. Built once per texture, outside the timed step.
    // shortcut: a kept-length normal chain (`normal_base = keep`) runs `kept_normal_chain`, not this box step; its rows
    // here approximate it with the plain box step, upgrade if a run selects `keep` normals.
    fn first_source(work: &Work, pk: &Profile) -> Rgba32F {
        if work.roughness_r_squared {
            let mut squared = work.img.clone();
            for px in &mut squared.px {
                px[0] *= px[0];
            }
            squared
        } else if matches!(work.domain, Domain::Normal | Domain::Msn) {
            base_level(work, pk, pk.subtype)
        } else {
            work.img.clone()
        }
    }

    /// The box step of `level` (`downsample` plus `finalize`, as `build_chain_for_output` calls them) from `prev`, or
    /// from `first` (the first downsample's source) at level 1; emits its median and returns the accumulation level
    /// and the finalized level.
    fn box_step(
        work: &Work,
        weighted: bool,
        first: &Rgba32F,
        level: usize,
        prev: Option<&Rgba32F>,
        row: &mut impl FnMut(Option<usize>, &'static str, Duration),
    ) -> (Rgba32F, Rgba32F) {
        let src = prev.unwrap_or(first);
        let mut last = None;
        let d = median5(|| {
            let t = Instant::now();
            let next = downsample(src, weighted);
            let fin = finalize(&next, work);
            let d = t.elapsed();
            last = Some((next, fin));
            d
        });
        row(Some(level), "box_step", d);
        last.expect("five runs")
    }

    /// Measures one texture whose effective filter is not Kaiser (alpha weighting or a non-colour type falls back to
    /// box, an above-range HDR image to tent): no Kaiser resample runs, but the chain still pays the box step for every level, which Step 6's share counts.
    fn fallback(
        work: &Work,
        pk: &Profile,
        row: &mut impl FnMut(Option<usize>, &'static str, Duration),
    ) {
        let (c, marks) = pass_marks::record(|| build_chain_for_output(work, pk, None, pk.subtype));
        black_box(c);
        // A box chain resamples nothing; a tent chain (above-range HDR, Note LZ2) resamples but is no Kaiser part.
        assert!(
            marks.is_empty() || effective_filter(work, pk) == MipFilter::Tent,
            "a resample ran without Kaiser"
        );
        let weighted = weighted_rgb(work, pk);
        let first = first_source(work, pk);
        let n = level_count(work.img.width, work.img.height, &pk.mips.levels) as usize;
        let mut prev: Option<Rgba32F> = None;
        for level in 1..n {
            prev = Some(box_step(work, weighted, &first, level, prev.as_ref(), row).0);
        }
    }

    /// Everything one texture contributes to one pool: the parts of a Kaiser texture, the box step of a texture that
    /// fell back to box or tent (an above-range HDR image), then the whole chains.
    /// `kaiser` is whether the effective filter is Kaiser.
    fn measure(
        work: &Work,
        pk: &Profile,
        configs: &[(&'static str, Profile)],
        only_kaiser: bool,
        kaiser: bool,
        capture_mip1: bool,
        row: &mut impl FnMut(Option<usize>, &'static str, Duration),
    ) {
        if !only_kaiser {
            if kaiser {
                parts(work, pk, row);
            } else {
                // Box, or tent (an above-range HDR image): production runs the box step for every lower mip first.
                fallback(work, pk, row);
            }
        }
        chains(work, configs, capture_mip1, row);
    }

    /// Measures (a) to (f) of one texture whose effective filter is Kaiser (`pk`): the four recorded parts of each
    /// level's resample, the box step (`downsample` plus `finalize`, as `build_chain_for_output` calls them), the
    /// footprint bounds (the computation alone, not the per-texel clamp: only the anti-ringing path runs it, so its
    /// share is relative to the plain chain's time, not part of it) and the copy-and-clamp loop.
    fn parts(
        work: &Work,
        pk: &Profile,
        row: &mut impl FnMut(Option<usize>, &'static str, Duration),
    ) {
        let n = level_count(work.img.width, work.img.height, &pk.mips.levels) as usize;
        let runs: Vec<Vec<(Part, Duration)>> = (0..5)
            .map(|_| {
                let (chain, parts) =
                    pass_marks::record(|| build_chain_for_output(work, pk, None, pk.subtype));
                black_box(chain);
                assert_eq!(parts.len(), 4 * (n - 1), "one quadruple per level >= 1");
                for (q, quad) in parts.chunks(4).enumerate() {
                    let names: Vec<_> = quad.iter().map(|p| p.0).collect();
                    assert_eq!(names, FOUR, "level {}", q + 1);
                }
                parts
            })
            .collect();
        for level in 1..n {
            for (k, part) in FOUR.into_iter().enumerate() {
                let mut v: Vec<Duration> = runs.iter().map(|r| r[4 * (level - 1) + k].1).collect();
                v.sort_unstable();
                row(Some(level), part_name(part), v[2]);
            }
        }
        let weighted = weighted_rgb(work, pk);
        let first = first_source(work, pk);
        // Mip 0 as written (`out[0]`), which the resample and the footprint read.
        let base = base_level(work, pk, pk.subtype);
        let edges = resolve_edges(&base, pk);
        let mut prev: Option<Rgba32F> = None;
        for level in 1..n {
            let (next, fin) = box_step(work, weighted, &first, level, prev.as_ref(), row);
            let size = (next.width, next.height);
            let d = median5(|| {
                let t = Instant::now();
                let b = footprint_bounds(&base, size);
                let d = t.elapsed();
                black_box(b);
                d
            });
            row(Some(level), "footprint_bounds", d);
            let width = pk.mips.kaiser_width;
            let direct = resample_direct(&base, size, MipFilter::Kaiser, width, weighted, edges);
            let d = median5(|| {
                let mut out = fin.clone();
                let t = Instant::now();
                // The copy loop alone; production Kaiser also clamps to the footprint (Note NQ3), which `footprint_bounds` above and this loop do not include.
                for (px, d) in out.px.iter_mut().zip(&direct.px) {
                    px[..3].copy_from_slice(&d[..3]);
                    clamp_rgb_filtered(px, work.domain, MipFilter::Kaiser);
                }
                let d = t.elapsed();
                black_box(out);
                d
            });
            row(Some(level), "copy_clamp", d);
            prev = Some(next);
        }
    }

    /// `(pool, scope, part, ns, share)` per pool, scope and part: the parts summed over the textures whose effective
    /// filter is Kaiser (scope `kaiser`) or over every selected texture (scope `all`, which also counts the box step of
    /// a texture that fell back to box), each with its share of `chain_kaiser` summed over the same textures.
    fn totals(
        rows: &[Row],
        kaiser_textures: &BTreeSet<String>,
    ) -> Vec<(&'static str, &'static str, &'static str, u128, f64)> {
        const ORDER: [&str; 9] = [
            "taps_x",
            "taps_y",
            "taps",
            "horizontal",
            "vertical",
            "passes",
            "box_step",
            "footprint_bounds",
            "copy_clamp",
        ];
        let mut out = Vec::new();
        for pool in POOLS {
            for (scope, all) in [("kaiser", false), ("all", true)] {
                let mut sums: BTreeMap<&str, u128> = BTreeMap::new();
                for r in rows
                    .iter()
                    .filter(|r| r.pool == pool && (all || kaiser_textures.contains(&r.texture)))
                {
                    *sums.entry(r.part).or_default() += r.ns;
                    let group = match r.part {
                        "taps_x" | "taps_y" => Some("taps"),
                        "horizontal" | "vertical" => Some("passes"),
                        _ => None,
                    };
                    if let Some(g) = group {
                        *sums.entry(g).or_default() += r.ns;
                    }
                }
                let base = sums.get("chain_kaiser").copied().unwrap_or(0);
                for part in ORDER.iter().chain(&CHAINS) {
                    let Some(&ns) = sums.get(part) else { continue };
                    let share = if base > 0 {
                        ns as f64 / base as f64
                    } else {
                        f64::NAN
                    };
                    out.push((pool, scope, *part, ns, share));
                }
            }
        }
        out
    }

    /// See `kaiser_mip_step_breakdown`.
    pub(super) fn run(input: &Path, out: &Path) {
        let only_kaiser = match std::env::var("SDC_KAISER_TIMING_ONLY").as_deref() {
            Err(_) | Ok("") => false,
            Ok("kaiser") => true,
            Ok(other) => panic!("SDC_KAISER_TIMING_ONLY={other}: only `kaiser` is known"),
        };
        let count = match std::env::var("SDC_KAISER_TIMING_COUNT").as_deref() {
            Err(_) | Ok("") => (!only_kaiser).then_some(24),
            Ok(n) => Some(
                n.parse::<usize>()
                    .expect("SDC_KAISER_TIMING_COUNT is a count"),
            ),
        };
        run_with(input, out, only_kaiser, count, "mips.filter=kaiser", false);
    }

    /// [`run`] with its environment settings and the planner's `;`-separated `--set` overrides as arguments.
    fn run_with(
        input: &Path,
        out: &Path,
        only_kaiser: bool,
        count: Option<usize>,
        sets: &str,
        capture_mip1: bool,
    ) {
        use std::io::Write;
        let mut file = create_new(out);
        let scratch = tempfile::tempdir().unwrap();
        let plan = crate::mip_quality::plan(input, scratch.path(), sets);
        let mut jobs: Vec<_> = plan.jobs.iter().collect();
        jobs.sort_by(|a, b| a.output.cmp(&b.output));
        if let Some(n) = count {
            jobs.truncate(n);
        }
        assert!(!jobs.is_empty(), "no jobs planned in {}", input.display());
        // Profiling off: no span is timed, so the spans' cost cannot differ between builds.
        assert!(crate::profile::capture().is_none(), "profiling is on");
        let one = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let mut rows: Vec<Row> = Vec::new();
        let mut timed = [0usize; 2];
        let mut threads = [0usize; 2];
        let mut kaiser_textures = BTreeSet::new();
        for job in &jobs {
            assert!(
                job.pack.is_none()
                    && job.derive.is_none()
                    && job.cube.is_none()
                    && job.fill.is_none(),
                "{}: the harness times plain file jobs only",
                job.input.display()
            );
            let texture = crate::manifest::output_key(scratch.path(), &job.output);
            let p = &job.profile;
            let (img, info) = crate::load::load_image_as(&job.input, p.alpha.exr_straight)
                .unwrap_or_else(|e| panic!("{}: {e}", job.input.display()));
            let transfer = crate::ops::SourceTransfer::for_profile(&info, p);
            let work = crate::ops::preprocess_with(img, p, transfer);
            let (pk, configs) = job_profiles(p, only_kaiser);
            let kaiser = effective_filter(&work, &pk) == MipFilter::Kaiser;
            if kaiser {
                kaiser_textures.insert(texture.clone());
            }
            for (i, pool) in POOLS.into_iter().enumerate() {
                let (got, t) = on_pool((i == 0).then_some(&one), || {
                    let mut got = Vec::new();
                    let mut row = |level: Option<usize>, part: &'static str, d: Duration| {
                        got.push((level, part, d))
                    };
                    measure(
                        &work,
                        &pk,
                        &configs,
                        only_kaiser,
                        kaiser,
                        capture_mip1,
                        &mut row,
                    );
                    got
                });
                threads[i] = t;
                timed[i] += 1;
                rows.extend(got.into_iter().map(|(level, part, d)| Row {
                    texture: texture.clone(),
                    level,
                    part,
                    pool,
                    ns: d.as_nanos(),
                }));
            }
        }
        let mut text = String::new();
        let w = &mut text;
        writeln!(
            w,
            "commit {} input {}",
            crate::manifest::engine_commit(),
            input.display()
        )
        .unwrap();
        for (i, pool) in POOLS.into_iter().enumerate() {
            writeln!(w, "pool {pool} jobs {} threads {}", timed[i], threads[i]).unwrap();
        }
        let mode = if only_kaiser { "t1" } else { "full" };
        writeln!(
            w,
            "mode {mode} textures {} kaiser_textures {}",
            jobs.len(),
            kaiser_textures.len()
        )
        .unwrap();
        writeln!(w, "#row\ttexture\tlevel\tpart\tpool\tmedian_ns").unwrap();
        for r in &rows {
            let level = r.level.map_or("all".to_owned(), |l| l.to_string());
            writeln!(
                w,
                "row\t{}\t{level}\t{}\t{}\t{}",
                r.texture, r.part, r.pool, r.ns
            )
            .unwrap();
        }
        writeln!(w, "#total\tpool\tscope\tpart\tns\tshare_of_chain_kaiser").unwrap();
        for (pool, scope, part, ns, share) in totals(&rows, &kaiser_textures) {
            writeln!(w, "total\t{pool}\t{scope}\t{part}\t{ns}\t{share:.4}").unwrap();
        }
        if only_kaiser {
            for pool in POOLS {
                let sum: u128 = rows
                    .iter()
                    .filter(|r| r.pool == pool && r.part == CHAINS[1])
                    .map(|r| r.ns)
                    .sum();
                writeln!(w, "t1_sum {pool} {sum}").unwrap();
            }
        }
        file.write_all(text.as_bytes()).unwrap();
        file.sync_all().unwrap();
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::config::{AlphaPolicy, Subtype, Target};
        use crate::presets::PresetRegistry;

        fn row(texture: &str, part: &'static str, ns: u128) -> Row {
            Row {
                texture: texture.to_owned(),
                level: None,
                part,
                pool: "global",
                ns,
            }
        }

        /// A texture that fell back to box pays the box step: `all` counts it against every selected texture's whole
        /// chain, `kaiser` leaves it out. Catches a total that filters scope `all` by the Kaiser set too (box_step 10,
        /// share 0.1, instead of 40 and 0.2).
        #[test]
        fn the_box_step_share_counts_every_selected_texture() {
            let rows = [
                row("kaiser.dds", "box_step", 10),
                row("kaiser.dds", "chain_kaiser", 100),
                row("fallback.dds", "box_step", 30),
                row("fallback.dds", "chain_kaiser", 100),
            ];
            let kaiser = BTreeSet::from(["kaiser.dds".to_owned()]);
            let t = totals(&rows, &kaiser);
            let get = |scope: &str, part: &str| {
                t.iter()
                    .find(|r| r.1 == scope && r.2 == part)
                    .map(|r| (r.3, (r.4 * 1000.0).round() / 1000.0))
            };
            assert_eq!(get("kaiser", "box_step"), Some((10, 0.1)));
            assert_eq!(get("all", "box_step"), Some((40, 0.2)));
            assert_eq!(get("all", "chain_kaiser"), Some((200, 1.0)));
        }

        /// A texture whose alpha weighting forces the box path (Mitchell, which alpha weighting still bars, Note NQ1)
        /// emits one `box_step` per level 1.. and no resample part.
        /// Catches a harness that skips the box step of a fallback texture (no rows) or measures a wrong level count.
        #[test]
        fn a_fallback_texture_measures_its_box_step_per_level() {
            let mut pk = PresetRegistry::builtin()
                .unwrap()
                .profile("cs-quality", Target::Cs, Subtype::Diffuse)
                .unwrap();
            pk.alpha.policy = AlphaPolicy::Cutout;
            pk.mips.filter = MipFilter::Mitchell;
            let mut img = Rgba32F::new(16, 16, [0.5, 0.25, 0.75, 1.0]);
            for (i, p) in img.px.iter_mut().enumerate() {
                p[3] = (i % 5) as f32 / 4.0;
            }
            let work = Work {
                img,
                alpha_present: true,
                domain: Domain::LinearLight,
                roughness_r_squared: false,
                nonfinite_samples: 0,
                source_coverage: None,
            };
            assert_eq!(effective_filter(&work, &pk), MipFilter::Box, "premise");
            let mut got = Vec::new();
            let mut sink = |level: Option<usize>, part: &'static str, _: Duration| {
                got.push((level, part));
            };
            measure(&work, &pk, &[], false, false, false, &mut sink);
            let want: Vec<_> = (1..5).map(|l| (Some(l), "box_step")).collect();
            assert_eq!(got, want);
        }

        /// The tests that run `chains` share `MIP1_OF_KAISER_CHAIN`; each holds this while it reads it.
        static CHAIN_STATIC: std::sync::Mutex<()> = std::sync::Mutex::new(());

        /// Through the timing entry point (`run_with`, which `run` calls): an `.hdr` peaking at 4, planned as a BC6H
        /// glow with Kaiser requested, is timed as the tent the planner chose (Note LZ2). The report counts no Kaiser
        /// texture and has box-step rows, and the `chain_kaiser` chain that was actually timed equals an explicit tent
        /// chain of the same image, which differs from the Kaiser chain (checked). Catches Kaiser forced anywhere
        /// between the plan and the timed `build_chain_for_output`: in `job_profiles`, in `run` before it, or at the
        /// chain call alone (which leaves the row labels and the Kaiser count unchanged).
        #[test]
        fn the_timing_entry_point_keeps_the_hdr_tent_fallback() {
            let _one = CHAIN_STATIC.lock().unwrap_or_else(|e| e.into_inner());
            let d = tempfile::tempdir().unwrap();
            let t = d.path().join("textures/fx");
            std::fs::create_dir_all(&t).unwrap();
            image::DynamicImage::ImageRgb32F(image::ImageBuffer::from_fn(64, 64, |x, y| {
                image::Rgb([4.0 * x as f32 / 63.0, 2.0 * y as f32 / 63.0, 0.25f32])
            }))
            .save(t.join("lamp.hdr"))
            .unwrap();
            let input = d.path().join("textures");
            let sets = "subtype=glow;format=bc6h_uf16;color.tag=n/a;alpha.policy=remove;mips.filter=kaiser";
            let out = d.path().join("timing.txt");
            run_with(&input, &out, false, None, sets, true);
            let text = std::fs::read_to_string(&out).unwrap();
            assert!(
                text.contains("mode full textures 1 kaiser_textures 0"),
                "{text}"
            );
            assert!(text.contains("\tbox_step\t"), "the tent job's box steps");
            let timed = MIP1_OF_KAISER_CHAIN
                .lock()
                .unwrap()
                .take()
                .expect("mip 1 captured");
            // The reference: the planned job's own profile, which the range rule sent to tent.
            let scratch = tempfile::tempdir().unwrap();
            let plan = crate::mip_quality::plan(&input, scratch.path(), sets);
            let job = &plan.jobs[0];
            assert_eq!(job.profile.mips.filter, MipFilter::Tent, "premise");
            let (img, info) =
                crate::load::load_image_as(&job.input, job.profile.alpha.exr_straight).unwrap();
            let work = crate::ops::preprocess_with(
                img,
                &job.profile,
                crate::ops::SourceTransfer::for_profile(&info, &job.profile),
            );
            let chain = |f| {
                let q = with(&job.profile, f, DEFAULT_KAISER_WIDTH, false);
                build_chain_for_output(&work, &q, None, q.subtype)
            };
            let (tent, kaiser) = (chain(MipFilter::Tent), chain(MipFilter::Kaiser));
            assert!(
                tent[1].px != kaiser[1].px,
                "premise: Kaiser differs from tent at mip 1"
            );
            assert!(
                timed.px == tent[1].px,
                "the timed chain is not the tent chain"
            );
        }

        /// A BC6H glow whose image peaks at 4 and that the planner sent to tent (Note LZ2) is timed as tent: every
        /// Kaiser-labelled chain carries tent, the effective filter is not Kaiser, and the job emits the box step
        /// of each lower mip, then the whole chains (no Kaiser part). Catches a harness that assigns Kaiser to every
        /// job (a Kaiser chain production never runs, counted as a Kaiser texture) and one that leaves out the box
        /// steps production runs for tent.
        #[test]
        fn an_above_range_hdr_job_is_timed_as_tent_and_is_no_kaiser_texture() {
            let _one = CHAIN_STATIC.lock().unwrap_or_else(|e| e.into_inner());
            let mut p = PresetRegistry::builtin()
                .unwrap()
                .profile("cs-quality", Target::Cs, Subtype::Glow)
                .unwrap();
            p.format = crate::config::Format::Bc6hUf16;
            p.alpha.policy = AlphaPolicy::Remove;
            p.mips.filter = MipFilter::Tent;
            assert_eq!(crate::filter::filter_allowed(&p), Ok(()), "premise");
            let mut img = Rgba32F::new(16, 16, [0.5, 0.25, 0.75, 1.0]);
            img.px[37][0] = 4.0;
            let work = Work {
                img,
                alpha_present: false,
                domain: Domain::Hdr,
                roughness_r_squared: false,
                nonfinite_samples: 0,
                source_coverage: None,
            };
            let (pk, configs) = job_profiles(&p, false);
            assert_eq!(pk.mips.filter, MipFilter::Tent);
            let filters: Vec<_> = configs.iter().map(|c| (c.0, c.1.mips.filter)).collect();
            assert_eq!(
                filters,
                [
                    (CHAINS[0], MipFilter::Box),
                    (CHAINS[1], MipFilter::Tent),
                    (CHAINS[2], MipFilter::Tent),
                    (CHAINS[3], MipFilter::Tent),
                ]
            );
            let kaiser = effective_filter(&work, &pk) == MipFilter::Kaiser;
            assert!(!kaiser, "the job does not run Kaiser");
            let mut got = Vec::new();
            let mut sink = |level: Option<usize>, part: &'static str, _: Duration| {
                got.push((level, part));
            };
            measure(&work, &pk, &configs, false, kaiser, false, &mut sink);
            // Production runs the box step for each lower mip of a tent job too: one row per level, then the chains.
            let want: Vec<_> = (1..5)
                .map(|l| (Some(l), "box_step"))
                .chain(CHAINS.map(|c| (None, c)))
                .collect();
            assert_eq!(got, want);
        }

        /// A mixed selection (a normal map, a model-space normal map, a squared-roughness map) in full mode measures
        /// every texture's box step, from the source the production chain's first downsample reads, and its totals
        /// count all of them. Catches a fallback that asserts the input is plain colour (a panic on the first non-colour
        /// texture, which aborted the run before it wrote any total).
        #[test]
        fn a_mixed_selection_measures_non_colour_box_steps_and_writes_totals() {
            let mut rows = Vec::new();
            for (subtype, domain, squared) in [
                (Subtype::Normal, Domain::Normal, false),
                (Subtype::Msn, Domain::Msn, false),
                (Subtype::Rmaos, Domain::LinearLight, true),
            ] {
                let pk = PresetRegistry::builtin()
                    .unwrap()
                    .profile("cs-quality", Target::Cs, subtype)
                    .unwrap();
                let mut img = Rgba32F::new(16, 16, [0.0; 4]);
                for (i, p) in img.px.iter_mut().enumerate() {
                    let t = i as f32 * 0.37;
                    *p = [t.sin() * 0.6, t.cos() * 0.6, 0.5 + t.sin() * 0.1, 0.5];
                }
                let work = Work {
                    img,
                    alpha_present: true,
                    domain,
                    roughness_r_squared: squared,
                    nonfinite_samples: 0,
                    source_coverage: None,
                };
                assert_eq!(effective_filter(&work, &pk), MipFilter::Box, "premise");
                let texture = format!("{subtype:?}.dds");
                let mut got = Vec::new();
                let mut sink = |level: Option<usize>, part: &'static str, d: Duration| {
                    got.push((level, part, d))
                };
                measure(&work, &pk, &[], false, false, false, &mut sink);
                let levels: Vec<_> = got.iter().map(|g| (g.0, g.1)).collect();
                let want: Vec<_> = (1..5).map(|l| (Some(l), "box_step")).collect();
                assert_eq!(levels, want, "{texture}");
                rows.extend(got.into_iter().map(|(level, part, d)| Row {
                    texture: texture.clone(),
                    level,
                    part,
                    pool: "global",
                    ns: d.as_nanos().max(1),
                }));
            }
            let t = totals(&rows, &BTreeSet::new());
            let all = t.iter().find(|r| r.1 == "all" && r.2 == "box_step");
            let sum: u128 = rows.iter().map(|r| r.ns).sum();
            assert_eq!(all.map(|r| r.3), Some(sum));
        }
    }
}

/// Times the Kaiser mip step of the folder `SDC_KAISER_TIMING_INPUT`, planned with `mips.filter=kaiser`, and writes the
/// new file `SDC_KAISER_TIMING_OUT`: the commit and input, one `pool <1thread|global> jobs <n> threads <t>` line per
/// pool, one `row` per texture, level, part and pool (median of 5, ns) and the `total` per part with its share of the
/// whole Kaiser chain. `SDC_KAISER_TIMING_COUNT` (default 24) takes the first jobs by output path.
/// `SDC_KAISER_TIMING_ONLY=kaiser` (T1 mode) times only the whole Kaiser width-3 chain, of every job unless a count is
/// set, and ends with one `t1_sum <pool> <ns>` line per pool, the sum over textures of the per-texture medians.
#[test]
#[ignore = "timing: needs SDC_KAISER_TIMING_INPUT and SDC_KAISER_TIMING_OUT"]
fn kaiser_mip_step_breakdown() {
    let Some([input, out]) = env_paths(["SDC_KAISER_TIMING_INPUT", "SDC_KAISER_TIMING_OUT"]) else {
        eprintln!("skipped: set SDC_KAISER_TIMING_INPUT and SDC_KAISER_TIMING_OUT");
        return;
    };
    breakdown::run(&input, &out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Format;
    use crate::dds::{dds_bytes, DdsDesc, DdsPixelFormat, ResolvedHeader};
    use crate::decode::{decode_level, Decoded};

    fn write(root: &Path, rel: &str, desc: &DdsDesc, levels: &[Vec<u8>]) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, dds_bytes(desc, levels).unwrap()).unwrap();
    }

    fn rgba8(w: u32, h: u32) -> DdsDesc {
        DdsDesc {
            width: w,
            height: h,
            format: Format::Rgba8,
            srgb: false,
            header: ResolvedHeader::Legacy,
        }
    }

    /// `n` levels of a `w`x`h` rgba8 file in its stored B8G8R8A8 order, every code in 20..220 so a test can raise one
    /// by 3 without wrapping, and no two channels equal at a texel.
    fn rgba8_levels(w: u32, h: u32, n: u32) -> Vec<Vec<u8>> {
        (0..n)
            .map(|l| {
                let texels = ((w >> l).max(1) * (h >> l).max(1)) as usize;
                (0..texels * 4)
                    .map(|i| ((i * 7 + (i % 4) * 31 + l as usize * 13) % 200 + 20) as u8)
                    .collect()
            })
            .collect()
    }

    /// One BC7 mode-6 block: both endpoints `(r, g, b, a)` as 7-bit values, p-bits 0, every index 0, so every texel
    /// decodes to `(r << 1, g << 1, b << 1, a << 1)`. Bits: mode 0-6 (bit 6 set, first byte 0x40), R 7-20, G 21-34,
    /// B 35-48, A 49-62, p-bits 63-64, indices 65-127.
    fn mode6(r: u8, g: u8, b: u8, a: u8) -> [u8; 16] {
        let e = |v: u8, at: u32| (u128::from(v & 0x7f) << at) | (u128::from(v & 0x7f) << (at + 7));
        ((1u128 << 6) | e(r, 7) | e(g, 21) | e(b, 35) | e(a, 49)).to_le_bytes()
    }

    struct Pair {
        _dir: tempfile::TempDir,
        base: PathBuf,
        cand: PathBuf,
    }

    fn pair() -> Pair {
        let dir = tempfile::tempdir().unwrap();
        let (base, cand) = (dir.path().join("base"), dir.path().join("cand"));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&cand).unwrap();
        Pair {
            _dir: dir,
            base,
            cand,
        }
    }

    impl Pair {
        fn diff(&self) -> TreeDiff {
            diff_trees(&self.base, &self.cand)
        }
    }

    /// The JSON shape `check-criteria.py` reads (fixed by the plan's run root).
    fn assert_shape(d: &TreeDiff) {
        let v = serde_json::to_value(d).unwrap();
        let keys = |v: &serde_json::Value| {
            v.as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>()
        };
        let counts = [
            "rgb_changed_l1",
            "rgb_values_l1",
            "max_code_diff",
            "alpha_changed",
            "level0_changed",
            "bc7_blocks_changed",
        ];
        let want = |extra: &[&str]| {
            counts
                .iter()
                .chain(extra)
                .map(|s| s.to_string())
                .collect::<std::collections::BTreeSet<_>>()
        };
        let top = [
            "contract",
            "reasons",
            "one_side_only",
            "decode_errors",
            "total",
            "files",
        ];
        assert_eq!(keys(&v), top.iter().map(|s| s.to_string()).collect());
        assert_eq!(keys(&v["total"]), want(&[]));
        assert_eq!(v["total"]["max_code_diff"].as_array().unwrap().len(), 3);
        for f in v["files"].as_object().unwrap().values() {
            assert_eq!(keys(f), want(&["dims", "mips"]));
        }
    }

    /// `dds_tree_diff_rejects_cubemaps_and_arrays`: `DdsFile::levels` describes face 0 and slice 0 only, so a pair that
    /// differs on its second surface only must FAIL the contract, not pass as equal. Catches a comparer that walks
    /// `levels` of a cube or an array and reports zero changes.
    #[test]
    fn dds_tree_diff_rejects_cubemaps_and_arrays() {
        let write_bytes = |root: &Path, rel: &str, bytes: Vec<u8>| {
            std::fs::write(root.join(rel), bytes).unwrap();
        };
        let desc = rgba8(4, 4);
        let face = rgba8_levels(4, 4, 1);
        let faces = |second: &[Vec<u8>]| {
            let mut all = face.clone();
            all.extend_from_slice(second);
            all.extend(std::iter::repeat_n(face[0].clone(), 4));
            all
        };
        let mut other = face.clone();
        other[0][2] += 1;
        let p = pair();
        write_bytes(
            &p.base,
            "cube.dds",
            crate::dds::dds_bytes_cube(&desc, &faces(&face)).unwrap(),
        );
        write_bytes(
            &p.cand,
            "cube.dds",
            crate::dds::dds_bytes_cube(&desc, &faces(&other)).unwrap(),
        );
        let d = p.diff();
        assert_eq!(d.contract, "FAIL", "cube: {:?}", d.total);
        assert!(
            d.reasons
                .iter()
                .any(|r| r.contains("cube.dds") && r.contains("only 2D")),
            "{:?}",
            d.reasons
        );

        // A DX10 array of two slices (array_size, byte 140, patched to 2; the second slice appended).
        let dx10 = DdsDesc {
            header: ResolvedHeader::Dx10,
            ..rgba8(4, 4)
        };
        let array = |second: &[u8]| {
            let mut b = dds_bytes(&dx10, &face).unwrap();
            b[140..144].copy_from_slice(&2u32.to_le_bytes());
            b.extend_from_slice(second);
            b
        };
        let p = pair();
        write_bytes(&p.base, "arr.dds", array(&face[0]));
        write_bytes(&p.cand, "arr.dds", array(&other[0]));
        let d = p.diff();
        assert_eq!(d.contract, "FAIL", "array: {:?}", d.total);
        assert!(
            d.reasons.iter().any(|r| r.contains("arr.dds")),
            "{:?}",
            d.reasons
        );
    }

    /// `dds_tree_diff_counts_what_changed` (faster-Kaiser plan, Task 1): decoded counts per case, hand values. Catches
    /// a raw-byte comparison of rgba8 (B8G8R8A8 order puts the red change in blue), alpha read from raw BC7 bytes (the
    /// alpha bits span two bytes, not 16 texels), a missing file counted as equal, and a level-0 change counted in the
    /// level >= 1 share.
    #[test]
    fn dds_tree_diff_counts_what_changed() {
        let desc = rgba8(16, 16);
        let levels = rgba8_levels(16, 16, 5);
        // RGB values at levels 1-4: (64 + 16 + 4 + 1) texels x 3 (hand value).
        let values_l1 = 255;

        // Against itself: no difference. The on-disk spelling folds to the canonical key.
        let p = pair();
        write(&p.base, "Sub/Tex.dds", &desc, &levels);
        write(&p.cand, "Sub/Tex.dds", &desc, &levels);
        let d = p.diff();
        assert_shape(&d);
        assert_eq!(d.contract, "PASS", "{:?}", d.reasons);
        let same = Counts {
            rgb_values_l1: values_l1,
            bc7_blocks_changed: vec![0; 5],
            ..Counts::default()
        };
        assert_eq!(d.total, same);
        let f = &d.files["sub/tex.dds"];
        assert_eq!((f.dims, f.mips, &f.counts), ([[16, 16]; 2], [5, 5], &same));

        // One texel's red code + 1 at level 1 (byte 2 of B8G8R8A8).
        let p = pair();
        let mut red = levels.clone();
        red[1][5 * 4 + 2] += 1;
        write(&p.base, "t.dds", &desc, &levels);
        write(&p.cand, "t.dds", &desc, &red);
        let d = p.diff();
        assert_eq!(d.contract, "PASS", "{:?}", d.reasons);
        let want = Counts {
            rgb_changed_l1: 1,
            max_code_diff: [1, 0, 0],
            ..same.clone()
        };
        assert_eq!(d.total, want);
        assert_eq!(d.files["t.dds"].counts, want);

        // One texel's alpha + 3 at level 2: an alpha change, no RGB change.
        let p = pair();
        let mut alpha = levels.clone();
        alpha[2][3 * 4 + 3] += 3;
        write(&p.base, "t.dds", &desc, &levels);
        write(&p.cand, "t.dds", &desc, &alpha);
        let d = p.diff();
        let want = Counts {
            alpha_changed: 1,
            ..same.clone()
        };
        assert_eq!((d.contract, &d.total), ("PASS", &want));

        // A level-0 change counts at level 0, not in the level >= 1 share.
        let p = pair();
        let mut top = levels.clone();
        top[0][7 * 4 + 2] += 1;
        write(&p.base, "t.dds", &desc, &levels);
        write(&p.cand, "t.dds", &desc, &top);
        let d = p.diff();
        let want = Counts {
            level0_changed: 1,
            max_code_diff: [1, 0, 0],
            ..same.clone()
        };
        assert_eq!((d.contract, &d.total), ("PASS", &want));

        // BC7, 8x8, one level of four mode-6 blocks; block 2's endpoint alpha differs: 16 texels, 1 block (hand values).
        let bc7 = DdsDesc {
            width: 8,
            height: 8,
            format: Format::Bc7,
            srgb: false,
            header: ResolvedHeader::Dx10,
        };
        let block = mode6(10, 40, 90, 120);
        let base: Vec<u8> = block.repeat(4);
        let mut cand = base.clone();
        cand[32..48].copy_from_slice(&mode6(10, 40, 90, 20));
        let decoded =
            |bytes: &[u8]| match decode_level(DdsPixelFormat::Bc7 { srgb: false }, 8, 8, bytes) {
                Ok(Decoded::Ldr(px)) => px,
                other => panic!("{other:?}"),
            };
        assert!(
            decoded(&base).iter().all(|p| *p == [20, 80, 180, 240]),
            "premise: mode 6 with index 0 decodes to endpoint 0"
        );
        let p = pair();
        write(&p.base, "c.dds", &bc7, &[base]);
        write(&p.cand, "c.dds", &bc7, &[cand]);
        let d = p.diff();
        assert_shape(&d);
        let want = Counts {
            alpha_changed: 16,
            level0_changed: 16,
            bc7_blocks_changed: vec![1],
            ..Counts::default()
        };
        assert_eq!((d.contract, &d.total), ("PASS", &want), "{:?}", d.reasons);

        // A file on one side only: FAIL, named.
        let p = pair();
        write(&p.base, "t.dds", &desc, &levels);
        write(&p.cand, "t.dds", &desc, &levels);
        write(&p.base, "gone.dds", &desc, &levels);
        let d = p.diff();
        assert_eq!(d.contract, "FAIL");
        assert_eq!(d.one_side_only, ["gone.dds"]);
        assert!(
            d.reasons
                .iter()
                .any(|r| r.contains("one side only") && r.contains("gone.dds")),
            "{:?}",
            d.reasons
        );

        // A mip count that differs: FAIL, named.
        let p = pair();
        write(&p.base, "t.dds", &desc, &levels);
        write(&p.cand, "t.dds", &desc, &levels[..4]);
        let d = p.diff();
        assert_eq!(d.contract, "FAIL");
        assert_eq!(d.files["t.dds"].mips, [5, 4]);
        assert!(
            d.reasons
                .iter()
                .any(|r| r.contains("mips") && r.contains("t.dds")),
            "{:?}",
            d.reasons
        );

        // A file that does not parse, and two empty trees: FAIL, never equal.
        let p = pair();
        std::fs::write(p.base.join("bad.dds"), b"not a dds").unwrap();
        std::fs::write(p.cand.join("bad.dds"), b"not a dds").unwrap();
        let d = p.diff();
        assert_eq!(d.contract, "FAIL");
        assert_eq!(
            d.decode_errors.len(),
            2,
            "one per side: {:?}",
            d.decode_errors
        );
        let d = pair().diff();
        assert_eq!(d.contract, "FAIL");
        assert!(
            d.reasons.iter().any(|r| r.contains("no DDS")),
            "{:?}",
            d.reasons
        );
    }

    /// K3's comparison by value (hand values): -0.0 against 0.0 agrees (`c.max(0.0)` and `c.clamp(0.0, 1.0)` may give
    /// either sign), 1.5 against 1.0 differs and counts above 1, a NaN differs, and another mip 0 is not compared.
    /// Catches a bit comparison, a `min(1)` step that hides 1.5 against 1.0 (or reads a NaN as 1.0), and an
    /// unchecked mip 0.
    #[test]
    fn k3_compares_values_not_bits() {
        use crate::image::Rgba32F;
        let chain = |level1: [f32; 3]| {
            vec![
                Rgba32F::new(2, 1, [0.5, 0.5, 0.5, 1.0]),
                Rgba32F::new(1, 1, [level1[0], level1[1], level1[2], 1.0]),
            ]
        };
        let l = k3::compare(&chain([-0.0, 1.0, 0.25]), &chain([0.0, 1.0, 0.25])).unwrap();
        assert_eq!((l[0].differing, l[0].above_one, l[0].texels), (0, 0, 1));
        assert_eq!(l[0].max_hdr, Some(1.0));
        // KF-C18: the HDR chain is clamped at 1 too, so 1.5 against 1.0 is a difference and counts above 1.
        let l = k3::compare(&chain([0.0, 1.5, 0.25]), &chain([0.0, 1.0, 0.25])).unwrap();
        assert_eq!((l[0].differing, l[0].above_one), (1, 1));
        let l = k3::compare(&chain([f32::NAN, 0.5, 0.25]), &chain([1.0, 0.5, 0.25])).unwrap();
        assert_eq!(l[0].differing, 1);
        let mut other = chain([0.0, 0.5, 0.25]);
        other[0].px[1][2] = 0.75;
        let e = k3::compare(&chain([0.0, 0.5, 0.25]), &other).unwrap_err();
        assert_eq!(e, "mip 0 differs");
    }

    /// K3 counts every texel of every level: a buffer shorter than `width x height` is an error on either side and at
    /// any level (hand values: a 2x1 level holds 2 texels). Catches a `zip` that stops at the shorter buffer and a
    /// count read from the HDR side alone, either of which passes with fewer texels compared than reported.
    #[test]
    fn k3_refuses_a_short_buffer_at_any_level() {
        use crate::image::Rgba32F;
        let chain = || {
            vec![
                Rgba32F::new(2, 1, [0.5, 0.5, 0.5, 1.0]),
                Rgba32F::new(2, 1, [0.25, 0.25, 0.25, 1.0]),
            ]
        };
        assert!(k3::compare(&chain(), &chain()).is_ok());
        for level in [0, 1] {
            let mut short = chain();
            short[level].px.pop();
            let e = k3::compare(&chain(), &short).unwrap_err();
            assert!(
                e.contains("srgb") && e.contains(&format!("level {level}")),
                "{e}"
            );
            let e = k3::compare(&short, &chain()).unwrap_err();
            assert!(
                e.contains("hdr") && e.contains(&format!("level {level}")),
                "{e}"
            );
        }
    }

    /// K3 compares a BC6H plan with a BC7 plan only: the sRGB settings given to both plans leave nothing compared,
    /// every output skipped with its format named. Catches a pair that checks readiness and the filter but not the
    /// format, which compares BC7 with itself and passes with zero differences.
    #[test]
    fn k3_refuses_a_pair_that_is_not_bc6h_against_bc7() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("textures/fx/lamp.png");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(64, 64, |x, y| {
            let v = if x < 32 { 9000u16 } else { 52000 };
            image::Rgb([v, 20000 + (y * 400) as u16, 65535 - v])
        })
        .save(&p)
        .unwrap();
        let sets = "format=bc7;alpha.policy=remove;mips.filter=kaiser";
        let r = k3::report_with(d.path(), sets, sets);
        assert_eq!(r.pairs, 0);
        assert_eq!(r.skipped.len(), 1, "{:?}", r.skipped);
        assert!(
            r.skipped[0].reason.contains("bc6h job resolved format"),
            "{:?}",
            r.skipped
        );
        assert!(r.files.is_empty());
    }

    /// The K3 run on three generated 64x64 16-bit sources (mid-tones with a hard step), typed by `[files]` as the
    /// BC6H corpus's `sdc.toml` types them: `pbr_emissive`, `glow` and `diffuse`. Every job resolves Ready with Kaiser
    /// on both sides, every pair is compared with levels 1 to 6 at their sizes, the HDR chain clamped at 1 equals the
    /// sRGB chain, and the JSON carries the field names `check-criteria.py` reads. Catches a set string that leaves a
    /// job not Ready or not Kaiser, keys that do not match across the two plans, a level row with the wrong size or
    /// count, and a pair whose two sides start from different mip 0s.
    #[test]
    fn k3_report_compares_both_kaiser_paths_on_generated_sources() {
        let d = tempfile::tempdir().unwrap();
        let toml = "[files.\"pbr/lamp_g.png\"]\nsubtype = \"pbr_emissive\"\n\
                    [files.\"effects/flame_g.png\"]\nsubtype = \"glow\"\n\
                    [files.\"armor/iron.png\"]\nsubtype = \"diffuse\"\n";
        std::fs::write(d.path().join("sdc.toml"), toml).unwrap();
        for rel in [
            "textures/pbr/lamp_g.png",
            "textures/effects/flame_g.png",
            "textures/armor/iron.png",
        ] {
            let p = d.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            image::ImageBuffer::from_fn(64, 64, |x, y| {
                let v = if x < 32 { 9000u16 } else { 52000 };
                image::Rgb([v, 20000 + (y * 400) as u16, 65535 - v])
            })
            .save(&p)
            .unwrap();
        }
        let r = k3::report(d.path());
        assert!(r.skipped.is_empty(), "{:?}", r.skipped);
        assert_eq!(r.pairs, 3);
        assert_eq!(r.files.len(), 3);
        for (key, f) in &r.files {
            let sizes: Vec<_> = f
                .levels
                .iter()
                .map(|l| (l.level, l.width, l.height))
                .collect();
            let want: Vec<_> = (1..=6usize).map(|l| (l, 64 >> l, 64 >> l)).collect();
            assert_eq!(sizes, want, "{key}");
            assert!(f
                .levels
                .iter()
                .all(|l| l.texels == u64::from(l.width * l.height)));
        }
        assert_eq!(r.totals.differing, 0);
        let v = serde_json::to_value(&r).unwrap();
        let level = &v["files"].as_object().unwrap().values().next().unwrap()["levels"][0];
        for k in [
            "level",
            "width",
            "height",
            "texels",
            "differing",
            "above_one",
            "max_hdr",
        ] {
            assert!(level.get(k).is_some(), "{k}: {level}");
        }
        for k in ["differing", "above_one", "max_hdr"] {
            assert!(v["totals"].get(k).is_some(), "{k}");
        }
        assert!(v["pairs"].is_u64() && v["skipped"].is_array());
    }
}
