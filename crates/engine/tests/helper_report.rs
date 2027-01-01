//! Helper textures Task 5 (Note DY13-DY14): one report per helper, and `if-changed` re-encodes the outputs a helper
//! fills when the helper or its read changes.
use engine::api::*;
use engine::codes::Code;
use engine::config::*;
use engine::events::*;
use engine::helper::report::HelperReport;
use engine::helper::{AlphaTarget, FillTarget, HelperRole};
use engine::overrides::parse_set;
use engine::policy::AcceptSuggestions;
use image::{ImageBuffer, Luma, Rgb};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const N: u32 = 64;
const DIFFUSE: &str = "file:**/x.png.subtype=diffuse";
/// A filled alpha needs a confirmed meaning to convert.
const BLEND: &str = "alpha.policy=blend";

fn at(d: &Path, name: &str) -> PathBuf {
    let p = d.join("in/textures/a").join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    p
}

fn rgb(d: &Path, name: &str) {
    ImageBuffer::from_fn(N, N, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 90]))
        .save(at(d, name))
        .unwrap();
}

fn normal(d: &Path, name: &str) {
    ImageBuffer::from_fn(N, N, |x, _| Rgb([120 + (x % 16) as u8, 128, 255]))
        .save(at(d, name))
        .unwrap();
}

/// 16 px squares of `lo` and `hi`.
fn checker(d: &Path, name: &str, lo: u8, hi: u8) {
    ImageBuffer::from_fn(N, N, |x, y| {
        Luma([if (x / 16 + y / 16) % 2 == 0 { hi } else { lo }])
    })
    .save(at(d, name))
    .unwrap();
}

fn toml(d: &Path, text: &str) {
    std::fs::write(d.join("in/sdc.toml"), text).unwrap();
}

fn req(d: &Path, sets: &[&str]) -> BatchRequest {
    let mut r = BatchRequest::new(vec![d.join("in")], d.join("out"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.on_existing = OnExisting::IfChanged;
    r.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    r
}

fn plan_ev(d: &Path, sets: &[&str]) -> (Plan, Vec<EngineEvent>) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "helper-report");
    let p = Engine::new()
        .unwrap()
        .plan(req(d, sets), &rep, &CancelToken::default())
        .unwrap();
    (p, sink.take())
}

fn plan(d: &Path, sets: &[&str]) -> Plan {
    plan_ev(d, sets).0
}

fn run(d: &Path, sets: &[&str]) -> BatchSummary {
    let rep = Reporter::new(Arc::new(VecSink::default()), "helper-report");
    let e = Engine::new().unwrap();
    let p = e.plan(req(d, sets), &rep, &CancelToken::default()).unwrap();
    e.run(p, &rep, &CancelToken::default()).unwrap()
}

fn report<'a>(p: &'a Plan, name: &str) -> &'a HelperReport {
    p.helpers
        .iter()
        .find(|h| h.path.ends_with(name))
        .unwrap_or_else(|| panic!("no report for {name}: {:#?}", p.helpers))
}

