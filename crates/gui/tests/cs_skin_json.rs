//! Task 4b: the Advanced skin `_wet` and `_detail_n` fill slots 9 and 10, which the cards, locks and borrows know but no
//! game-facing writer (PGPatcher `slotN`, TXST, NIF) ever sees.
use crate::support;
use eframe::egui;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use image::{ImageBuffer, Luma};
use sdc_gui::model::pbr_export::json_entries;
use sdc_gui::model::sets::{set_views, DropChoice, SetView, SlotFill, SlotKind};
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use std::path::Path;
use std::time::Duration;
use support::idle;
pub(crate) use support::projects::cs_skin::skin_project;
use support::projects::cs_skin::{colour, opened_skin, opened_skin_at};
use support::session;

#[test]
fn a_skin_set_warns_only_for_the_slots_its_material_reads() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    for f in ["a_n.png", "b_n.png", "c.png"] {
        colour(&r, f);
    }
    let mut m = skin_project(d.path(), "textures/x", &["a", "b"]);
    m.decide(
        "textures/x/c.png",
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::SkinAlbedo),
    );
    let (a, b) = (id_of(&m, "x/a"), id_of(&m, "x/b"));
    for f in ["textures/x/a_n.png", "textures/x/b_n.png"] {
        m.decide(
            f,
            sdc_gui::model::Answer::Green(engine::config::GreenConvention::Directx),
        );
    }
    m.edit_docs("Borrow controls and normal", None, true, |_, s| {
        s.set_borrow(&a, 6, Some(&b));
        s.set_borrow(&a, 2, Some(&b));
    });
    idle(&mut m);
    let v = view(&m, &a);
    for kind in [SlotKind::Normal, SlotKind::Rmaos] {
        assert!(matches!(v.slots.get(&kind), Some(SlotFill::Borrowed { from, .. }) if from == &b));
    }
    let rows = crate::slot_links::unused_rows(&m);
    assert_eq!(rows.len(), 1, "skin reads controls only");
    assert!(rows[0].shown().contains("Slot 6"));
    export_and_wait(&mut m);
    let j = read_json(&out(&m, "textures/x/a.csskin.json"));
    assert_eq!(j["textures"]["controls"], json!("textures/x/b_rfaos.dds"));
    assert!(j["textures"].get("normal").is_none());

    let c = id_of(&m, "x/c");
    m.edit_docs("Read a's controls", None, true, |_, s| {
        s.set_borrow(&c, 6, Some(&a));
    });
    export_and_wait(&mut m);
    let j = read_json(&out(&m, "textures/x/c.csskin.json"));
    // Note NS15: a lends the file its own entry names, which is b's.
    assert_eq!(j["textures"]["controls"], json!("textures/x/b_rfaos.dds"));
    assert_eq!(
        j["textures"]["controls"],
        read_json(&out(&m, "textures/x/a.csskin.json"))["textures"]["controls"],
        "the borrower and its lender name one file"
    );
    assert_eq!(
        crate::slot_links::unused_rows(&m).len(),
        1,
        "c reads b's file through a, so a's own pack is still unread"
    );

    m.edit_docs("Remove the controls borrow", None, true, |_, s| {
        s.set_borrow(&c, 6, None);
    });
    idle(&mut m);
    let restored = crate::slot_links::unused_rows(&m);
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].at, rows[0].at);
    assert_eq!(restored[0].shown(), rows[0].shown());

    m.edit_docs("Borrow wet and detail", None, true, |_, s| {
        s.set_borrow(&a, 9, Some(&b));
        s.set_borrow(&a, 10, Some(&b));
    });
    export_and_wait(&mut m);
    let rows = crate::slot_links::unused_rows(&m);
    assert_eq!(rows.len(), 3);
    let j = read_json(&out(&m, "textures/x/a.csskin.json"));
    for (slot, field, suffix) in [(9, "wet", "wet"), (10, "detail", "detail_n")] {
        assert!(rows
            .iter()
            .any(|r| r.shown().contains(&format!("Slot {slot} "))));
        assert_eq!(
            j["textures"][field],
            json!(format!("textures/x/b_{suffix}.dds"))
        );
        assert!(out(&m, &format!("textures/x/a_{suffix}.dds")).is_file());
    }
}

fn grey(dir: &Path, name: &str) {
    ImageBuffer::from_fn(64, 64, |x, _| Luma([(x * 3) as u8]))
        .save(dir.join(name))
        .unwrap();
}

/// Two Advanced skin sets (`rock01`, `rock02`: diffuse, `_rfaos`, `_wet`, `_detail_n`) and a plain `plain` diffuse.
fn fixture(dir: &Path) -> AppModel {
    let r = dir.join("m");
    std::fs::create_dir_all(&r).unwrap();
    for base in ["rock01", "rock02"] {
        colour(&r, &format!("{base}.png"));
        colour(&r, &format!("{base}_rfaos.png"));
        colour(&r, &format!("{base}_wet.png"));
        colour(&r, &format!("{base}_detail_n.png"));
    }
    colour(&r, "plain.png");
    grey(&r, "plain_roughness.png");
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(dir.to_path_buf());
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not finish"
    );
    m
}

fn view(m: &AppModel, id: &str) -> SetView {
    set_views(m)
        .into_iter()
        .find(|v| v.id == id)
        .unwrap_or_else(|| panic!("no set {id}"))
}

#[test]
fn wet_and_detail_have_slots_9_and_10() {
    assert_eq!(SlotKind::SkinWet.slot_number(), Some(9));
    assert_eq!(SlotKind::SkinDetail.slot_number(), Some(10));
    assert_eq!(SlotKind::SkinWet.game_slot(), None);
    assert_eq!(SlotKind::SkinDetail.game_slot(), None);
    assert_eq!(SlotKind::Subsurface.game_slot(), Some(8));
    assert_eq!(sdc_gui::model::sets::LAST_GAME_SLOT, 8);
    assert_eq!(SlotKind::SkinWet.suffix(), "wet");
    assert_eq!(SlotKind::SkinDetail.suffix(), "detail_n");
    assert_eq!(SlotKind::SkinWet.label(), "Skin wet");
    assert_eq!(SlotKind::SkinDetail.label(), "Skin detail");
    assert_eq!(SlotKind::ALL.len(), 13);
}

