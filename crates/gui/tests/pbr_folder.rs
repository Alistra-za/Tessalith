//! Note RL: a PBR set without a diffuse writes under `textures\pbr\` like every other PBR set.
use crate::slot_links::{cape_project, settle};
use crate::support::*;
use engine::codes::Code;
use engine::config::{GreenConvention, Subtype, Target};
use engine::presets::AlsoTarget;
use engine::sets::fold_id;
use engine::shader::Shader;
use sdc_gui::model::bottom::problems;
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::cs_pbr::{Kind, Statics};
use sdc_gui::model::known_paths::TxstRecord;
use sdc_gui::model::pbr_export::export_blocks;
use sdc_gui::model::rename::RenameMode;
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::sets::{
    engine_inputs, views, DropChoice, DropOutcome, SetView, SlotCommand, SlotFill, SlotKind,
};
use sdc_gui::model::{Answer, AppModel, Dialog, Selection, SetTarget};
use sdc_gui::sets_doc::TxstMap;
use sdc_gui::worker::WorkerMsg;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A PBR set with no diffuse, whose RMAOS is packed from its parts; `match1` is its entry's.
pub(crate) const GATE: &str = "textures/arch/gate/Gate";
const GATE_MATCH: &str = r"arch\gate\Gate.dds";
const PARTS: &[&str] = &["_n", "_roughness", "_ao"];
pub(crate) const NEW: [&str; 2] = [
    "textures/pbr/arch/gate/Gate_n.dds",
    "textures/pbr/arch/gate/Gate_rmaos.dds",
];
pub(crate) const OLD: [&str; 2] = [
    "textures/arch/gate/Gate_n.dds",
    "textures/arch/gate/Gate_rmaos.dds",
];

pub(crate) fn gate(dir: &Path, settings: &str) -> AppModel {
    cape_project(dir, &[(GATE, PARTS, settings)])
}

fn view(m: &AppModel, id: &str) -> SetView {
    let all = views(m);
    let found = all.iter().find(|v| v.id.eq_ignore_ascii_case(id));
    found.unwrap_or_else(|| panic!("no set {id}")).clone()
}

/// Every DDS under `root`, relative to it: `/`, as spelled on disk, sorted.
fn dds_in(root: &Path) -> Vec<String> {
    let files = walkdir::WalkDir::new(root).into_iter().flatten();
    let mut out: Vec<String> = files
        .filter(|e| e.path().extension().is_some_and(|x| x == "dds"))
        .map(|e| {
            let rel = e.path().strip_prefix(root).unwrap().to_string_lossy();
            rel.replace('\\', "/")
        })
        .collect();
    out.sort();
    out
}

/// Where the plan writes the files of set `id`: under the export folder, `/`, spelled as planned (the exports' record goes
/// by the exact spelling, LY19), sorted.
fn planned(m: &AppModel, id: &str) -> Vec<String> {
    let mut out: Vec<String> = (view(m, id).outputs.iter())
        .map(|(_, _, p)| {
            let rel = p.strip_prefix(m.output_root()).unwrap().to_string_lossy();
            rel.replace('\\', "/")
        })
        .collect();
    out.sort();
    out
}

#[track_caller]
fn export(m: &mut AppModel) -> engine::api::BatchSummary {
    export_through(m);
    idle_long(m);
    let kept: Vec<_> = m.export.not_written.iter().map(|r| &r.entry.path).collect();
    assert!(kept.is_empty(), "not written: {kept:?}");
    (m.export.summary.clone()).unwrap_or_else(|| panic!("no export: {:?}", problems(m)))
}

/// Paints `file` in one colour.
fn paint(file: &Path, rgb: [u8; 3]) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    image::RgbImage::from_pixel(64, 64, image::Rgb(rgb))
        .save(file)
        .unwrap();
}

fn json_doc(m: &AppModel) -> Value {
    let path = m
        .output_root()
        .join("PBRNIFPatcher")
        .join(pgp_json_path(m).file_name().unwrap());
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn entry(doc: &Value, match1: &str) -> Value {
    let all = doc["entries"].as_array().unwrap();
    let found = all.iter().find(|e| {
        e["match1"]
            .as_str()
            .is_some_and(|x| x.eq_ignore_ascii_case(match1))
    });
    found
        .unwrap_or_else(|| panic!("no entry {match1} in {doc}"))
        .clone()
}

fn slot(e: &Value, n: u8) -> String {
    let path = e[format!("slot{n}")].as_str();
    path.unwrap_or_else(|| panic!("no slot{n} in {e}"))
        .replace('\\', "/")
}

/// PGPatcher run on entry `e` of `doc` patches a shape whose slot 1 is `diffuse`. The files that exist are the ones the
/// export wrote and the game's own `theirs`, so a slot that names anything else skips the shape.
fn patches(m: &AppModel, doc: &Value, e: &Value, diffuse: &str, theirs: &[&str]) {
    let mut source = pgpsim::MaterialState::builtin_default();
    source.set_slot_raw(0, diffuse);
    let root = m.output_root();
    let exists = |p: &str| {
        theirs.iter().any(|t| t.eq_ignore_ascii_case(p))
            || root.join(p.replace('\\', "/")).is_file()
    };
    let done = pgpsim::simulate(&pgpsim::SimInput {
        entry: e,
        default: &doc["default"],
        nif_path: r"meshes\arch\a.nif",
        source: &source,
        exists: &exists,
    });
    assert!(
        matches!(done, pgpsim::SimResult::Patched { .. }),
        "{done:?}\n{e}"
    );
}

/// Exports as before the update did: the files at the normal path.
fn export_at_the_old_place(m: &mut AppModel) {
    m.set_output_name(GATE, Some(r"arch\gate\Gate")).unwrap();
    settle(m);
    let done = export(m);
    assert_eq!(
        (done.converted, dds_in(&m.output_root())),
        (2, OLD.map(String::from).to_vec())
    );
    m.set_output_name(GATE, None).unwrap();
    settle(m);
}

/// The owner's set, its shader by Auto. Catches a rule that moves the files but leaves the old paths in the JSON, one
/// that moves only the files and not the packed one, and one that points slot 1 into `textures\pbr`.
#[test]
fn a_set_without_a_diffuse_writes_under_pbr_and_its_entry_names_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "slot1 = \"black.dds\"");
    m.set_shader(GATE, None);
    settle(&mut m);
    assert!(view(&m, GATE).json, "premise: Auto makes it PBR");
    assert_eq!(export(&mut m).converted, 2);
    assert_eq!(dds_in(&m.export_root()), NEW);
    let doc = json_doc(&m);
    let e = entry(&doc, GATE_MATCH);
    assert_eq!(e["slot1"], "black.dds", "as typed");
    assert_eq!([slot(&e, 2), slot(&e, 6)], NEW);
    patches(
        &m,
        &doc,
        &e,
        r"textures\arch\gate\gate.dds",
        &["black.dds", r"textures\black.dds"],
    );
}

/// With nothing in slot 1 the mesh keeps its own diffuse, at the normal path, and Problems names that one.
#[test]
fn with_nothing_in_slot_1_the_mesh_keeps_its_own_diffuse() {
    const MESH: &str = r"textures\arch\gate\gate.dds";
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    export(&mut m);
    let doc = json_doc(&m);
    let e = entry(&doc, GATE_MATCH);
    assert_eq!(slot(&e, 1), MESH.replace('\\', "/"));
    assert_eq!([slot(&e, 2), slot(&e, 6)], NEW);
    patches(&m, &doc, &e, MESH, &[MESH]);
    let rows = problems(&m);
    let says = |p: &&sdc_gui::model::bottom::Problem| p.text.contains(&format!("keeps {MESH}."));
    assert_eq!(rows.iter().filter(says).count(), 1, "{rows:?}");
}

/// A file of another mod at the normal path is none of the export's business.
#[test]
fn a_foreign_file_at_the_normal_path_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    let theirs = m.export_root().join(OLD[0]);
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::write(&theirs, b"theirs").unwrap();
    assert_eq!(export(&mut m).converted, 2);
    assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");
    let foreign = |w: &engine::codes::Warning| w.code == Code::OutUnknownExisting;
    assert!(!m.export.rows.iter().any(|r| r.warnings.iter().any(foreign)));
}

/// **Rename > Outputs** is offered, takes a name and a whole path, and the entry follows.
#[test]
fn rename_outputs_works_on_a_set_without_a_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    m.click_set(&view(&m, GATE).key, false, false);
    assert_eq!(m.rename_keys(RenameMode::Outputs), [view(&m, GATE).id]);
    let mut check = |name: &str, dir: &str| {
        m.set_output_name(GATE, Some(name)).unwrap();
        settle(&mut m);
        let want = ["_n", "_rmaos"].map(|t| format!("{dir}{t}.dds"));
        assert_eq!(planned(&m, GATE), want, "{name}");
        export(&mut m);
        let e = entry(&json_doc(&m), GATE_MATCH);
        assert_eq!([slot(&e, 2), slot(&e, 6)], want, "{name}");
        assert!(want.iter().all(|p| m.export_root().join(p).is_file()));
    };
    check("rip", "textures/pbr/arch/gate/rip");
    check(r"kit\rip", "textures/kit/rip");
}

/// A whole path keeps a set where it was, for meshes edited by hand to the old paths. The record of the files there
/// still counts: a changed source replaces them.
#[test]
fn a_whole_path_keeps_the_set_at_the_old_place() {
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    export_at_the_old_place(&mut m);
    export(&mut m);
    assert_eq!(planned(&m, GATE), NEW, "premise: it moved");
    m.set_output_name(GATE, Some(r"arch\gate\Gate")).unwrap();
    settle(&mut m);
    assert_eq!(planned(&m, GATE), OLD);
    assert_eq!(export(&mut m).up_to_date, 2);
    let e = entry(&json_doc(&m), GATE_MATCH);
    assert_eq!([slot(&e, 2), slot(&e, 6)], OLD);
    let old = m.export_root().join(OLD[0]);
    let before = std::fs::read(&old).unwrap();
    let source = d.path().join(format!("{GATE}_n.png"));
    image::RgbImage::from_pixel(64, 64, image::Rgb([150, 128, 250]))
        .save(source)
        .unwrap();
    m.replan();
    settle(&mut m);
    // The normal, and the roughness that takes its variance.
    assert_eq!(export(&mut m).converted, 2);
    assert_ne!(std::fs::read(&old).unwrap(), before, "ours, so replaced");
}

/// The first export after the update copies the files to their new place instead of encoding them again.
#[test]
fn the_first_export_after_the_update_copies() {
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    // A chosen format: by default the normal is BC5 only under `textures\pbr\` (Note SG), so a move would encode it.
    m.set_field(&format!("{GATE}_n.png"), "format", json!("bc5"));
    settle(&mut m);
    export_at_the_old_place(&mut m);
    let done = export(&mut m);
    assert_eq!((done.converted, done.copied), (2, 2));
    for (old, new) in OLD.iter().zip(NEW) {
        let read = |p: &str| std::fs::read(m.export_root().join(p)).unwrap();
        assert!(read(old) == read(new), "{new}");
    }
    assert_eq!(
        m.old_names.rows.len(),
        2,
        "the Files tab lists the old ones"
    );
}

/// A set with a height, a coat and a finished RMAOS, whose slot 8 names its own RMAOS under `textures\pbr`: as a plain
/// old path, and linked. PGPatcher skips a shape for one missing texture, so every slot must name a written file.
#[test]
fn every_slot_of_a_coat_set_names_a_written_file() {
    const LID: &str = "textures/arch/kit/lid";
    let plain = r"slot8 = 'textures\pbr\arch\kit\lid_rmaos.dds'";
    for linked in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut settings = String::from("slot1 = 'textures\\black.dds'\nmultilayer = true\n");
        if !linked {
            settings += plain;
        }
        let mut m = cape_project(
            d.path(),
            &[(LID, &["_n", "_p", "_cnr", "_rmaos"], &settings)],
        );
        let own = format!("{LID}_rmaos.png");
        if linked {
            // Stored while the set wrote to the normal place.
            m.set_output_name(LID, Some(r"arch\kit\lid")).unwrap();
            settle(&mut m);
            let link = MenuAction::SlotLink {
                set: LID.into(),
                n: 8,
                item: own,
            };
            assert_eq!(m.run_menu(link), None);
            settle(&mut m);
            let at = view(&m, LID).settings["slot8"].clone();
            assert_eq!(at, r"textures\arch\kit\lid_rmaos.dds", "premise");
            m.set_output_name(LID, None).unwrap();
            settle(&mut m);
        }
        export(&mut m);
        let doc = json_doc(&m);
        let e = entry(&doc, r"arch\kit\lid.dds");
        for (n, tail) in [(2, "n"), (4, "p"), (6, "rmaos"), (7, "cnr"), (8, "rmaos")] {
            let want = format!("textures/pbr/arch/kit/lid_{tail}.dds");
            assert_eq!(slot(&e, n), want, "linked {linked}: slot {n}");
            assert!(m.export_root().join(&want).is_file(), "{want}");
        }
        let black = r"textures\black.dds";
        patches(&m, &doc, &e, r"textures\arch\kit\lid.dds", &[black]);
    }
}