fn names(p: &Plan) -> Vec<String> {
    p.helpers
        .iter()
        .map(|h| h.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn report_lists_every_helper_once() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_roughness.png", 40, 200);
    checker(d.path(), "x_ao.png", 100, 255);
    checker(d.path(), "x_opacity.png", 0, 255);
    normal(d.path(), "x_n.png");
    let p = plan(d.path(), &[DIFFUSE]);
    assert_eq!(names(&p), ["x_ao.png", "x_opacity.png", "x_roughness.png"]);
    let rmaos = |channel| FillTarget::Packed {
        suffix: "rmaos",
        channel,
    };
    assert_eq!(report(&p, "x_roughness.png").fills, [rmaos(0)]);
    assert_eq!(report(&p, "x_ao.png").fills, [rmaos(2)]);
    let op = report(&p, "x_opacity.png");
    assert_eq!(op.fills, [FillTarget::Alpha(AlphaTarget::Diffuse)]);
    assert_eq!(op.role, HelperRole::Raw(RawMap::Opacity));
    assert!(op.outputs[0].ends_with("x.dds"), "{:?}", op.outputs);
    assert!(op
        .options
        .contains(&FillTarget::Alpha(AlphaTarget::Diffuse)));
    // A PBR set's `_n` is a PbrNormal: never an alpha target (Ruling 4).
    assert!(!op.options.contains(&FillTarget::Alpha(AlphaTarget::N)));
    assert!(op.options.contains(&rmaos(3)));
    for h in &p.helpers {
        assert!(!h.role_hand_set && !h.fills_hand_set, "{h:#?}");
        assert_eq!(h.not_used, None, "{h:#?}");
    }
}

#[test]
fn report_not_used_says_why() {
    let d = tempfile::tempdir().unwrap();
    checker(d.path(), "x_opacity.png", 0, 255);
    let p = plan(d.path(), &[]);
    let w = p
        .jobs
        .iter()
        .find(|j| j.input.ends_with("x_opacity.png"))
        .and_then(|j| j.warnings.iter().find(|w| w.code == Code::PackUnusedInput))
        .expect("x_opacity.png is reported unused");
    let h = report(&p, "x_opacity.png");
    assert!(h.fills.is_empty());
    assert_eq!(h.not_used.as_deref(), Some(w.message.as_str()));
}

#[test]
fn report_marks_hand_set() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_roughness.png", 40, 200);
    checker(d.path(), "x_ao.png", 100, 255);
    toml(
        d.path(),
        "[files.\"textures/a/x_roughness\"]\nhelper.role = \"glossiness\"\n\
         [files.\"textures/a/x_ao\"]\nhelper.fills = []\n",
    );
    let p = plan(d.path(), &[DIFFUSE]);
    let g = report(&p, "x_roughness.png");
    assert!(g.role_hand_set && !g.fills_hand_set, "{g:#?}");
    assert_eq!(g.role, HelperRole::Raw(RawMap::Glossiness));
    let ao = report(&p, "x_ao.png");
    assert!(!ao.role_hand_set && ao.fills_hand_set, "{ao:#?}");
    assert!(ao.fills.is_empty());
    assert_eq!(ao.not_used.as_deref(), Some("no targets chosen"));
}

/// Note NW4 (review I2): a helper that only packs keeps the reason of its hand-set alpha target with no job.
#[test]
fn a_packing_only_helper_keeps_its_skipped_alpha_target() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_roughness.png", 40, 200);
    toml(
        d.path(),
        "[files.\"textures/a/x_roughness\"]\nhelper.fills = [\"rmaos.r\", \"cnr.a\"]\n",
    );
    let p = plan(d.path(), &[DIFFUSE]);
    let h = report(&p, "x_roughness.png");
    assert_eq!(
        h.fills,
        [FillTarget::Packed {
            suffix: "rmaos",
            channel: 0
        }]
    );
    assert_eq!(h.not_used, None);
    assert_eq!(
        h.skipped_targets,
        [(
            FillTarget::Alpha(AlphaTarget::Cnr),
            "no _cnr planned".to_string()
        )]
    );
}

/// Guard: a helper that fills nothing says why in `not_used`; the skipped list does not repeat it.
#[test]
fn a_helper_that_fills_nothing_has_no_skipped_list() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 0, 255);
    toml(
        d.path(),
        "[files.\"textures/a/x_opacity\"]\nhelper.fills = [\"cnr.a\"]\n",
    );
    let p = plan(d.path(), &[DIFFUSE]);
    let h = report(&p, "x_opacity.png");
    assert!(h.not_used.is_some(), "{h:#?}");
    assert!(h.skipped_targets.is_empty(), "{h:#?}");
}

#[test]
fn sets_without_helpers_report_nothing() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    normal(d.path(), "x_n.png");
    assert!(plan(d.path(), &[DIFFUSE]).helpers.is_empty());
}

#[test]
fn if_changed_reencodes_when_helper_changes() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 0, 255);
    let s = run(d.path(), &[DIFFUSE, BLEND]);
    assert_eq!((s.converted, s.up_to_date), (1, 0), "{s:?}");
    checker(d.path(), "x_opacity.png", 30, 220);
    let s = run(d.path(), &[DIFFUSE, BLEND]);
    assert_eq!((s.converted, s.up_to_date), (1, 0), "{s:?}");
    let s = run(d.path(), &[DIFFUSE, BLEND]);
    assert_eq!((s.converted, s.up_to_date), (0, 1), "{s:?}");
}

