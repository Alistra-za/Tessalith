//! M4 Task 8: which sets bake (spec §6.2–6.3), the four SET-* codes, the switch and shared roughness slots
//! (DECISIONS R7–R10, Note PU).
use engine::api::*;
use engine::codes::{Code, Severity};
use engine::config::*;
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, JobStatus, ResolvedJob};
use engine::sets::SetEdit;
use image::{ImageBuffer, Luma, Rgb, Rgba};
use std::path::Path;
use std::sync::Arc;

/// An `_n` whose columns alternate between two tilts (unit length, short footprints).
fn normal(dir: &Path, rel: &str, w: u32, h: u32) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(w, h, |x, _| {
        Rgb([if x % 2 == 0 { 204u8 } else { 51 }, 128, 230])
    })
    .save(p)
    .unwrap();
}

/// An RGBA `_n` like `normal` (same tilts), with `a` (a specular) in its alpha: the case `normal` cannot make.
fn normal_with_alpha(dir: &Path, rel: &str, w: u32, h: u32, a: u8) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(w, h, |x, _| {
        Rgba([if x % 2 == 0 { 204u8 } else { 51 }, 128, 230, a])
    })
    .save(p)
    .unwrap();
}

fn rough(dir: &Path, rel: &str, w: u32, h: u32) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(w, h, |x, _| Rgba([(x * 4) as u8, 0, 200, 255]))
        .save(p)
        .unwrap();
}

fn gray(dir: &Path, rel: &str, v: u8) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| Luma([v.wrapping_add(x as u8)]))
        .save(p)
        .unwrap();
}

fn fake_dds(dir: &Path, rel: &str) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b"DDS not a real texture").unwrap();
}

fn req(dir: &Path, sets: &[&str]) -> BatchRequest {
    let mut r = BatchRequest::new(vec![dir.join("in")], dir.join("out"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    r
}

#[path = "common/plan_events.rs"]
mod plan_events;
use plan_events::plan_events as plan;

fn job<'a>(p: &'a Plan, tail: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.input.to_string_lossy().replace('\\', "/").ends_with(tail))
        .unwrap_or_else(|| panic!("no job for {tail}"))
}

fn codes(j: &ResolvedJob) -> Vec<Code> {
    j.warnings.iter().map(|w| w.code).collect()
}

fn set_codes(j: &ResolvedJob) -> Vec<Code> {
    codes(j)
        .into_iter()
        .filter(|c| c.as_str().starts_with("SET-"))
        .collect()
}

/// `set_resolved.bake` of the set whose key ends with `tail`.
fn bake_flag(ev: &[EngineEvent], tail: &str) -> bool {
    ev.iter()
        .find_map(|e| match &e.kind {
            EventKind::SetResolved { bake, .. }
                if e.set.as_deref().is_some_and(|s| s.ends_with(tail)) =>
            {
                Some(*bake)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no set_resolved for {tail}"))
}

#[test]
fn an_n_and_its_rmaos_bake_and_the_n_stays_as_resolved() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let (p, ev) = plan(req(d.path(), &[]));
    let b = job(&p, "iron_rmaos.png")
        .bake
        .as_ref()
        .expect("the rmaos bakes");
    assert!(b.normal.ends_with("iron_n.png"));
    assert_eq!(b.shift, 0);
    assert!(b.stamp.is_some());
    let n = job(&p, "iron_n.png");
    assert_eq!(n.profile.mips.normal, NormalMips::Renormalize);
    assert_eq!(n.provenance["mips.normal"].to_string(), "builtin");
    assert!(bake_flag(&ev, "textures/pbr/iron"));
    assert!(set_codes(n).is_empty(), "{:?}", n.warnings);
    assert!(set_codes(job(&p, "iron_rmaos.png")).is_empty());
}

#[test]
fn rmaos_and_rfaos_in_one_set_both_bake() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/skin_n.png", 64, 64);
    rough(d.path(), "textures/pbr/skin_rmaos.png", 64, 64);
    rough(d.path(), "textures/pbr/skin_rfaos.png", 64, 64);
    let (p, _) = plan(req(d.path(), &[]));
    assert!(job(&p, "skin_rmaos.png").bake.is_some());
    assert!(job(&p, "skin_rfaos.png").bake.is_some());
}

#[test]
fn a_packed_rmaos_bakes_like_a_prepacked_one() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    gray(d.path(), "textures/pbr/iron_roughness.png", 120);
    gray(d.path(), "textures/pbr/iron_ao.png", 200);
    let (p, ev) = plan(req(d.path(), &[]));
    let packed = p
        .jobs
        .iter()
        .find(|j| j.pack.is_some())
        .expect("a packed rmaos");
    assert!(packed.bake.is_some(), "{:?}", packed.warnings);
    assert!(bake_flag(&ev, "textures/pbr/iron"));
}

/// Trace-debug 2026-11-04 #5 (Note FO5): a packed member's shift uses the common canvas the pack is built at
/// (Note FM30), not its first source's own size.
#[test]
fn packed_member_bake_shift_uses_the_common_canvas_size() {
    let sized = |dir: &Path, rel: &str, w: u32, h: u32| {
        let p = dir.join("in").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        ImageBuffer::from_fn(w, h, |x, _| Luma([x as u8]))
            .save(p)
            .unwrap();
    };
    // (roughness, ao, normal) sizes and the shift the run will compute.
    for ((r, a, n), shift) in [((32u32, 64u32, 64u32), 0i32), ((64, 128, 64), -1)] {
        let d = tempfile::tempdir().unwrap();
        normal(d.path(), "textures/pbr/iron_n.png", n, n);
        sized(d.path(), "textures/pbr/iron_roughness.png", r, r);
        sized(d.path(), "textures/pbr/iron_ao.png", a, a);
        let (p, _) = plan(req(d.path(), &[]));
        let packed = p
            .jobs
            .iter()
            .find(|j| j.pack.is_some())
            .expect("a packed rmaos");
        assert!(
            packed.input.ends_with("iron_roughness.png"),
            "{:?}",
            packed.input
        );
        assert_eq!(
            packed.bake.as_ref().map(|b| b.shift),
            Some(shift),
            "{r}/{a}/{n}: {:?}",
            packed.warnings
        );
    }
}

/// Note FO5: `input_dims` (via `job_dims`) sizes a pack source by content, as Load reads it: a PNG named `.jpg`.
#[test]
fn a_mislabelled_pack_source_is_sized_by_content() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    let sized = |rel: &str, w: u32, ext: image::ImageFormat| {
        let p = d.path().join("in").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        ImageBuffer::from_fn(w, w, |x, _| Luma([x as u8]))
            .save_with_format(p, ext)
            .unwrap();
    };
    sized(
        "textures/pbr/iron_roughness.png",
        32,
        image::ImageFormat::Png,
    );
    sized("textures/pbr/iron_ao.jpg", 64, image::ImageFormat::Png);
    let (p, _) = plan(req(d.path(), &[]));
    let packed = p
        .jobs
        .iter()
        .find(|j| j.pack.is_some())
        .expect("a packed rmaos");
    assert_eq!(
        packed.bake.as_ref().map(|b| b.shift),
        Some(0),
        "{:?}",
        packed.warnings
    );
}

#[test]
fn size_ratios_give_the_level_shift() {
    for ((nw, nh), (mw, mh), shift) in [
        ((128u32, 128u32), (64u32, 64u32), 1i32),
        ((32, 32), (64, 64), -1),
        ((128, 64), (64, 32), 1),
    ] {
        let d = tempfile::tempdir().unwrap();
        normal(d.path(), "textures/pbr/iron_n.png", nw, nh);
        rough(d.path(), "textures/pbr/iron_rmaos.png", mw, mh);
        let (p, _) = plan(req(d.path(), &[]));
        let m = job(&p, "iron_rmaos.png");
        assert_eq!(
            m.bake.as_ref().map(|b| b.shift),
            Some(shift),
            "{nw}x{nh} / {mw}x{mh}: {:?}",
            m.warnings
        );
    }
}

#[test]
fn an_aspect_mismatch_fits_and_bakes() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 32);
    let (p, ev) = plan(req(d.path(), &[]));
    let m = job(&p, "iron_rmaos.png");
    let b = m.bake.as_ref().unwrap();
    assert_eq!((b.shift, b.fit), (0, Some((64, 32))));
    assert!(!codes(m).contains(&Code::SetBakeRatio), "{:?}", m.warnings);
    assert!(bake_flag(&ev, "textures/pbr/iron"));
}

#[test]
fn a_pair_that_lines_up_stays_on_the_shift_path() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 128, 128);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 32, 32);
    let (p, _) = plan(req(d.path(), &[]));
    let b = job(&p, "iron_rmaos.png").bake.as_ref().unwrap();
    assert_eq!((b.shift, b.fit), (2, None));
}

/// A written `rfaos` on the skin set `b` (a fuzz map alone is no skin evidence, Fuzz-1).
const B_RFAOS: &str = "[files.\"textures/actors/skin/b_rfaos\".packing]\nrecipe = \"rfaos\"\n";

#[test]
fn a_packed_rfaos_fits_to_its_canvas() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/actors/skin/b_n.png", 64, 32);
    gray(d.path(), "textures/actors/skin/b_roughness.png", 120);
    gray(d.path(), "textures/actors/skin/b_fuzz.png", 30);
    std::fs::write(d.path().join("in/sdc.toml"), B_RFAOS).unwrap();
    let (p, _) = plan(req(d.path(), &[]));
    let b = p
        .jobs
        .iter()
        .find(|j| j.pack.is_some())
        .expect("a packed rfaos");
    assert_eq!(
        b.output.file_name().unwrap().to_string_lossy(),
        "b_rfaos.dds"
    );
    assert_eq!(
        b.bake.as_ref().unwrap().fit,
        Some((64, 64)),
        "{:?}",
        b.warnings
    );
}