#[test]
fn a_skin_set_fills_its_wet_and_detail_slots() {
    let d = tempfile::tempdir().unwrap();
    let m = fixture(d.path());
    let v = view(&m, "m/rock01");
    assert!(v.skin, "{:?}", v.slots);
    assert_eq!(
        v.slots.get(&SlotKind::SkinWet),
        Some(&SlotFill::Own {
            item: "m/rock01_wet.png".into()
        })
    );
    assert!(matches!(
        v.slots.get(&SlotKind::SkinDetail),
        Some(SlotFill::Own { .. })
    ));
}

#[test]
fn wet_can_be_shared_from_another_skin_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    // rock01 gives its own `_wet` up for rock02's: Share rock02's into rock01 (replacing the occupant).
    let out = m.drop_choice("m/rock02_wet.png", "m/rock01", DropChoice::Share);
    let r = match out {
        sdc_gui::model::sets::DropOutcome::AskReplace { kind, existing } => m.drop_replace(
            "m/rock02_wet.png",
            "m/rock01",
            DropChoice::Share,
            kind,
            &existing,
        ),
        sdc_gui::model::sets::DropOutcome::Joined => Ok(()),
        other => panic!("{other:?}"),
    };
    r.unwrap();
    idle(&mut m);
    let v = view(&m, "m/rock01");
    assert_eq!(
        v.slots.get(&SlotKind::SkinWet),
        Some(&SlotFill::Borrowed {
            from: "m/rock02".into(),
            item: "m/rock02_wet.png".into()
        }),
        "{:?}",
        v.slots
    );
    // The borrow persists in sdc-project.toml under slot 9 and reads back.
    let e = m
        .sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|e| e.id == "m/rock01")
        .cloned()
        .unwrap();
    assert_eq!(e.borrow.get(&9).map(String::as_str), Some("m/rock02"));
}

#[test]
fn a_wet_slot_can_be_pinned() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    m.set_slot_lock("m/rock01", 9, true).unwrap();
    idle(&mut m);
    assert!(view(&m, "m/rock01").locks.contains(&9));
    assert!(m.slot_locked("m/rock01", 9));
}

/// rock01 borrows rock02's `_wet` (slot 9).
fn with_borrowed_wet(m: &mut AppModel) {
    let out = m.drop_choice("m/rock02_wet.png", "m/rock01", DropChoice::Share);
    if let sdc_gui::model::sets::DropOutcome::AskReplace { kind, existing } = out {
        m.drop_replace(
            "m/rock02_wet.png",
            "m/rock01",
            DropChoice::Share,
            kind,
            &existing,
        )
        .unwrap();
    }
    idle(m);
    assert!(matches!(
        view(m, "m/rock01").slots.get(&SlotKind::SkinWet),
        Some(SlotFill::Borrowed { .. })
    ));
}

fn clear_entry(m: &AppModel) -> sdc_gui::model::bulk::MenuEntry {
    m.slot_menu("m/rock01", SlotKind::SkinWet)
        .into_iter()
        .find(|e| {
            matches!(
                e.action,
                sdc_gui::model::bulk::MenuAction::ClearBorrow { n: 9, .. }
            )
        })
        .expect("a borrowed skin slot offers Clear")
}

#[test]
fn a_borrowed_wet_can_be_cleared_from_its_menu() {
    use sdc_gui::model::bulk::MenuAction;
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    with_borrowed_wet(&mut m);
    let e = clear_entry(&m);
    assert_eq!(e.disabled, None);
    assert_eq!(m.run_menu(e.action), None);
    idle(&mut m);
    // The borrow is gone from the view and the document, no PGPatcher setting was written, and an own slot offers no Clear.
    let v = view(&m, "m/rock01");
    assert!(
        !matches!(
            v.slots.get(&SlotKind::SkinWet),
            Some(SlotFill::Borrowed { .. })
        ),
        "{:?}",
        v.slots
    );
    assert!(!v.settings.keys().any(|k| k.starts_with("slot")));
    let e = m
        .sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|e| e.id == "m/rock01")
        .cloned()
        .unwrap();
    assert!(e.borrow.is_empty(), "{:?}", e.borrow);
    assert!(!m
        .slot_menu("m/rock01", SlotKind::SkinWet)
        .iter()
        .any(|e| matches!(e.action, MenuAction::ClearBorrow { .. })));
}

#[test]
fn a_pinned_borrowed_wet_refuses_clear() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    with_borrowed_wet(&mut m);
    m.set_slot_lock("m/rock01", 9, true).unwrap();
    idle(&mut m);
    let e = clear_entry(&m);
    assert!(e.disabled.is_some());
    assert!(m.run_menu(e.action).is_some());
    idle(&mut m);
    assert!(matches!(
        view(&m, "m/rock01").slots.get(&SlotKind::SkinWet),
        Some(SlotFill::Borrowed { .. })
    ));
}

#[test]
fn the_wet_slot_menu_offers_no_slot_command() {
    let d = tempfile::tempdir().unwrap();
    let m = fixture(d.path());
    let menu = m.slot_menu("m/rock01", SlotKind::SkinWet);
    assert!(!menu.is_empty());
    for e in &menu {
        assert!(
            !matches!(
                e.action,
                sdc_gui::model::bulk::MenuAction::Slot { .. }
                    | sdc_gui::model::bulk::MenuAction::SlotPath { .. }
                    | sdc_gui::model::bulk::MenuAction::SlotLink { .. }
                    | sdc_gui::model::bulk::MenuAction::PgpLock { .. }
            ),
            "{}",
            e.label
        );
    }
    assert!(menu.iter().any(|e| matches!(
        e.action,
        sdc_gui::model::bulk::MenuAction::SlotLock { n: 9, .. }
    )));
}

#[test]
fn pgpatcher_json_never_names_slot_9_or_10() {
    use sdc_gui::model::Answer;
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    // `plain` is a TruePBR set that borrows both skin maps from a skin set.
    m.decide(
        "m/plain.png",
        Answer::Subtype(engine::config::Subtype::PbrAlbedo),
    );
    idle(&mut m);
    hand_borrow_skin_maps(&mut m);
    let v = view(&m, "m/plain");
    assert!(v.pbr, "plain is a JSON set");
    assert!(
        matches!(
            v.slots.get(&SlotKind::SkinWet),
            Some(SlotFill::Borrowed { .. })
        ),
        "{:?}",
        v.slots
    );
    assert!(matches!(
        v.slots.get(&SlotKind::SkinDetail),
        Some(SlotFill::Borrowed { .. })
    ));
    let entries: Vec<_> = json_entries(&m).into_iter().map(|(_, e)| e).collect();
    assert!(!entries.is_empty());
    for e in &entries {
        assert!(e.slots.keys().all(|n| *n <= 8), "{:?}", e.slots);
    }
    let text = sdc_gui::pgp::writer::to_text(&sdc_gui::pgp::writer::document(&entries));
    for bad in ["slot9", "slot10"] {
        assert!(!text.contains(bad), "{bad} in {text}");
    }
}