fn record(slots: &[(u8, &str)]) -> TxstMap {
    TxstMap {
        plugin: "a.esp".into(),
        formid: "1".into(),
        edid: "S".into(),
        slots: slots.iter().map(|(n, p)| (*n, p.to_string())).collect(),
        base: None,
    }
}

/// A mapping places a set's files itself, a file it says nothing about included; a stored output name names them under
/// `textures\pbr\`. A set stays where it was with no entry, by its match or by its statics, and every set outside the cs mode.
#[test]
fn a_set_placed_otherwise_or_without_an_entry_stays() {
    let mapped = [OLD[1], "textures/z/a_n.dds"];
    let based = ["textures/z/b_n.dds", "textures/z/b_rmaos.dds"];
    let named = [
        "textures/pbr/arch/gate/rip_n.dds",
        "textures/pbr/arch/gate/rip_rmaos.dds",
    ];
    type Edit = fn(&mut AppModel);
    let cases: [(&str, Edit, [&str; 2]); 6] = [
        (
            "a record of slot 2",
            |m| {
                m.map_record(GATE, record(&[(2, "textures/z/a_n.dds")]))
                    .unwrap()
            },
            mapped,
        ),
        (
            "a base file",
            |m| {
                let base = Some("textures/z/b".into());
                m.map_record(
                    GATE,
                    TxstMap {
                        base,
                        ..TxstMap::default()
                    },
                )
                .unwrap()
            },
            based,
        ),
        (
            "an output name",
            |m| seed_output_name(m, GATE, "rip"),
            named,
        ),
        (
            "matches nothing",
            |m| m.set_json_value(GATE, "match1", Some(json!(""))),
            OLD,
        ),
        (
            "statics never",
            |m| {
                m.add_cs_block(GATE, Kind::Txst);
                m.set_cs_statics(GATE, Statics::Never);
            },
            OLD,
        ),
        ("vanilla", |m| m.set_target(Target::Vanilla), ["", ""]),
    ];
    for (what, edit, want) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = gate(d.path(), "");
        assert_eq!(planned(&m, GATE), NEW, "premise");
        m.click_set(&view(&m, GATE).key, false, false);
        assert_eq!(m.rename_keys(RenameMode::Outputs).len(), 1, "premise");
        edit(&mut m);
        settle(&mut m);
        m.click_set(&view(&m, GATE).key, false, false);
        let got = planned(&m, GATE);
        if what == "vanilla" {
            let under = |p: &String| p.starts_with("textures/pbr/");
            assert!(!got.is_empty() && !got.iter().any(under), "{got:?}");
        } else {
            assert_eq!(got, want, "{what}");
            assert!(m.rename_keys(RenameMode::Outputs).is_empty(), "{what}");
        }
    }
}

/// Statics alone take the entry away and bring it back: the files move at once, with no other edit.
#[test]
fn the_statics_choice_moves_the_files() {
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    m.add_cs_block(GATE, Kind::Txst);
    settle(&mut m);
    for (statics, want) in [
        (Statics::Never, OLD),
        (Statics::Always, NEW),
        (Statics::Never, OLD),
    ] {
        m.set_cs_statics(GATE, statics);
        settle(&mut m);
        assert_eq!(planned(&m, GATE), want, "{statics:?}");
    }
}

/// A set that renames its outputs can still be mapped: the picker shows where the record would put each file. Catches
/// one question for "names its outputs" and "ignores a mapping".
#[test]
fn a_set_without_a_diffuse_can_still_be_mapped() {
    let d = tempfile::tempdir().unwrap();
    let m = gate(d.path(), "");
    let r = TxstRecord {
        plugin: "a.esp".into(),
        winner: "a.esp".into(),
        formid: "0x1".into(),
        edid: "S".into(),
        slots: [(2, "textures/z/a_n.dds".to_string())].into(),
    };
    let rows = m.record_preview(GATE, &r);
    let to: Vec<_> = rows.iter().filter_map(|(_, p)| p.as_deref()).collect();
    assert_eq!(to, ["textures/z/a_n.dds"], "{rows:?}");
}

/// A set that borrows this set's RMAOS names its new path, with an albedo and without.
#[test]
fn borrowed_maps_name_the_lenders_path() {
    let lend = format!("[sets.borrow]\nslot6 = \"{GATE}\"");
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (GATE, PARTS, ""),
            ("textures/arch/x/with", &["", "_n"], &lend),
            ("textures/arch/x/without", &["_n"], &lend),
        ],
    );
    m.decide(
        "textures/arch/x/with.png",
        Answer::Subtype(Subtype::PbrAlbedo),
    );
    settle(&mut m);
    export(&mut m);
    let doc = json_doc(&m);
    for id in ["with", "without"] {
        let e = entry(&doc, &format!(r"arch\x\{id}.dds"));
        assert_eq!(slot(&e, 6), NEW[1], "{id}");
    }
    assert!(m.export_root().join(NEW[1]).is_file());
}

/// A map borrowed from a set that isn't PBR stays where that set's own meshes read it. Catches an owner rule that lets
/// every PBR user of a file take it.
#[test]
fn borrowing_from_a_set_that_is_not_pbr_moves_none_of_its_files() {
    const PLAIN: &str = "textures/arch/gate/plain";
    let normal = format!("[sets.borrow]\nslot2 = \"{PLAIN}\"");
    let d = tempfile::tempdir().unwrap();
    let sets: [(_, &[&str], _); 2] = [
        (GATE, &["_rmaos"], normal.as_str()),
        (PLAIN, &["", "_n"], ""),
    ];
    let mut m = cape_project(d.path(), &sets);
    m.decide(&format!("{PLAIN}.png"), Answer::Subtype(Subtype::Diffuse));
    m.decide(&format!("{PLAIN}_n.png"), Answer::Subtype(Subtype::Normal));
    m.set_shader(PLAIN, Some(Shader::Default.into()));
    settle(&mut m);
    assert!(view(&m, GATE).json && !view(&m, PLAIN).json, "premise");
    assert_eq!(planned(&m, GATE), [NEW[1]]);
    assert_eq!(
        planned(&m, PLAIN),
        [format!("{PLAIN}.dds"), format!("{PLAIN}_n.dds")]
    );
}

/// The fast re-plan and the full plan behind it send the same paths and show the same views.
#[test]
fn the_fast_replan_and_the_full_plan_give_the_same_paths() {
    both_plans_agree("");
    // The set's own normal, under a borrowed one (Note RL10).
    both_plans_agree("[sets.borrow]\nslot2 = \"textures/arch/x/other\"");
}

fn both_plans_agree(settings: &str) {
    let d = tempfile::tempdir().unwrap();
    let lender = ("textures/arch/x/other", &["", "_n"] as &[&str], "");
    let mut m = cape_project(d.path(), &[(GATE, PARTS, settings), lender]);
    let paths = |m: &AppModel| -> Vec<PathBuf> { engine_inputs(m).1.into_values().collect() };
    let before = paths(&m);
    assert_eq!(before.len(), 4, "{before:?}");
    m.hold_plan_results = true;
    m.decide(
        &format!("{GATE}_n.png"),
        Answer::Green(GreenConvention::Opengl),
    );
    let end = std::time::Instant::now() + Duration::from_secs(60);
    let mut held = vec![];
    while !(held.iter().any(|x| matches!(x, WorkerMsg::Partial { .. }))
        && held.iter().any(|x| matches!(x, WorkerMsg::Planned { .. })))
    {
        assert!(std::time::Instant::now() < end, "no plan came");
        m.poll();
        held.extend(m.take_held());
        std::thread::sleep(Duration::from_millis(10));
    }
    let (partial, full): (Vec<_>, Vec<_>) =
        (held.into_iter()).partition(|x| matches!(x, WorkerMsg::Partial { .. }));
    let applied = m.applied_seq;
    partial.into_iter().for_each(|x| m.handle_held(x));
    assert!(m.applied_seq > applied, "premise: the partial landed");
    assert_eq!(
        (paths(&m), planned(&m, GATE)),
        (before.clone(), NEW.map(String::from).to_vec())
    );
    let spliced = views(&m);
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));
    m.hold_plan_results = false;
    full.into_iter().for_each(|x| m.handle_held(x));
    settle(&mut m);
    assert_eq!(
        (paths(&m), planned(&m, GATE)),
        (before, NEW.map(String::from).to_vec())
    );
}

/// A diffuse that joins the set and leaves it again moves nothing.
#[test]
fn a_diffuse_added_and_taken_away_moves_nothing() {
    const DIFFUSE: &str = "textures/arch/gate/Gate.png";
    const OTHER: &str = "textures/arch/x/other";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(GATE, PARTS, ""), (OTHER, &["_n"], "")]);
    assert_eq!(planned(&m, GATE), NEW);
    image::RgbImage::from_pixel(64, 64, image::Rgb([90, 80, 70]))
        .save(d.path().join(DIFFUSE))
        .unwrap();
    m.replan();
    settle(&mut m);
    m.decide(DIFFUSE, Answer::Subtype(Subtype::PbrAlbedo));
    settle(&mut m);
    assert!(view(&m, GATE).pbr, "premise: an albedo set");
    let with = planned(&m, GATE);
    assert_eq!(with.len(), 3);
    assert!(NEW.iter().all(|p| with.iter().any(|w| w == p)), "{with:?}");
    let moved = m.drop_choice(DIFFUSE, OTHER, DropChoice::Move);
    assert_eq!(moved, DropOutcome::Joined);
    settle(&mut m);
    assert!(!view(&m, GATE).pbr, "premise: no albedo any more");
    assert_eq!(planned(&m, GATE), NEW);
}

/// The Vanilla and Complex Material folders of an Also export keep the paths of the sources.
#[test]
fn the_also_folders_keep_the_normal_paths() {
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    m.set_also_tick(AlsoTarget::Cm, true);
    idle_long(&mut m);
    export(&mut m);
    let [pbr, vanilla, cm] = m.also_folders();
    assert_eq!(dds_in(&vanilla), ["textures/arch/gate/Gate_n.dds"]);
    assert_eq!(dds_in(&cm), ["textures/arch/gate/Gate_m.dds"]);
    assert_eq!(dds_in(&pbr), NEW);
}

/// So does a set with an albedo whose sources are outside `textures\pbr`: no vanilla mesh reads that folder. What the user
/// typed says what the meshes ask for, so it holds there too, less the `pbr` folder, and for the `_m`.
#[test]
fn an_albedo_set_outside_pbr_keeps_its_vanilla_and_cm_place() {
    const WALL: &str = "textures/b/wall";
    let d = tempfile::tempdir().unwrap();
    let parts = &["", "_n", "_roughness", "_ao"];
    let mut m = cape_project(d.path(), &[(WALL, parts, "")]);
    assert!(view(&m, WALL).pbr, "premise");
    m.set_also_tick(AlsoTarget::Cm, true);
    let typed = |v: &str| (!v.is_empty()).then(|| json!(v));
    for (match1, rename, pbr_base, base) in [
        ("", "", "textures/pbr/b/wall", WALL),
        ("", "rip", "textures/pbr/b/rip", "textures/b/rip"),
        ("", r"kit\rip", "textures/kit/rip", "textures/kit/rip"),
        (
            "",
            r"pbr\kit\rip",
            "textures/pbr/kit/rip",
            "textures/kit/rip",
        ),
        (r"b\wall", "", "textures/pbr/b/wall", WALL),
        (
            r"arm\iron",
            "",
            "textures/pbr/arm/iron",
            "textures/arm/iron",
        ),
        (
            r"arm\iron",
            "rip",
            "textures/pbr/arm/rip",
            "textures/arm/rip",
        ),
    ] {
        m.set_json_value(WALL, "match1", typed(match1));
        m.set_json_value(WALL, "rename", typed(rename));
        idle_long(&mut m);
        let rename = (match1, rename);
        let folders = m.also_folders();
        for f in &folders {
            let _ = std::fs::remove_dir_all(f);
        }
        export(&mut m);
        let files = |base: &str, tails: &[&str]| -> Vec<String> {
            tails.iter().map(|t| format!("{base}{t}.dds")).collect()
        };
        let [pbr, vanilla, cm] = folders.map(|f| dds_in(&f));
        assert_eq!(pbr, files(pbr_base, &["", "_n", "_rmaos"]), "{rename:?}");
        assert_eq!(vanilla, files(base, &["", "_n"]), "{rename:?}");
        assert_eq!(cm, files(base, &["_m"]), "{rename:?}");
    }
}