/// Note PR4: only packed roughness (`_rmaos`, `_rfaos`) is the `_n`'s bake companion. A `_cnr` (Roughness in A) or a
/// complex `_m` (Glossiness in G) beside an `_n` leaves the `_n` without one and takes no roughness bake.
#[test]
fn coat_and_complex_m_are_no_roughness_companion() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    normal_with_alpha(d.path(), "textures/pbr/iron_cnr.png", 64, 64, 90);
    normal(d.path(), "textures/pbr/bolt_n.png", 64, 64);
    rough(d.path(), "textures/pbr/bolt_m.png", 64, 64);
    let (p, _) = plan(req(
        d.path(),
        &["file:**/bolt_m.png.subtype=complex_material"],
    ));
    assert_eq!(job(&p, "iron_cnr.png").profile.subtype, Subtype::CoatNormal);
    assert_eq!(
        job(&p, "bolt_m.png").profile.subtype,
        Subtype::ComplexMaterial
    );
    for tail in ["iron_n.png", "bolt_n.png"] {
        let j = job(&p, tail);
        assert_eq!(set_codes(j), vec![Code::SetMissingCompanion], "{tail}");
    }
    for tail in ["iron_cnr.png", "bolt_m.png"] {
        let j = job(&p, tail);
        assert!(j.bake.is_none(), "{tail}");
        assert!(set_codes(j).is_empty(), "{tail}: {:?}", j.warnings);
    }
    rough(d.path(), "textures/pbr/iron_rfaos.png", 64, 64);
    let (p, _) = plan(req(
        d.path(),
        &["file:**/bolt_m.png.subtype=complex_material"],
    ));
    assert!(job(&p, "iron_rfaos.png").bake.is_some());
    assert!(set_codes(job(&p, "iron_n.png")).is_empty());
}

#[test]
fn a_lone_n_or_a_lone_rmaos_in_a_pbr_set_is_set_missing_companion_info() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/steel_rmaos.png", 64, 64);
    for (setting, base) in [
        (
            "file:**/iron_n.png.mips.normal_base=renormalize",
            NormalBase::Renormalize,
        ),
        ("file:**/iron_n.png.mips.normal_base=keep", NormalBase::Keep),
    ] {
        let (p, _) = plan(req(d.path(), &[setting]));
        assert_eq!(job(&p, "iron_n.png").profile.mips.normal_base, base);
        for (tail, needle) in [
            (
                "iron_n.png",
                "no _rmaos or _rfaos in this set, so there is no roughness bake",
            ),
            (
                "steel_rmaos.png",
                "Variance bake has no normal map to read: no _n in this set",
            ),
        ] {
            let j = job(&p, tail);
            assert_eq!(set_codes(j), vec![Code::SetMissingCompanion], "{tail}");
            let w = &j.warnings[j.warnings.len() - 1];
            assert_eq!(w.severity, Severity::Info);
            assert!(w.message.contains(needle), "{tail}: {}", w.message);
        }
    }
}

#[test]
fn flow_without_n_and_msn_without_s_are_set_missing_companion() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/hair/h_flow.png", 64, 64);
    normal(d.path(), "textures/a/w_msn.png", 64, 64);
    let (p, _) = plan(req(d.path(), &[]));
    assert_eq!(
        set_codes(job(&p, "h_flow.png")),
        vec![Code::SetMissingCompanion]
    );
    assert_eq!(
        set_codes(job(&p, "w_msn.png")),
        vec![Code::SetMissingCompanion]
    );
}

/// Review Focus 2.
#[test]
fn a_dds_companion_is_set_companion_dds_in_both_directions() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    fake_dds(d.path(), "textures/pbr/iron_rmaos.dds");
    fake_dds(d.path(), "textures/pbr/steel_n.dds");
    rough(d.path(), "textures/pbr/steel_rmaos.png", 64, 64);
    let (p, _) = plan(req(d.path(), &[]));
    for tail in ["iron_n.png", "steel_rmaos.png"] {
        let j = job(&p, tail);
        assert_eq!(set_codes(j), vec![Code::SetCompanionDds], "{tail}");
        let w = j
            .warnings
            .iter()
            .find(|w| w.code == Code::SetCompanionDds)
            .unwrap();
        assert_eq!(w.severity, Severity::Warning);
        if tail == "iron_n.png" {
            assert!(
                w.message
                    .contains("no roughness bake. Supply the original image"),
                "{}",
                w.message
            );
        }
        assert!(
            w.data["companion"].as_str().unwrap().ends_with(".dds"),
            "{tail}: {}",
            w.data
        );
    }
    assert!(job(&p, "steel_rmaos.png").bake.is_none());
}

#[test]
fn a_dds_roughness_outside_the_batch_explains_the_missing_bake() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    fake_dds(d.path(), "textures/pbr/iron_rmaos.dds");
    let mut r = req(d.path(), &["file:**/iron_n.png.mips.normal_base=keep"]);
    r.inputs = vec![d.path().join("in/textures/pbr/iron_n.png")];
    let (p, _) = plan(r);
    let w = job(&p, "iron_n.png")
        .warnings
        .iter()
        .find(|w| w.code == Code::SetCompanionDds)
        .unwrap();
    assert!(w.message.contains("not in this batch"), "{}", w.message);
    assert!(
        w.message
            .contains("no roughness bake. Supply the original image"),
        "{}",
        w.message
    );
}

/// Review Focus 2: converting one file of a set leaves the other on disk.
#[test]
fn a_companion_on_disk_but_not_in_the_batch_is_not_reported() {
    for given in ["iron_n.png", "iron_rmaos.png"] {
        let d = tempfile::tempdir().unwrap();
        normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
        rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
        let mut r = req(d.path(), &[]);
        r.inputs = vec![d.path().join("in/textures/pbr").join(given)];
        let (p, _) = plan(r);
        let j = job(&p, given);
        assert!(set_codes(j).is_empty(), "{given}: {:?}", j.warnings);
        assert!(j.bake.is_none());
    }
}

/// Review Focus 2: a member moved into the set from another folder bakes from the `_n`'s real path.
#[test]
fn a_member_from_another_folder_bakes_from_its_own_path() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "other/iron_rmaos.png", 64, 64);
    let mut r = req(d.path(), &[]);
    r.set_edits = vec![SetEdit::Move {
        file: "other/iron_rmaos.png".into(),
        to: "textures/pbr/iron".into(),
    }];
    let (p, _) = plan(r);
    let b = job(&p, "other/iron_rmaos.png")
        .bake
        .as_ref()
        .expect("the moved rmaos bakes");
    assert!(b.normal.ends_with("textures/pbr/iron_n.png"));
}

/// Note PU: the switch is the `_rmaos`'s own; its set does not bake and neither texture says anything.
#[test]
fn an_rmaos_switched_off_does_not_bake() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let (p, ev) = plan(req(
        d.path(),
        &["file:**/iron_rmaos.png.mips.variance_bake=false"],
    ));
    assert!(job(&p, "iron_rmaos.png").bake.is_none());
    for tail in ["iron_rmaos.png", "iron_n.png"] {
        assert!(set_codes(job(&p, tail)).is_empty(), "{tail}");
    }
    assert!(!bake_flag(&ev, "textures/pbr/iron"));
}

/// A shared roughness skips the bake, and its borrower reports nothing missing (DECISIONS R7).
#[test]
fn a_shared_roughness_is_never_baked_and_reports_nothing() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    normal(d.path(), "textures/pbr/steel_n.png", 64, 64);
    let mut r = req(d.path(), &[]);
    r.shared_roughness = ["textures/pbr/iron", "textures/pbr/steel"]
        .into_iter()
        .map(String::from)
        .collect();
    let (p, ev) = plan(r);
    assert!(job(&p, "iron_rmaos.png").bake.is_none());
    assert!(set_codes(job(&p, "steel_n.png")).is_empty());
    assert!(set_codes(job(&p, "iron_rmaos.png")).is_empty());
    assert!(!bake_flag(&ev, "textures/pbr/iron"));
}

fn borrow(r: &mut BatchRequest, pairs: &[(&str, &str)]) {
    r.borrowed_normal = pairs
        .iter()
        .map(|(b, o)| ((*b).to_string(), (*o).to_string()))
        .collect();
}

/// DECISIONS Note R M4-final-1: a set whose Normal slot is borrowed (GUI share) bakes its own roughness from the
/// owner set's `_n`, and neither set reports a missing companion.
#[test]
fn a_borrowed_n_bakes_the_borrowers_own_roughness() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    rough(d.path(), "textures/pbr/steel_rmaos.png", 32, 32);
    // An owner with no roughness of its own lends its `_n` too.
    normal(d.path(), "textures/pbr/copper_n.png", 64, 64);
    rough(d.path(), "textures/pbr/brass_rmaos.png", 64, 64);
    let mut r = req(d.path(), &[]);
    borrow(
        &mut r,
        &[
            ("textures/pbr/steel", "textures/pbr/iron"),
            ("textures/pbr/brass", "textures/pbr/copper"),
        ],
    );
    let (p, ev) = plan(r);
    let s = job(&p, "steel_rmaos.png");
    let b = s.bake.as_ref().expect("the borrower's rmaos bakes");
    assert!(b.normal.ends_with("iron_n.png"));
    assert_eq!(b.shift, 1); // the 64 px `_n` over a 32 px member
    assert!(b.stamp.is_some());
    assert!(set_codes(s).is_empty(), "{:?}", s.warnings);
    assert!(job(&p, "iron_rmaos.png").bake.is_some());
    assert!(bake_flag(&ev, "textures/pbr/steel"));
    let brass = job(&p, "brass_rmaos.png");
    assert!(brass
        .bake
        .as_ref()
        .is_some_and(|b| b.normal.ends_with("copper_n.png")));
    assert!(set_codes(brass).is_empty(), "{:?}", brass.warnings);
    let copper = job(&p, "copper_n.png");
    assert!(set_codes(copper).is_empty(), "{:?}", copper.warnings);
    assert!(bake_flag(&ev, "textures/pbr/brass"));
    assert!(!bake_flag(&ev, "textures/pbr/copper"));
}