fn harness(m: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 2400.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

/// `plain` borrows rock02's `_wet` and `_detail_n` (slots 9 and 10) through a hand-edited `sdc-project.toml`: Share
/// refuses them into a set that is not Advanced skin.
fn hand_borrow_skin_maps(m: &mut AppModel) {
    m.edit_docs("borrow", None, true, |_, s| {
        s.set_borrow("m/plain", 9, Some("m/rock02"));
        s.set_borrow("m/plain", 10, Some("m/rock02"));
    });
    idle(m);
}

/// Final review M4: Share refuses a `_wet` or `_detail_n` into a set that is not Advanced skin, and a skin set still
/// takes one.
#[test]
fn share_of_wet_or_detail_needs_an_advanced_skin_set() {
    use sdc_gui::model::sets::DropOutcome;
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    for (item, kind) in [
        ("m/rock02_wet.png", SlotKind::SkinWet),
        ("m/rock02_detail_n.png", SlotKind::SkinDetail),
    ] {
        match m.drop_choice(item, "m/plain", DropChoice::Share) {
            DropOutcome::Refused(why) => assert!(why.contains("not an Advanced skin set"), "{why}"),
            other => panic!("{item}: {other:?}"),
        }
        assert!(m
            .drop_replace(item, "m/plain", DropChoice::Share, kind, &SlotFill::Empty)
            .unwrap_err()
            .contains("not an Advanced skin set"));
    }
    idle(&mut m);
    let e = m
        .sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|e| e.id == "m/plain")
        .cloned()
        .unwrap_or_default();
    assert!(e.borrow.is_empty(), "{:?}", e.borrow);
    let plain = view(&m, "m/plain");
    assert!(!plain.slots.contains_key(&SlotKind::SkinWet));
    // A skin set takes it (rock01 replaces its own `_wet`).
    share(&mut m, "m/rock02_wet.png", "m/rock01");
    assert!(matches!(
        view(&m, "m/rock01").slots.get(&SlotKind::SkinWet),
        Some(SlotFill::Borrowed { .. })
    ));
}

#[test]
fn wet_and_detail_cards_only_in_advanced_skin_sets() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    // The plain set borrows the skin set's `_wet` and `_detail_n`; its view then holds both slots but is not an
    // Advanced skin set.
    hand_borrow_skin_maps(&mut m);
    let plain = view(&m, "m/plain");
    assert!(!plain.skin);
    for k in [SlotKind::SkinWet, SlotKind::SkinDetail] {
        assert!(plain.slots.contains_key(&k), "{:?}", plain.slots);
    }
    let (plain_key, skin_key) = (plain.key.clone(), view(&m, "m/rock01").key);
    m.select_set(&plain_key);
    let mut h = harness(m);
    h.run();
    assert_eq!(h.query_all_by_label("Skin wet").count(), 0);
    assert_eq!(h.query_all_by_label("Skin detail").count(), 0);
    h.state_mut().select_set(&skin_key);
    h.run();
    h.get_by_label("Skin wet");
    h.get_by_label("Skin detail");
}

// ---- Task 5: the `.csskin.json` writer ----

use sdc_gui::model::cs_skin_json::{
    fnv1a64, material_text, skin_json_plan, SkinMaterial, SkinSkip,
};
use sdc_gui::model::review::{DiskState, JsonKind};
use serde_json::{json, Value as Json};
use std::path::PathBuf;

fn id_of(m: &AppModel, key_end: &str) -> String {
    let v = set_views(m)
        .into_iter()
        .find(|v| v.key.ends_with(key_end))
        .unwrap_or_else(|| panic!("no set {key_end}"));
    v.id
}

fn export_and_wait(m: &mut AppModel) {
    idle(m);
    support::export_through(m);
    assert!(
        m.wait_idle(Duration::from_secs(120)),
        "export did not finish"
    );
}

fn notes(m: &AppModel) -> String {
    m.export.notes.join("\n")
}

fn out(m: &AppModel, rel: &str) -> PathBuf {
    m.export_root().join(rel)
}

fn read_json(p: &Path) -> Json {
    let t = std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    serde_json::from_str(&t).unwrap()
}

/// Share `item` into set `to` (replacing its own occupant).
fn share(m: &mut AppModel, item: &str, to: &str) {
    let o = m.drop_choice(item, to, DropChoice::Share);
    if let sdc_gui::model::sets::DropOutcome::AskReplace { kind, existing } = o {
        m.drop_replace(item, to, DropChoice::Share, kind, &existing)
            .unwrap();
    }
    idle(m);
}

#[test]
fn fnv1a64_matches_cs() {
    assert_eq!(fnv1a64(b""), 0xcbf29ce484222325);
    assert_eq!(fnv1a64(b"a"), 0xaf63dc4c8601ec8c);
}

#[test]
fn material_text_orders_keys_and_omits_empty_members() {
    let mut parameters = serde_json::Map::new();
    parameters.insert("Roughness".into(), json!(0.5));
    let m = SkinMaterial {
        parameters,
        controls: Some("textures/x/h_rfaos.dds".into()),
        wet: None,
        detail: None,
        authored_for: Some((12, 0xab)),
    };
    assert_eq!(
        material_text(&m),
        "{\n  \"format\": \"CommunityShaders.SkinMaterial\",\n  \"version\": 1,\n  \"parameters\": {\n    \
         \"Roughness\": 0.5\n  },\n  \"textures\": {\n    \"controls\": \"textures/x/h_rfaos.dds\"\n  },\n  \
         \"authoredFor\": {\n    \"size\": 12,\n    \"hash\": \"00000000000000ab\"\n  }\n}\n"
    );
    let bare = SkinMaterial {
        parameters: serde_json::Map::new(),
        controls: None,
        wet: None,
        detail: None,
        authored_for: None,
    };
    assert_eq!(
        material_text(&bare),
        "{\n  \"format\": \"CommunityShaders.SkinMaterial\",\n  \"version\": 1\n}\n"
    );
}

