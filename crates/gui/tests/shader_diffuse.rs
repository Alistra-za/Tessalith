//! Note PW: a shader pick changes the type of the set's own diffuse, and the SHADER-EXTRA-MAP row offers the type the
//! shader expects.
use crate::support::{self, idle};
use eframe::egui;
use egui_kittest::kittest::Queryable;
use engine::codes::Code;
use engine::config::{Subtype, Target};
use engine::policy::AcceptSuggestions;
use engine::shader::Shader;
use image::{ImageBuffer, Rgb};
use sdc_gui::model::bottom::{problems, Fix, Problem};
use sdc_gui::model::sets::{set_views, DropChoice, DropOutcome};
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use serde_json::json;
use std::path::Path;

const SET: &str = "bake/bake_1001";
const DIFFUSE: &str = "bake/bake_1001.png";
const FUZZ: &str = "other/peach_mask.png";

fn rgb(root: &Path, rel: &str, px: [u8; 3]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |_, _| Rgb(px))
        .save(p)
        .unwrap();
}

fn open(root: &Path, accept: AcceptSuggestions) -> AppModel {
    let settings = GuiSettings {
        export_folder: Some(root.with_file_name("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, support::session());
    m.accept = accept;
    m.open_folder(root.to_path_buf());
    idle(&mut m);
    m
}

/// A set that opens as PBR by its roughness, and a mask in another set that holds a fuzz role set by hand.
fn maps(root: &Path, pbr: bool) {
    rgb(root, DIFFUSE, [150, 110, 90]);
    rgb(root, "bake/bake_1001_n.png", [128, 128, 255]);
    if pbr {
        rgb(root, "bake/bake_1001_roughness.png", [120, 120, 120]);
        rgb(root, "bake/bake_1001_ao.png", [200, 200, 200]);
    }
    rgb(root, "other/peach.png", [90, 60, 30]);
    rgb(root, FUZZ, [40, 40, 40]);
    let role = format!("[files.\"{FUZZ}\".helper]\nrole = \"fuzz\"\n");
    std::fs::write(root.join("sdc.toml"), role).unwrap();
}

fn share_fuzz(m: &mut AppModel) {
    let out = m.drop_choice(FUZZ, SET, DropChoice::Share);
    assert_eq!(out, DropOutcome::Joined);
    idle(m);
}

fn written(m: &AppModel, key: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(key, "subtype")
}

/// The type the plan gives `key`.
fn planned(m: &AppModel, key: &str) -> Subtype {
    m.item(key).unwrap().job.as_ref().unwrap().profile.subtype
}

/// The SHADER-EXTRA-MAP row that names `out`.
fn extra_row(m: &AppModel, out: &str) -> Option<Problem> {
    let rows = problems(m);
    let row = |p: &&Problem| p.code == Some(Code::ShaderExtraMap) && p.text.contains(out);
    rows.iter().find(row).cloned()
}

/// The file and the type of the row's Change type button.
fn change(row: &Problem) -> Option<(&str, Subtype)> {
    match row.fix.as_ref()? {
        Fix::ChangeType { item, to, .. } => Some((item, *to)),
        _ => None,
    }
}

fn unread(m: &AppModel) -> bool {
    extra_row(m, "bake_1001.dds").is_some()
}

fn pick(m: &mut AppModel, shader: Option<Shader>) {
    m.set_shader(SET, shader);
    idle(m);
}

fn set_type(m: &mut AppModel, key: &str, st: Subtype) {
    m.set_field(key, "subtype", json!(st));
    idle(m);
}

/// What `sdc convert` plans from the text of `sdc.toml`.
fn cli_type(root: &Path, toml: &str, name: &str) -> Subtype {
    use engine::api::*;
    use engine::events::{new_batch_id, NullSink, Reporter};
    let mut req = BatchRequest::new(vec![root.to_path_buf()], root.join("../cli"), Target::Cs);
    req.recursive = true;
    req.project_config_inline = Some(engine::presets::ConfigFile::parse(toml, "sdc.toml").unwrap());
    let rep = Reporter::new(std::sync::Arc::new(NullSink), new_batch_id());
    let plan = Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap();
    let job = plan.jobs.iter().find(|j| j.input.ends_with(name));
    job.unwrap().profile.subtype
}

/// The owner's report: the set opened as PBR, a fuzz map was shared into it, then the shader was picked.
#[test]
fn advanced_skin_after_a_shared_fuzz_map_changes_the_recorded_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, true);
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    assert_eq!(written(&m, DIFFUSE), Some(json!("pbr_albedo")));
    share_fuzz(&mut m);
    // The share alone makes the set skin, so the suggestion is no longer what was recorded.
    let job = m.item(DIFFUSE).unwrap().job.clone().unwrap();
    assert_eq!(job.suggestions[0].subtype, Subtype::SkinAlbedo);
    assert_eq!(written(&m, DIFFUSE), Some(json!("pbr_albedo")));
    let before = texts(&m);
    let steps = m.history.undo.len();

    m.set_shader(SET, Some(Shader::AdvancedSkin));
    idle(&mut m);
    assert_eq!(written(&m, DIFFUSE), Some(json!("skin_albedo")));
    assert_eq!(planned(&m, DIFFUSE), Subtype::SkinAlbedo);
    assert!(!unread(&m));
    assert!(m.item("bake/bake_1001_rfaos").is_some(), "Note DQ");
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    let after = texts(&m);
    assert_eq!(
        cli_type(&root, &after.0, "bake_1001.png"),
        Subtype::SkinAlbedo
    );
    m.undo();
    idle(&mut m);
    assert_eq!(texts(&m), before);
    m.redo();
    idle(&mut m);
    assert_eq!(texts(&m), after);

    m.set_shader(SET, None);
    idle(&mut m);
    assert_eq!(written(&m, DIFFUSE), Some(json!("pbr_albedo")), "DU7");
}

/// Both project files' text.
fn texts(m: &AppModel) -> (String, String) {
    (
        m.project.as_ref().unwrap().text(),
        m.sets_doc.as_ref().unwrap().text(),
    )
}

/// The type a pick of `s` makes of a diffuse that was `held` before the picks.
fn expected(s: Shader, held: &'static str) -> &'static str {
    match s {
        Shader::Pbr | Shader::PbrGrass => "pbr_albedo",
        Shader::PbrLandscape if held == "diffuse" => "diffuse",
        Shader::PbrLandscape => "pbr_albedo",
        Shader::AdvancedSkin => "skin_albedo",
        Shader::Landscape => "landscape_diffuse",
        Shader::ComplexGrass => "complex_grass",
        _ => "diffuse",
    }
}

/// `auto_skin`'s entry of a diffuse that was `before`, written, and holds `now`.
fn entry(key: &str, before: &str, now: &str) -> String {
    format!("\"{key}\" = {{ before = \"{before}\", written = true, now = \"{now}\" }}")
}

/// Every pick, over each of the three types written by hand, in both accept modes and from three starting shaders: the
/// type depends on the shader and the user's type alone, never on the picks between, and Auto brings the user's back.
#[test]
fn every_pick_gives_a_type_the_shader_reads_and_auto_brings_the_old_one_back() {
    for (accept, first) in [
        (AcceptSuggestions::High, 0),
        (AcceptSuggestions::None, 5),
        (AcceptSuggestions::High, 10),
    ] {
        for held in ["diffuse", "pbr_albedo", "skin_albedo"] {
            let d = tempfile::tempdir().unwrap();
            let root = d.path().join("textures");
            maps(&root, held != "diffuse");
            let mut m = open(&root, accept);
            set_type(
                &mut m,
                DIFFUSE,
                serde_json::from_value(json!(held)).unwrap(),
            );
            for n in 0..Shader::ALL.len() {
                let s = Shader::ALL[(first + n) % Shader::ALL.len()];
                pick(&mut m, Some(s));
                let row = format!("{accept:?} {held} {}", s.id());
                let want = expected(s, held);
                assert_eq!(written(&m, DIFFUSE), Some(json!(want)), "{row}");
                assert_eq!(json!(planned(&m, DIFFUSE)), json!(want), "{row}");
                assert!(!unread(&m), "{row}");
                let listed = texts(&m).1;
                assert_eq!(listed.contains("auto_skin"), want != held, "{row}");
                if want != held {
                    let entry = entry(DIFFUSE, held, want);
                    assert!(listed.contains(&entry), "{row}: {listed}");
                }
            }
            pick(&mut m, None);
            assert_eq!(written(&m, DIFFUSE), Some(json!(held)), "{accept:?}");
            assert!(!texts(&m).1.contains("auto_skin"), "{held}");
        }
    }
}

enum Step {
    Pick(Option<Shader>),
    /// Two picks, the second before the first one's plan landed.
    Quick(Option<Shader>, Option<Shader>),
    Pin(bool),
    /// Saved, edited outside the GUI (`old` to `new` in `sdc.toml`) and opened again.
    Reopen(&'static str, &'static str),
}
use Step::*;

/// Saved and opened again as it was.
const REOPEN: Step = Reopen("", "");
const AUTO: Option<Shader> = None;
const PBR: Option<Shader> = Some(Shader::Pbr);
const GLOW: Option<Shader> = Some(Shader::Glow);
const SKIN: Option<Shader> = Some(Shader::AdvancedSkin);

struct Row {
    name: &'static str,
    accept: AcceptSuggestions,
    /// The first is the set's diffuse.
    files: &'static [&'static str],
    toml: &'static str,
    sets: &'static str,
    /// Each step with the diffuse's written type after it ("" for none).
    steps: &'static [(Step, &'static str)],
    /// Fields of the packed output (by its suffix) at the end.
    packed: &'static [(&'static str, &'static str, Option<&'static str>)],
}