fn shared_cloak(dir: &Path, overrides: &[&str]) -> BatchRequest {
    let mut r = req(dir, overrides);
    let lender = "textures/pbr/02/cloak";
    let source = "textures/pbr/07/cloak_roughness.png";
    normal(dir, &format!("{lender}_n.png"), 64, 64);
    gray(dir, source, 45);
    let mut users = std::collections::BTreeMap::new();
    for id in [
        "textures/pbr/07/cloak",
        "textures/pbr/08/cloak",
        "textures/pbr/09/cloak",
    ] {
        gray(dir, &format!("{id}_d.png"), 100);
        r.set_shaders
            .insert(id.into(), engine::shader::Shader::Pbr.into());
        r.borrowed_normal.insert(id.into(), lender.into());
        users.insert(
            id.into(),
            Some((
                lender.into(),
                dir.join("in").join(format!("{lender}_n.png")),
            )),
        );
    }
    r.shared_roughness_groups.push(SharedRoughness {
        producer: "textures/pbr/07/cloak".into(),
        source: None,
        subtype: Subtype::Rmaos,
        users,
    });
    r
}

fn cloak_pack(p: &Plan) -> &ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.output.ends_with("07/cloak_rmaos.dds"))
        .expect("producer's pack")
}

#[test]
fn shared_cloak_bakes_once_from_the_lent_normal() {
    let d = tempfile::tempdir().unwrap();
    let (p, ev) = plan(shared_cloak(d.path(), &[]));
    let m = cloak_pack(&p);
    let n = job(&p, "02/cloak_n.png");
    assert_eq!(m.bake.as_ref().map(|b| &b.normal), Some(&n.input));
    assert_eq!(p.jobs.iter().filter(|j| j.bake.is_some()).count(), 1);
    assert!(bake_flag(&ev, "07/cloak"));
    assert!(!bake_flag(&ev, "08/cloak") && !bake_flag(&ev, "09/cloak"));
    assert!(set_codes(m).is_empty());
}

#[test]
fn shared_cloak_with_different_normals_warns_on_the_producer() {
    let d = tempfile::tempdir().unwrap();
    let mut r = shared_cloak(d.path(), &[]);
    let other = "textures/pbr/09/cloak";
    let path = format!("{other}_n.png");
    normal(d.path(), &path, 64, 64);
    r.borrowed_normal.remove(other);
    r.shared_roughness_groups[0].users.insert(
        other.into(),
        Some((other.into(), d.path().join("in").join(path))),
    );
    let (p, _) = plan(r);
    let m = cloak_pack(&p);
    assert!(m.bake.is_none());
    assert_eq!(set_codes(m), [Code::SetSharedRoughnessNormal]);
    assert!(m
        .warnings
        .iter()
        .any(|w| w.message.contains("sets use different normal maps")));
}

fn assert_unverified_cloak(p: &Plan, user: &str) {
    let m = cloak_pack(p);
    assert!(
        m.bake.is_none(),
        "unverified normal must leave the pack unbaked"
    );
    assert_eq!(set_codes(m), [Code::SetSharedRoughnessNormal]);
    let w = m
        .warnings
        .iter()
        .find(|w| w.code == Code::SetSharedRoughnessNormal)
        .unwrap();
    assert!(
        w.message.contains(user) && w.message.contains("no verified normal map"),
        "{}",
        w.message
    );
}

#[test]
fn shared_cloak_with_a_non_priority_normal_of_the_same_lender_warns() {
    let d = tempfile::tempdir().unwrap();
    let mut r = shared_cloak(d.path(), &["file:**/second_n.png.subtype=normal"]);
    let second = "textures/pbr/02/second_n.png";
    let lender = "textures/pbr/02/cloak";
    let user = "textures/pbr/09/cloak";
    normal(d.path(), second, 64, 64);
    r.set_edits.push(SetEdit::Move {
        file: second.into(),
        to: lender.into(),
    });
    r.shared_roughness_groups[0].users.insert(
        user.into(),
        Some((lender.into(), d.path().join("in").join(second))),
    );
    let (p, _) = plan(r);
    let preferred = job(&p, "02/cloak_n.png");
    let other = job(&p, "02/second_n.png");
    assert_eq!(preferred.set_key, other.set_key);
    assert_eq!(preferred.profile.subtype, Subtype::PbrNormal);
    assert_eq!(other.profile.subtype, Subtype::Normal);
    assert_unverified_cloak(&p, user);
}

#[test]
fn shared_cloak_with_an_empty_normal_slot_warns() {
    let d = tempfile::tempdir().unwrap();
    let mut r = shared_cloak(d.path(), &[]);
    let user = "textures/pbr/08/cloak";
    r.shared_roughness_groups[0].users.insert(user.into(), None);
    let (p, _) = plan(r);
    assert_unverified_cloak(&p, user);
}

#[test]
fn shared_cloak_with_an_undecided_normal_warns() {
    let d = tempfile::tempdir().unwrap();
    let mut r = shared_cloak(d.path(), &[]);
    let dir = d.path().join("in/textures/pbr/02");
    let input = dir.join("cloak_normal.png");
    std::fs::rename(dir.join("cloak_n.png"), &input).unwrap();
    for (_, path) in r.shared_roughness_groups[0].users.values_mut().flatten() {
        *path = input.clone();
    }
    r.accept = AcceptSuggestions::None;
    let (p, _) = plan(r);
    assert!(matches!(
        job(&p, "02/cloak_normal.png").status,
        engine::policy::JobStatus::Unresolved { .. }
    ));
    assert_unverified_cloak(&p, "textures/pbr/07/cloak");
}

#[test]
fn shared_cloak_with_an_explicitly_excluded_user_skips_the_bake() {
    for excluded in ["textures/pbr/07/cloak", "textures/pbr/09/cloak"] {
        let d = tempfile::tempdir().unwrap();
        let mut r = shared_cloak(d.path(), &[]);
        r.shared_roughness.insert(excluded.into());
        let (p, _) = plan(r);
        let m = cloak_pack(&p);
        assert!(m.bake.is_none(), "excluded {excluded}");
        assert!(set_codes(m).is_empty());
    }
}

#[test]
fn shared_dds_roughness_keeps_the_r7_skip_for_every_user() {
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["file:**/iron_rmaos.dds.reencode=true"]);
    let producer = "textures/pbr/iron";
    let mut users = std::collections::BTreeMap::new();
    for id in [producer, "textures/pbr/steel", "textures/pbr/copper"] {
        let path = format!("{id}_n.png");
        normal(d.path(), &path, 64, 64);
        users.insert(id.into(), Some((id.into(), d.path().join("in").join(path))));
    }
    rough(d.path(), "textures/pbr/steel_rmaos.png", 64, 64);
    let source = d.path().join("in/textures/pbr/iron_rmaos.dds");
    let desc = DdsDesc {
        width: 64,
        height: 64,
        format: Format::Rgba8,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    std::fs::write(
        &source,
        dds_bytes(&desc, &[vec![128; 64 * 64 * 4]]).unwrap(),
    )
    .unwrap();
    r.shared_roughness_groups.push(SharedRoughness {
        producer: producer.into(),
        source: Some(source),
        subtype: Subtype::Rmaos,
        users,
    });

    let (p, _) = plan(r);
    assert_eq!(job(&p, "iron_rmaos.dds").profile.subtype, Subtype::Rmaos);
    assert_eq!(job(&p, "steel_rmaos.png").profile.subtype, Subtype::Rmaos);
    for j in &p.jobs {
        assert!(j.bake.is_none(), "unexpected bake on {}", j.input.display());
        assert!(
            set_codes(j).is_empty(),
            "{}: {:?}",
            j.input.display(),
            j.warnings
        );
    }
}

#[test]
fn errored_shared_roughness_keeps_the_r7_skip_for_every_user() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["file:**/iron_rmaos.png.mips.bake_clamp=0.0"]);
    let producer = "textures/pbr/iron";
    let mut users = std::collections::BTreeMap::new();
    for id in [producer, "textures/pbr/steel", "textures/pbr/copper"] {
        let path = format!("{id}_n.png");
        normal(d.path(), &path, 64, 64);
        users.insert(id.into(), Some((id.into(), d.path().join("in").join(path))));
    }
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    rough(d.path(), "textures/pbr/steel_rmaos.png", 64, 64);
    r.shared_roughness_groups.push(SharedRoughness {
        producer: producer.into(),
        source: Some(d.path().join("in/textures/pbr/iron_rmaos.png")),
        subtype: Subtype::Rmaos,
        users,
    });

    let (p, _) = plan(r);
    let iron = job(&p, "iron_rmaos.png");
    assert!(
        matches!(&iron.status, engine::policy::JobStatus::Error { codes } if codes.contains(&Code::CfgInvalid)),
        "{:?}",
        iron.status
    );
    assert_eq!(job(&p, "steel_rmaos.png").profile.subtype, Subtype::Rmaos);
    for j in &p.jobs {
        assert!(j.bake.is_none(), "unexpected bake on {}", j.input.display());
        assert!(
            set_codes(j).is_empty(),
            "{}: {:?}",
            j.input.display(),
            j.warnings
        );
    }
}

#[test]
fn stale_shared_cloak_pack_does_not_suppress_the_current_member() {
    let d = tempfile::tempdir().unwrap();
    let mut r = shared_cloak(d.path(), &[]);
    r.shared_roughness_groups[0].subtype = Subtype::SkinRfaos;
    let (p, _) = plan(r);
    assert_eq!(
        cloak_pack(&p).bake.as_ref().map(|b| &b.normal),
        Some(&job(&p, "02/cloak_n.png").input)
    );
}

/// Note PU: a shared roughness follows the switch of the texture itself, its producer. Catches one read from a user's or
/// the lender's settings.
#[test]
fn a_shared_roughness_follows_the_producers_switch() {
    for (switched, bakes) in [
        ("07/cloak_rmaos*", false),
        ("08/cloak*", true),
        ("02/cloak_n*", true),
    ] {
        let d = tempfile::tempdir().unwrap();
        let set = format!("file:**/{switched}.mips.variance_bake=false");
        let (p, ev) = plan(shared_cloak(d.path(), &[&set]));
        assert_eq!(cloak_pack(&p).bake.is_some(), bakes, "{switched}");
        assert_eq!(bake_flag(&ev, "07/cloak"), bakes, "{switched}");
        for j in &p.jobs {
            assert!(set_codes(j).is_empty(), "{switched}: {:?}", j.warnings);
        }
    }
}