/// Note PY7: a skin set whose roughness comes from another set names its own `_rfaos` in `controls`, and that file is there.
#[test]
fn controls_names_the_sets_own_rfaos_where_its_map_was_moved_in() {
    use engine::shader::Shader;
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    for f in ["h.png", "k.png", "k_roughness.png"] {
        colour(&r, f);
    }
    let mut m = opened_skin(d.path());
    let id = id_of(&m, "x/h");
    m.edit_docs("t", None, true, |_, s| {
        s.add_member(&id, "textures/x/k_roughness.png");
        s.set_shader(&id, Some(Shader::AdvancedSkin.into()));
    });
    idle(&mut m);
    m.set_skin_value(&id, "Roughness", Some(json!(0.62)));
    export_and_wait(&mut m);
    let j = read_json(&out(&m, "textures/x/h.csskin.json"));
    assert_eq!(j["textures"]["controls"], json!("textures/x/h_rfaos.dds"));
    assert!(out(&m, "textures/x/h_rfaos.dds").is_file());
    assert!(!out(&m, "textures/x/k_rfaos.dds").exists());
}

#[test]
fn export_writes_one_csskin_json_beside_the_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["h"]);
    let id = id_of(&m, "x/h");
    m.set_skin_value(&id, "Roughness", Some(json!(0.62)));
    m.set_skin_value(&id, "DetailEnabled", Some(json!(false)));
    export_and_wait(&mut m);
    let f = out(&m, "textures/x/h.csskin.json");
    let j = read_json(&f);
    assert_eq!(j["format"], json!("CommunityShaders.SkinMaterial"), "{j}");
    assert_eq!(j["version"], json!(1));
    assert_eq!(
        j["parameters"],
        json!({"Roughness": 0.62, "DetailEnabled": false})
    );
    assert_eq!(j["textures"]["controls"], json!("textures/x/h_rfaos.dds"));
    assert_eq!(j["textures"]["wet"], json!("textures/x/h_wet.dds"));
    assert_eq!(j["textures"]["detail"], json!("textures/x/h_detail_n.dds"));
    for t in ["h_rfaos.dds", "h_wet.dds", "h_detail_n.dds"] {
        assert!(out(&m, &format!("textures/x/{t}")).is_file(), "{t}");
    }
    let bytes = std::fs::read(out(&m, "textures/x/h.dds")).unwrap();
    assert_eq!(j["authoredFor"]["size"], json!(bytes.len()));
    assert_eq!(
        j["authoredFor"]["hash"],
        json!(format!("{:016x}", fnv1a64(&bytes)))
    );
    assert!(notes(&m).contains("CS skin JSON written"), "{}", notes(&m));
}

#[test]
fn untouched_card_writes_no_parameters_member() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["h"]);
    export_and_wait(&mut m);
    let j = read_json(&out(&m, "textures/x/h.csskin.json"));
    assert!(j.get("parameters").is_none(), "{j}");
    assert!(j.get("textures").is_some(), "{j}");
}

#[test]
fn paths_inside_are_lowercase_forward_slash() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/Tex/Body", &["Hand"]);
    export_and_wait(&mut m);
    let j = read_json(&out(&m, "textures/Tex/Body/Hand.csskin.json"));
    assert_eq!(
        j["textures"]["controls"],
        json!("textures/tex/body/hand_rfaos.dds")
    );
    assert_eq!(
        j["textures"]["wet"],
        json!("textures/tex/body/hand_wet.dds")
    );
    assert_eq!(
        j["textures"]["detail"],
        json!("textures/tex/body/hand_detail_n.dds")
    );
}

#[test]
fn edited_csskin_json_is_kept_with_a_note() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["h"]);
    export_and_wait(&mut m);
    let f = out(&m, "textures/x/h.csskin.json");
    std::fs::write(&f, "{}\n").unwrap();
    let id = id_of(&m, "x/h");
    m.set_skin_value(&id, "Roughness", Some(json!(0.5)));
    export_and_wait(&mut m);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "{}\n");
    assert!(
        notes(&m).contains("kept as edited outside Tessalith"),
        "{}",
        notes(&m)
    );
}

#[test]
fn foreign_csskin_json_is_never_overwritten() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["h"]);
    let f = out(&m, "textures/x/h.csskin.json");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, "{\"theirs\":1}\n").unwrap();
    export_and_wait(&mut m);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "{\"theirs\":1}\n");
    assert!(
        notes(&m).contains("kept as edited outside Tessalith"),
        "{}",
        notes(&m)
    );
}

#[test]
fn authored_for_hashes_an_unchanged_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["h"]);
    export_and_wait(&mut m);
    let dds = out(&m, "textures/x/h.dds");
    let before = std::fs::metadata(&dds).unwrap().modified().unwrap();
    export_and_wait(&mut m);
    // The diffuse was current, so the second export left it alone.
    assert_eq!(std::fs::metadata(&dds).unwrap().modified().unwrap(), before);
    let bytes = std::fs::read(&dds).unwrap();
    let j = read_json(&out(&m, "textures/x/h.csskin.json"));
    assert_eq!(j["authoredFor"]["size"], json!(bytes.len()));
    assert_eq!(
        j["authoredFor"]["hash"],
        json!(format!("{:016x}", fnv1a64(&bytes)))
    );
    assert!(!notes(&m).contains("kept"), "{}", notes(&m));
}

#[test]
fn borrowed_rfaos_points_at_the_host_output() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["a", "b"]);
    let (a, b) = (id_of(&m, "x/a"), id_of(&m, "x/b"));
    share(&mut m, "textures/x/b_rfaos.png", &a);
    let v = view(&m, &a);
    assert!(v.skin, "{:?}", v.slots);
    assert_eq!(
        v.slots.get(&SlotKind::Rmaos),
        Some(&SlotFill::Borrowed {
            from: b.clone(),
            item: "textures/x/b_rfaos.png".into()
        })
    );
    export_and_wait(&mut m);
    let j = read_json(&out(&m, "textures/x/a.csskin.json"));
    assert_eq!(j["textures"]["controls"], json!("textures/x/b_rfaos.dds"));
    assert_eq!(j["textures"]["wet"], json!("textures/x/a_wet.dds"));
}