/// A match or a rename that gives the PBR folder the names it has anyway is typed all the same: the Vanilla folder takes
/// it as it is spelled, and not the source's `_d` or letter case.
#[test]
fn a_typed_name_equal_to_the_automatic_one_holds_in_vanilla() {
    const STEEL: &str = "textures/arm/steel";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(STEEL, &["_d", "_n", "_rmaos"], "")]);
    m.decide(
        "textures/arm/steel_d.png",
        Answer::Subtype(Subtype::PbrAlbedo),
    );
    m.set_also_tick(AlsoTarget::Vanilla, true);
    settle(&mut m);
    for (key, typed, name) in [
        ("rename", None, "steel_d"),
        ("rename", Some("Steel"), "Steel"),
        ("match1", Some(r"arm\steel"), "steel"),
    ] {
        m.set_json_value(STEEL, "rename", None);
        m.set_json_value(STEEL, key, typed.map(|t| json!(t)));
        idle_long(&mut m);
        let folders = m.also_folders();
        for f in &folders {
            let _ = std::fs::remove_dir_all(f);
        }
        export(&mut m);
        let vanilla = dds_in(&folders[1]);
        let diffuse = format!("textures/arm/{name}.dds");
        assert!(vanilla.contains(&diffuse), "{key} {typed:?}: {vanilla:?}");
    }
}

/// Files an earlier export left at another place in the Vanilla and CM folders, as under `textures\pbr` before that change:
/// the next export copies them to their place, leaves them on disk, says so for each, and the Files tab lists them.
#[test]
fn the_old_vanilla_and_cm_files_are_copied_kept_and_listed() {
    const WALL: &str = "textures/b/wall";
    let d = tempfile::tempdir().unwrap();
    let parts = &["", "_n", "_roughness", "_ao"];
    let mut m = cape_project(d.path(), &[(WALL, parts, "")]);
    m.set_also_tick(AlsoTarget::Cm, true);
    // A chosen format, as in `the_first_export_after_the_update_copies` (Note SG).
    m.set_field(&format!("{WALL}_n.png"), "format", json!("bc5"));
    m.set_json_value(WALL, "rename", Some(json!(r"old\b\wall")));
    idle_long(&mut m);
    export(&mut m);
    let [pbr, vanilla, cm] = m.also_folders();
    let old = |f: &str| format!("textures/old/b/{f}.dds");
    let new = |f: &str| format!("textures/b/{f}.dds");
    assert_eq!(dds_in(&vanilla), [old("wall"), old("wall_n")], "premise");
    assert_eq!(dds_in(&cm), [old("wall_m")], "premise");
    m.set_json_value(WALL, "rename", None);
    idle_long(&mut m);
    let done = export(&mut m);
    // Three of them are the PBR folder's.
    assert_eq!((done.converted, done.copied), (6, 6));
    let both = |f: &str| [new(f), old(f)];
    assert_eq!(
        dds_in(&vanilla),
        [new("wall"), new("wall_n"), old("wall"), old("wall_n")]
    );
    assert_eq!(dds_in(&cm), both("wall_m"));
    let kept = m.export.notes.iter();
    let kept = kept.filter(|n| n.contains("not written by this export"));
    assert_eq!(kept.count(), 6, "{:?}", m.export.notes);
    let pair = |folder: &std::path::Path, stem: &str, to: &str| {
        let path = folder.join(to);
        let rel = path.strip_prefix(m.export_root()).unwrap_or(&path);
        (
            folder.join(old(stem)),
            format!("now {}", rel.to_string_lossy().replace('\\', "/")),
        )
    };
    let mut want = [
        pair(&pbr, "wall", "textures/pbr/b/wall.dds"),
        pair(&pbr, "wall_n", "textures/pbr/b/wall_n.dds"),
        pair(&pbr, "wall_rmaos", "textures/pbr/b/wall_rmaos.dds"),
        pair(&vanilla, "wall", &new("wall")),
        pair(&vanilla, "wall_n", &new("wall_n")),
        pair(&cm, "wall_m", &new("wall_m")),
    ];
    let mut got: Vec<_> = m
        .old_names
        .rows
        .iter()
        .map(|r| {
            (
                r.path.clone(),
                r.now.split(" · ").next().unwrap().to_owned(),
            )
        })
        .collect();
    got.sort();
    want.sort();
    assert_eq!(got, want);
}

/// The slot row's own path of the set's RMAOS, typed by hand at the normal place, is offered the new one.
#[test]
fn a_typed_old_path_is_offered_the_new_one() {
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    let old = r"textures\arch\gate\gate_rmaos.dds";
    m.set_slot_command(GATE, 8, SlotCommand::Path(old.into()))
        .unwrap();
    settle(&mut m);
    let hints = sdc_gui::model::slot_paths::path_hints(&m);
    let of: Vec<_> = hints.values().flat_map(|h| h.values()).collect();
    let now: Vec<&str> = of.iter().map(|h| h.now.as_str()).collect();
    assert_eq!(now, [NEW[1].replace('/', "\\")]);
}

/// The folders and names of the sources are the spelling of the set's paths, with a diffuse and without: the exports'
/// record goes by it (LY19), so a diffuse that joins or leaves makes no file foreign. Every export writes, copies or
/// keeps each file.
#[test]
fn a_diffuse_that_joins_and_leaves_makes_no_file_foreign() {
    const DIFFUSE: &str = "textures/arch/gate/Gate.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    assert_eq!(export(&mut m).converted, 2);
    assert_eq!(dds_in(&m.export_root()), NEW);
    paint(&d.path().join(DIFFUSE), [90, 80, 70]);
    m.replan();
    settle(&mut m);
    m.decide(DIFFUSE, Answer::Subtype(Subtype::PbrAlbedo));
    settle(&mut m);
    let done = export(&mut m);
    assert_eq!(
        (done.converted, done.up_to_date),
        (1, 2),
        "the diffuse alone"
    );
    let with = ["textures/pbr/arch/gate/Gate.dds", NEW[0], NEW[1]];
    assert_eq!(dds_in(&m.export_root()), with);
    assert_eq!(planned(&m, GATE), with);
    std::fs::remove_file(d.path().join(DIFFUSE)).unwrap();
    m.replan();
    settle(&mut m);
    assert!(!view(&m, GATE).pbr, "premise: no albedo any more");
    let done = export(&mut m);
    assert_eq!((done.converted, done.up_to_date), (0, 2));
    assert_eq!(planned(&m, GATE), NEW);
}

/// A folder opened below `textures`: the set's folder is beside the export's own output folder. The second export knows
/// its files, a changed source replaces them, and a file somebody else changed is kept.
#[test]
fn a_project_opened_below_textures_knows_its_files_again() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("src/textures/arch");
    for (tail, rgb) in [("n", [128, 128, 255]), ("rmaos", [90, 0, 255])] {
        paint(&root.join(format!("gate_{tail}.png")), rgb);
    }
    let sets = "[[sets]]\nid = \"gate\"\nshader = \"pbr\"\nmatch1 = 'arch\\gate'\n";
    std::fs::write(root.join("sdc-project.toml"), sets).unwrap();
    let mut m = opened_as_the_app(root.clone(), d.path().join("out"));
    for (file, subtype) in [
        ("gate_n.png", Subtype::PbrNormal),
        ("gate_rmaos.png", Subtype::Rmaos),
    ] {
        m.decide(file, Answer::Subtype(subtype));
    }
    m.decide("gate_n.png", Answer::Green(GreenConvention::Directx));
    settle(&mut m);
    let files = [
        "textures/pbr/arch/gate_n.dds",
        "textures/pbr/arch/gate_rmaos.dds",
    ];
    assert_eq!(export(&mut m).converted, 2);
    assert_eq!(dds_in(&m.export_root()), files);
    assert_eq!(export(&mut m).up_to_date, 2);
    let normal = m.export_root().join(files[0]);
    let before = std::fs::read(&normal).unwrap();
    paint(&root.join("gate_n.png"), [150, 128, 250]);
    m.replan();
    settle(&mut m);
    export(&mut m);
    assert_ne!(std::fs::read(&normal).unwrap(), before, "ours, so replaced");
    std::fs::write(&normal, b"theirs").unwrap();
    paint(&root.join("gate_n.png"), [128, 150, 250]);
    m.replan();
    settle(&mut m);
    export_through(&mut m);
    idle_long(&mut m);
    assert_eq!(m.export.not_written.len(), 1);
    assert_eq!(std::fs::read(&normal).unwrap(), b"theirs");
}

/// An ordinary diffuse in a set picked PBR stays where the mesh has it: slot 1 names no copy under `textures\pbr`, and a
/// name for the outputs leaves it.
#[test]
fn a_plain_diffuse_in_a_pbr_pick_keeps_its_place() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(GATE, &["", "_n", "_roughness", "_ao"], "")]);
    m.decide(&format!("{GATE}.png"), Answer::Subtype(Subtype::Diffuse));
    settle(&mut m);
    let v = view(&m, GATE);
    assert!(v.json && !v.pbr, "premise: a PBR pick without an albedo");
    let diffuse = "textures/arch/gate/Gate.dds";
    assert_eq!(planned(&m, GATE), [diffuse, NEW[0], NEW[1]]);
    export(&mut m);
    let doc = json_doc(&m);
    let e = entry(&doc, GATE_MATCH);
    assert_eq!(
        [slot(&e, 1), slot(&e, 2), slot(&e, 6)],
        ["textures/arch/gate/gate.dds", NEW[0], NEW[1]],
        "slot 1 is the game path"
    );
    patches(&m, &doc, &e, r"textures\arch\gate\Gate.dds", &[]);
    m.set_output_name(GATE, Some("rip")).unwrap();
    settle(&mut m);
    let rip = ["n", "rmaos"].map(|t| format!("textures/pbr/arch/gate/rip_{t}.dds"));
    assert_eq!(planned(&m, GATE), [diffuse, &rip[0], &rip[1]]);
}

/// The scan has grass under the name a set's outputs are given. The set on Auto stays PBR: its diffuse is written where
/// it was, so no lookup by its file name changes.
#[test]
fn an_output_name_of_a_grass_texture_leaves_the_shader_alone() {
    const TILE: &str = "textures/plants/tile";
    let d = tempfile::tempdir().unwrap();
    let parts = &["", "_n", "_roughness", "_ao"];
    let mut m = cape_project(d.path(), &[(TILE, parts, "")]);
    m.decide(&format!("{TILE}.png"), Answer::Subtype(Subtype::Diffuse));
    m.set_shader(TILE, None);
    let scan = |m: &mut AppModel, grass: &str| {
        let grass = engine::grass::path_key(grass);
        m.gras_diffuses = [grass.clone()].into();
        m.gras_all_diffuses = [grass].into();
        m.replan();
        settle(m);
    };
    scan(&mut m, "textures/plants/tile.dds");
    assert!(!view(&m, TILE).json, "premise: grass by its own name");
    let want = [
        "textures/pbr/plants/fern_n.dds",
        "textures/pbr/plants/fern_rmaos.dds",
        "textures/plants/tile.dds",
    ];
    for grass in ["fern", "fern_n", "fern_rmaos"] {
        m.set_output_name(TILE, None).unwrap();
        scan(&mut m, &format!("textures/plants/{grass}.dds"));
        let v = view(&m, TILE);
        assert!(v.json && !v.pbr, "premise: Auto makes it PBR");
        m.set_output_name(TILE, Some("fern")).unwrap();
        settle(&mut m);
        for _ in 0..3 {
            assert_eq!(planned(&m, TILE), want, "{grass}");
            assert!(view(&m, TILE).json, "{grass}");
            m.replan();
            settle(&mut m);
        }
    }
    export(&mut m);
}

/// A borrow that takes a slot over leaves the set's own file in the set's folder: it is still written, **Rename >
/// Outputs** moves it along, and another file at its place blocks the export.
#[test]
fn an_own_file_a_borrow_displaces_stays_in_the_sets_folder() {
    const LENDER: &str = "textures/arch/x/other";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(GATE, PARTS, ""), (LENDER, &["", "_n"], "")]);
    borrow_normal(&mut m, Some(LENDER));
    assert_eq!(planned(&m, GATE), NEW, "displaced, and still in place");
    export(&mut m);
    assert!(m.export_root().join(NEW[0]).is_file());
    assert!(!m.export_root().join(OLD[0]).exists());
    m.set_output_name(GATE, Some("rip")).unwrap();
    settle(&mut m);
    let rip = ["n", "rmaos"].map(|t| format!("textures/pbr/arch/gate/rip_{t}.dds"));
    assert_eq!(planned(&m, GATE), rip);
    // Another set that is given the same name writes the same normal.
    let same = r"pbr\arch\gate\rip";
    m.set_output_name(LENDER, Some(same)).unwrap();
    settle(&mut m);
    let blocks = export_blocks(&m);
    assert!(
        blocks.iter().any(|b| b.text.contains("rip_n.dds")),
        "{blocks:?}"
    );
    m.set_output_name(LENDER, None).unwrap();
    m.set_output_name(GATE, None).unwrap();
    borrow_normal(&mut m, None);
    assert_eq!(planned(&m, GATE), NEW);
}