#[test]
fn if_changed_reencodes_when_read_changes() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_roughness.png", 40, 200);
    let s = run(d.path(), &[DIFFUSE, BLEND]);
    assert_eq!((s.converted, s.up_to_date), (2, 0), "{s:?}");
    toml(
        d.path(),
        "[files.\"textures/a/x_roughness\"]\nhelper.read = \"g\"\n",
    );
    // x.dds stays; only x_rmaos.dds reads the helper.
    let s = run(d.path(), &[DIFFUSE, BLEND]);
    assert_eq!((s.converted, s.up_to_date), (1, 1), "{s:?}");
    let s = run(d.path(), &[DIFFUSE, BLEND]);
    assert_eq!((s.converted, s.up_to_date), (0, 2), "{s:?}");
}

#[test]
fn helper_files_entry_is_not_unmatched() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 0, 255);
    toml(
        d.path(),
        "[files.\"textures/a/x_opacity\"]\nhelper.invert = true\n",
    );
    let (p, ev) = plan_ev(d.path(), &[DIFFUSE]);
    assert!(p.jobs.iter().any(|j| j.fill.is_some()), "{:#?}", p.jobs);
    let unmatched: Vec<_> = ev
        .iter()
        .filter(|e| matches!(&e.kind, EventKind::Warning(w) if w.code == Code::CfgFileUnmatched))
        .collect();
    assert!(unmatched.is_empty(), "{unmatched:#?}");
}

#[test]
fn if_changed_reencodes_when_orm_read_changes() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    // Grey, so only the recorded read tells the runs apart (the packed pixels are the same).
    checker(d.path(), "x_orm.png", 40, 200);
    let s = run(d.path(), &[DIFFUSE]);
    assert_eq!((s.converted, s.up_to_date), (2, 0), "{s:?}");
    toml(
        d.path(),
        "[files.\"textures/a/x_orm\"]\nhelper.read = \"g\"\n",
    );
    let s = run(d.path(), &[DIFFUSE]);
    assert_eq!((s.converted, s.up_to_date), (1, 1), "{s:?}");
    let s = run(d.path(), &[DIFFUSE]);
    assert_eq!((s.converted, s.up_to_date), (0, 2), "{s:?}");
}

/// Note CO103: a pre-packed `_rmaos` whose empty B takes a generated AO joins the recipe as a source; an explicit
/// read on it is recorded too (its channels stay as the recipe sets them).
#[test]
fn if_changed_reencodes_when_prepacked_rmaos_read_changes() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    ImageBuffer::from_fn(N, N, |_, _| image::Rgba([120u8, 0, 255, 0]))
        .save(at(d.path(), "x_rmaos.png"))
        .unwrap();
    checker(d.path(), "x_ao_generated.png", 60, 220);
    let s = run(d.path(), &[DIFFUSE]);
    assert_eq!((s.converted, s.up_to_date), (2, 0), "{s:?}");
    toml(
        d.path(),
        "[files.\"textures/a/x_rmaos\"]\nhelper.read = \"g\"\n",
    );
    let s = run(d.path(), &[DIFFUSE]);
    assert_eq!((s.converted, s.up_to_date), (1, 1), "{s:?}");
    let s = run(d.path(), &[DIFFUSE]);
    assert_eq!((s.converted, s.up_to_date), (0, 2), "{s:?}");
}