/// The owner's question (Note HC7): a skin set that borrows its `_n` bakes its `_rfaos` from the host's, and the export
/// writes the host's `_n` only. The material file names no normal: the game reads the one the mesh names.
#[test]
fn a_borrowed_normal_bakes_the_skin_rfaos_and_exports_one_normal() {
    use engine::config::GreenConvention;
    use sdc_gui::model::Answer;
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    for f in ["a.png", "a_n.png", "a_rfaos.png", "b.png", "b_rfaos.png"] {
        colour(&r, f);
    }
    let mut m = opened_skin(d.path());
    m.decide(
        "textures/x/a_n.png",
        Answer::Green(GreenConvention::Directx),
    );
    idle(&mut m);
    let b = id_of(&m, "x/b");
    share(&mut m, "textures/x/a_n.png", &b);
    let v = view(&m, &b);
    assert!(v.skin, "{:?}", v.slots);
    assert!(matches!(
        v.slots.get(&SlotKind::Normal),
        Some(SlotFill::Borrowed { .. })
    ));
    let bake = m
        .items
        .iter()
        .find(|i| i.key == "textures/x/b_rfaos.png")
        .and_then(|i| i.job.as_ref())
        .and_then(|j| j.bake.as_ref())
        .expect("the borrower's rfaos bakes");
    assert!(bake.normal.ends_with("a_n.png"), "{:?}", bake.normal);
    export_and_wait(&mut m);
    assert!(out(&m, "textures/x/b_rfaos.dds").is_file(), "{}", notes(&m));
    assert!(out(&m, "textures/x/a_n.dds").is_file(), "{}", notes(&m));
    assert!(!out(&m, "textures/x/b_n.dds").exists(), "no second normal");
    let j = read_json(&out(&m, "textures/x/b.csskin.json"));
    assert_eq!(j["textures"]["controls"], json!("textures/x/b_rfaos.dds"));
    assert!(j["textures"].get("normal").is_none(), "{j}");
}

#[test]
fn borrowed_wet_and_detail_point_at_the_host_output() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["a", "b"]);
    let a = id_of(&m, "x/a");
    share(&mut m, "textures/x/b_wet.png", &a);
    share(&mut m, "textures/x/b_detail_n.png", &a);
    let v = view(&m, &a);
    for k in [SlotKind::SkinWet, SlotKind::SkinDetail] {
        assert!(
            matches!(v.slots.get(&k), Some(SlotFill::Borrowed { .. })),
            "{:?}",
            v.slots
        );
    }
    export_and_wait(&mut m);
    let j = read_json(&out(&m, "textures/x/a.csskin.json"));
    assert_eq!(j["textures"]["wet"], json!("textures/x/b_wet.dds"));
    assert_eq!(j["textures"]["detail"], json!("textures/x/b_detail_n.dds"));
    assert_eq!(j["textures"]["controls"], json!("textures/x/a_rfaos.dds"));
}

#[test]
fn borrowed_diffuse_writes_no_json_for_the_borrower() {
    let d = tempfile::tempdir().unwrap();
    // `b` has no diffuse of its own (one would leave the set as its own skin set and write its own file).
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    for s in ["", "_rfaos", "_wet", "_detail_n"] {
        colour(&r, &format!("a{s}.png"));
    }
    colour(&r, "b_rfaos.png");
    let mut m = opened_skin(d.path());
    let (a, b) = (id_of(&m, "x/a"), id_of(&m, "x/b"));
    share(&mut m, "textures/x/a.png", &b);
    let (plan, skips) = skin_json_plan(&m);
    assert!(
        skips
            .iter()
            .any(|(id, _, s)| *id == b && *s == SkinSkip::BorrowedDiffuse { host: a.clone() }),
        "{skips:?}"
    );
    assert!(!plan.iter().any(|(id, ..)| *id == b), "{plan:?}");
    export_and_wait(&mut m);
    assert!(out(&m, "textures/x/a.csskin.json").is_file());
    assert!(
        !out(&m, "textures/x/b.csskin.json").exists(),
        "{:?}\n{:?}",
        skin_json_plan(&m),
        set_views(&m)
            .iter()
            .map(|v| (&v.id, &v.members, v.skin, &v.slots))
            .collect::<Vec<_>>()
    );
}

#[test]
fn grey_wet_is_left_out_of_textures() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    for s in ["", "_rfaos", "_detail_n"] {
        colour(&r, &format!("h{s}.png"));
    }
    grey(&r, "h_wet.png");
    let mut m = opened_skin(d.path());
    export_and_wait(&mut m);
    let j = read_json(&out(&m, "textures/x/h.csskin.json"));
    assert!(j["textures"].get("wet").is_none(), "{j}");
    assert_eq!(j["textures"]["controls"], json!("textures/x/h_rfaos.dds"));
    assert!(!out(&m, "textures/x/h_wet.dds").exists());
}

#[test]
fn a_skin_set_without_a_diffuse_is_skipped() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    colour(&r, "q_rfaos.png");
    let m = opened_skin(d.path());
    let (plan, skips) = skin_json_plan(&m);
    assert!(plan.is_empty(), "{plan:?}");
    assert!(
        skips.iter().any(|(_, _, s)| *s == SkinSkip::NoDiffuse),
        "{skips:?} {:?}",
        set_views(&m)
    );
}

#[test]
fn review_lists_the_csskin_json() {
    let d = tempfile::tempdir().unwrap();
    let m = skin_project(d.path(), "textures/x", &["h"]);
    let l: Vec<_> = m
        .review_json()
        .into_iter()
        .filter(|l| l.kind == JsonKind::CsSkin)
        .collect();
    assert_eq!(l.len(), 1, "{:?}", m.review_json());
    assert_eq!(l[0].path, out(&m, "textures/x/h.csskin.json"));
    assert_eq!(l[0].state, DiskState::New);
}

/// FS-C50 (fs-t12 I1): Review's JSON row and its write list both treat a link at the file's path as a link: the row
/// says so (never "will be written" or "will be replaced"), and the file is not listed as written. A junction is made
/// with `mklink /J` (no privilege), a dangling symbolic link where the account may create one. Catches a row that
/// reads through the link (a dangling one reads as new).
#[cfg(windows)]
#[test]
fn review_shows_a_linked_csskin_json_as_a_link() {
    let d = tempfile::tempdir().unwrap();
    let m = skin_project(d.path(), "textures/x", &["h"]);
    let p = out(&m, "textures/x/h.csskin.json");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let elsewhere = d.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let shown: std::path::PathBuf = p.components().collect();
    let junction = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        // mklink wants backslashes: `shown` is the path rebuilt from its components.
        .arg(&shown)
        .arg(&elsewhere)
        .output()
        .unwrap();
    // A junction needs no privilege, so a failure here is a failure of the test. (Its write-list entry is not asserted:
    // a junction to a directory is unreadable, hence unlisted, with or without the link guard.)
    assert!(junction.status.success(), "mklink /J: {junction:?}");
    m.expire_review_json();
    let l = m
        .review_json()
        .into_iter()
        .find(|l| l.kind == JsonKind::CsSkin)
        .expect("the CS skin line");
    assert_eq!(l.state, DiskState::Link, "a junction");
    std::fs::remove_dir(&p).unwrap();
    // Only the missing privilege (os error 1314) skips the symbolic link.
    match std::os::windows::fs::symlink_file(d.path().join("nowhere.json"), &p) {
        Ok(()) => {
            m.expire_review_json();
            let l = m
                .review_json()
                .into_iter()
                .find(|l| l.kind == JsonKind::CsSkin)
                .expect("the CS skin line");
            assert_eq!(l.state, DiskState::Link, "a dangling symbolic link");
            assert!(
                !m.review_writes().outputs.iter().any(|o| o.path == shown),
                "a dangling link is not written"
            );
        }
        Err(e) if e.raw_os_error() == Some(1314) => {
            eprintln!("skipped: this account cannot create a symbolic link ({e})")
        }
        Err(e) => panic!("symbolic link: {e}"),
    }
}