/// A set with an albedo names the normal it borrows when it comes before the lender. Its own normal at that path too
/// would block an export that worked.
#[test]
fn a_displaced_file_of_an_albedo_set_stays_out_of_the_borrowed_ones_way() {
    const LENDER: &str = "textures/arch/x/other";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[(GATE, &["", "_n"], ""), (LENDER, &["", "_n"], "")],
    );
    borrow_normal(&mut m, Some(LENDER));
    assert!(view(&m, GATE).pbr, "premise");
    assert_eq!(planned(&m, LENDER)[0], NEW[0], "premise: named by Gate");
    let albedo = "textures/pbr/arch/gate/Gate.dds";
    assert_eq!(planned(&m, GATE), [OLD[0], albedo]);
    export(&mut m);
}

/// A set that borrows its diffuse has the lender's prefix. Its displaced normal is not written over the lender's.
#[test]
fn a_displaced_file_of_a_set_with_a_borrowed_diffuse_stays_out_of_the_lenders_way() {
    const LENDER: &str = "textures/arch/x/other";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(GATE, PARTS, ""), (LENDER, &["", "_n"], "")]);
    m.decide(&format!("{LENDER}.png"), Answer::Subtype(Subtype::Diffuse));
    m.edit_docs("Borrow", None, true, |_, s| {
        s.set_borrow(GATE, 1, Some(LENDER))
    });
    borrow_normal(&mut m, Some(LENDER));
    let lent = view(&m, GATE);
    assert!(lent.own_prefix && !lent.pbr, "premise");
    let packed = "textures/pbr/arch/x/other_rmaos.dds";
    assert_eq!(planned(&m, GATE), [OLD[0], packed]);
    let blocks = export_blocks(&m);
    assert!(
        !blocks.iter().any(|b| b.text.contains("both write")),
        "{blocks:?}"
    );
}

/// In a project opened below `textures` too, the notes and the Files tab name the old files alone and none this export
/// wrote: what they name may be deleted.
#[test]
fn a_project_opened_below_textures_lists_only_the_old_also_files() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("src/textures/armor");
    paint(&root.join("iron.png"), [200, 200, 200]);
    paint(&root.join("iron_n.png"), [128, 128, 255]);
    paint(&root.join("iron_rmaos.png"), [128, 255, 200]);
    let sets = "[[sets]]\nid = \"iron\"\nshader = \"pbr\"\nrename = 'old\\iron'\n";
    std::fs::write(root.join("sdc-project.toml"), sets).unwrap();
    let mut m = opened_as_the_app(root, d.path().join("out"));
    for (file, subtype) in [
        ("iron.png", Subtype::PbrAlbedo),
        ("iron_n.png", Subtype::PbrNormal),
        ("iron_rmaos.png", Subtype::Rmaos),
    ] {
        m.decide(file, Answer::Subtype(subtype));
    }
    m.decide("iron_n.png", Answer::Green(GreenConvention::Directx));
    m.set_also_tick(AlsoTarget::Cm, true);
    // A chosen format, as in `the_first_export_after_the_update_copies` (Note SG).
    m.set_field("iron_n.png", "format", json!("bc5"));
    settle(&mut m);
    let notes = |m: &AppModel| -> Vec<String> {
        let all = m.export.notes.iter();
        all.filter(|n| n.contains("not written by this export"))
            .cloned()
            .collect()
    };
    export(&mut m);
    let folders = m.also_folders();
    let old: Vec<String> = (folders.iter())
        .flat_map(|f| dds_in(f).into_iter().map(|p| f.join(p)))
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(old.len(), 6, "{old:?}");
    assert!(
        old.iter().all(|p| p.contains("/textures/old/iron")),
        "{old:?}"
    );
    assert_eq!(notes(&m), Vec::<String>::new(), "nothing is old yet");
    m.set_json_value("iron", "rename", None);
    settle(&mut m);
    export(&mut m);
    let listed = notes(&m);
    assert!(
        listed.len() == 6 && listed.iter().all(|n| n.contains("/textures/old/iron")),
        "{listed:#?}"
    );
    assert_eq!(m.old_names.rows.len(), 6);
}

/// The scan is asked for the diffuse the Vanilla folder gets, which is what the mesh names: at a typed place, and with the
/// `_d` the PBR folder's file loses.
#[test]
fn the_environment_m_follows_the_mesh_of_the_vanilla_file() {
    for (diffuse, match1, place) in [
        ("", r"armor\iron", "textures/armor/iron"),
        ("_d", "", "textures/raw/steel_d"),
    ] {
        const STEEL: &str = "textures/raw/steel";
        let d = tempfile::tempdir().unwrap();
        let mut m = cape_project(d.path(), &[(STEEL, &[diffuse, "_n", "_rmaos"], "")]);
        let file = format!("{STEEL}{diffuse}.png");
        m.decide(&file, Answer::Subtype(Subtype::PbrAlbedo));
        if !match1.is_empty() {
            m.set_json_value(STEEL, "match1", Some(json!(match1)));
        }
        m.set_also_tick(AlsoTarget::Vanilla, true);
        let scan = tempfile::tempdir().unwrap();
        let db = scan.path().join("scan.db");
        // One mesh with the Environment Map shader.
        let mesh = [(1, 0, 1, false, true)];
        crate::sets_model::scan_db(&db, &format!("{place}.dds"), &mesh);
        m.scan_db = Some(db);
        settle(&mut m);
        idle_long(&mut m);
        export(&mut m);
        let vanilla = dds_in(&m.also_folders()[1]);
        assert!(vanilla.contains(&format!("{place}.dds")), "{vanilla:?}");
        let env = format!("{}_m.dds", place.trim_end_matches("_d"));
        assert!(vanilla.contains(&env), "no {env}: {vanilla:?}");
    }
}

/// Every way to name a set reaches the Vanilla and CM folders as it reaches the PBR one: the output name, the set's own name
/// where that names the outputs, and the input name, which takes a diffuse.
#[test]
fn each_way_to_name_a_set_holds_in_the_also_folders() {
    type Name = fn(&mut AppModel) -> Result<(), String>;
    const DOOR: &str = "textures/arch/gate/Door";
    const WITH_DIFFUSE: &[&str] = &["", "_n", "_roughness", "_ao"];
    let ways: [(&str, &[&str], Name); 3] = [
        ("output name", PARTS, |m| {
            m.set_output_name(GATE, Some("Door"))
        }),
        ("set name", PARTS, |m| m.rename_set(GATE, DOOR)),
        ("input name", WITH_DIFFUSE, |m| m.set_input_name(GATE, DOOR)),
    ];
    for (way, parts, name) in ways {
        let d = tempfile::tempdir().unwrap();
        let mut m = cape_project(d.path(), &[(GATE, parts, "")]);
        m.set_also_tick(AlsoTarget::Cm, true);
        settle(&mut m);
        name(&mut m).unwrap();
        settle(&mut m);
        export(&mut m);
        let files = |dir: &str, tails: &[&str]| -> Vec<String> {
            let own = parts.contains(&"").then_some("");
            let tails = own.into_iter().chain(tails.iter().copied());
            tails.map(|t| format!("{dir}/door{t}.dds")).collect()
        };
        let low =
            |f: PathBuf| -> Vec<String> { dds_in(&f).iter().map(|p| p.to_lowercase()).collect() };
        let [pbr, vanilla, cm] = m.also_folders().map(low);
        let pbr_files = files("textures/pbr/arch/gate", &["_n", "_rmaos"]);
        assert_eq!(pbr, pbr_files, "premise: {way}");
        assert_eq!(vanilla, files("textures/arch/gate", &["_n"]), "{way}");
        assert_eq!(cm, ["textures/arch/gate/door_m.dds"], "{way}");
    }
}

fn borrow_normal(m: &mut AppModel, from: Option<&str>) {
    m.edit_docs("Borrow", None, true, |_, s| s.set_borrow(GATE, 2, from));
    settle(m);
    let normal = &view(m, GATE).slots[&SlotKind::Normal];
    assert_eq!(
        matches!(normal, SlotFill::Borrowed { .. }),
        from.is_some(),
        "premise"
    );
}

/// A normal two sets use goes to its own set's place in Vanilla and Complex Material, whichever of the two sets names it in
/// the PBR folder: its source's, or the one typed for that set.
#[test]
fn a_shared_normal_keeps_its_vanilla_and_cm_place() {
    const WALL: &str = "textures/b/wall";
    const LENDER: &str = "textures/a/gate";
    let lend = format!("[sets.borrow]\nslot2 = \"{LENDER}\"");
    let mut seen = vec![];
    let orders = [[LENDER, WALL], [WALL, LENDER]];
    let named = [("", "gate"), ("rename = \"door\"", "door")];
    for (order, (typed, name)) in orders.iter().flat_map(|o| named.map(|n| (*o, n))) {
        let d = tempfile::tempdir().unwrap();
        let mut m = cape_project(d.path(), &[(LENDER, PARTS, typed), (WALL, &[""], &lend)]);
        let order = order.map(String::from).to_vec();
        m.edit_docs("Order", None, true, move |_, s| s.set_order(&order));
        settle(&mut m);
        assert!(view(&m, WALL).pbr && !view(&m, LENDER).pbr, "premise");
        m.set_also_tick(AlsoTarget::Cm, true);
        idle_long(&mut m);
        export(&mut m);
        let [_, vanilla, cm] = m.also_folders();
        seen.push((name, dds_in(&vanilla), dds_in(&cm)));
    }
    for (name, got_vanilla, got_cm) in seen {
        let own = |tail: &str| format!("textures/a/{name}_{tail}.dds");
        assert_eq!(got_vanilla, [own("n"), "textures/b/wall.dds".into()]);
        assert_eq!(got_cm, [own("m"), "textures/b/wall_m.dds".into()]);
    }
}

/// The owner's rule: a stored output name (HJ2) changes a PBR set's file names, never takes them out of `textures\pbr\`.
/// The folder is the one the set has without a name.
#[test]
fn a_stored_output_name_stays_under_pbr() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"b/gray_x.png\"]\nhelper.role = \"roughness\"\n";
    let files = ["a/wall_ao.png", "b/gray.png", "b/gray_x.png"];
    let mut m = textures_fixture(d.path(), &files, toml);
    accept_drop(&mut m, "b/gray_x.png", "a/wall", DropChoice::Move).unwrap();
    idle(&mut m);
    m.set_shader("a/wall", Some(Shader::Pbr.into()));
    settle(&mut m);
    let want = |stem: &str| vec![format!("textures/pbr/{stem}_rmaos.dds")];
    assert_eq!(planned(&m, "a/wall"), want("a/wall"), "premise");
    seed_output_name(&mut m, "a/wall", "maple");
    assert_eq!(planned(&m, "a/wall"), want("a/maple"));
    export(&mut m);
    let at = want("a/maple").remove(0);
    assert!(m.export_root().join(&at).is_file(), "{at}");
    let doc = json_doc(&m);
    assert_eq!(slot(&doc["entries"][0], 6), at, "{doc}");
    assert_eq!(export(&mut m).converted, 0, "ours by its record");
}

/// Files exported at the old place stay when the stored output name moves the set under `textures\pbr\`, and the entry
/// names the new ones. Old names lists those a new file was copied from, as here (Note RF1).
#[test]
fn a_moved_stored_name_keeps_the_files_at_the_old_place() {
    let old = [
        "textures/arch/gate/rip_n.dds",
        "textures/arch/gate/rip_rmaos.dds",
    ];
    let new = [
        "textures/pbr/arch/gate/rip_n.dds",
        "textures/pbr/arch/gate/rip_rmaos.dds",
    ];
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    // A chosen format, as in `the_first_export_after_the_update_copies` (Note SG).
    m.set_field(&format!("{GATE}_n.png"), "format", json!("bc5"));
    m.set_output_name(GATE, Some(r"arch\gate\rip")).unwrap();
    settle(&mut m);
    export(&mut m);
    m.set_output_name(GATE, None).unwrap();
    settle(&mut m);
    seed_output_name(&mut m, GATE, "rip");
    export(&mut m);
    for p in old.iter().chain(&new) {
        assert!(m.export_root().join(p).is_file(), "{p}");
    }
    assert_eq!(m.old_names.rows.len(), 2, "both were copied");
    let e = entry(&json_doc(&m), GATE_MATCH);
    assert_eq!([slot(&e, 2), slot(&e, 6)], new);
}