const RMAOS_FILL: &str = "[files.\"m/rock_rmaos\"]\npacking.fill.ao = 99\n";
const RFAOS_FILL: &str =
    "[files.\"m/rock_rfaos\"]\npacking = { recipe = \"rfaos\", fill = { ao = 99 } }\n";
const RMAOS_KEPT: &[(&str, &str, Option<&str>)] = &[
    ("rmaos", "packing.recipe", Some("\"rmaos\"")),
    ("rmaos", "packing.fill.ao", Some("99")),
    ("rfaos", "packing.recipe", None),
    ("rfaos", "packing.fill.ao", None),
];
const RFAOS_KEPT: &[(&str, &str, Option<&str>)] = &[
    ("rfaos", "packing.recipe", Some("\"rfaos\"")),
    ("rfaos", "packing.fill.ao", Some("99")),
    ("rmaos", "packing.recipe", None),
    ("rmaos", "packing.fill.ao", None),
];
const ALBEDO: &str = "[files.\"m/rock.png\"]\nsubtype = \"pbr_albedo\"\n";
const PLAIN: &[&str] = &["m/rock.png", "m/rock_n.png"];
const ROUGH: &[&str] = &["m/rock.png", "m/rock_roughness.png"];
const FUZZY: &[&str] = &["m/rock.png", "m/rock_g.png", "m/rock_fuzz.png"];
use AcceptSuggestions::{High, None as Off};