#[test]
fn second_export_records_ours() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["h"]);
    export_and_wait(&mut m);
    m.expire_review_json();
    let l = m
        .review_json()
        .into_iter()
        .find(|l| l.kind == JsonKind::CsSkin)
        .expect("the CS skin line");
    assert_eq!(l.state, DiskState::Ours);
}

/// Fix round 1 #1: a project opened at its `textures` folder writes outputs without that folder; renamed outputs
/// (and a borrowed renamed one) still get complete `textures/...` game paths.
#[test]
fn renamed_outputs_opened_beneath_textures_keep_full_game_paths() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    for base in ["a", "b"] {
        for s in ["", "_rfaos", "_wet", "_detail_n"] {
            colour(&r, &format!("{base}{s}.png"));
        }
    }
    let mut m = opened_skin_at(d.path(), &d.path().join("textures"));
    let (a, b) = (id_of(&m, "x/a"), id_of(&m, "x/b"));
    support::seed_output_name(&mut m, &a, "ay");
    support::seed_output_name(&mut m, &b, "bee");
    share(&mut m, "x/b_rfaos.png", &a);
    export_and_wait(&mut m);
    let j = read_json(&out(&m, "textures/x/ay.csskin.json"));
    assert_eq!(
        j["textures"]["controls"],
        json!("textures/x/bee_rfaos.dds"),
        "{j}"
    );
    // Every path is a written file under the export folder (Note HQ1: it holds `textures/x/...` here).
    for k in ["controls", "wet", "detail"] {
        let g = j["textures"][k]
            .as_str()
            .unwrap_or_else(|| panic!("{k}: {j}"));
        assert!(g.starts_with("textures/") && out(&m, g).is_file(), "{g}");
    }
    // Final review I1: the joined skin members keep their own tails under the new name.
    assert_eq!(j["textures"]["wet"], json!("textures/x/ay_wet.dds"), "{j}");
    assert_eq!(
        j["textures"]["detail"],
        json!("textures/x/ay_detail_n.dds"),
        "{j}"
    );
    for f in [
        "textures/x/ay.dds",
        "textures/x/ay_wet.dds",
        "textures/x/ay_detail_n.dds",
    ] {
        assert!(out(&m, f).is_file(), "{f}");
    }
}

#[test]
fn mapped_controls_in_a_shallower_folder() {
    mapped_controls("a/b/c", "z");
}

#[test]
fn mapped_controls_in_a_deeper_folder() {
    mapped_controls("a", "x/y/z");
}

fn mapped_controls(src: &str, dest: &str) {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), &format!("textures/{src}"), &["body"]);
    let id = id_of(&m, &format!("{src}/body"));
    let controls = format!("textures/{dest}/other_rfaos.dds");
    m.map_record(
        &id,
        sdc_gui::sets_doc::TxstMap {
            plugin: "Example.esp".into(),
            formid: "000800".into(),
            edid: "Body".into(),
            slots: [(6, controls.clone())].into(),
            base: None,
        },
    )
    .unwrap();
    export_and_wait(&mut m);
    let j = read_json(&out(&m, &format!("textures/{src}/body.csskin.json")));
    assert!(out(&m, &controls).is_file(), "{}", notes(&m));
    assert_eq!(j["textures"]["controls"], controls, "{}", notes(&m));
    assert_eq!(j["textures"]["wet"], format!("textures/{src}/body_wet.dds"));
    assert_eq!(
        j["textures"]["detail"],
        format!("textures/{src}/body_detail_n.dds")
    );
}

/// Fix round 2: an input alias to another folder depth (`set_input_name`) moves the game path and the output, not the
/// source; the JSON's paths follow the aliased name, deeper or shallower.
#[test]
fn input_aliases_to_another_folder_depth_keep_full_game_paths() {
    for (src, alias, folder) in [("x", "textures/y/z/a", "y/z"), ("x/y", "textures/x/a", "x")] {
        let d = tempfile::tempdir().unwrap();
        let r = d.path().join("textures").join(src);
        std::fs::create_dir_all(&r).unwrap();
        for s in ["", "_rfaos", "_wet", "_detail_n"] {
            colour(&r, &format!("a{s}.png"));
        }
        let mut m = opened_skin_at(d.path(), &d.path().join("textures"));
        let id = id_of(&m, &format!("{src}/a"));
        m.set_input_name(&id, alias).unwrap();
        idle(&mut m);
        export_and_wait(&mut m);
        let j = read_json(&out(&m, &format!("textures/{folder}/a.csskin.json")));
        assert_eq!(
            j["textures"]["controls"],
            json!(format!("textures/{folder}/a_rfaos.dds")),
            "{alias}: {j}"
        );
        assert!(
            out(&m, &format!("textures/{folder}/a_rfaos.dds")).is_file(),
            "{alias}"
        );
    }
}

/// Final review I2: an input name keeps the skin `_wet` and `_detail_n` tails, so the detail map is still the set's
/// `skin_detail`, not a plain `_n`.
#[test]
fn input_name_keeps_the_wet_and_detail_tails() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    for s in ["", "_rfaos", "_wet", "_detail_n"] {
        colour(&r, &format!("a{s}.png"));
    }
    let mut m = opened_skin(d.path());
    let id = id_of(&m, "x/a");
    m.set_input_name(&id, "textures/x/new").unwrap();
    idle(&mut m);
    for (file, alias) in [
        ("a_wet.png", "new_wet.png"),
        ("a_detail_n.png", "new_detail_n.png"),
    ] {
        assert_eq!(
            m.read_as_of(&format!("textures/x/{file}")).as_deref(),
            Some(format!("textures/x/{alias}").as_str()),
            "{file}"
        );
    }
    let v = view(&m, &id_of(&m, "x/new"));
    assert_eq!(
        v.slots.get(&SlotKind::SkinDetail),
        Some(&SlotFill::Own {
            item: "textures/x/a_detail_n.png".into()
        }),
        "{:?}",
        v.slots
    );
    assert!(matches!(
        v.slots.get(&SlotKind::SkinWet),
        Some(SlotFill::Own { .. })
    ));
}