/// Two stored names that now meet under `textures\pbr\`, or a name that meets a file with no path of its own, are a
/// block, whichever set comes first.
#[test]
fn a_stored_name_that_meets_another_output_blocks() {
    use sdc_gui::model::pbr_export::path_collisions;
    const GATE: &str = "textures/a/gate";
    const OAK: &str = "textures/pbr/a/oak";
    for oak_first in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = cape_project(
            d.path(),
            &[(GATE, &["_n", "_rmaos"], ""), (OAK, &["_n", "_rmaos"], "")],
        );
        seed_output_name(&mut m, GATE, "rip");
        seed_output_name(&mut m, OAK, "rip");
        if oak_first {
            assert!(m.reorder_set(OAK, 0));
            settle(&mut m);
        }
        let found = path_collisions(&m);
        assert!(
            !found.is_empty(),
            "named against named, Oak first: {oak_first}"
        );
    }
    let d = tempfile::tempdir().unwrap();
    paint(&d.path().join("textures/pbr/a/rip_n.png"), [128, 128, 255]);
    let mut m = cape_project(d.path(), &[(GATE, &["_n", "_rmaos"], "")]);
    m.decide("textures/pbr/a/rip_n.png", Answer::Subtype(Subtype::Normal));
    m.decide(
        "textures/pbr/a/rip_n.png",
        Answer::Green(GreenConvention::Directx),
    );
    m.set_shader("textures/pbr/a/rip", Some(Shader::Default.into()));
    settle(&mut m);
    seed_output_name(&mut m, GATE, "rip");
    let found = path_collisions(&m);
    assert!(
        !found.is_empty(),
        "named against a file with no path of its own"
    );
}

/// A project outside `textures`, its files in `pbr\`: the stored name's files and the entry are under `textures\pbr\`.
#[test]
fn a_stored_name_in_a_bare_pbr_folder_writes_under_textures_pbr() {
    const SET: &str = "pbr/a/gate";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(SET, &["_n", "_rmaos"], "")]);
    seed_output_name(&mut m, SET, "rip");
    let want = ["n", "rmaos"].map(|t| format!("textures/pbr/a/rip_{t}.dds"));
    assert_eq!(planned(&m, SET), want);
    export(&mut m);
    let doc = json_doc(&m);
    let e = &doc["entries"][0];
    assert_eq!([slot(e, 2), slot(e, 6)], want, "{doc}");
    assert!(want.iter().all(|p| m.export_root().join(p).is_file()));
}

/// A named lender names its own files, whichever side of its borrower it stands on.
#[test]
fn a_named_lender_keeps_its_name_beside_an_albedo_borrower() {
    const DOOR: &str = "textures/z/door";
    let lend = format!("[sets.borrow]\nslot2 = \"{GATE}\"\nslot6 = \"{GATE}\"");
    let want = ["n", "rmaos"].map(|t| format!("textures/pbr/arch/gate/rip_{t}.dds"));
    for door_first in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = cape_project(d.path(), &[(GATE, PARTS, ""), (DOOR, &[""], &lend)]);
        seed_output_name(&mut m, GATE, "rip");
        if door_first {
            assert!(m.reorder_set(DOOR, 0));
            settle(&mut m);
        }
        assert_eq!(planned(&m, GATE), want, "Door first: {door_first}");
        export(&mut m);
        let e = entry(&json_doc(&m), r"z\door.dds");
        assert_eq!([slot(&e, 2), slot(&e, 6)], want, "Door first: {door_first}");
    }
}

/// A folder below `Textures\\PBR`, as made by 3.6: a stored name keeps the spelling, so the next export knows its files.
#[test]
fn a_stored_name_below_textures_pbr_knows_its_files_again() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("src/Textures/PBR/arch");
    for (tail, rgb) in [("n", [128, 128, 255]), ("rmaos", [90, 0, 255])] {
        paint(&root.join(format!("gate_{tail}.png")), rgb);
    }
    let sets =
        "[[sets]]\nid = \"gate\"\nshader = \"pbr\"\nmatch1 = 'arch\\gate'\noutput_name = \"rip\"\n";
    std::fs::write(root.join("sdc-project.toml"), sets).unwrap();
    let mut m = opened_as_the_app(root.clone(), d.path().join("out"));
    m.decide("gate_n.png", Answer::Subtype(Subtype::PbrNormal));
    m.decide("gate_rmaos.png", Answer::Subtype(Subtype::Rmaos));
    m.decide("gate_n.png", Answer::Green(GreenConvention::Directx));
    settle(&mut m);
    // As 3.6 wrote and recorded it: another spelling misses the record, and the file is refused.
    let want = [
        "Textures/PBR/arch/rip_n.dds",
        "Textures/PBR/arch/rip_rmaos.dds",
    ];
    assert_eq!(planned(&m, "gate"), want);
    assert_eq!(export(&mut m).converted, 2);
    let files = dds_in(&m.export_root());
    paint(&root.join("gate_n.png"), [150, 128, 250]);
    m.replan();
    settle(&mut m);
    // The normal shapes the RMAOS mips too.
    assert_eq!(export(&mut m).converted, 2, "ours, so replaced");
    assert_eq!(dds_in(&m.export_root()), files);
    assert_eq!(export(&mut m).up_to_date, 2);
    let doc = json_doc(&m);
    assert!(
        slot(&doc["entries"][0], 2).ends_with("arch/rip_n.dds"),
        "{doc}"
    );
}

const STONE: &str = "textures/wall/stone";
const BRICK: &str = "textures/wall/brick";
const BRICK_N: &str = "textures/wall/brick_n.png";

fn conflicts(m: &AppModel) -> Vec<&engine::codes::Warning> {
    m.export
        .rows
        .iter()
        .flat_map(|r| &r.warnings)
        .filter(|w| w.code == Code::DerivePathConflict)
        .collect()
}

fn normal_clash(skip: bool, parts: &[&str]) {
    let d = tempfile::tempdir().unwrap();
    paint(&d.path().join(BRICK_N), [184, 103, 240]);
    let mut m = cape_project(d.path(), &[(STONE, parts, "")]);
    m.decide(BRICK_N, Answer::Subtype(Subtype::Normal));
    m.decide(BRICK_N, Answer::Green(GreenConvention::Directx));
    m.set_shader(BRICK, Some(Shader::Default.into()));
    m.set_field(BRICK_N, "format", json!("bc5"));
    m.set_field(&format!("{STONE}_n.png"), "format", json!("bc5"));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    seed_output_name(&mut m, STONE, "brick");
    m.set_skip_also(STONE, skip);
    settle(&mut m);
    export(&mut m);
    let [pbr, vanilla, _] = m.also_folders();
    let name = "textures/wall/brick_n.dds";
    let plain = std::fs::read(pbr.join(name)).unwrap();
    let pbr_normal = std::fs::read(pbr.join("textures/pbr/wall/brick_n.dds")).unwrap();
    assert!(plain != pbr_normal);
    let actual = std::fs::read(vanilla.join(name)).unwrap();
    assert!(
        actual == plain,
        "Vanilla lost brick_n.png, conflicts {:?}",
        conflicts(&m)
    );
    let found = conflicts(&m);
    assert_eq!(found.len(), usize::from(!skip), "{found:?}");
    for w in found {
        assert!(w.data["output"].as_str().unwrap().ends_with(name));
        assert!(w.data["other"].as_str().unwrap().ends_with(BRICK_N));
    }
    assert!(!m.export.to_jsonl().contains("IN-DUPLICATE"));
}

#[test]
fn also_clash_keeps_the_plain_normal() {
    normal_clash(false, &["_n", "_rmaos"]);
}

#[test]
fn also_clash_skipping_the_pbr_set_spares_the_plain_normal() {
    normal_clash(true, &["_n", "_rmaos"]);
}

#[test]
fn also_clash_with_a_packed_set_keeps_the_plain_normal() {
    normal_clash(false, PARTS);
}

/// A fresh destination distinguishes a winning file from an old one left on disk.
fn clash_against_reference(m: &mut AppModel, name: &str, out: &Path) {
    settle(m);
    export(m);
    let reference = std::fs::read(m.also_folders()[1].join(name)).unwrap();
    assert!(conflicts(m).is_empty());
    m.set_also_location(out);
    seed_output_name(m, STONE, "brick");
    export(m);
    let actual = std::fs::read(m.also_folders()[1].join(name)).unwrap();
    assert!(actual == reference, "the winner changed at {name}");
    let found = conflicts(m);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].data["output"].as_str().unwrap().ends_with(name));
    assert!(!m.export.to_jsonl().contains("IN-DUPLICATE"));
}

/// CM writes only derived jobs. Both an existing material and a pack from a raw
/// height must reserve the Vanilla path when the CM overlay is planned.
#[test]
fn also_clash_cm_respects_plain_and_packed_materials() {
    for packed in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let tail = if packed { "height" } else { "m" };
        let file = format!("{BRICK}_{tail}.png");
        paint(&d.path().join(&file), [71, 86, 152]);
        let mut m = cape_project(d.path(), &[(STONE, PARTS, "")]);
        if !packed {
            m.decide(&file, Answer::Subtype(Subtype::ComplexMaterial));
        }
        m.set_shader(BRICK, Some(Shader::ComplexMaterial.into()));
        m.set_also_tick(AlsoTarget::Cm, true);
        let name = "textures/wall/brick_m.dds";
        let out = tempfile::tempdir().unwrap();
        clash_against_reference(&mut m, name, out.path());
        let [pbr, _, cm] = m.also_folders();
        assert!(pbr.join("textures/pbr/wall/brick_rmaos.dds").is_file());
        assert!(!cm.join(name).exists());
    }
}

#[test]
fn also_clash_between_two_derived_normals_keeps_the_first() {
    let d = tempfile::tempdir().unwrap();
    paint(&d.path().join(BRICK_N), [178, 83, 239]);
    let mut m = cape_project(d.path(), &[(STONE, PARTS, ""), (BRICK, &["_rmaos"], "")]);
    m.decide(BRICK_N, Answer::Subtype(Subtype::PbrNormal));
    m.decide(BRICK_N, Answer::Green(GreenConvention::Directx));
    m.set_json_value(BRICK, "rename", Some(json!(r"wall\brick")));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    let name = "textures/wall/brick_n.dds";
    let out = tempfile::tempdir().unwrap();
    clash_against_reference(&mut m, name, out.path());
    assert_eq!(dds_in(&m.also_folders()[1]), [name]);
    assert!(conflicts(&m)[0].data["other"]
        .as_str()
        .unwrap()
        .ends_with(BRICK_N));
}

#[test]
fn also_stored_name_keeps_the_source_folder_unless_typed() {
    const ID: &str = "mod_a/textures/wall/stone";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(ID, PARTS, "")]);
    m.set_also_tick(AlsoTarget::Cm, true);
    m.set_field(&format!("{ID}_n.png"), "format", json!("bc5"));
    seed_output_name(&mut m, ID, "brick");
    // A typed match equal to the automatic one puts the copies at the old locations.
    m.set_json_value(ID, "match1", Some(json!(r"mod_a\textures\wall\stone.dds")));
    settle(&mut m);
    export(&mut m);
    let [pbr, vanilla, cm] = m.also_folders();
    let old = [
        vanilla.join("textures/mod_a/textures/wall/brick_n.dds"),
        cm.join("textures/mod_a/textures/wall/brick_m.dds"),
    ];
    assert!(
        old.iter().all(|p| p.is_file()),
        "{old:?} {:?} {:?}",
        dds_in(&vanilla),
        dds_in(&cm)
    );
    m.set_json_value(ID, "match1", None);
    settle(&mut m);
    export(&mut m);
    assert_eq!(
        dds_in(&pbr),
        [
            "textures/pbr/mod_a/textures/wall/brick_n.dds",
            "textures/pbr/mod_a/textures/wall/brick_rmaos.dds"
        ]
    );
    for (dir, tail) in [(&vanilla, "n"), (&cm, "m")] {
        let new = dir.join(format!("mod_a/textures/wall/brick_{tail}.dds"));
        assert!(new.is_file(), "{new:?} {:?}", dds_in(dir));
    }
    for path in old {
        assert!(path.is_file());
        assert!(
            m.export
                .notes
                .iter()
                .any(|n| n.contains("not written by this export")
                    && n.contains(path.file_name().unwrap().to_str().unwrap())),
            "{:?}",
            m.export.notes
        );
        assert!(m.old_names.rows.iter().any(|r| r.path == path), "{path:?}");
    }
}