/// Note PU: a third set whose `_n` the users read only through JSON slot links (no `borrowed_normal` entry) lends it
/// whether the shared roughness bakes or not, so it is never told that its set has no roughness.
#[test]
fn a_linked_lender_of_an_off_producer_gets_no_note() {
    for on in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let set = format!("file:**/07/cloak_rmaos*.mips.variance_bake={on}");
        let mut r = shared_cloak(d.path(), &[&set]);
        r.borrowed_normal.clear();
        let (p, _) = plan(r);
        assert_eq!(cloak_pack(&p).bake.is_some(), on);
        for j in &p.jobs {
            assert!(set_codes(j).is_empty(), "on {on}: {:?}", j.warnings);
        }
    }
}

/// Note PU: a receiver that is off is told nothing about the normal it does not read, in each case where one that is on
/// is, and the set's other textures keep their notes.
#[test]
fn an_off_receiver_raises_no_bake_note() {
    type Build = fn(&Path) -> BatchRequest;
    let undecided: Build = |d| {
        normal(d, "textures/pbr/iron_normal.png", 64, 64);
        rough(d, "textures/pbr/iron_rmaos.png", 64, 64);
        let mut r = req(d, &[]);
        r.accept = AcceptSuggestions::None;
        r
    };
    let conflicting: Build = |d| {
        let mut r = shared_cloak(d, &[]);
        let user = "textures/pbr/08/cloak";
        r.shared_roughness_groups[0].users.insert(user.into(), None);
        r
    };
    let cases: [(&str, Code, Build); 7] = [
        ("no _n", Code::SetMissingCompanion, |d| {
            rough(d, "textures/pbr/iron_rmaos.png", 64, 64);
            req(d, &[])
        }),
        ("a DDS _n", Code::SetCompanionDds, |d| {
            fake_dds(d, "textures/pbr/iron_n.dds");
            rough(d, "textures/pbr/iron_rmaos.png", 64, 64);
            req(d, &[])
        }),
        ("a DDS _n outside", Code::SetCompanionDds, |d| {
            fake_dds(d, "textures/pbr/iron_n.dds");
            rough(d, "textures/pbr/iron_rmaos.png", 64, 64);
            let mut r = req(d, &[]);
            r.inputs = vec![d.join("in/textures/pbr/iron_rmaos.png")];
            r
        }),
        ("no normal that bakes", Code::SetMissingCompanion, |d| {
            normal(d, "textures/pbr/iron_n.png", 64, 64);
            rough(d, "textures/pbr/iron_rmaos.png", 64, 64);
            let mut r = req(d, &["file:**/iron_n.png.subtype=normal"]);
            r.set_shaders.insert(
                "textures/pbr/iron".into(),
                engine::shader::Shader::Default.into(),
            );
            r
        }),
        ("an empty lender", Code::SetMissingCompanion, |d| {
            rough(d, "textures/pbr/iron_rmaos.png", 64, 64);
            gray(d, "textures/pbr/steel_d.png", 90);
            let mut r = req(d, &[]);
            borrow(&mut r, &[("textures/pbr/iron", "textures/pbr/steel")]);
            r
        }),
        ("undecided", Code::SetMissingCompanion, undecided),
        ("conflicting", Code::SetSharedRoughnessNormal, conflicting),
    ];
    for (name, code, build) in cases {
        let run = |on: bool| {
            let d = tempfile::tempdir().unwrap();
            let mut r = build(d.path());
            let set = format!("subtype:rmaos.mips.variance_bake={on}");
            r.overrides.push(parse_set(&set).unwrap());
            let (p, _) = plan(r);
            let of = |rmaos: bool| -> Vec<Code> {
                p.jobs
                    .iter()
                    .filter(|j| (j.profile.subtype == Subtype::Rmaos) == rmaos)
                    .flat_map(set_codes)
                    .collect()
            };
            assert!(p.jobs.iter().all(|j| j.bake.is_none()), "{name}");
            (of(true), of(false))
        };
        let (on, off) = (run(true), run(false));
        assert_eq!(on.0, [code], "{name}: on");
        assert_eq!(off.0, [], "{name}: off");
        assert_eq!(on.1, off.1, "{name}: the other textures");
    }
}

/// Note PU: of two receivers in one set with nothing to bake from, only the one that is on is told. Catches one verdict for
/// the whole set.
#[test]
fn only_the_receiver_that_is_on_is_told_of_a_missing_normal() {
    for undecided in [false, true] {
        let d = tempfile::tempdir().unwrap();
        if undecided {
            normal(d.path(), "textures/pbr/iron_normal.png", 64, 64);
        }
        rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
        rough(d.path(), "textures/pbr/iron_rfaos.png", 64, 64);
        let off = "file:**/iron_rfaos.png.mips.variance_bake=false";
        let mut r = req(d.path(), &[off]);
        r.accept = AcceptSuggestions::None;
        let (p, _) = plan(r);
        assert_eq!(
            set_codes(job(&p, "iron_rmaos.png")),
            [Code::SetMissingCompanion],
            "undecided {undecided}"
        );
        assert_eq!(
            set_codes(job(&p, "iron_rfaos.png")),
            [],
            "undecided {undecided}"
        );
    }
}

/// Note PU: every text a receiver gets names the row that has nothing to read, and calls no Advanced Skin set PBR.
#[test]
fn a_receivers_bake_note_names_the_row() {
    let d = tempfile::tempdir().unwrap();
    rough(d.path(), "textures/pbr/a_rmaos.png", 64, 64);
    rough(d.path(), "textures/actors/skin/b_rfaos.png", 64, 64);
    fake_dds(d.path(), "textures/pbr/c_n.dds");
    rough(d.path(), "textures/pbr/c_rmaos.png", 64, 64);
    rough(d.path(), "textures/pbr/e_rmaos.png", 64, 64);
    normal(d.path(), "textures/pbr/f_normal.png", 64, 64);
    rough(d.path(), "textures/pbr/f_rmaos.png", 64, 64);
    let mut r = req(d.path(), &[]);
    r.accept = AcceptSuggestions::None;
    borrow(&mut r, &[("textures/pbr/e", "textures/pbr/a")]);
    let (p, _) = plan(r);
    for tail in ["a_rmaos", "b_rfaos", "c_rmaos", "e_rmaos", "f_rmaos"] {
        let j = job(&p, &format!("{tail}.png"));
        let w = j
            .warnings
            .iter()
            .find(|w| matches!(w.code, Code::SetMissingCompanion | Code::SetCompanionDds))
            .unwrap_or_else(|| panic!("{tail}: {:?}", j.warnings));
        assert!(
            w.message
                .starts_with("Variance bake has no normal map to read: ")
                && !w.message.contains("PBR"),
            "{tail}: {}",
            w.message
        );
    }
}

/// The usual rules hold for a borrowed `_n`: the size ratio.
#[test]
fn a_borrowed_n_of_another_aspect_fits() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/steel_rmaos.png", 64, 32);
    let mut r = req(d.path(), &[]);
    borrow(&mut r, &[("textures/pbr/steel", "textures/pbr/iron")]);
    let (p, _) = plan(r);
    let s = job(&p, "steel_rmaos.png");
    assert_eq!(s.bake.as_ref().unwrap().fit, Some((64, 32)));
    assert!(set_codes(s).is_empty(), "{:?}", s.warnings);
}

/// R7 still wins at any size: a shared roughness slot never fits either.
#[test]
fn a_shared_roughness_never_fits() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/steel_rmaos.png", 64, 32);
    let mut r = req(d.path(), &[]);
    borrow(&mut r, &[("textures/pbr/steel", "textures/pbr/iron")]);
    r.shared_roughness = ["textures/pbr/steel".to_string()].into_iter().collect();
    let (p, _) = plan(r);
    let s = job(&p, "steel_rmaos.png");
    assert!(s.bake.is_none());
    assert!(set_codes(s).is_empty(), "{:?}", s.warnings);
}

/// R7 still wins: a shared roughness slot never bakes, even from a borrowed `_n`.
#[test]
fn a_shared_roughness_never_bakes_even_with_a_borrowed_n() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/steel_rmaos.png", 64, 64);
    let mut r = req(d.path(), &[]);
    borrow(&mut r, &[("textures/pbr/steel", "textures/pbr/iron")]);
    r.shared_roughness = ["textures/pbr/steel".to_string()].into_iter().collect();
    let (p, ev) = plan(r);
    let s = job(&p, "steel_rmaos.png");
    assert!(s.bake.is_none());
    assert!(set_codes(s).is_empty(), "{:?}", s.warnings);
    assert!(!bake_flag(&ev, "textures/pbr/steel"));
    // The lent `_n` supplies no bake and raises no warning because its borrower's roughness is shared (R7).
    let n = job(&p, "iron_n.png");
    assert!(set_codes(n).is_empty(), "{:?}", n.warnings);
}

#[test]
fn an_undecided_n_does_not_bake_and_says_so() {
    let d = tempfile::tempdir().unwrap();
    // Without --accept-suggestions the `_normal` sub-type is an unconfirmed suggestion, so the `_n` is unresolved.
    normal(d.path(), "textures/pbr/iron_normal.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let mut r = req(d.path(), &[]);
    r.accept = AcceptSuggestions::None;
    let (p, _) = plan(r);
    let m = job(&p, "iron_rmaos.png");
    assert!(m.bake.is_none());
    let w = m
        .warnings
        .iter()
        .find(|w| w.code == Code::SetMissingCompanion)
        .expect("SET-MISSING-COMPANION");
    assert!(w.message.contains("not decided"), "{}", w.message);
}

#[test]
fn a_blocked_bc5_n_still_bakes_from_its_source() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let (p, _) = plan(req(d.path(), &["file:**/iron_n.png.format=bc4"]));
    assert!(codes(job(&p, "iron_n.png")).contains(&Code::FmtBc5Normal));
    assert!(job(&p, "iron_rmaos.png").bake.is_some());
}