const ROWS: &[Row] = &[
    Row {
        name: "an inferred skin albedo comes back with its written recipe and fill",
        accept: Off,
        files: ROUGH,
        toml: RFAOS_FILL,
        sets: "",
        steps: &[(Pick(PBR), "pbr_albedo"), (REOPEN, "pbr_albedo"), (Pick(AUTO), ""), (REOPEN, "")],
        packed: RFAOS_KEPT,
    },
    Row {
        name: "an inferred PBR albedo comes back with its fill",
        accept: Off,
        files: ROUGH,
        toml: RMAOS_FILL,
        sets: "",
        steps: &[(Pick(SKIN), "skin_albedo"), (REOPEN, "skin_albedo"), (Pick(AUTO), ""), (REOPEN, "")],
        packed: RMAOS_KEPT,
    },
    Row {
        name: "a type changed outside the GUI is the user's",
        accept: Off,
        files: PLAIN,
        toml: ALBEDO,
        sets: "",
        steps: &[
            (Pick(GLOW), "diffuse"),
            (Reopen("\"diffuse\"", "\"skin_albedo\""), "skin_albedo"),
            (Pick(AUTO), "skin_albedo"),
        ],
        packed: &[],
    },
    Row {
        name: "an entry of today is Advanced Skin's own",
        accept: Off,
        files: PLAIN,
        toml: "[files.\"m/rock.png\"]\nsubtype = \"skin_albedo\"\n",
        sets: "[project]\nauto_skin = { \"m/rock.png\" = \"pbr_albedo\" }\n[[sets]]\nid = \"m/rock\"\nshader = \"advanced_skin\"\n",
        steps: &[(Pick(GLOW), "diffuse"), (Pick(AUTO), "pbr_albedo")],
        packed: &[],
    },
    Row {
        name: "an entry of today says nothing about another type",
        accept: Off,
        files: PLAIN,
        toml: "[files.\"m/rock.png\"]\nsubtype = \"diffuse\"\n",
        sets: "[project]\nauto_skin = { \"m/rock.png\" = \"pbr_albedo\" }\n[[sets]]\nid = \"m/rock\"\nshader = \"glow\"\n",
        steps: &[(Pick(AUTO), "diffuse")],
        packed: &[],
    },
    Row {
        name: "a pinned recorded diffuse stays under every shader",
        accept: High,
        files: PLAIN,
        toml: "",
        sets: "",
        steps: &[
            (Pin(true), "diffuse"),
            (Pick(Some(Shader::Landscape)), "diffuse"),
            (Pick(Some(Shader::ComplexGrass)), "diffuse"),
            (Pick(PBR), "diffuse"),
            (Pick(AUTO), "diffuse"),
        ],
        packed: &[],
    },
    Row {
        name: "a pinned recorded albedo stays under every shader",
        accept: High,
        files: ROUGH,
        toml: "",
        sets: "",
        steps: &[
            (Pin(true), "pbr_albedo"),
            (Pick(Some(Shader::Landscape)), "pbr_albedo"),
            (Pick(Some(Shader::ComplexGrass)), "pbr_albedo"),
            (Pick(Some(Shader::PbrGrass)), "pbr_albedo"),
            (Pick(GLOW), "pbr_albedo"),
        ],
        packed: &[],
    },
    Row {
        name: "a pin between two picks keeps the way back",
        accept: Off,
        files: PLAIN,
        toml: ALBEDO,
        sets: "",
        steps: &[
            (Pick(GLOW), "diffuse"),
            (Pin(true), "diffuse"),
            (Pick(PBR), "diffuse"),
            (REOPEN, "diffuse"),
            (Pin(false), "diffuse"),
            (Pick(AUTO), "pbr_albedo"),
        ],
        packed: &[],
    },
    Row {
        name: "Landscape's type is not the old one",
        accept: High,
        files: PLAIN,
        toml: "",
        sets: "",
        steps: &[
            (Pick(Some(Shader::Landscape)), "landscape_diffuse"),
            (Pick(PBR), "pbr_albedo"),
            (REOPEN, "pbr_albedo"),
            (Pick(AUTO), "diffuse"),
        ],
        packed: &[],
    },
    Row {
        name: "repeated PBR picks beside a fuzz map keep the old type",
        accept: High,
        files: FUZZY,
        toml: "",
        sets: "",
        steps: &[
            (Pick(PBR), "pbr_albedo"),
            (Pick(SKIN), "skin_albedo"),
            (Pick(PBR), "pbr_albedo"),
            (REOPEN, "pbr_albedo"),
            (Pick(AUTO), "diffuse"),
        ],
        packed: &[],
    },
    Row {
        name: "a fuzz map's PBR reading is no type from before",
        accept: Off,
        files: FUZZY,
        toml: "",
        sets: "",
        steps: &[(Pick(PBR), ""), (REOPEN, ""), (Pick(SKIN), "skin_albedo"), (Pick(AUTO), "")],
        packed: &[],
    },
    Row {
        name: "a landscape path is stronger than the fuzz map",
        accept: Off,
        files: &["landscape/rock.png", "landscape/rock_fuzz.png"],
        toml: "",
        sets: "",
        steps: &[(Pick(PBR), "pbr_albedo"), (REOPEN, "pbr_albedo"), (Pick(AUTO), "")],
        packed: &[],
    },
    Row {
        name: "a second pick before the plan takes the recipe back",
        accept: Off,
        files: ROUGH,
        toml: "[files.\"m/rock.png\"]\nsubtype = \"pbr_albedo\"\n[files.\"m/rock_rmaos\"]\npacking.fill.ao = 99\n",
        sets: "",
        steps: &[(Quick(SKIN, GLOW), "diffuse")],
        packed: RMAOS_KEPT,
    },
    Row {
        name: "a type taken off waits for the plan",
        accept: Off,
        files: ROUGH,
        toml: RMAOS_FILL,
        sets: "",
        steps: &[
            (Pick(SKIN), "skin_albedo"),
            (Quick(AUTO, SKIN), ""),
            (Pick(GLOW), "diffuse"),
            (Quick(AUTO, GLOW), ""),
        ],
        packed: RMAOS_KEPT,
    },
];