/// SA2: with a stored name a set's files lie where they lie without one, whatever folders the sources are in.
#[test]
fn a_stored_name_changes_the_name_alone() {
    for dir in [
        "mod_a/textures/arch",
        "mod_a/textures/pbr/arch",
        "mod_a/Textures/PBR/arch",
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("src");
        let [rmaos, fuzz] = ["rmaos", "f"].map(|tail| format!("{dir}/lacq_{tail}.png"));
        paint(&root.join(&rmaos), [90, 0, 255]);
        paint(&root.join(&fuzz), [90, 90, 90]);
        let mut m = opened_as_the_app(root, d.path().join("out"));
        m.decide(&rmaos, Answer::Subtype(Subtype::Rmaos));
        m.decide(&fuzz, Answer::Subtype(Subtype::PbrFuzz));
        settle(&mut m);
        let id = format!("{}/lacq", dir.to_lowercase());
        m.set_shader(&id, Some(Shader::Pbr.into()));
        settle(&mut m);
        let renamed = |s: String| s.replace("lacq_", "maple_");
        let plain: Vec<String> = planned(&m, &id).into_iter().map(renamed).collect();
        export(&mut m);
        let entry_of_plain = renamed(json_doc(&m)["entries"][0].to_string());
        seed_output_name(&mut m, &id, "maple");
        assert_eq!(planned(&m, &id), plain, "{dir}");
        export(&mut m);
        assert_eq!(
            json_doc(&m)["entries"][0].to_string(),
            entry_of_plain,
            "{dir}"
        );
    }
}

/// The names that read GATE's `tails` as `name`.
fn read_gate_as(m: &mut AppModel, name: &str, tails: &[&str]) -> Vec<String> {
    let names: Vec<_> = tails
        .iter()
        .map(|t| (format!("{GATE}{t}.png"), format!("{name}{t}.png")))
        .collect();
    let pairs: Vec<_> = names.iter().map(|(a, b)| (&**a, &**b)).collect();
    assert!(
        crate::support::rename_inputs(m, &pairs),
        "{}",
        m.status_line
    );
    settle(m);
    names.into_iter().map(|(key, _)| key).collect()
}

#[test]
fn a_set_without_a_diffuse_takes_its_settings_along_under_a_new_input_name() {
    const PORTAL: &str = "textures/arch/gate/portal";
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "slot1 = \"black.dds\"");
    m.set_skip_also(GATE, true);
    settle(&mut m);
    let at = |m: &AppModel, id: &str, when: &str| {
        let doc = m.sets_doc.as_ref().unwrap();
        let e = doc.entries();
        assert_eq!(e.len(), 1, "{when}");
        assert!(e[0].id.eq_ignore_ascii_case(id), "{when}: {}", e[0].id);
        assert_eq!(e[0].shader, Some(Shader::Pbr.into()), "{when}");
        assert!(doc.text().contains("slot1 = \"black.dds\""), "{when}");
        assert!(!view(m, id).members.is_empty(), "{when}");
        assert_eq!(views(m).len(), 1, "{when}: no empty card stays");
        assert!(m.also_skipped(id), "{when}");
    };
    at(&m, GATE, "premise");
    let steps = m.history.undo.len();
    let keys = read_gate_as(&mut m, PORTAL, PARTS);
    assert_eq!(m.history.undo.len(), steps + 1);
    at(&m, PORTAL, "renamed");
    m.undo();
    settle(&mut m);
    at(&m, GATE, "undone");
    m.redo();
    settle(&mut m);
    at(&m, PORTAL, "redone");
    assert!(m.clear_input_alias(&keys), "{}", m.status_line);
    settle(&mut m);
    at(&m, GATE, "cleared");
}

#[test]
fn a_set_that_borrows_its_diffuse_takes_the_borrow_along() {
    const LENDER: &str = "textures/arch/wall";
    const PORTAL: &str = "textures/arch/gate/portal";
    let d = tempfile::tempdir().unwrap();
    let borrow = format!("[sets.borrow]\nslot1 = \"{LENDER}\"");
    let mut m = cape_project(
        d.path(),
        &[(LENDER, &["", "_n"], ""), (GATE, PARTS, &borrow)],
    );
    let lent = |m: &AppModel, id: &str| {
        matches!(
            view(m, id).slots[&SlotKind::Diffuse],
            SlotFill::Borrowed { .. }
        )
    };
    assert!(lent(&m, GATE), "premise");
    read_gate_as(&mut m, PORTAL, PARTS);
    assert!(lent(&m, PORTAL));
}

/// A lone map read into a set that keeps its files leaves its own settings behind.
#[test]
fn a_lone_map_read_into_another_set_leaves_its_settings_behind() {
    const WALL: &str = "textures/arch/gate/wall";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(GATE, &["_n"], "slot1 = \"black.dds\"")]);
    paint(&d.path().join(format!("{WALL}.png")), [90, 90, 90]);
    m.replan();
    settle(&mut m);
    read_gate_as(&mut m, WALL, &["_n"]);
    let e = m.sets_doc.as_ref().unwrap().entries();
    assert_eq!(e.len(), 1);
    assert!(e[0].id.eq_ignore_ascii_case(GATE), "{}", e[0].id);
    let wall = view(&m, WALL);
    assert!(
        wall.members.iter().any(|k| k.contains("Gate_n")),
        "{wall:?}"
    );
}

#[test]
fn the_set_with_the_diffuse_wins_a_shared_new_name() {
    const WALL: &str = "textures/arch/gate/wall";
    const PORTAL: &str = "textures/arch/gate/portal";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (GATE, &["_n"], "slot1 = \"black.dds\""),
            (WALL, &["", "_roughness"], "slot1 = \"white.dds\""),
        ],
    );
    let names: Vec<(String, String)> = [(GATE, "_n"), (WALL, ""), (WALL, "_roughness")]
        .iter()
        .map(|(id, t)| (format!("{id}{t}.png"), format!("{PORTAL}{t}.png")))
        .collect();
    let pairs: Vec<_> = names.iter().map(|(a, b)| (&**a, &**b)).collect();
    assert!(
        crate::support::rename_inputs(&mut m, &pairs),
        "{}",
        m.status_line
    );
    settle(&mut m);
    let text = m.sets_doc.as_ref().unwrap().text();
    let e = m.sets_doc.as_ref().unwrap().entries();
    let ids: Vec<&str> = e.iter().map(|e| e.id.as_str()).collect();
    assert!(ids.iter().any(|i| i.eq_ignore_ascii_case(GATE)), "{text}");
    assert!(ids.iter().any(|i| i.eq_ignore_ascii_case(PORTAL)), "{text}");
    let portal = view(&m, PORTAL);
    assert_eq!(
        portal.settings.get("slot1"),
        Some(&json!("white.dds")),
        "{text}"
    );
}

const WALL: &str = "textures/arch/gate/wall";

fn sets_text(m: &AppModel) -> String {
    m.sets_doc.as_ref().unwrap().text()
}

/// No two entries share an id or a `renamed_from`.
#[track_caller]
fn one_entry_per_id(m: &AppModel, what: &str) {
    let entries = m.sets_doc.as_ref().unwrap().entries();
    let mut ids = std::collections::HashSet::new();
    let mut from = std::collections::HashSet::new();
    for e in entries.iter() {
        let claimed = e.renamed_from.as_ref().is_some_and(|r| {
            entries
                .iter()
                .any(|x| fold_id(&x.id) == fold_id(r) && fold_id(&x.id) != fold_id(&e.id))
        });
        assert!(!claimed, "{what}: {}", sets_text(m));
        assert!(ids.insert(fold_id(&e.id)), "{what}: {}", sets_text(m));
        let new = e.renamed_from.as_ref();
        assert!(
            new.is_none_or(|r| from.insert(fold_id(r))),
            "{what}: {}",
            sets_text(m)
        );
    }
}

/// Saves, rewrites `sdc-project.toml` through `edit` and reads it again.
fn by_hand_sets(m: &mut AppModel, edit: impl Fn(&str) -> String) {
    m.save().unwrap();
    let file = m.root.clone().unwrap().join("sdc-project.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, edit(&text)).unwrap();
    m.reload_documents();
    settle(m);
}

/// A comment beside every `id` and `renamed_from`, naming its value.
fn commented(text: &str) -> String {
    let line = |l: &str| {
        let key = l.split(' ').next().unwrap_or_default();
        match key {
            "id" | "renamed_from" => format!("{l} # keep {key} {}\n", l.len()),
            _ => format!("{l}\n"),
        }
    };
    text.lines().map(line).collect()
}

fn comments(text: &str) -> Vec<String> {
    let found = text
        .split('\n')
        .filter_map(|l| l.find("# keep").map(|i| l[i..].trim().into()));
    let mut out: Vec<String> = found.collect();
    out.sort();
    out
}

fn read_as(m: &mut AppModel, files: &[(String, String)]) -> bool {
    let pairs: Vec<_> = files.iter().map(|(a, b)| (&**a, &**b)).collect();
    let done = crate::support::rename_inputs(m, &pairs);
    settle(m);
    done
}

fn pairs_of(sets: &[(&str, &str, &str)]) -> Vec<(String, String)> {
    let pair = |(old, tail, new): &(&str, &str, &str)| {
        (format!("{old}{tail}.png"), format!("{new}{tail}.png"))
    };
    sets.iter().map(pair).collect()
}

#[test]
fn a_retarget_keeps_the_comments_on_the_id_and_the_old_name() {
    const TRIM: &str = "textures/arch/gate/trim";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(GATE, &["_n"], "slot1 = \"black.dds\"")]);
    m.rename_set(GATE, TRIM).unwrap();
    settle(&mut m);
    by_hand_sets(&mut m, commented);
    let first = comments(&sets_text(&m));
    assert_eq!(first.len(), 2, "premise: {}", sets_text(&m));
    // The set's files take the name the user gave it: `renamed_from` goes.
    let files = pairs_of(&[(GATE, "_n", TRIM)]);
    assert!(read_as(&mut m, &files), "{}", m.status_line);
    assert!(
        !sets_text(&m).contains("renamed_from ="),
        "{}",
        sets_text(&m)
    );
    assert_eq!(
        comments(&sets_text(&m)),
        first,
        "renamed: {}",
        sets_text(&m)
    );
    let keys: Vec<String> = files.iter().map(|(k, _)| k.clone()).collect();
    assert!(m.clear_input_alias(&keys), "{}", m.status_line);
    settle(&mut m);
    assert_eq!(
        comments(&sets_text(&m)),
        first,
        "cleared: {}",
        sets_text(&m)
    );
    m.undo();
    settle(&mut m);
    assert_eq!(comments(&sets_text(&m)), first, "undone: {}", sets_text(&m));
    m.redo();
    settle(&mut m);
    m.save().unwrap();
    m.reload_documents();
    assert_eq!(
        comments(&sets_text(&m)),
        first,
        "reopened: {}",
        sets_text(&m)
    );
}

/// A named set is a claimant like any other: the set with its own diffuse wins the new name.
#[test]
fn a_named_set_without_a_diffuse_leaves_a_contested_name_alone() {
    const TRIM: &str = "textures/arch/gate/trim";
    const PORTAL: &str = "textures/arch/gate/portal";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (WALL, &["", "_roughness"], "slot1 = \"white.dds\""),
            (GATE, &["_n"], "slot1 = \"black.dds\""),
        ],
    );
    m.rename_set(GATE, TRIM).unwrap();
    settle(&mut m);
    let first = sets_text(&m);
    let files = pairs_of(&[
        (WALL, "", PORTAL),
        (WALL, "_roughness", PORTAL),
        (GATE, "_n", PORTAL),
    ]);
    assert!(read_as(&mut m, &files), "{}", m.status_line);
    one_entry_per_id(&m, "renamed");
    assert_eq!(
        view(&m, PORTAL).settings.get("slot1"),
        Some(&json!("white.dds"))
    );
    let keys: Vec<String> = files.iter().map(|(k, _)| k.clone()).collect();
    assert!(m.clear_input_alias(&keys), "{}", m.status_line);
    settle(&mut m);
    assert_eq!(sets_text(&m), first);
}

/// Two sets without a diffuse read into one name both keep their entries, so Clear finds them where they were.
#[test]
fn two_sets_without_a_diffuse_keep_their_entries_when_they_merge() {
    const A: &str = "textures/arch/gate/aaa";
    const B: &str = "textures/arch/gate/bbb";
    const X: &str = "textures/arch/gate/x";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (B, &["_p"], "slot1 = \"b.dds\""),
            (A, &["_n"], "slot1 = \"a.dds\""),
        ],
    );
    m.set_skip_also(B, true);
    settle(&mut m);
    let first = sets_text(&m);
    let files = pairs_of(&[(A, "_n", X), (B, "_p", X)]);
    assert!(read_as(&mut m, &files), "{}", m.status_line);
    assert_eq!(sets_text(&m), first, "both entries stay");
    assert!(!m.also_skipped(X));
    let keys: Vec<String> = files.iter().map(|(k, _)| k.clone()).collect();
    assert!(m.clear_input_alias(&keys), "{}", m.status_line);
    settle(&mut m);
    assert_eq!(sets_text(&m), first);
    assert!(m.also_skipped(B) && !m.also_skipped(A));
}