/// Every fixture shape the pins use, minus any helper: nothing in them is filled (Note DY15).
#[test]
fn no_helper_fixture_plans_carry_no_fill() {
    let d = tempfile::tempdir().unwrap();
    let mut sets = vec![];
    for st in Subtype::ALL {
        let id = st.id();
        ImageBuffer::from_fn(N, N, |x, y| {
            image::Rgba([(x * 4) as u8, (y * 4) as u8, 90, 200])
        })
        .save(at(d.path(), &format!("{id}.png")))
        .unwrap();
        sets.push(format!("file:**/a/{id}.png.subtype={id}"));
    }
    // golden.rs `pbr_fixture` and the bake set.
    for (rel, flat) in [
        ("pbr/rock.png", false),
        ("pbr/rock_n.png", true),
        ("pbr/rock_rmaos.png", false),
        ("rnm/iron.png", false),
        ("rnm/iron_n.png", true),
        ("rnm/iron_rmaos.png", false),
    ] {
        let p = d.path().join("in/textures").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        ImageBuffer::from_fn(N, N, |x, y| {
            if flat {
                Rgb([128, 128, 255])
            } else {
                Rgb([(x * 4) as u8, (y * 4) as u8, 90])
            }
        })
        .save(p)
        .unwrap();
    }
    for target in [Target::Cs, Target::Vanilla] {
        let mut r = req(d.path(), &[]);
        r.target = Some(target.into());
        r.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
        let rep = Reporter::new(Arc::new(VecSink::default()), "helper-report");
        let p = Engine::new()
            .unwrap()
            .plan(r, &rep, &CancelToken::default())
            .unwrap();
        assert!(p.jobs.len() > 30, "{} jobs", p.jobs.len());
        assert!(
            p.helpers.iter().all(|h| h.fills.is_empty()),
            "{target:?}: {:#?}",
            p.helpers
        );
        assert!(
            p.jobs.iter().all(|j| j.fill.is_none()),
            "{target:?}: {:?}",
            p.jobs
                .iter()
                .filter(|j| j.fill.is_some())
                .map(|j| &j.input)
                .collect::<Vec<_>>()
        );
    }
}

/// A manifest written before fills existed has no fill source. Adding the helper re-encodes only the output it
/// fills; the rest stay up to date (Note DY15).
#[test]
fn old_record_reexports_only_filled_outputs() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    normal(d.path(), "x_n.png");
    rgb(d.path(), "y.png");
    checker(d.path(), "x_opacity.png", 0, 255);
    toml(
        d.path(),
        "[files.\"textures/a/x_opacity\"]\nhelper.fills = []\n",
    );
    let s = run(d.path(), &[DIFFUSE, BLEND]);
    assert_eq!((s.converted, s.up_to_date), (3, 0), "{s:?}");
    toml(d.path(), "");
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "helper-report");
    let e = Engine::new().unwrap();
    let p = e
        .plan(
            req(d.path(), &[DIFFUSE, BLEND]),
            &rep,
            &CancelToken::default(),
        )
        .unwrap();
    let s = e.run(p, &rep, &CancelToken::default()).unwrap();
    assert_eq!((s.converted, s.up_to_date), (1, 2), "{s:?}");
    // Which output re-encodes matters, not just how many.
    let ev = sink.take();
    let path = |e: &EngineEvent| e.path.clone().unwrap_or_default().replace('\\', "/");
    let done: Vec<String> = ev
        .iter()
        .filter(|e| matches!(e.kind, EventKind::FileDone { .. }))
        .map(path)
        .collect();
    let fresh: Vec<String> = ev
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                EventKind::FileSkipped {
                    kind: SkipKind::UpToDate,
                    ..
                }
            )
        })
        .map(path)
        .collect();
    assert!(done.len() == 1 && done[0].ends_with("/x.png"), "{done:?}");
    assert!(
        fresh.len() == 2
            && fresh.iter().any(|p| p.ends_with("/x_n.png"))
            && fresh.iter().any(|p| p.ends_with("/y.png")),
        "{fresh:?}"
    );
    let s = run(d.path(), &[DIFFUSE, BLEND]);
    assert_eq!((s.converted, s.up_to_date), (0, 3), "{s:?}");
}