/// Pick sequences (findings 1, 2 and 4 to 9 of the review), each step's type asserted. A save and reopen plans the same
/// again, in the GUI and in `sdc convert`.
#[test]
fn a_sequence_of_picks_keeps_the_type_from_before_the_first() {
    let mut failed = vec![];
    for r in ROWS {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        for (n, f) in r.files.iter().enumerate() {
            rgb(
                &root,
                f,
                if n == 1 {
                    [128, 128, 255]
                } else {
                    [90, 80, 70]
                },
            );
        }
        std::fs::write(root.join("sdc.toml"), r.toml).unwrap();
        std::fs::write(root.join("sdc-project.toml"), r.sets).unwrap();
        let key = r.files[0];
        let set = key.trim_end_matches(".png");
        let mut m = open(&root, r.accept);
        for (n, (step, want)) in r.steps.iter().enumerate() {
            match step {
                Pick(s) => m.set_shader(set, *s),
                Quick(a, b) => {
                    m.set_shader(set, *a);
                    m.set_shader(set, *b);
                }
                Pin(on) => m.set_slot_lock(set, 1, *on).unwrap(),
                Reopen(old, new) => {
                    let was = planned(&m, key);
                    m.save().unwrap();
                    let path = root.join("sdc.toml");
                    let text = std::fs::read_to_string(&path).unwrap();
                    if old.is_empty() {
                        let cli = cli_type(&root, &text, key);
                        if cli != was {
                            failed.push(format!("{} [{n}]: {was:?}, sdc convert {cli:?}", r.name));
                        }
                    }
                    std::fs::write(path, text.replace(old, new)).unwrap();
                    m = open(&root, r.accept);
                    if old.is_empty() && planned(&m, key) != was {
                        failed.push(format!("{} [{n}]: reopened {:?}", r.name, planned(&m, key)));
                    }
                }
            }
            idle(&mut m);
            let has = written(&m, key);
            if has != (!want.is_empty()).then(|| json!(want)) {
                failed.push(format!("{} [{n}]: {has:?}, not {want:?}", r.name));
            }
        }
        for (suffix, field, want) in r.packed {
            let p = m.project.as_ref().unwrap();
            let has = p.file_value(&format!("{set}_{suffix}"), field);
            if has.as_ref().map(|v| v.to_string()).as_deref() != *want {
                failed.push(format!("{}: {suffix} {field} is {has:?}", r.name));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Where a type or its record can't be written, the pick writes neither: a read-only `sdc.toml` takes the shader alone,
/// and with no `[project]` table to keep the old type in, the pick is refused with the reason.
#[test]
fn a_pick_writes_no_type_it_cannot_take_back() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for f in FUZZY {
        rgb(&root, f, [90, 80, 70]);
    }
    std::fs::write(root.join("sdc.toml"), "this is = [not toml").unwrap();
    let mut m = open(&root, High);
    m.set_shader("m/rock", PBR);
    idle(&mut m);
    let sets = texts(&m).1;
    assert!(sets.contains("shader = \"pbr\""), "{sets}");
    assert!(!sets.contains("auto_"), "{sets}");

    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    PLAIN.iter().for_each(|f| rgb(&root, f, [90, 80, 70]));
    std::fs::write(root.join("sdc.toml"), ALBEDO).unwrap();
    std::fs::write(root.join("sdc-project.toml"), "project = \"x\"\n").unwrap();
    let mut m = open(&root, Off);
    let before = texts(&m);
    let logged = m.messages.entries().count();
    m.set_shader("m/rock", GLOW);
    idle(&mut m);
    assert_eq!(texts(&m), before);
    let mut said = m.messages.entries().skip(logged);
    assert!(said.any(|e| e.text.contains("project in sdc-project.toml")));
}

/// With accept off and nothing written, a pick writes only what the plan would not infer, and Auto leaves nothing.
#[test]
fn an_inferred_diffuse_is_written_only_where_the_shader_does_not_read_it() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, true);
    let mut m = open(&root, AcceptSuggestions::None);
    let before = texts(&m);
    for (s, want) in [
        (Shader::Pbr, None),
        (Shader::Glow, Some("diffuse")),
        (Shader::ComplexGrass, None),
        (Shader::AdvancedSkin, Some("skin_albedo")),
    ] {
        pick(&mut m, Some(s));
        assert_eq!(written(&m, DIFFUSE), want.map(|w| json!(w)), "{}", s.id());
        assert!(!unread(&m), "{}", s.id());
        pick(&mut m, None);
        assert_eq!(written(&m, DIFFUSE), None, "{}", s.id());
    }
    // An `[project]` table or a recipe can stay from the way back; no type does.
    assert!(!texts(&m).0.contains("subtype"), "{before:?}");
}

/// A pinned diffuse keeps its type both ways, and a borrower's pick never writes the lender's file.
#[test]
fn a_pinned_and_a_borrowed_diffuse_stay() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, true);
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    m.set_slot_lock(SET, 1, true).unwrap();
    idle(&mut m);
    for s in [Shader::AdvancedSkin, Shader::Glow] {
        pick(&mut m, Some(s));
        assert_eq!(written(&m, DIFFUSE), Some(json!("pbr_albedo")), "pinned");
    }
    m.set_slot_lock(SET, 1, false).unwrap();
    pick(&mut m, None);
    m.edit_docs("t", None, true, |_, s| {
        s.create_set("bake/two");
        s.set_borrow("bake/two", 1, Some(SET));
    });
    idle(&mut m);
    let two = set_views(&m).into_iter().find(|v| v.id == "bake/two");
    let slot = two.unwrap().slots[&sdc_gui::model::sets::SlotKind::Diffuse].clone();
    let lent = sdc_gui::model::sets::SlotFill::Borrowed {
        from: SET.into(),
        item: DIFFUSE.into(),
    };
    assert_eq!(slot, lent, "premise");
    for s in [Shader::AdvancedSkin, Shader::Glow] {
        m.set_shader("bake/two", Some(s));
        idle(&mut m);
        assert_eq!(written(&m, DIFFUSE), Some(json!("pbr_albedo")), "borrowed");
    }
}