/// Note IP: BC5 is allowed for a `pbr_normal` in a PBR set (the RED is the first assertion), and the bake still reads
/// the `_n` source whatever the `_n` is written as (R9).
#[test]
fn a_bc5_pbr_n_is_ready_and_still_bakes_from_its_source() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let (p, _) = plan(req(d.path(), &["file:**/iron_n.png.format=bc5"]));
    let n = job(&p, "iron_n.png");
    assert_eq!(n.profile.subtype, Subtype::PbrNormal);
    assert_eq!(n.profile.format, Format::Bc5);
    assert!(!codes(n).contains(&Code::FmtBc5Normal), "{:?}", n.warnings);
    assert_eq!(n.status, JobStatus::Ready, "{:?}", n.warnings);
    assert!(job(&p, "iron_rmaos.png").bake.is_some());
}

#[test]
fn an_srgb_roughness_member_does_not_bake() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let (p, _) = plan(req(
        d.path(),
        &["file:**/iron_rmaos.png.color.content=srgb"],
    ));
    let m = job(&p, "iron_rmaos.png");
    assert!(m.bake.is_none());
    assert!(codes(m).contains(&Code::TagContentMismatch));
}

#[test]
fn vanilla_neither_bakes_nor_reports_bake_companions() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    let mut r = req(d.path(), &[]);
    r.target = Some(Target::Vanilla.into());
    let (p, _) = plan(r);
    let n = job(&p, "iron_n.png");
    assert_eq!(n.profile.subtype, Subtype::Normal);
    assert!(set_codes(n).is_empty(), "{:?}", n.warnings);
}

/// Controller ruling (pre-flight drift 1): an unavailable `_flow` (CFG-UNAVAILABLE) raises nothing else, so it gets
/// no `SET-MISSING-COMPANION` for its missing `_n`.
#[test]
fn an_unavailable_flow_reports_no_missing_companion() {
    let target = Target::Vanilla;
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/hair/h_flow.png", 64, 64);
    let mut r = req(d.path(), &[]);
    r.target = Some(target.into());
    let (p, _) = plan(r);
    let j = job(&p, "h_flow.png");
    assert_eq!(j.profile.subtype, Subtype::Flow, "{target:?}");
    assert_eq!(codes(j), vec![Code::CfgUnavailable], "{target:?}");
}

/// Controller ruling: only roughness members (`rmaos`, `skin_rfaos`) get a `BakeJob`; the set's other members never.
#[test]
fn only_roughness_members_get_a_bake_job() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_cnr.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_d.png", 64, 64);
    let (p, _) = plan(req(d.path(), &[]));
    assert!(job(&p, "iron_rmaos.png").bake.is_some());
    for (tail, subtype) in [
        ("iron_cnr.png", Subtype::CoatNormal),
        ("iron_d.png", Subtype::PbrAlbedo),
        ("iron_n.png", Subtype::PbrNormal),
    ] {
        let j = job(&p, tail);
        assert_eq!(j.profile.subtype, subtype, "{tail}");
        assert!(j.bake.is_none(), "{tail}");
    }
}

/// Controller ruling: an Advanced skin set's `_rfaos` bakes from its `_n` like an `_rmaos`, pre-packed or packed
/// from raw maps (a written `rfaos`), outside a `pbr` folder too.
#[test]
fn an_advanced_skin_rfaos_bakes_from_its_n() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/actors/skin/a_n.png", 64, 64);
    rough(d.path(), "textures/actors/skin/a_rfaos.png", 64, 64);
    normal(d.path(), "textures/actors/skin/b_n.png", 64, 64);
    gray(d.path(), "textures/actors/skin/b_roughness.png", 120);
    gray(d.path(), "textures/actors/skin/b_fuzz.png", 30);
    std::fs::write(d.path().join("in/sdc.toml"), B_RFAOS).unwrap();
    let (p, ev) = plan(req(d.path(), &[]));
    let a = job(&p, "a_rfaos.png");
    assert_eq!(a.profile.subtype, Subtype::SkinRfaos);
    assert!(a
        .bake
        .as_ref()
        .expect("a_rfaos bakes")
        .normal
        .ends_with("a_n.png"));
    let b = p
        .jobs
        .iter()
        .find(|j| j.pack.is_some())
        .expect("a packed rfaos");
    assert_eq!(b.profile.subtype, Subtype::SkinRfaos);
    assert!(
        b.bake
            .as_ref()
            .expect("the packed rfaos bakes")
            .normal
            .ends_with("b_n.png"),
        "{:?}",
        b.warnings
    );
    for set in ["skin/a", "skin/b"] {
        assert!(bake_flag(&ev, set), "{set}");
    }
}

/// The owner's question (Note HC7): an Advanced skin `_rfaos` bakes from a borrowed `_n` like any roughness member, and
/// that `_n` is the only normal planned. A plain `_n` lent to it bakes it too (Note JS2).
#[test]
fn a_skin_rfaos_bakes_from_a_borrowed_n_with_one_normal_planned() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/actors/skin/a_n.png", 64, 64);
    rough(d.path(), "textures/actors/skin/a_rfaos.png", 64, 64);
    rough(d.path(), "textures/actors/skin/b_rfaos.png", 32, 32);
    let mut r = req(d.path(), &[]);
    borrow(
        &mut r,
        &[("textures/actors/skin/b", "textures/actors/skin/a")],
    );
    let (p, ev) = plan(r);
    let b = job(&p, "b_rfaos.png");
    assert_eq!(b.profile.subtype, Subtype::SkinRfaos);
    let baked = b.bake.as_ref().expect("the borrower's rfaos bakes");
    assert!(baked.normal.ends_with("a_n.png"));
    assert_eq!(baked.shift, 1);
    assert!(set_codes(b).is_empty(), "{:?}", b.warnings);
    assert!(bake_flag(&ev, "skin/b"));
    let normals: Vec<_> = p
        .jobs
        .iter()
        .filter(|j| j.profile.subtype == Subtype::PbrNormal)
        .collect();
    assert_eq!(normals.len(), 1, "one normal is written");
    assert!(normals[0].input.ends_with("a_n.png"));
}

/// N-7 (Note JS2): a plain `normal` lent to an Advanced Skin set bakes its `_rfaos`; the borrower's shader decides.
#[test]
fn a_vanilla_n_lent_to_a_skin_rfaos_bakes_it() {
    let d = tempfile::tempdir().unwrap();
    rough(d.path(), "textures/armor/x.png", 64, 64);
    normal(d.path(), "textures/armor/x_n.png", 64, 64);
    rough(d.path(), "textures/actors/skin/b_rfaos.png", 64, 64);
    let mut r = req(d.path(), &[]);
    borrow(&mut r, &[("textures/actors/skin/b", "textures/armor/x")]);
    let (p, ev) = plan(r);
    assert_eq!(job(&p, "x_n.png").profile.subtype, Subtype::Normal);
    let b = job(&p, "b_rfaos.png");
    assert!(
        b.bake
            .as_ref()
            .is_some_and(|k| k.normal.ends_with("x_n.png")),
        "{:?}",
        b.warnings
    );
    assert!(set_codes(b).is_empty(), "{:?}", b.warnings);
    assert!(bake_flag(&ev, "skin/b"));
}

/// A borrowed Normal slot whose owner set has no usable `_n` says so, instead of "no _n in this set".
#[test]
fn a_borrowed_n_from_a_set_without_one_is_set_missing_companion() {
    let d = tempfile::tempdir().unwrap();
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    rough(d.path(), "textures/pbr/steel_rmaos.png", 64, 64);
    let mut r = req(d.path(), &[]);
    borrow(&mut r, &[("textures/pbr/steel", "textures/pbr/iron")]);
    let (p, _) = plan(r);
    let s = job(&p, "steel_rmaos.png");
    assert!(s.bake.is_none());
    assert_eq!(set_codes(s), vec![Code::SetMissingCompanion]);
    let w = s.warnings.last().unwrap();
    assert!(w.message.contains("borrowed"), "{}", w.message);
}

/// S-mips-7: the bake's size check reads the post-resize sizes, so an NPOT pair (written at its power-of-two size,
/// Note FM29) bakes. A `_n` without mips keeps its 48 px and no longer pairs with the 32 px member.
#[test]
fn resized_npot_pair_bakes_on_post_resize_sizes() {
    for resize in [true, false] {
        let d = tempfile::tempdir().unwrap();
        normal(d.path(), "textures/pbr/iron_n.png", 48, 48);
        rough(d.path(), "textures/pbr/iron_rmaos.png", 48, 48);
        let sets: &[&str] = if resize {
            &[]
        } else {
            &["file:**/iron_n.png.mips.levels=none"]
        };
        let (p, _) = plan(req(d.path(), sets));
        let m = job(&p, "iron_rmaos.png");
        if resize {
            assert_eq!(
                m.bake.as_ref().map(|b| b.shift),
                Some(0),
                "{:?}",
                m.warnings
            );
            assert!(!codes(m).contains(&Code::SetBakeRatio), "{:?}", m.warnings);
        } else {
            let fit = m.bake.as_ref().expect("bakes").fit;
            // The 48 px member is written at 32 px (`pot_dims`); the `_n` keeps 48.
            assert_eq!(fit, Some((32, 32)));
            assert!(!codes(m).contains(&Code::SetBakeRatio), "{:?}", m.warnings);
        }
    }
}

/// The bake sizes its inputs by content (`load::image_size`), as Load and admission do, not by extension: an
/// `_rmaos.tga` that holds a PNG still bakes. A DDS member in the same set changes nothing (DECISIONS S6).
#[test]
fn bake_sizes_members_by_content_beside_a_dds_member() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let png = d.path().join("in/textures/pbr/iron_rmaos.png");
    std::fs::rename(&png, png.with_extension("tga")).unwrap();
    fake_dds(d.path(), "textures/pbr/iron_s.dds");
    let (p, ev) = plan(req(d.path(), &[]));
    let m = job(&p, "iron_rmaos.tga");
    assert!(m.bake.is_some(), "{:?}", m.warnings);
    assert!(bake_flag(&ev, "textures/pbr/iron"));
}