/// The step keeps the one pair that moved: the selection stays with the set that has the diffuse, both ways.
#[test]
fn undo_and_redo_of_a_merge_follow_the_set_that_moved() {
    const PORTAL: &str = "textures/arch/gate/portal";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[(GATE, &["_n"], ""), (WALL, &["", "_roughness"], "")],
    );
    let files = pairs_of(&[
        (GATE, "_n", PORTAL),
        (WALL, "", PORTAL),
        (WALL, "_roughness", PORTAL),
    ]);
    assert!(read_as(&mut m, &files), "{}", m.status_line);
    m.select_target(SetTarget::view(&view(&m, PORTAL)));
    let selected = |m: &AppModel| match &m.selection {
        Selection::Set(k) => views(m)
            .iter()
            .find(|v| v.key == *k)
            .map(|v| fold_id(&v.id)),
        Selection::SetId(id) => Some(fold_id(id)),
        _ => None,
    };
    assert_eq!(selected(&m), Some(fold_id(PORTAL)), "premise");
    m.undo();
    settle(&mut m);
    assert_eq!(selected(&m), Some(fold_id(WALL)), "undone");
    m.redo();
    settle(&mut m);
    assert_eq!(selected(&m), Some(fold_id(PORTAL)), "redone");
}

/// Another window gives a set of an unsaved merge settings under its old id: the save asks, for the winner and for the
/// loser.
#[test]
fn a_merge_asks_when_another_window_saved_settings_under_an_old_id() {
    const PORTAL: &str = "textures/arch/gate/portal";
    // Taken back, the saved file knows the winner by the new id.
    for (theirs, taken_back) in [(WALL, false), (GATE, false), (PORTAL, true), (GATE, true)] {
        let d = tempfile::tempdir().unwrap();
        for (file, c) in [(WALL, ""), (WALL, "_roughness"), (GATE, "_n")] {
            paint(&d.path().join(format!("{file}{c}.png")), [128, 128, 255]);
        }
        let mut m = cape_project(d.path(), &[]);
        m.decide(&format!("{WALL}.png"), Answer::Subtype(Subtype::PbrAlbedo));
        settle(&mut m);
        m.save().unwrap();
        let files = pairs_of(&[
            (WALL, "", PORTAL),
            (WALL, "_roughness", PORTAL),
            (GATE, "_n", PORTAL),
        ]);
        assert!(read_as(&mut m, &files), "{}", m.status_line);
        if taken_back {
            m.save().unwrap();
            // A follow-up step can lie above the rename.
            while !m.project.as_ref().unwrap().read_as_all().is_empty() {
                m.undo();
                settle(&mut m);
            }
        }
        let mut other = sdc_gui::sets_doc::SetsDoc::open(&m.root.clone().unwrap());
        other.set_value(theirs, "specular_level", Some(json!(0.5)));
        other.save(false).unwrap();
        assert!(m.save().is_err(), "{theirs} {taken_back}");
        assert_eq!(
            m.dialog,
            Some(Dialog::RenameConflict),
            "{theirs} {taken_back}"
        );
    }
}

/// An alias the engine refuses names no output, also when it would end like the game path.
#[test]
fn a_refused_alias_of_another_mod_reaches_neither_the_json_nor_a_path() {
    const CAPE: &str = "mod_a/textures/x/cape";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(CAPE, &["", "_n"], "")]);
    m.edit_docs("t", None, true, |p, _| {
        p.set_read_as(&format!("{CAPE}.png"), Some("mod_b/textures/x/cape.tga"));
    });
    settle(&mut m);
    assert_eq!(
        view(&m, CAPE).derived_match.as_deref(),
        Some(r"mod_a\textures\x\cape")
    );
    export(&mut m);
    let json = json_doc(&m).to_string();
    assert!(!json.contains("mod_b"), "{json}");
    let written = dds_in(&m.output_root());
    assert!(written.iter().all(|f| !f.contains("mod_b")), "{written:?}");
}

#[test]
fn clearing_input_aliases_respects_the_old_sets_lock() {
    const BASE: &str = "textures/a/loose.png";
    const KEY: &str = "textures/a/loose_n.png";
    let d = tempfile::tempdir().unwrap();
    paint(&d.path().join(BASE), [22, 64, 90]);
    paint(&d.path().join(KEY), [128, 128, 255]);
    paint(&d.path().join("textures/a/coat_rmaos.png"), [123, 0, 255]);
    let mut m = opened_as_the_app(d.path().to_owned(), d.path().join("export"));
    settle(&mut m);
    assert!(rename_inputs(
        &mut m,
        &[
            (BASE, "textures/a/coat.png"),
            (KEY, "textures/a/coat_n.png")
        ]
    ));
    settle(&mut m);
    assert_eq!(m.untouched_normal(KEY), Some(Subtype::PbrNormal));
    m.set_slot_lock("textures/a/coat", 2, true).unwrap();
    settle(&mut m);
    assert!(!rename_inputs(&mut m, &[(KEY, "textures/a/new_n.png")]));
    assert!(m.clear_input_alias(&[BASE.into(), KEY.into()]));
    settle(&mut m);
    assert_eq!(
        m.project.as_ref().unwrap().file_value(KEY, "subtype"),
        Some(json!("pbr_normal"))
    );
}

#[test]
fn undoing_an_input_rename_restores_the_automatic_follow() {
    const KEY: &str = "textures/a/loose_n.png";
    let d = tempfile::tempdir().unwrap();
    paint(&d.path().join(KEY), [128, 128, 255]);
    let mut m = cape_project(d.path(), &[("textures/a/coat", &[""], "")]);
    assert!(read_as(
        &mut m,
        &[(KEY.into(), "textures/a/coat_n.png".into())]
    ));
    assert_eq!(m.untouched_normal(KEY), Some(Subtype::PbrNormal));
    assert!(read_as(
        &mut m,
        &[(KEY.into(), "textures/a/new_n.png".into())]
    ));
    m.undo();
    settle(&mut m);
    assert_eq!(m.untouched_normal(KEY), Some(Subtype::PbrNormal));
    m.undo();
    settle(&mut m);
    assert_eq!(m.untouched_normal(KEY), Some(Subtype::Normal));
    assert!(m.can_redo());
    m.redo();
    settle(&mut m);
    m.redo();
    settle(&mut m);
    assert_eq!(m.untouched_normal(KEY), Some(Subtype::Normal));
    assert!(read_as(
        &mut m,
        &[(KEY.into(), "textures/a/coat_n.png".into())]
    ));
    assert_eq!(m.untouched_normal(KEY), Some(Subtype::PbrNormal));
}

#[test]
fn clearing_an_alias_unlists_a_normal_that_waits_for_a_type() {
    const KEY: &str = "textures/a/loose_alt.png";
    let d = tempfile::tempdir().unwrap();
    paint(&d.path().join(KEY), [128, 128, 255]);
    let mut m = cape_project(d.path(), &[("textures/a/coat", &[""], "")]);
    assert!(read_as(
        &mut m,
        &[(KEY.into(), "textures/a/coat_n.png".into())]
    ));
    assert_eq!(m.untouched_normal(KEY), Some(Subtype::PbrNormal));
    let before = sets_text(&m);
    assert!(m.clear_input_alias(&[KEY.into()]));
    settle(&mut m);
    assert_eq!(m.project.as_ref().unwrap().file_value(KEY, "subtype"), None);
    m.save().unwrap();
    assert!(!sdc_gui::sets_doc::SetsDoc::open(d.path())
        .auto_normal()
        .contains_key(KEY));
    m.undo();
    settle(&mut m);
    assert_eq!(sets_text(&m), before);
    assert_eq!(m.untouched_normal(KEY), Some(Subtype::PbrNormal));
}

#[test]
fn clearing_an_alias_takes_back_only_the_recorded_pbr_normal() {
    const KEY: &str = "textures/a/loose_n.png";
    const ALIAS: &str = "textures/a/coat_n.png";
    for manual in [true, false] {
        let d = tempfile::tempdir().unwrap();
        paint(&d.path().join(KEY), [128, 128, 255]);
        let mut m = cape_project(d.path(), &[("textures/a/coat", &[""], "")]);
        assert_eq!(m.untouched_normal(KEY), Some(Subtype::Normal));
        assert!(read_as(&mut m, &[(KEY.into(), ALIAS.into())]));
        assert_eq!(m.untouched_normal(KEY), Some(Subtype::PbrNormal));
        if manual {
            m.decide(KEY, Answer::Subtype(Subtype::PbrNormal));
            settle(&mut m);
            assert_eq!(m.untouched_normal(KEY), None);
        }
        let check = |m: &AppModel, expected: Subtype| {
            assert_eq!(
                m.item(KEY).unwrap().job.as_ref().unwrap().profile.subtype,
                expected
            );
            let listed = m.sets_doc.as_ref().unwrap().auto_normal();
            assert_eq!(
                listed.get(KEY).map(String::as_str),
                (!manual).then_some(expected.id())
            );
        };
        assert!(m.clear_input_alias(&[KEY.into()]));
        settle(&mut m);
        let cleared = if manual {
            Subtype::PbrNormal
        } else {
            Subtype::Normal
        };
        check(&m, cleared);
        m.undo();
        settle(&mut m);
        assert_eq!(m.read_as_of(KEY).as_deref(), Some(ALIAS));
        check(&m, Subtype::PbrNormal);
        m.redo();
        settle(&mut m);
        assert_eq!(m.read_as_of(KEY), None);
        check(&m, cleared);
        assert!(read_as(&mut m, &[(KEY.into(), ALIAS.into())]));
        check(&m, Subtype::PbrNormal);
    }
}