/// The row's first button gives the type the shader reads, as the Texture type row does: one undo step, the packed
/// output follows, and the row goes. Its name holds the file.
#[test]
fn the_row_offers_the_expected_type_first() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, true);
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    pick(&mut m, Some(Shader::AdvancedSkin));
    set_type(&mut m, DIFFUSE, Subtype::PbrAlbedo);
    let row = extra_row(&m, "bake_1001.dds").expect("the row");
    assert_eq!(change(&row), Some((DIFFUSE, Subtype::SkinAlbedo)));
    assert_eq!(row.second_fix, Some(Fix::ChangeShader(SET.into())));
    let steps = m.history.undo.len();
    m.open_problems(None);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    let button = "Change type to Skin albedo: bake/bake_1001.png";
    let at = h.get_by_label(button).rect().center();
    // The packed output's row has a Change shader… of its own.
    let shader = format!("Change shader for {SET} (SHADER-EXTRA-MAP)");
    let beside = h
        .query_all_by_label(&shader)
        .map(|n| n.rect().center())
        .find(|c| (c.y - at.y).abs() <= 4.0);
    assert!(
        at.x < beside.expect("on the same row").x,
        "the first button"
    );
    assert!(h
        .query_by_label(&format!("Remove bake_1001.png from {SET}"))
        .is_none());
    h.get_by_label(button).click();
    h.step();
    idle(h.state_mut());
    h.run();
    let m = h.state();
    assert_eq!(written(m, DIFFUSE), Some(json!("skin_albedo")));
    assert!(m.item("bake/bake_1001_rfaos").is_some(), "Note DQ");
    assert!(!unread(m), "the row is gone");
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    assert!(h.query_by_label(button).is_none());
}