/// Trace-debug #32 (Note BQ): the eye shader re-types an eye's `_n` to `msn`, and eyes have no `_s`, so an eye
/// set's msn is not SET-MISSING-COMPANION.
#[test]
fn an_eye_shader_msn_is_not_set_missing_companion() {
    let d = tempfile::tempdir().unwrap();
    gray(d.path(), "textures/eyes/eye.png", 90);
    normal(d.path(), "textures/eyes/eye_n.png", 64, 64);
    for t in [Target::Cs, Target::Vanilla] {
        let mut r = req(d.path(), &[]);
        r.target = Some(t.into());
        let (p, _) = plan(r);
        let n = job(&p, "eye_n.png");
        assert_eq!(n.profile.subtype, Subtype::Msn, "{t:?}");
        assert_eq!(set_codes(n), vec![], "{t:?}");
    }
}

/// Note HD5: the bake adds nothing to mip 0, so a member with one level (`levels = none`, which also keeps an NPOT
/// size, or `levels = 1`) gets no `BakeJob`. A companion with mips still bakes and the set reports it.
#[test]
fn a_member_with_no_mips_does_not_bake() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 48, 48);
    rough(d.path(), "textures/pbr/iron_rfaos.png", 64, 64);
    let (p, ev) = plan(req(d.path(), &["file:**/iron_rmaos.png.mips.levels=none"]));
    assert!(job(&p, "iron_rmaos.png").bake.is_none());
    assert!(job(&p, "iron_rfaos.png").bake.is_some());
    assert!(bake_flag(&ev, "textures/pbr/iron"));

    // Every member one level: nothing bakes and the set is not reported as baked.
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rfaos.png", 48, 48);
    let sets = [
        "file:**/iron_rmaos.png.mips.levels=1",
        "file:**/iron_rfaos.png.mips.levels=none",
    ];
    let (p, ev) = plan(req(d.path(), &sets));
    assert!(job(&p, "iron_rmaos.png").bake.is_none());
    assert!(job(&p, "iron_rfaos.png").bake.is_none());
    assert!(!bake_flag(&ev, "textures/pbr/iron"));
}

/// N-7 (Note JS2): an own plain `normal` in a PBR set keeps its alpha and its `_n.dds` name, and the set's `_rmaos`
/// bakes from it.
#[test]
fn an_own_plain_normal_in_a_pbr_set_keeps_its_alpha_and_bakes() {
    let d = tempfile::tempdir().unwrap();
    normal_with_alpha(d.path(), "textures/pbr/iron_n.png", 64, 64, 40);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let (p, ev) = plan(req(d.path(), &["file:**/iron_n.png.subtype=normal"]));
    let n = job(&p, "iron_n.png");
    assert_eq!(n.profile.subtype, Subtype::Normal);
    assert_eq!(n.profile.alpha.policy, AlphaPolicy::Data);
    assert!(n.output.ends_with("iron_n.dds"), "{}", n.output.display());
    let r = job(&p, "iron_rmaos.png");
    assert!(r
        .bake
        .as_ref()
        .is_some_and(|b| b.normal.ends_with("iron_n.png")));
    assert!(set_codes(r).is_empty(), "{:?}", r.warnings);
    assert!(bake_flag(&ev, "textures/pbr/iron"));
}

/// N-7, Note NR3a: the `_n` of an automatic PBR Landscape set is a `pbr_normal`, and the set's `_rmaos` bakes from it.
#[test]
fn a_normal_in_a_pbr_landscape_set_bakes() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/landscape/rock_n.png", 64, 64);
    rough(d.path(), "textures/landscape/rock_rmaos.png", 64, 64);
    let (p, ev) = plan(req(d.path(), &[]));
    assert_eq!(job(&p, "rock_n.png").profile.subtype, Subtype::PbrNormal);
    assert!(job(&p, "rock_rmaos.png").bake.is_some());
    assert!(bake_flag(&ev, "landscape/rock"));
}

#[test]
fn advanced_skin_reports_its_landscape_normal_as_extra_and_leaves_roughness_unbaked() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "skin/body_n.png", 64, 64);
    rough(d.path(), "skin/body_rfaos.png", 64, 64);
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[files.'skin/body_n.png']\nsubtype = 'landscape_normal'\n",
    )
    .unwrap();
    let mut r = req(d.path(), &[]);
    r.set_shaders.insert(
        "skin/body".into(),
        engine::shader::Shader::AdvancedSkin.into(),
    );
    let (p, ev) = plan(r);
    let n = job(&p, "body_n.png");
    assert_eq!(n.profile.subtype, Subtype::LandscapeNormal);
    let member = job(&p, "body_rfaos.png");
    assert_eq!(member.profile.subtype, Subtype::SkinRfaos);
    assert_eq!(
        member.profile.mips.levels,
        MipLevels::Keyword(MipKeyword::Full)
    );
    assert!(matches!(member.status, engine::policy::JobStatus::Ready));
    assert!(ev.iter().any(|e| matches!(&e.kind, EventKind::SetResolved {warnings, ..}
        if warnings.iter().any(|w| w.code == Code::ShaderExtraMap && w.data["member"] == "body_n.dds"))));
    assert!(
        member.bake.is_none(),
        "Advanced Skin must not bake from its EXTRA landscape normal"
    );
    assert!(!bake_flag(&ev, "skin/body"));
}

#[test]
fn advanced_skin_cannot_bake_from_a_lent_landscape_normal() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "pbr/rock_n.png", 64, 64);
    rough(d.path(), "pbr/rock_rmaos.png", 64, 64);
    rough(d.path(), "skin/body_rfaos.png", 64, 64);
    let mut r = req(d.path(), &["file:**/rock_n.png.subtype=landscape_normal"]);
    borrow(&mut r, &[("skin/body", "pbr/rock")]);
    let (p, _) = plan(r);
    assert!(job(&p, "rock_rmaos.png")
        .bake
        .as_ref()
        .is_some_and(|b| b.normal.ends_with("rock_n.png")));
    let skin = job(&p, "body_rfaos.png");
    assert_eq!(
        skin.shader.as_ref().unwrap().shader,
        engine::shader::Shader::AdvancedSkin
    );
    assert!(skin.bake.is_none(), "the borrowing shader decides");
    assert!(codes(skin).contains(&Code::SetMissingCompanion));
}

/// N-7, N-15: under an explicit regular shader a plain `normal` does not bake, and the `_rmaos` says why.
#[test]
fn a_plain_normal_under_a_regular_shader_does_not_bake() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let mut r = req(d.path(), &["file:**/iron_n.png.subtype=normal"]);
    r.set_shaders = [(
        "textures/pbr/iron".to_string(),
        engine::shader::Shader::Default.into(),
    )]
    .into();
    let (p, _) = plan(r);
    let r = job(&p, "iron_rmaos.png");
    assert!(r.bake.is_none());
    assert!(
        r.warnings
            .iter()
            .any(|w| w.code == Code::SetMissingCompanion
                && w.message
                    .contains("its type does not bake under this shader")),
        "{:?}",
        r.warnings
    );
}

/// N-7, N-15 (Note JS2): a regular borrower of a PBR owner's plain normal does not bake, and its `_rmaos` says why in
/// the reworded `missing_borrowed_normal`; the owner bakes from its own plain normal.
#[test]
fn a_regular_borrower_of_a_plain_normal_does_not_bake() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    rough(d.path(), "textures/armor/steel_rmaos.png", 64, 64);
    let mut r = req(d.path(), &["file:**/iron_n.png.subtype=normal"]);
    borrow(&mut r, &[("textures/armor/steel", "textures/pbr/iron")]);
    r.set_shaders = [(
        "textures/armor/steel".to_string(),
        engine::shader::Shader::Default.into(),
    )]
    .into();
    let (p, _) = plan(r);
    assert!(job(&p, "iron_rmaos.png").bake.is_some(), "the owner bakes");
    let s = job(&p, "steel_rmaos.png");
    assert!(s.bake.is_none());
    let w = s.warnings.last().unwrap();
    assert_eq!(w.code, Code::SetMissingCompanion);
    assert!(
        w.message
            .starts_with("Variance bake has no normal map to read: the set's borrowed _n (")
            && w.message.ends_with("iron_n.png) has no usable normal job"),
        "{}",
        w.message
    );
}

/// N-22 (Note JS2): a plain normal in a PBR set with no roughness member gets the SET-MISSING-COMPANION Info a
/// `pbr_normal` already gets (an Info: no Problems row).
#[test]
fn a_plain_normal_with_no_roughness_in_a_pbr_set_says_so() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    let (p, _) = plan(req(d.path(), &["file:**/iron_n.png.subtype=normal"]));
    let n = job(&p, "iron_n.png");
    assert_eq!(
        set_codes(n),
        vec![Code::SetMissingCompanion],
        "{:?}",
        n.warnings
    );
}

/// B3-4 pin (Note JS1): the written `iron_n.dds` keeps the source's alpha.
#[test]
fn an_own_plain_normal_in_a_pbr_set_is_written_with_its_alpha() {
    let d = tempfile::tempdir().unwrap();
    normal_with_alpha(d.path(), "textures/pbr/iron_n.png", 64, 64, 40);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "t");
    let e = Engine::new().unwrap();
    let p = e
        .plan(
            req(d.path(), &["file:**/iron_n.png.subtype=normal"]),
            &rep,
            &CancelToken::default(),
        )
        .unwrap();
    e.run(p, &rep, &CancelToken::default()).unwrap();
    let b = std::fs::read(d.path().join("out/textures/pbr/iron_n.dds")).unwrap();
    let f = engine::dds::read_dds(&b).unwrap();
    let (w, h, r) = f.levels[0].clone();
    let engine::decode::Decoded::Ldr(px) =
        engine::decode::decode_level(f.format, w, h, &f.data[r]).unwrap()
    else {
        panic!("LDR expected")
    };
    assert!(
        px.iter().all(|t| t[3].abs_diff(40) <= 2),
        "the alpha is kept"
    );
}