/// Random sets, a random batch, then Clear, Undo and Redo: no entry or comment is lost, no two entries share a name,
/// and Clear gives the first text again.
#[test]
fn a_random_batch_and_its_clear_lose_no_entry_and_no_comment() {
    let (mut applied, mut kept) = (0, 0);
    for seed in 1u64..=200 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut roll = move |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        let ids: Vec<String> = (0..4).map(|i| format!("textures/a/s{i}")).collect();
        let diffuse: Vec<bool> = (0..4).map(|_| roll(2) == 0).collect();
        let maps: Vec<usize> = (0..4).map(|_| roll(3) as usize).collect();
        let tails = |i: usize| -> &'static [&'static str] {
            if diffuse[i] {
                return &["", "_n"];
            }
            match maps[i] {
                0 => &["_n"],
                1 => &["_p"],
                _ => &["_n", "_p"],
            }
        };
        let entries: Vec<bool> = (0..4).map(|_| roll(4) != 0).collect();
        let settings: Vec<String> = (0..4)
            .map(|i| {
                let lender = (0..4).find(|&j| j != i && diffuse[j] && entries[j]);
                match lender.filter(|_| !diffuse[i] && roll(3) == 0) {
                    Some(j) => {
                        format!("slot2 = \"{i}.dds\"\n[sets.borrow]\nslot1 = \"{}\"", ids[j])
                    }
                    None => format!("slot2 = \"{i}.dds\""),
                }
            })
            .collect();
        let sets: Vec<(&str, &[&str], &str)> = (0..4)
            .filter(|&i| entries[i])
            .map(|i| (ids[i].as_str(), tails(i), settings[i].as_str()))
            .collect();
        let d = tempfile::tempdir().unwrap();
        for i in (0..4).filter(|&i| !entries[i]) {
            for t in tails(i) {
                paint(
                    &d.path().join(format!("{}{t}.png", ids[i])),
                    [128, 128, 255],
                );
            }
        }
        let mut m = cape_project(d.path(), &sets);
        for i in (0..4).filter(|&i| entries[i]) {
            if roll(4) == 0 {
                m.rename_set(&ids[i], &format!("textures/a/n{i}")).unwrap();
                settle(&mut m);
            }
        }
        // A saved order, opt-outs and a group, by the ids the sets show.
        let shown: Vec<String> = views(&m).iter().map(|v| v.id.clone()).collect();
        for id in &shown {
            if roll(3) == 0 {
                m.reorder_set(id, roll(shown.len() as u64) as usize);
                settle(&mut m);
            }
            if roll(3) == 0 {
                m.set_skip_also(id, true);
                settle(&mut m);
            }
            if roll(4) == 0 {
                let group = GroupTarget::New("g".into());
                let _ = m.move_to_group(std::slice::from_ref(id), group);
                settle(&mut m);
            }
        }
        by_hand_sets(&mut m, commented);
        let first = sets_text(&m);
        let first_skips = skipped(&m);
        let bases = [
            "textures/a/x0",
            "textures/a/x1",
            "textures/a/s0",
            "textures/a/s1",
            "textures/a/n2",
        ];
        let mut files = vec![];
        for (i, id) in ids.iter().enumerate() {
            if roll(4) == 0 {
                continue;
            }
            let base = bases[roll(bases.len() as u64) as usize];
            let one = roll(4) == 0;
            for t in tails(i).iter().skip(usize::from(one)) {
                files.push((format!("{id}{t}.png"), format!("{base}{t}.png")));
            }
        }
        files.retain(|(a, b)| a != b);
        if files.is_empty() || !read_as(&mut m, &files) {
            continue;
        }
        applied += 1;
        let what = format!("seed {seed}, {files:?}, first:\n{first}");
        let renamed = sets_text(&m);
        let count = |t: &str| t.matches("[[sets]]").count();
        assert_eq!(count(&renamed), count(&first), "{what}");
        // A set that stayed: an entry still under an id whose files were renamed.
        kept += usize::from((0..4).any(|i| {
            let line = format!("id = \"textures/a/s{i}\"");
            let moved = files
                .iter()
                .any(|(a, _)| a.starts_with(&format!("{}_", ids[i])));
            moved && renamed.contains(&line)
        }));
        assert_eq!(comments(&renamed), comments(&first), "{what}");
        one_entry_per_id(&m, &what);
        once_each(&saved_order(&m), &what);
        once_each(&skipped(&m), &what);
        assert_eq!(skipped(&m).len(), first_skips.len(), "{what}");
        // NW2: where a diffuse joins a set whose other files stay, Clear takes that set's entry with the diffuse.
        let joined = (0..4).any(|j| {
            let to = format!("{}.png", ids[j]);
            let stays = tails(j).iter().any(|t| {
                !files
                    .iter()
                    .any(|(a, _)| *a == format!("{}{t}.png", ids[j]))
            });
            stays && files.iter().any(|(_, b)| *b == to)
        });
        if joined {
            continue;
        }
        let keys: Vec<String> = files.iter().map(|(k, _)| k.clone()).collect();
        assert!(m.clear_input_alias(&keys), "{what}: {}", m.status_line);
        settle(&mut m);
        let cleared = sets_text(&m);
        // A named set whose files took its name has no `renamed_from` any more, so Clear can't know the name was the
        // user's: the entry goes to the automatic id, and the comment of the old line stays above `id`.
        let mut expected = first.clone();
        let mut dropped = false;
        for k in 0..4 {
            let line = format!("renamed_from = \"textures/a/s{k}\"");
            let id = format!("id = \"textures/a/n{k}\"");
            let bare = renamed.split("[[sets]]").any(|block| {
                block.lines().any(|l| l.starts_with(&id)) && !block.contains("renamed_from =")
            });
            if first.contains(&line) && bare {
                dropped = true;
                let lines = expected.split_inclusive('\n');
                expected = lines.filter(|l| !l.starts_with(&line)).collect();
                let (own, auto) = (format!("textures/a/n{k}\""), format!("textures/a/s{k}\""));
                expected = expected.replace(&own, &auto);
            }
        }
        // Comments move then, so they are compared apart, all of them.
        let compared = |t: &str| {
            if !dropped {
                return t.to_owned();
            }
            let lines = t.lines().filter(|l| !l.starts_with('#'));
            let bare: Vec<&str> = lines.map(|l| l.split(" # keep").next().unwrap()).collect();
            bare.join("\n")
        };
        assert_eq!(
            compared(&cleared),
            compared(&expected),
            "{what}\nrenamed:\n{renamed}"
        );
        assert_eq!(comments(&cleared), comments(&first), "{what}");
        let mut skips = first_skips.clone();
        for k in 0..4 {
            let (own, auto) = (format!("textures/a/n{k}"), format!("textures/a/s{k}"));
            if expected.contains(&format!("\"{auto}\""))
                && !expected.contains(&format!("\"{own}\""))
            {
                skips
                    .iter_mut()
                    .filter(|s| **s == own)
                    .for_each(|s| s.clone_from(&auto));
            }
        }
        skips.sort();
        assert_eq!(skipped(&m), skips, "{what}\nrenamed:\n{renamed}");
        m.undo();
        settle(&mut m);
        assert_eq!(sets_text(&m), renamed, "{what}: undone");
        m.redo();
        settle(&mut m);
        assert_eq!(sets_text(&m), cleared, "{what}: redone");
    }
    assert!(applied >= 30 && kept >= 3, "{applied} {kept}");
}

fn skipped(m: &AppModel) -> Vec<String> {
    let skip = m.project.as_ref().unwrap().export_config().skip;
    let mut out: Vec<String> = skip.iter().map(|id| fold_id(id)).collect();
    out.sort();
    out
}

fn saved_order(m: &AppModel) -> Vec<String> {
    let order = m.sets_doc.as_ref().unwrap().order();
    order.iter().map(|id| fold_id(id)).collect()
}

/// No set is listed twice in the order.
#[track_caller]
fn once_each(ids: &[String], what: &str) {
    let unique: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "{what}: {ids:?}");
}

/// Gate has no diffuse, loses Portal to Wall and keeps its id, so Door, whose files are read as Gate, can't take it: not
/// in the saved order or the opt-outs, and not when the user named Gate (its `renamed_from` holds the id).
#[test]
fn an_id_a_losing_set_keeps_is_taken_by_no_other_set() {
    const A: &str = "textures/a/gate";
    const B: &str = "textures/a/wall";
    const C: &str = "textures/a/door";
    const P: &str = "textures/a/portal";
    // Also as two batches: Gate's files have left before Door's are read under its name.
    for (named, split) in [(false, false), (true, false), (false, true), (true, true)] {
        let d = tempfile::tempdir().unwrap();
        for file in [format!("{A}_n"), B.into(), C.into()] {
            paint(&d.path().join(format!("{file}.png")), [128, 128, 255]);
        }
        let mut m = cape_project(d.path(), &[]);
        for file in [B, C] {
            m.decide(&format!("{file}.png"), Answer::Subtype(Subtype::PbrAlbedo));
        }
        settle(&mut m);
        let gate = if named { "textures/a/trim" } else { A };
        if named {
            m.rename_set(A, gate).unwrap();
            settle(&mut m);
            m.set_json_value(C, "specular_level", Some(json!(0.5)));
        }
        m.set_skip_also(gate, true);
        m.reorder_set(C, 0);
        m.reorder_set(gate, 0);
        settle(&mut m);
        m.save().unwrap();
        let first = (sets_text(&m), saved_order(&m), skipped(&m));
        assert_eq!(first.1.len(), 3, "premise: {first:?}");
        let pair = |a: &str, b: &str| (format!("{a}.png"), format!("{b}.png"));
        let files = [
            pair(&format!("{A}_n"), &format!("{P}_n")),
            pair(B, P),
            pair(C, A),
        ];
        let (before, after) = files.split_at(if split { 2 } else { 3 });
        assert!(read_as(&mut m, before), "{}", m.status_line);
        assert!(
            after.is_empty() || read_as(&mut m, after),
            "{}",
            m.status_line
        );
        let what = format!("named {named}, split {split}, renamed: {}", sets_text(&m));
        once_each(&saved_order(&m), &what);
        assert_eq!(saved_order(&m).len(), 3, "{what}");
        assert_eq!(skipped(&m), first.2, "{what}");
        one_entry_per_id(&m, &what);
        let keys: Vec<String> = files.iter().map(|(k, _)| k.clone()).collect();
        assert!(m.clear_input_alias(&keys), "{}", m.status_line);
        settle(&mut m);
        m.save().unwrap();
        m.reload_documents();
        settle(&mut m);
        assert_eq!(
            (sets_text(&m), saved_order(&m), skipped(&m)),
            first,
            "named {named}, split {split}"
        );
    }
}

/// A set without settings that joins a set which stays is displaced too: what another window then saves under its id is
/// asked about, before either file is written.
#[test]
fn a_set_that_joins_a_staying_one_asks_about_its_old_id() {
    let d = tempfile::tempdir().unwrap();
    for file in [format!("{WALL}.png"), format!("{GATE}_n.png")] {
        paint(&d.path().join(file), [128, 128, 255]);
    }
    let mut m = cape_project(d.path(), &[]);
    m.decide(&format!("{WALL}.png"), Answer::Subtype(Subtype::PbrAlbedo));
    settle(&mut m);
    m.save().unwrap();
    let files = pairs_of(&[(GATE, "_n", WALL)]);
    assert!(read_as(&mut m, &files), "{}", m.status_line);
    asks_about(&mut m, GATE);
}

/// Two sets without a diffuse merged, saved and taken back: the saved names know the merged id.
#[test]
fn a_taken_back_merge_without_a_winner_asks_about_the_merged_id() {
    const A: &str = "textures/a/aaa";
    const B: &str = "textures/a/bbb";
    const X: &str = "textures/a/x";
    let d = tempfile::tempdir().unwrap();
    for file in [format!("{A}_n.png"), format!("{B}_p.png")] {
        paint(&d.path().join(file), [128, 128, 255]);
    }
    let mut m = cape_project(d.path(), &[]);
    m.save().unwrap();
    let files = pairs_of(&[(A, "_n", X), (B, "_p", X)]);
    assert!(read_as(&mut m, &files), "{}", m.status_line);
    m.save().unwrap();
    while !m.project.as_ref().unwrap().read_as_all().is_empty() {
        m.undo();
        settle(&mut m);
    }
    asks_about(&mut m, X);
}

/// Another window saves a setting of set `id`: the save asks and writes neither file.
#[track_caller]
fn asks_about(m: &mut AppModel, id: &str) {
    let root = m.root.clone().unwrap();
    let mut other = sdc_gui::sets_doc::SetsDoc::open(&root);
    other.set_value(id, "specular_level", Some(json!(0.5)));
    other.save(false).unwrap();
    let files = || {
        ["sdc.toml", "sdc-project.toml"].map(|f| std::fs::read(root.join(f)).unwrap_or_default())
    };
    let before = files();
    assert!(m.save().is_err(), "{id}");
    assert_eq!(m.dialog, Some(Dialog::RenameConflict), "{id}");
    assert_eq!(files(), before, "{id}");
}

/// A deleted set's id that only the saved order and an opt-out still name, and that no file has on disk, is free: the set
/// whose diffuse takes it keeps its settings (NW2), and the order lists the id once.
#[test]
fn a_deleted_sets_id_stops_no_set() {
    const A: &str = "textures/a/wall";
    const OLD: &str = "textures/a/old";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(A, &["", "_n"], "slot1 = \"white.dds\"")]);
    by_hand_sets(&mut m, |t| {
        let order = format!("[project]\norder = [\"{OLD}\", \"{A}\"]");
        t.replace("[project]", &order)
    });
    m.set_skip_also(OLD, true);
    settle(&mut m);
    assert_eq!(saved_order(&m).len(), 2, "premise: {}", sets_text(&m));
    let files = pairs_of(&[(A, "", OLD), (A, "_n", OLD)]);
    assert!(read_as(&mut m, &files), "{}", m.status_line);
    assert_eq!(
        view(&m, OLD).settings.get("slot1"),
        Some(&json!("white.dds")),
        "{}",
        sets_text(&m)
    );
    assert_eq!(saved_order(&m), [OLD], "{}", sets_text(&m));
    // As in 3.6.0: the opt-out names an id, so the set that takes the id is left out.
    assert_eq!(skipped(&m), [OLD]);
}

/// The update from 3.6 as it really goes (Note SG): the normal was BC7 at the normal path, and is encoded as BC5 under
/// `textures\pbr\`. **Old names** offers the file left behind.
#[test]
fn the_old_bc7_normal_is_listed_after_the_update() {
    use engine::dds::DdsPixelFormat as F;
    let d = tempfile::tempdir().unwrap();
    let mut m = gate(d.path(), "");
    export_at_the_old_place(&mut m);
    let format = |p: &Path| {
        engine::dds::read_dds(&std::fs::read(p).unwrap())
            .unwrap()
            .format
    };
    let old = m.export_root().join(OLD[0]);
    let before = std::fs::read(&old).unwrap();
    assert_eq!(format(&old), F::Bc7 { srgb: false }, "premise");
    export(&mut m);
    assert_eq!(format(&m.export_root().join(NEW[0])), F::Bc5, "premise");
    let shown: Vec<&str> = m.old_names.rows.iter().map(|r| r.shown.as_str()).collect();
    assert!(shown.contains(&OLD[0]), "{shown:?}");
    assert!(std::fs::read(&old).unwrap() == before, "untouched");
}