/// Remove from set stays where the shader reads nothing in the member's slot, and where it takes one of several types.
#[test]
fn a_member_with_no_one_expected_type_keeps_remove_from_set() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, false);
    rgb(&root, "bake/bake_1001_g.png", [9, 9, 9]);
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    set_type(&mut m, "bake/bake_1001_n.png", Subtype::Msn);
    pick(&mut m, Some(Shader::Default));
    for name in ["bake_1001_g", "bake_1001_n"] {
        let row = extra_row(&m, &format!("{name}.dds")).unwrap_or_else(|| panic!("{name}"));
        let remove = Fix::RemoveMember {
            set_id: SET.into(),
            item: format!("bake/{name}.png"),
        };
        assert_eq!(row.fix, Some(remove), "{name}");
    }
    // Eye reads one type of normal, a model-space one.
    pick(&mut m, Some(Shader::Eye));
    set_type(&mut m, "bake/bake_1001_n.png", Subtype::Normal);
    let row = extra_row(&m, "bake_1001_n.dds").expect("the normal");
    let normal = Some(("bake/bake_1001_n.png", Subtype::Msn));
    assert_eq!(change(&row), normal);
}

/// The row finds the member the shader doesn't read: a second normal whose slot shows another file, and, of two files
/// with one output name, the one with the wrong type. Two such files get no button of their own, and an inner layer
/// (`_i`), typed as a diffuse too, is not offered the albedo's type.
#[test]
fn the_row_names_the_member_the_shader_does_not_read() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let sets = "[[sets]]\nid = \"a/wall\"\nshader = \"eye\"\nadd = [\"b/wall_n.png\"]\n";
    for f in ["a/wall.png", "a/wall_n.png", "b/wall_n.png"] {
        rgb(&root, f, [128, 128, 255]);
    }
    std::fs::write(root.join("sdc-project.toml"), sets).unwrap();
    let (a, b) = ("a/wall_n.png", "b/wall_n.png");
    let mut m = open(&root, Off);
    for (first, second, want) in [
        (Subtype::Msn, Subtype::Normal, Some((b, Subtype::Msn))),
        (Subtype::Normal, Subtype::Msn, Some((a, Subtype::Msn))),
        (Subtype::Normal, Subtype::Normal, None),
    ] {
        set_type(&mut m, a, first);
        set_type(&mut m, b, second);
        let row = extra_row(&m, "wall_n.dds").expect("the row");
        assert_eq!(change(&row), want);
        if want.is_none() {
            assert_eq!(row.fix, Some(Fix::ChangeShader("a/wall".into())));
        }
    }

    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for f in [
        "m/rock.png",
        "m/rock_msn.png",
        "m/rock_n.png",
        "m/rock_i.png",
    ] {
        rgb(&root, f, [128, 128, 255]);
    }
    let mut m = open(&root, Off);
    m.set_shader("m/rock", Some(Shader::Eye));
    idle(&mut m);
    set_type(&mut m, "m/rock_n.png", Subtype::Normal);
    let row = extra_row(&m, "rock_n.dds").expect("the second normal");
    assert_eq!(change(&row), Some(("m/rock_n.png", Subtype::Msn)));
    m.set_shader("m/rock", PBR);
    idle(&mut m);
    let row = extra_row(&m, "rock_i.dds").expect("the inner layer");
    assert!(matches!(row.fix, Some(Fix::RemoveMember { .. })));
}