/// Note PP: the packed `_n` is no plain normal any more, so its fill says where the flow went. Catches a report read from
/// the target's sub-type alone, which leaves `fills` and both helpers' `options` empty of it.
#[test]
fn a_hair_flow_reports_its_target() {
    const FLOW: &str = "file:**/x_flow.png.helper.role=hairflow";
    let planned = |n: &str, files: &[&str], sets: &[&str]| {
        let d = tempfile::tempdir().unwrap();
        for f in files {
            normal(d.path(), f);
        }
        checker(d.path(), "x_spec.png", 40, 200);
        let n = format!("file:**/x_n.png.subtype={n}");
        plan(d.path(), &[&[FLOW, &n], sets].concat())
    };
    let n_alpha = FillTarget::Alpha(AlphaTarget::N);
    let files = ["x_n.png", "x_flow.png"];

    let p = planned("normal", &files, &[]);
    let h = report(&p, "x_flow.png");
    assert_eq!(h.role, HelperRole::Raw(RawMap::HairFlow));
    assert_eq!(h.fills, [FillTarget::NormalFlow]);
    assert_eq!(h.options, [FillTarget::NormalFlow]);
    assert_eq!(h.outputs.len(), 1);
    assert!(h.outputs[0].ends_with("x_n.dds"), "{:?}", h.outputs);
    assert_eq!(h.not_used, None);
    let spec = report(&p, "x_spec.png");
    assert!(spec.options.contains(&n_alpha), "{:?}", spec.options);
    assert!(!spec.options.contains(&FillTarget::NormalFlow));
    let why = spec.not_used.as_deref().unwrap();
    assert!(why.contains("x_n alpha is filled by x_flow.png"), "{why}");

    // Switched off, it can be switched on again.
    let off = "file:**/x_flow.png.helper.fills=[]";
    let p = planned("normal", &files, &[off]);
    let h = report(&p, "x_flow.png");
    assert_eq!(
        (h.fills.len(), &h.options[..]),
        (0, &[FillTarget::NormalFlow][..])
    );
    assert_eq!(h.not_used.as_deref(), Some("no targets chosen"));
    assert_eq!(report(&p, "x_spec.png").fills, [n_alpha]);

    for (n, files, sets, why) in [
        (
            "hair_normal_flow",
            &files[..],
            &[][..],
            "x_n already holds a flow",
        ),
        ("pbr_normal", &files[..], &[][..], "no non-PBR _n planned"),
        ("normal", &files[1..], &[][..], "no non-PBR _n planned"),
        (
            "normal",
            &files[..],
            &["file:**/x_flow.png.helper.fills=[\"rmaos.r\"]"][..],
            "a hair flow only fills N blue + alpha",
        ),
    ] {
        let p = planned(n, files, sets);
        assert!(p.jobs.iter().all(|j| j.pack.is_none()), "{why}");
        let h = report(&p, "x_flow.png");
        assert!(h.fills.is_empty(), "{why}: {:?}", h.fills);
        let got = h.not_used.as_deref().unwrap_or_default();
        assert!(got.contains(why), "{got}");
    }
}

/// Every channel the helper panel offers is one that packing takes: a `packing.recipe = rfaos` set with no `_rfaos`
/// planned offers its channels, not those of `_rmaos`, whose green is the metallic.
#[test]
fn every_offered_packed_channel_is_accepted() {
    let skin = "set:textures/a/x.shader=advanced_skin";
    for (maps, sets, helper) in [
        (
            &["x_opacity"][..],
            &[DIFFUSE, "packing.recipe=rfaos"][..],
            "x_opacity",
        ),
        (&["x_opacity"], &[DIFFUSE, skin], "x_opacity"),
        (&["x_opacity", "x_fuzz"], &[DIFFUSE], "x_opacity"),
    ] {
        let d = tempfile::tempdir().unwrap();
        rgb(d.path(), "x.png");
        for m in maps {
            checker(d.path(), &format!("{m}.png"), 0, 255);
        }
        let name = format!("{helper}.png");
        let options = report(&plan(d.path(), sets), &name).options.clone();
        for t in options {
            let FillTarget::Packed { .. } = t else {
                continue;
            };
            let id = t.id();
            let text = format!("[files.\"textures/a/{helper}\"]\nhelper.fills = [\"{id}\"]\n");
            toml(d.path(), &text);
            let h = report(&plan(d.path(), sets), &name).clone();
            assert!(h.fills.contains(&t), "{maps:?} {sets:?} {id}: {h:#?}");
            std::fs::remove_file(d.path().join("in/sdc.toml")).unwrap();
        }
    }
}