/// Final review I1/I2: the Rename dialog reads the skin `_wet` and `_detail_n` as tails (Inputs; a skin set has no
/// Outputs mode, Note HJ1).
#[test]
fn rename_dialog_keeps_the_skin_tails() {
    use sdc_gui::model::rename::{plan_rename, RenameDialog, RenameMode};
    let d = tempfile::tempdir().unwrap();
    let m = skin_project(d.path(), "textures/x", &["a"]);
    let v = view(&m, &id_of(&m, "x/a"));
    let mut dlg = RenameDialog {
        mode: RenameMode::Inputs,
        keys: v.members.clone(),
        ..RenameDialog::default()
    };
    dlg.recipe.suffix = "2".into();
    let p = plan_rename(&m, &dlg);
    for (key, new, tail) in [
        ("textures/x/a_wet.png", "textures/x/a2_wet.png", "_wet"),
        (
            "textures/x/a_detail_n.png",
            "textures/x/a2_detail_n.png",
            "_detail_n",
        ),
    ] {
        let r = p
            .rows
            .iter()
            .find(|r| r.key == key)
            .unwrap_or_else(|| panic!("{key}: {:?}", p.rows));
        assert_eq!(r.new, new);
        assert_eq!(r.kind, Some((tail.to_string(), tail.to_string())));
        assert_eq!((&r.problem, &r.warning), (&None, &None));
    }
    assert!(p.can_apply(), "{:?}", p.rows);
}

/// Fix round 1 #1: a texture with no `textures/...dds` game path is never written; the JSON leaves it out, with a note.
#[test]
fn a_texture_outside_textures_is_left_out_with_a_note() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("m");
    std::fs::create_dir_all(&r).unwrap();
    for s in ["", "_rfaos"] {
        colour(&r, &format!("h{s}.png"));
    }
    let mut m = opened_skin(d.path());
    export_and_wait(&mut m);
    let j = read_json(&out(&m, "m/h.csskin.json"));
    assert!(j.get("textures").is_none(), "{j}");
    assert!(
        notes(&m).contains("controls left out of the CS skin JSON"),
        "{}",
        notes(&m)
    );
}

/// R4: a borrowed slot whose host has no file there (its grey `_wet` is not exported) is a plan-time `HostMissing`,
/// and the JSON leaves it out.
#[test]
fn a_borrow_from_a_host_without_that_texture_is_host_missing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["a", "b"]);
    let (a, b) = (id_of(&m, "x/a"), id_of(&m, "x/b"));
    share(&mut m, "textures/x/b_wet.png", &a);
    grey(&d.path().join("textures/x"), "b_wet.png");
    m.replan();
    idle(&mut m);
    let (plan, skips) = skin_json_plan(&m);
    assert!(
        skips.iter().any(|(id, _, s)| *id == a
            && *s
                == SkinSkip::HostMissing {
                    slot: "wet",
                    host: b.clone()
                }),
        "{skips:?} {:?}",
        view(&m, &a).missing
    );
    let row = plan
        .iter()
        .find(|(id, ..)| *id == a)
        .expect("a still writes");
    assert_eq!(row.3.wet, None);
    assert!(row.3.controls.is_some());
}

// ---- Task 6: Problems rows and the export block ----

use sdc_gui::model::bottom::{problems, At, Level};

fn skin_rows(m: &AppModel, id: &str) -> Vec<(Level, String)> {
    problems(m)
        .iter()
        .filter(|p| matches!(&p.at, At::Set { id: i, .. } if i == id))
        .map(|p| (p.level, p.text.clone()))
        .collect()
}

fn has_row(m: &AppModel, id: &str, level: Level, start: &str) {
    let rows = skin_rows(m, id);
    assert!(
        rows.iter()
            .any(|(l, t)| *l == level && t.starts_with(start)),
        "{start}: {rows:?}"
    );
}

#[test]
fn set_without_diffuse_gets_an_amber_row() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    colour(&r, "q_rfaos.png");
    let m = opened_skin(d.path());
    let id = id_of(&m, "x/q");
    has_row(
        &m,
        &id,
        Level::Warning,
        "Advanced skin needs a diffuse in its set",
    );
}

#[test]
fn borrowed_diffuse_gets_an_amber_row_naming_the_host() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    for s in ["", "_rfaos", "_wet", "_detail_n"] {
        colour(&r, &format!("a{s}.png"));
    }
    colour(&r, "b_rfaos.png");
    let mut m = opened_skin(d.path());
    let (a, b) = (id_of(&m, "x/a"), id_of(&m, "x/b"));
    share(&mut m, "textures/x/a.png", &b);
    has_row(&m, &b, Level::Warning, &format!("Uses {a}'s diffuse"));
}

#[test]
fn borrowing_a_non_skin_diffuse_gets_an_amber_row() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    colour(&r, "p.png");
    grey(&r, "p_roughness.png");
    colour(&r, "b_rfaos.png");
    let mut m = opened_skin(d.path());
    let (p, b) = (id_of(&m, "x/p"), id_of(&m, "x/b"));
    share(&mut m, "textures/x/p.png", &b);
    has_row(
        &m,
        &b,
        Level::Warning,
        &format!("{p} owns this diffuse but is not an Advanced skin set"),
    );
}

#[test]
fn a_host_without_the_texture_gets_an_amber_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["a", "b"]);
    let (a, b) = (id_of(&m, "x/a"), id_of(&m, "x/b"));
    share(&mut m, "textures/x/b_wet.png", &a);
    grey(&d.path().join("textures/x"), "b_wet.png");
    m.replan();
    idle(&mut m);
    has_row(
        &m,
        &a,
        Level::Warning,
        &format!("The wet texture borrowed from {b} is not exported by {b};"),
    );
    // Final review M3: the generic borrow row names slot 9 as the card does, not `slot9`.
    has_row(
        &m,
        &a,
        Level::Warning,
        &format!("No file matches Skin wet from {b} (it has none)"),
    );
}