/// The fast re-plan of another edit keeps the row and its type, as the full plan does. (The type change itself sends the
/// full plan alone: it moves the packed output.)
#[test]
fn the_fast_re_plan_keeps_the_rows_type() {
    use sdc_gui::worker::WorkerMsg;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, true);
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    pick(&mut m, Some(Shader::AdvancedSkin));
    set_type(&mut m, DIFFUSE, Subtype::PbrAlbedo);
    m.hold_plan_results = true;
    m.set_field(DIFFUSE, "resize", json!("half"));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while m.plan_wait() {
        assert!(std::time::Instant::now() < end, "no partial plan");
        m.poll();
        for x in m.take_held() {
            if matches!(x, WorkerMsg::Partial { .. }) {
                m.handle_held(x);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(m.full_plan_pending(), "premise: only the fast one landed");
    let row = extra_row(&m, "bake_1001.dds").expect("the row");
    assert_eq!(change(&row), Some((DIFFUSE, Subtype::SkinAlbedo)));
}

/// Vanilla has no PBR or skin type, so a regular pick there gives a plain diffuse too.
#[test]
fn a_vanilla_pick_changes_the_diffuse_too() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, false);
    let toml = format!("target = \"vanilla\"\n[files.\"{DIFFUSE}\"]\nsubtype = \"pbr_albedo\"\n");
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    let mut m = open(&root, AcceptSuggestions::None);
    assert_eq!(m.target, Target::Vanilla, "premise");
    for (s, want) in [(Some(Shader::Glow), "diffuse"), (None, "pbr_albedo")] {
        pick(&mut m, s);
        assert_eq!(written(&m, DIFFUSE), Some(json!(want)), "{s:?}");
    }
}