#[test]
fn green_uses_the_recipe_of_the_first_source_after_the_fill() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_a.bmp", 17, 215);
    checker(d.path(), "x_b.png", 19, 229);
    toml(
        d.path(),
        "[files.'textures/a/x_a.bmp']\nhelper.role = 'fuzz'\nhelper.fills = []\n\
                    [files.'textures/a/x_b.png']\nhelper.role = 'fuzz'\nhelper.fills = []\n\
                    [files.'textures/a/x_rfaos.png']\npacking.recipe = 'rmaos'\n",
    );
    let p = plan(
        d.path(),
        &[DIFFUSE, "set:textures/a/x.shader=advanced_skin"],
    );
    let green = FillTarget::Packed {
        suffix: "rfaos",
        channel: 1,
    };
    for (file, expected) in [("x_a.bmp", true), ("x_b.png", false)] {
        let h = report(&p, file);
        assert_eq!(h.options.contains(&green), expected, "{h:?}");
    }
}

/// A fuzz map is never offered the green of `_rmaos`, its metallic. It is offered the green of `_rfaos` only where
/// packing still takes it once set by hand: a hand fill stops the map counting as the set's fuzz source, so `auto`
/// then builds an `_rmaos`.
#[test]
fn a_fuzz_map_is_offered_only_a_green_that_lands() {
    let at = |suffix, channel| FillTarget::Packed { suffix, channel };
    for (sets, offered) in [
        (&[DIFFUSE][..], false),
        (&[DIFFUSE, "packing.recipe=rfaos"], true),
        (&[DIFFUSE, "set:textures/a/x.shader=advanced_skin"], true),
    ] {
        let d = tempfile::tempdir().unwrap();
        rgb(d.path(), "x.png");
        checker(d.path(), "x_mask.png", 0, 255);
        let role = "[files.\"textures/a/x_mask\"]\nhelper.role = \"fuzz\"\n";
        toml(d.path(), role);
        let options = report(&plan(d.path(), sets), "x_mask.png").options.clone();
        assert!(!options.contains(&at("rmaos", 1)), "{options:?}");
        assert_eq!(
            options.contains(&at("rfaos", 1)),
            offered,
            "{sets:?}: {options:?}"
        );
        for t in options {
            if !matches!(t, FillTarget::Packed { channel: 1, .. }) {
                continue;
            }
            let fill = format!("helper.fills = [\"{}\"]\n", t.id());
            toml(d.path(), &format!("{role}{fill}"));
            let h = report(&plan(d.path(), sets), "x_mask.png").clone();
            assert!(h.fills.contains(&t), "{sets:?}: {h:#?}");
        }
    }
}

/// The packed channels a helper is offered are those of the file packing would build: `_rfaos` beside a hand-set fuzz
/// source, and under the recipe of the set's name for a helper that joined the set.
#[test]
fn the_offered_packed_map_is_packings_own() {
    let at = |suffix, channel| FillTarget::Packed { suffix, channel };
    let cases = [
        (
            // By name after the opacity map, so a hand fill of green is not already taken.
            &["x_opacity", "x_zmask"][..],
            "[files.\"textures/a/x_zmask\"]\nhelper.role = \"fuzz\"\n",
            "x_opacity.png",
        ),
        (
            &["x_mask"],
            "[files.\"textures/a/x_mask\"]\nhelper.role = \"opacity\"\n\
             [files.\"textures/a/x_rfaos\"]\npacking.recipe = \"rfaos\"\n",
            "x_mask.png",
        ),
    ];
    for (maps, text, helper) in cases {
        let d = tempfile::tempdir().unwrap();
        rgb(d.path(), "x.png");
        for m in maps {
            checker(d.path(), &format!("{m}.png"), 0, 255);
        }
        toml(d.path(), text);
        let options = report(&plan(d.path(), &[DIFFUSE]), helper).options.clone();
        assert!(options.contains(&at("rfaos", 1)), "{helper}: {options:?}");
        assert!(!options.contains(&at("rmaos", 1)), "{helper}: {options:?}");
        // And packing takes it.
        let stem = helper.strip_suffix(".png").unwrap();
        let table = format!("[files.\"textures/a/{stem}\"]\n");
        let fill = "helper.fills = [\"rfaos.g\"]\n";
        let with = match text.contains(&table) {
            true => text.replace(&table, &format!("{table}{fill}")),
            false => format!("{text}{table}{fill}"),
        };
        toml(d.path(), &with);
        let h = report(&plan(d.path(), &[DIFFUSE]), helper).clone();
        assert!(h.fills.contains(&at("rfaos", 1)), "{helper}: {h:#?}");
    }
}
