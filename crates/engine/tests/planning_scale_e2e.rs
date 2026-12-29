//! Batch P1, review M1: the planner's per-file lookups on a whole synthetic batch planned through the production code
//! (`Session::plan_and_keep`), counted across its worker threads (`engine::visits::total`). The tests in
//! `planning_scale.rs` drive single functions; this one fails when a call site in the planner goes back to a scan or
//! rebuilds an index per set. It is the only test of this binary: the counts are process-wide.
use engine::api::{BatchRequest, CancelToken};
use engine::config::Target;
use engine::events::{Reporter, VecSink};
use engine::session::Session;
use engine::visits::{self, Row};
use image::{ImageBuffer, Luma, Rgb};
use std::sync::Arc;

/// Sets planned; each has a colour map, a roughness, a metallic and an AO map (one `_rmaos` recipe), an opacity helper
/// (an alpha fill into the colour map) and a kept `_n.dds`.
const SETS: usize = 1200;

fn write_batch(root: &std::path::Path) {
    let dir = root.join("in/dir");
    std::fs::create_dir_all(&dir).unwrap();
    let desc = engine::dds::DdsDesc {
        width: 4,
        height: 4,
        format: engine::config::Format::Rgba8,
        srgb: false,
        header: engine::dds::ResolvedHeader::Dx10,
    };
    let dds = engine::dds::dds_bytes(&desc, &[vec![0u8; 64]]).unwrap();
    for i in 0..SETS {
        let s = format!("s{i:04}");
        ImageBuffer::from_fn(4, 4, |x, y| {
            Rgb([(x * 9 + i as u32) as u8, (y * 7) as u8, 40])
        })
        .save(dir.join(format!("{s}.png")))
        .unwrap();
        for (n, suffix) in ["roughness", "metallic", "ao", "opacity"]
            .iter()
            .enumerate()
        {
            ImageBuffer::from_fn(4, 4, |x, _| Luma([(x * 5 + n as u32 * 40) as u8]))
                .save(dir.join(format!("{s}_{suffix}.png")))
                .unwrap();
        }
        std::fs::write(dir.join(format!("{s}_n.dds")), &dds).unwrap();
    }
}

#[test]
fn a_whole_batch_plans_without_a_scan_or_an_index_per_set() {
    let tmp = tempfile::tempdir().unwrap();
    write_batch(tmp.path());
    let mut req = BatchRequest::new(
        vec![tmp.path().join("in")],
        tmp.path().join("out"),
        Target::Cs,
    );
    req.recursive = true;
    // A few GUI shader choices, so the folded-id index is in use.
    let probe = req.output_root.clone();
    for i in 0..20 {
        let id = format!("dir/s{i:04}");
        assert!(!engine::sets::set_key(&probe, &id).is_empty());
        req.set_shaders.insert(id, engine::shader::Shader::Default);
    }
    let session = Session::new().unwrap();
    let reporter = Reporter::new(Arc::new(VecSink::default()), "t");
    visits::reset();
    session
        .plan_and_keep(req, &reporter, &CancelToken::default())
        .unwrap();
    let n = SETS as u64;
    let t = visits::total;
    // Each of the n recipes and n alpha fills finds its set by a search: about log2(n) comparisons each. A call site that scans instead of searching reads far above; one that bypasses the search reads
    // below.
    let log = u64::from(n.ilog2());
    let lookups = t(Row::SetLookup);
    assert!(
        (2 * n * (log - 2)..=2 * n * (log + 4)).contains(&lookups),
        "{lookups} set-key comparisons for {n} sets"
    );
    // One kept-DDS index per plan, then one lookup per kept DDS member.
    assert_eq!(t(Row::KeptBuilds), 1);
    let kept = t(Row::SkippedPaths);
    assert!((2 * n..=4 * n).contains(&kept), "{kept} kept-DDS visits");
    // One sharer index for the helper reports, one image-path index for the recipes' reads.
    assert_eq!(t(Row::SharerBuilds), 1);
    assert_eq!(t(Row::PackBuilds), 1);
    let visits = t(Row::FillLookups);
    assert_eq!(visits, 4 * n);
    let fills = t(Row::FillTargets);
    assert!((n..=8 * n).contains(&fills), "{fills} fill job visits");
    // The shader choices index their sets a bounded number of times (the pre-edit, prepare and plan calls), not once
    // per set.
    let builds = t(Row::ShaderBuilds);
    assert!((1..=6).contains(&builds), "{builds} folded-id indexes");
    // The joins check the order of the sets once each.
    let sorted = t(Row::SortChecks);
    assert!((1..=6).contains(&sorted), "{sorted} sortedness checks");
    assert_eq!(t(Row::DerivedBuilds), 0);
}