/// N-10 pin (Note JS7): a `[files]` `alpha.policy = "data"` beats the Analysis layer's `remove` on an RGB `pbr_normal`
/// (policy.rs `layered_profile_with`: the Analysis remove at l.736-750, `[files]` from l.834), and the set still bakes.
#[test]
fn a_files_data_beats_the_analysis_remove_on_a_pbr_normal() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 64, 64);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[files.\"textures/pbr/iron_n.png\"]\nalpha.policy = \"data\"\n",
    )
    .unwrap();
    let (p, _) = plan(req(d.path(), &[]));
    let n = job(&p, "iron_n.png");
    assert_eq!(n.profile.subtype, Subtype::PbrNormal);
    assert_eq!(n.profile.alpha.policy, AlphaPolicy::Data);
    assert_eq!(
        n.provenance.get("alpha.policy"),
        Some(&engine::presets::Provenance::ProjectFile)
    );
    assert!(job(&p, "iron_rmaos.png").bake.is_some());
}

/// An `_n` like `normal`, with a specular that changes per texel.
fn normal_with_varying_alpha(dir: &Path, rel: &str) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(64, 64, |x, y| {
        Rgba([
            if x % 2 == 0 { 204u8 } else { 51 },
            128,
            230,
            (x * 3 + y) as u8,
        ])
    })
    .save(p)
    .unwrap();
}

/// N-17 pin (DECISIONS P25, policy.rs:1983-2002): a `pbr_normal`'s varying alpha is dropped with no LOSS-ALPHA-DATA,
/// planned and run.
#[test]
fn a_pbr_normals_varying_alpha_is_dropped_without_a_message() {
    let d = tempfile::tempdir().unwrap();
    normal_with_varying_alpha(d.path(), "textures/pbr/iron_n.png");
    normal_with_varying_alpha(d.path(), "textures/pbr/control_n.png");
    rough(d.path(), "textures/pbr/iron_rmaos.png", 64, 64);
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "t");
    let e = Engine::new().unwrap();
    let p = e
        .plan(
            req(d.path(), &["file:**/control_n.png.subtype=normal"]),
            &rep,
            &CancelToken::default(),
        )
        .unwrap();
    let n = job(&p, "iron_n.png");
    assert_eq!(n.profile.subtype, Subtype::PbrNormal);
    assert_eq!(n.profile.alpha.policy, AlphaPolicy::Remove);
    assert!(!codes(n).contains(&Code::LossAlphaData), "{:?}", n.warnings);
    e.run(p, &rep, &CancelToken::default()).unwrap();
    let ev = format!("{:?}", sink.take());
    assert!(
        !ev.contains("LossAlphaData"),
        "no LOSS-ALPHA-DATA in the run's events"
    );
    let written = |name: &str| {
        let bytes = std::fs::read(d.path().join("out/textures/pbr").join(name)).unwrap();
        let f = engine::dds::read_dds(&bytes).unwrap();
        let (w, h, r) = f.levels[0].clone();
        let engine::decode::Decoded::Ldr(px) =
            engine::decode::decode_level(f.format, w, h, &f.data[r]).unwrap()
        else {
            panic!("LDR expected")
        };
        px
    };
    let control = written("control_n.dds");
    assert!(control[0][3].abs_diff(0) <= 2 && control.last().unwrap()[3].abs_diff(252) <= 2);
    // BC7 Remove permits 254 when exact_opaque is off.
    assert!(written("iron_n.dds").iter().all(|p| p[3] >= 254));
}

/// [`lent_to`] with a BC5 normal.
fn bc5_lent_to(
    shader: engine::shader::Shader,
    extra: &[&str],
    accept: AcceptSuggestions,
    name: &str,
) -> ResolvedJob {
    let pbr = engine::shader::Shader::Pbr;
    lent_to(Format::Bc5, pbr, shader, extra, accept, name)
}

/// A lender `02/cloak` under `own` with an opaque `format` normal `02/<name>`, and a borrower `07/cloak` read under
/// `shader`; `extra` overrides follow the lender's format. The lender normal's job.
fn lent_to(
    format: Format,
    own: engine::shader::Shader,
    shader: engine::shader::Shader,
    extra: &[&str],
    accept: AcceptSuggestions,
    name: &str,
) -> ResolvedJob {
    let d = tempfile::tempdir().unwrap();
    let set = format!("file:**/02/{name}.format={}", format.id());
    let sets: Vec<&str> = std::iter::once(set.as_str())
        .chain(extra.iter().copied())
        .collect();
    let mut r = req(d.path(), &sets);
    r.accept = accept;
    let (lender, borrower) = ("textures/pbr/02/cloak", "textures/pbr/07/cloak");
    normal(d.path(), &format!("textures/pbr/02/{name}"), 64, 64);
    gray(d.path(), &format!("{lender}_d.png"), 100);
    gray(d.path(), &format!("{borrower}_d.png"), 100);
    r.set_shaders.insert(lender.into(), own.into());
    r.set_shaders.insert(borrower.into(), shader.into());
    r.borrowed_normal.insert(borrower.into(), lender.into());
    let (p, _) = plan(r);
    let n = job(&p, &format!("02/{name}"));
    assert_eq!(n.profile.subtype, Subtype::PbrNormal, "{:?}", n.warnings);
    assert_eq!(n.profile.format, format);
    n.clone()
}

/// Note NZ: RG8 samples blue 0 as BC5 does, so a lent RG8 `pbr_normal` is judged by its borrower's shader too, and the
/// message names RG8.
#[test]
fn an_rg8_pbr_n_is_judged_by_its_borrower_as_bc5_is() {
    use engine::shader::Shader;
    for (shader, blocked) in [
        (Shader::Default, true),
        (Shader::Pbr, false),
        (Shader::AdvancedSkin, false),
    ] {
        let n = lent_to(
            Format::Rg8,
            Shader::Pbr,
            shader,
            &[],
            AcceptSuggestions::High,
            "cloak_n.png",
        );
        let said: Vec<_> = n
            .warnings
            .iter()
            .filter(|w| w.code == Code::FmtBc5Normal)
            .map(|w| w.message.as_str())
            .collect();
        assert_eq!(!said.is_empty(), blocked, "{shader:?}: {:?}", n.warnings);
        assert!(
            said.iter().all(|m| m.starts_with("RG8 on a pbr_normal")),
            "{said:?}"
        );
        assert_eq!(n.status == JobStatus::Ready, !blocked, "{shader:?}");
    }
}

/// Note NZ: pass 1 has no shader picks, so a two-channel `pbr_normal` is resolved again with its own set's. Nothing else
/// repeats it here: the set has no borrower and Default changes no member defaults.
#[test]
fn a_two_channel_pbr_n_is_judged_by_its_own_sets_default_shader() {
    for format in ["bc5", "rg8"] {
        let d = tempfile::tempdir().unwrap();
        let own = format!("file:**/02/cloak_n.png.format={format}");
        let mut r = req(
            d.path(),
            &["file:**/02/cloak_n.png.subtype=pbr_normal", own.as_str()],
        );
        normal(d.path(), "textures/pbr/02/cloak_n.png", 64, 64);
        gray(d.path(), "textures/pbr/02/cloak_d.png", 100);
        r.set_shaders.insert(
            "textures/pbr/02/cloak".into(),
            engine::shader::Shader::Default.into(),
        );
        let (p, _) = plan(r);
        let n = job(&p, "02/cloak_n.png");
        assert_eq!(n.profile.subtype, Subtype::PbrNormal);
        assert_eq!(
            n.status,
            JobStatus::Blocked {
                codes: vec![Code::FmtBc5Normal]
            },
            "{format}: {:?}",
            n.warnings
        );
    }
}

/// Note IP2 (T1-01): a borrower reads the lender's finished `_n` under its own shader, so BC5 needs every reader to
/// rebuild Z. A Default borrower keeps FMT-BC5-NORMAL on the lender's `_n`; a PBR borrower does not.
#[test]
fn a_bc5_pbr_n_lent_to_a_non_pbr_set_still_blocks() {
    use engine::shader::Shader;
    let lent = |shader| bc5_lent_to(shader, &[], AcceptSuggestions::High, "cloak_n.png");
    let n = lent(Shader::Default);
    assert!(codes(&n).contains(&Code::FmtBc5Normal));
    assert_eq!(
        n.status,
        JobStatus::Blocked {
            codes: vec![Code::FmtBc5Normal]
        }
    );
    let ok = lent(Shader::Pbr);
    assert!(
        !codes(&ok).contains(&Code::FmtBc5Normal),
        "{:?}",
        ok.warnings
    );
    assert_eq!(ok.status, JobStatus::Ready);
}

/// Note IP2: a PBR Grass lender changes its members' defaults, so its `_n` is resolved again after the picks, and the
/// borrower's block is added to that second resolve.
#[test]
fn a_bc5_n_of_a_pbr_grass_lender_blocks_after_its_second_resolve() {
    use engine::shader::Shader;
    for (shader, status) in [
        (
            Shader::Default,
            JobStatus::Blocked {
                codes: vec![Code::FmtBc5Normal],
            },
        ),
        (Shader::Pbr, JobStatus::Ready),
    ] {
        let high = AcceptSuggestions::High;
        let own = Shader::PbrGrass;
        let n = lent_to(Format::Bc5, own, shader, &[], high, "cloak_n.png");
        assert_eq!(n.status, status, "{shader:?}: {:?}", n.warnings);
        assert_eq!(n.read_by_non_pbr, shader == Shader::Default, "{shader:?}");
    }
}