/// Note JN4 (B2-12): c shares the wet slot from b, which shares it from a and has no `_wet` of its own. Clearing b's
/// share passes c on to a, in the same undo step.
#[test]
fn clearing_a_wet_share_in_the_middle_of_a_chain_passes_it_on() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    for s in ["", "_rfaos", "_wet", "_detail_n"] {
        colour(&r, &format!("a{s}.png"));
    }
    for f in ["b.png", "b_rfaos.png", "c.png", "c_rfaos.png"] {
        colour(&r, f);
    }
    let mut m = opened_skin(d.path());
    let (a, b, c) = (id_of(&m, "x/a"), id_of(&m, "x/b"), id_of(&m, "x/c"));
    let (a2, b2, c2) = (a.clone(), b.clone(), c.clone());
    m.edit_docs("t", None, true, move |_, s| {
        s.set_borrow(&b2, 9, Some(&a2));
        s.set_borrow(&c2, 9, Some(&b2));
    });
    idle(&mut m);
    let line = |m: &AppModel, id: &str| {
        m.sets_doc
            .as_ref()
            .unwrap()
            .entries()
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.borrow.get(&9).cloned())
    };
    let before = m.sets_doc.as_ref().unwrap().text();
    let steps = m.history.undo.len();
    m.clear_slot_borrow(&b, 9).unwrap();
    idle(&mut m);
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    assert_eq!(line(&m, &b), None);
    assert_eq!(line(&m, &c), Some(a.clone()));
    assert!(matches!(
        set_views(&m)
            .iter()
            .find(|v| v.id == c)
            .unwrap()
            .slots
            .get(&SlotKind::SkinWet),
        Some(SlotFill::Borrowed { from, .. }) if *from == a
    ));
    m.undo();
    idle(&mut m);
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before);
}

#[test]
fn bad_skin_value_blocks_export() {
    use sdc_gui::model::pbr_export::export_blocks;
    for (key, v, why) in [
        ("Reflectance", json!(0.5), "outside"),
        ("Roughness", json!("x"), "not a number"),
        ("DetailEnabled", json!(1), "not true or false"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = skin_project(d.path(), "textures/x", &["h"]);
        let id = id_of(&m, "x/h");
        m.set_skin_value(&id, key, Some(v));
        idle(&mut m);
        let b = export_blocks(&m);
        let mine: Vec<_> = b.iter().filter(|i| i.set_id == id).collect();
        assert_eq!(mine.len(), 1, "{key}: {b:?}");
        assert!(
            mine[0].text.starts_with(&format!("Skin value {key} is "))
                && mine[0].text.contains(why),
            "{}",
            mine[0].text
        );
        assert!(skin_rows(&m, &id)
            .iter()
            .any(|(l, t)| *l == Level::Blocks && t.contains(key)));
        m.export_clicked();
        assert!(m.review.is_some(), "{key}: Review opens");
        m.export_from_review();
        idle(&mut m);
        assert!(!out(&m, "textures/x/h.csskin.json").exists(), "{key}");
    }
}

#[test]
fn good_skin_values_do_not_block() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_project(d.path(), "textures/x", &["h"]);
    let id = id_of(&m, "x/h");
    m.set_skin_value(&id, "Reflectance", Some(json!(0.1)));
    idle(&mut m);
    assert!(sdc_gui::model::pbr_export::export_blocks(&m).is_empty());
}

#[test]
fn grey_wet_shows_skin_wet_grey_row() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    std::fs::create_dir_all(&r).unwrap();
    for s in ["", "_rfaos", "_detail_n"] {
        colour(&r, &format!("h{s}.png"));
    }
    grey(&r, "h_wet.png");
    let m = opened_skin(d.path());
    assert!(
        problems(&m)
            .iter()
            .any(|p| p.code == Some(engine::codes::Code::SkinWetGrey) && p.level == Level::Warning),
        "{:?}",
        problems(&m)
    );
}

/// Skin sets name the roughness slot's pack an RFAOS (Note HE1, owner): the chip, the rows and the slot menu say so,
/// while a PBR set in the same folder keeps RMAOS.
#[test]
fn an_rfaos_slot_reads_rfaos_everywhere() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    let r = d.path().join("m");
    for f in ["lava.png", "lava_n.png", "lava_rmaos.png"] {
        colour(&r, f);
    }
    m.open_folder(d.path().to_path_buf());
    idle(&mut m);
    let (skin, pbr) = (view(&m, "m/rock01"), view(&m, "m/lava"));
    assert!(skin.skin && !skin.pbr, "{:?}", skin.slots);
    assert!(pbr.pbr, "{:?}", pbr.slots);
    assert_eq!(skin.slot_text(SlotKind::Rmaos), "RFAOS");
    assert_eq!(pbr.slot_text(SlotKind::Rmaos), "RMAOS");
    let (skin_key, pbr_key) = (skin.key.clone(), pbr.key.clone());
    m.select_set(&skin_key);
    let mut h = harness(m);
    h.run();
    // The column's chips: the two skin sets' say RFAOS, the PBR set's and `plain`'s keep RMAOS; the open set's card
    // title (a label) says RFAOS.
    let count = |h: &Harness<'_, AppModel>, role, text: &str| {
        h.query_all_by_role_and_label(role, text).count()
    };
    // A chip with docked helpers is named "<letter>, <file>, filled by <helpers>" (Note HN).
    let chips = |h: &Harness<'_, AppModel>, text: &str| {
        h.query_all_by_role(Role::Button)
            .filter(|n| {
                let name = n.accesskit_node().label().unwrap_or_default();
                name == text || name.starts_with(&format!("{text}, "))
            })
            .count()
    };
    assert_eq!(chips(&h, "RFAOS"), 2);
    assert_eq!(chips(&h, "RMAOS"), 2);
    assert_eq!(count(&h, Role::Label, "RFAOS"), 1);
    assert_eq!(count(&h, Role::Label, "RMAOS"), 0);
    h.query_all_by_role_and_label(Role::Button, "RFAOS")
        .next()
        .unwrap()
        .click_secondary();
    h.run();
    h.get_by_label("Slot 6: RFAOS");
    h.key_press(egui::Key::Escape);
    h.state_mut().select_set(&pbr_key);
    h.run();
    assert_eq!(count(&h, Role::Label, "RFAOS"), 0);
    assert_eq!(count(&h, Role::Label, "RMAOS"), 1);
}
/// A skin set that borrows the host's `_rfaos` reads RFAOS too.
#[test]
fn a_borrowed_rfaos_reads_rfaos() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    share(&mut m, "m/rock02_rfaos.png", "m/rock01");
    let v = view(&m, "m/rock01");
    assert!(matches!(
        v.slots.get(&SlotKind::Rmaos),
        Some(SlotFill::Borrowed { .. })
    ));
    assert_eq!(v.slot_text(SlotKind::Rmaos), "RFAOS");
}