/// Note IR: Advanced Skin rebuilds a two-channel normal's Z like TruePBR (CS PR 3404), so an Advanced Skin borrower no
/// longer blocks the lent PBR `_n`. The RED is the code and the Blocked status the old rule gave it.
#[test]
fn a_bc5_pbr_n_lent_to_an_advanced_skin_set_does_not_block() {
    let n = bc5_lent_to(
        engine::shader::Shader::AdvancedSkin,
        &[],
        AcceptSuggestions::High,
        "cloak_n.png",
    );
    assert!(!codes(&n).contains(&Code::FmtBc5Normal), "{:?}", n.warnings);
    assert_eq!(n.status, JobStatus::Ready, "{:?}", n.warnings);
}

/// Note NP3: a lender `02/cloak` with two BC5 `pbr_normal`s and a Default borrower (Advanced Skin no longer blocks,
/// Note IR). The borrower's
/// `borrowed_normal_input` names the member its Normal slot reads, and only that one gets FMT-BC5-NORMAL; with no entry
/// every member carries it (the set-wide fallback).
#[test]
fn a_bc5_block_names_only_the_borrowed_normal() {
    use engine::shader::Shader;
    let d = tempfile::tempdir().unwrap();
    let (lender, borrower) = ("textures/pbr/02/cloak", "textures/pbr/07/cloak");
    let second = "textures/pbr/02/cloak_b_n.png";
    let mut r = req(
        d.path(),
        &[
            "file:**/02/cloak_n.png.format=bc5",
            "file:**/02/cloak_b_n.png.subtype=pbr_normal",
            "file:**/02/cloak_b_n.png.format=bc5",
        ],
    );
    normal(d.path(), &format!("{lender}_n.png"), 64, 64);
    normal(d.path(), second, 64, 64);
    gray(d.path(), &format!("{lender}_d.png"), 100);
    gray(d.path(), &format!("{borrower}_d.png"), 100);
    r.set_edits.push(SetEdit::Move {
        file: second.into(),
        to: lender.into(),
    });
    r.set_shaders.insert(lender.into(), Shader::Pbr.into());
    r.set_shaders
        .insert(borrower.into(), Shader::Default.into());
    r.borrowed_normal.insert(borrower.into(), lender.into());
    let both = ["02/cloak_n.png", "02/cloak_b_n.png"];
    let (p, _) = plan(r.clone());
    for t in both {
        let n = job(&p, t);
        assert_eq!(n.set_key, job(&p, both[0]).set_key, "{t}");
        assert_eq!(
            n.profile.subtype,
            Subtype::PbrNormal,
            "{t}: {:?}",
            n.warnings
        );
        assert_eq!(n.profile.format, Format::Bc5, "{t}");
        assert!(codes(n).contains(&Code::FmtBc5Normal), "fallback {t}");
    }
    let mut wrong = vec![];
    for named in both {
        let mut r = r.clone();
        r.borrowed_normal_input
            .insert(borrower.into(), job(&p, named).input.clone());
        let (p, _) = plan(r);
        for t in both {
            if codes(job(&p, t)).contains(&Code::FmtBc5Normal) != (t == named) {
                wrong.push(format!("lent {named}, {t}: {:?}", codes(job(&p, t))));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Note NP3: the lent file is a planning input, so a fast re-plan never reuses a skeleton planned for the
/// old one.
#[test]
fn the_request_signature_covers_the_lent_file() {
    let d = tempfile::tempdir().unwrap();
    let borrower = "textures/pbr/07/cloak";
    let mut a = req(d.path(), &[]);
    a.borrowed_normal
        .insert(borrower.into(), "textures/pbr/02/cloak".into());
    let mut b = a.clone();
    let lent = |name: &str| d.path().join("in/textures/pbr/02").join(name);
    a.borrowed_normal_input
        .insert(borrower.into(), lent("cloak_n.png"));
    b.borrowed_normal_input
        .insert(borrower.into(), lent("cloak_b_n.png"));
    assert_ne!(a.sig_without_files(), b.sig_without_files());
}

/// Note IP2: an Error or Unresolved status outranks the borrower's block (`resolve_decided`'s precedence), so the
/// lender's BC5 `pbr_normal` keeps its status and still shows FMT-BC5-NORMAL. Error: Keep with BC5 is CFG-INVALID
/// (LA1). Unresolved: a `_normal` with no accepted suggestion waits for a type (the `_n` name may be decided by a
/// rule). A PBR borrower adds no code in either status.
#[test]
fn a_bc5_pbr_n_lent_to_a_non_pbr_set_blocks_also_when_it_fails_or_waits() {
    use engine::shader::Shader;
    let keep = ["file:**/02/cloak_n.png.mips.normal_base=keep"];
    let cases: [(&str, &[&str], AcceptSuggestions, &str); 2] = [
        ("error", &keep, AcceptSuggestions::High, "cloak_n.png"),
        (
            "unresolved",
            &[],
            AcceptSuggestions::None,
            "cloak_normal.png",
        ),
    ];
    let starts = |case: &str, s: &JobStatus| match case {
        "error" => matches!(s, JobStatus::Error { .. }),
        _ => matches!(s, JobStatus::Unresolved { .. }),
    };
    let mut wrong = vec![];
    for (case, extra, accept, name) in cases {
        for shader in [Shader::AdvancedSkin, Shader::Default, Shader::Pbr] {
            let n = bc5_lent_to(shader, extra, accept, name);
            assert!(starts(case, &n.status), "{case} {shader:?}: {:?}", n.status);
            if codes(&n).contains(&Code::FmtBc5Normal) != (shader == Shader::Default) {
                wrong.push(format!("{case} {shader:?}: {:?}", codes(&n)));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Note IP2 (T1-02): a format set on a generated `_rfaos`'s own key is that output's, so the skin loader's refusal is
/// still reported for it (a packed output is a recipe job too, but inherits no source's setting).
#[test]
fn a_packed_rfaos_keeps_its_own_invalid_format_and_says_so() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/actors/skin/b_n.png", 64, 64);
    gray(d.path(), "textures/actors/skin/b_roughness.png", 120);
    gray(d.path(), "textures/actors/skin/b_fuzz.png", 30);
    std::fs::write(
        d.path().join("in/sdc.toml"),
        format!("{B_RFAOS}[files.\"textures/actors/skin/b_rfaos\"]\nformat = \"bc5\"\n"),
    )
    .unwrap();
    let (p, _) = plan(req(d.path(), &[]));
    let b = p
        .jobs
        .iter()
        .find(|j| j.pack.is_some())
        .expect("a packed rfaos");
    assert_eq!(b.profile.format, Format::Bc5, "{:?}", b.warnings);
    assert!(
        codes(b).contains(&Code::FmtCsSkinLoader),
        "{:?}",
        b.warnings
    );
}

/// Note IP2 (T1-R2-01): a borrower never changes the lender's resolve. Lent to an Eye set (which retypes a
/// `pbr_normal` to `msn`), the lender keeps its type, its BC5 profile and every warning of the unshared run, and gains
/// FMT-BC5-NORMAL. The RED is the type.
#[test]
fn a_borrower_that_retypes_the_n_leaves_the_lenders_resolve_alone() {
    use engine::shader::Shader;
    let run = |share: bool| {
        let d = tempfile::tempdir().unwrap();
        let mut r = req(
            d.path(),
            &["subtype:pbr_normal.format=bc5", "subtype:msn.format=bc7"],
        );
        let (lender, borrower) = ("textures/pbr/02/cloak", "textures/pbr/07/cloak");
        normal(d.path(), &format!("{lender}_n.png"), 64, 64);
        gray(d.path(), &format!("{lender}_d.png"), 100);
        gray(d.path(), &format!("{borrower}_d.png"), 100);
        r.set_shaders.insert(lender.into(), Shader::Pbr.into());
        r.set_shaders.insert(borrower.into(), Shader::Eye.into());
        if share {
            r.borrowed_normal.insert(borrower.into(), lender.into());
        }
        let (p, _) = plan(r);
        let n = job(&p, "02/cloak_n.png");
        let mut c = codes(n);
        c.sort();
        (n.profile.subtype, n.profile.format, c)
    };
    let (st, f, mut control) = run(false);
    assert_eq!((st, f), (Subtype::PbrNormal, Format::Bc5));
    assert!(!control.contains(&Code::FmtBc5Normal));
    let (st, f, shared) = run(true);
    assert_eq!((st, f), (Subtype::PbrNormal, Format::Bc5));
    control.push(Code::FmtBc5Normal);
    control.sort();
    assert_eq!(shared, control);
}

/// Branch review C2: the bake identity follows the `_n`'s enlarge edge. A 448x512 `_n` is enlarged to 512 with its
/// `mips.edge`; changing only that edge changes the baked `_rmaos`, so the second `if-changed` export re-encodes it
/// and equals a clean export.
#[test]
fn changing_only_the_normals_edge_rebakes_its_companion() {
    let d = tempfile::tempdir().unwrap();
    normal(d.path(), "textures/pbr/iron_n.png", 448, 512);
    rough(d.path(), "textures/pbr/iron_rmaos.png", 512, 512);
    let export = |out: &str, edge: &str| {
        // No clamp: at the default one, the footprints of this steep `_n` that the edge changes stay at the cap.
        let clamp = "file:**/iron_rmaos.png.mips.bake_clamp=1.0";
        let mut r = req(
            d.path(),
            &[&format!("file:**/iron_n.png.mips.edge={edge}"), clamp],
        );
        r.output_root = d.path().join(out);
        r.on_existing = OnExisting::IfChanged;
        let (p, _) = plan(r);
        assert!(job(&p, "iron_rmaos.png").bake.is_some());
        let rep = Reporter::new(Arc::new(VecSink::default()), "t");
        let s = Engine::new()
            .unwrap()
            .run(p, &rep, &CancelToken::default())
            .unwrap();
        assert_eq!(s.failed, 0);
        std::fs::read(d.path().join(out).join("textures/pbr/iron_rmaos.dds")).unwrap()
    };
    let clamped = export("out", "clamp");
    let again = export("out", "wrap");
    let clean = export("clean", "wrap");
    assert_ne!(clamped, clean, "the fixture's edge reaches the bake");
    assert!(
        again == clean,
        "the second if-changed export equals a clean one"
    );
}
