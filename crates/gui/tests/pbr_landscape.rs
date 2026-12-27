//! Note BM: the PBR Landscape shader in the GUI: the card, the PGPatcher box, the badge, the Advanced records panel
//! and an old project's export.
use crate::support;
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::shader::{AutoRule, Shader, ShaderOrigin};
use sdc_gui::model::cs_pbr::set_key;
use sdc_gui::model::cs_pbr::{Kind, SetFacts, Statics, PGP_BOX, PGP_BOX_UNAVAILABLE};
use sdc_gui::model::sets::{
    badge_text, set_views, SetView, BADGE_PBR_LANDSCAPE, BADGE_PBR_LANDSCAPE_NONE,
    BADGE_PBR_LANDSCAPE_PGP, BADGE_PBR_LANDSCAPE_PGP_ONLY,
};
use sdc_gui::model::AppModel;
use sdc_gui::ui::cs_pbr::{CARD, HIDDEN_ROWS, SECTION};
use std::time::Duration;

const ID: &str = "landscape/rock01";

fn view(m: &AppModel) -> SetView {
    set_views(m).into_iter().find(|v| v.id == ID).unwrap()
}

fn settle(m: &mut AppModel) {
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not finish"
    );
}

fn tall(mut model: AppModel) -> Harness<'static, AppModel> {
    let key = view(&model).key;
    model.select_set(&key);
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 2400.0))
        .build_ui_state(
            |ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model),
            model,
        );
    h
}

fn has(h: &Harness<'static, AppModel>, s: &str) -> bool {
    h.query_all_by_label_contains(s).next().is_some()
}

/// Layout v2 A5: the card's pill shows the kind; the badge is its hover.
fn pill_says(h: &mut Harness<'static, AppModel>, s: &str) -> bool {
    h.ctx.global_style_mut(|st| {
        st.interaction.tooltip_delay = 0.0;
        st.interaction.show_tooltips_only_when_still = false;
    });
    let pill = h
        .query_all_by_label("PBR Landscape")
        .find(|n| support::in_sets_column(h, n.rect()))
        .expect("the card's pill")
        .rect()
        .center();
    h.hover_at(pill);
    h.run();
    h.run();
    has(h, s)
}

/// The fixture's rock01 is a PBR set under `textures/landscape/`: auto PBR Landscape, card shown, records panel not.
/// The first card edit creates the block and, with no scan, changes neither the box nor the badge (Note BM6).
#[test]
fn a_pbr_landscape_set_gets_the_card_and_edits_write_the_blocks_with_undo() {
    let d = tempfile::tempdir().unwrap();
    let m = support::pbr_opened(d.path());
    let p = view(&m).shader.unwrap();
    assert_eq!(
        (p.shader, p.provenance),
        (
            Shader::PbrLandscape,
            ShaderOrigin::Auto(AutoRule::PbrLandscape)
        )
    );
    assert_eq!(badge_text(&m, &view(&m)), BADGE_PBR_LANDSCAPE_PGP_ONLY);
    let mut h = tall(m);
    h.run();
    assert!(has(&h, CARD));
    assert!(!has(&h, SECTION), "no second editor of the same blocks");
    assert!(has(&h, "PBR texture set"));
    assert!(has(&h, "Add PBR material object"));
    assert!(box_on(&h));
    // The texture set shows before it exists; the first field edit creates it.
    assert!(h.state().cs_block(ID, Kind::Txst).is_none());
    // The PGPatcher panel below has its own "Roughness scale"; the card's row comes first.
    h.query_all_by_label("Roughness scale")
        .next()
        .unwrap()
        .click();
    h.run();
    let b = h.state().cs_block(ID, Kind::Txst).expect("block made");
    assert_eq!(b.values["roughnessScale"], serde_json::json!(1.0));
    assert!(box_on(&h), "no scan: the entry stays");
    assert_eq!(
        badge_text(h.state(), &view(h.state())),
        BADGE_PBR_LANDSCAPE_PGP_ONLY
    );
    h.get_by_label("Add PBR material object").click();
    h.run();
    assert!(h.state().cs_block(ID, Kind::Mato).is_some());
    h.state_mut().undo();
    settle(h.state_mut());
    assert!(h.state().cs_block(ID, Kind::Mato).is_none(), "one step");
    h.state_mut().undo();
    settle(h.state_mut());
    assert!(h.state().cs_block(ID, Kind::Txst).is_none());
}

fn box_on(h: &Harness<'static, AppModel>) -> bool {
    h.get_by_label(PGP_BOX).accesskit_node().toggled()
        == Some(eframe::egui::accesskit::Toggled::True)
}

/// The box stores statics; with a scan, auto follows it; the badge says what is written (review I2).
#[test]
fn the_pgpatcher_box_stores_statics_and_drives_the_badge() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.set_cs_edids(ID, Kind::Txst, &["LandscapeRock01".into()]);
    settle(&mut m);
    // CS records and, with no scan, the PGPatcher entry.
    assert_eq!(badge_text(&m, &view(&m)), BADGE_PBR_LANDSCAPE_PGP);
    let mut h = tall(m);
    h.run();
    assert!(has(&h, "No scan yet"));
    assert!(box_on(&h));
    let st = |h: &Harness<'static, AppModel>| h.state().cs_block(ID, Kind::Txst).unwrap().statics;
    h.get_by_label(PGP_BOX).click();
    h.run();
    assert_eq!(st(&h), Statics::Never);
    assert_eq!(badge_text(h.state(), &view(h.state())), BADGE_PBR_LANDSCAPE);
    assert!(pill_says(&mut h, BADGE_PBR_LANDSCAPE));
    h.get_by_label(PGP_BOX).click();
    h.run();
    assert_eq!(st(&h), Statics::Always);
    assert_eq!(
        badge_text(h.state(), &view(h.state())),
        BADGE_PBR_LANDSCAPE_PGP
    );
    h.get_by_label("Back to auto").click();
    h.run();
    assert_eq!(st(&h), Statics::Auto);
    // A scan that finds no mesh using the diffuse yet: auto still writes the entry (Note HL6).
    let key = set_key(&view(h.state())).unwrap();
    h.state().cs_pbr.facts.borrow_mut().insert(
        key,
        Ok(SetFacts {
            txst_edids: vec![],
            statics: vec![],
        }),
    );
    h.run();
    assert!(box_on(&h));
    assert_eq!(
        badge_text(h.state(), &view(h.state())),
        BADGE_PBR_LANDSCAPE_PGP
    );
}

/// Review I2: a PBR Landscape set whose colour map is a landscape diffuse has no PGPatcher entry: the box is off and
/// says why, and the badge claims no JSON.
#[test]
fn a_landscape_diffuse_albedo_gets_no_pgpatcher_entry() {
    use engine::config::Subtype;
    use sdc_gui::model::Answer;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.decide(
        "landscape/rock01.png",
        Answer::Subtype(Subtype::LandscapeDiffuse),
    );
    settle(&mut m);
    let v = view(&m);
    assert_eq!(v.shader.as_ref().unwrap().shader, Shader::PbrLandscape);
    assert!(!v.pbr);
    assert_eq!(badge_text(&m, &v), BADGE_PBR_LANDSCAPE_NONE);
    let mut h = tall(m);
    h.run();
    assert!(!box_on(&h));
    assert!(h.get_by_label(PGP_BOX).accesskit_node().is_disabled());
    assert!(has(&h, PGP_BOX_UNAVAILABLE));
}

/// Owner: rows CS's landscape shader does not read are hidden while the box is off, shown while it is on, and a
/// hidden row with a value stays visible.
#[test]
fn rows_landscape_does_not_read_hide_while_the_box_is_off() {
    let d = tempfile::tempdir().unwrap();
    let m = support::pbr_opened(d.path());
    let mut h = tall(m);
    h.run();
    assert!(box_on(&h));
    assert!(has(&h, "Coat strength") && has(&h, "Fuzz weight"));
    assert!(!has(&h, HIDDEN_ROWS));
    h.get_by_label(PGP_BOX).click();
    h.run();
    assert!(!box_on(&h));
    assert!(!has(&h, "Coat strength") && !has(&h, "Subsurface opacity"));
    assert!(has(&h, "Roughness scale") && has(&h, "Glint parameters"));
    assert!(has(&h, &format!("9 {HIDDEN_ROWS}")));
    h.state_mut()
        .set_cs_value(ID, Kind::Txst, "coatStrength", Some(serde_json::json!(0.5)));
    h.run();
    assert!(has(&h, "Coat strength"), "a valued row is never hidden");
    assert!(has(&h, &format!("8 {HIDDEN_ROWS}")));
}

fn glint(m: &AppModel, kind: Kind) -> Option<serde_json::Value> {
    m.cs_block(ID, kind)
        .and_then(|b| b.values.get("glintParameters").cloned())
}

/// Note BM16: a Shared-section edit writes the texture set and the material object in one undo step.
#[test]
fn a_shared_edit_writes_every_block_with_one_undo() {
    let d = tempfile::tempdir().unwrap();
    let mut h = tall(support::pbr_opened(d.path()));
    h.run();
    h.get_by_label("Add PBR material object").click();
    h.run();
    assert!(has(&h, "Glint parameters: shared (above)"));
    // The Shared section comes first in the card (the PGPatcher panel below has its own glint rows).
    h.query_all_by_label("Glint parameters")
        .next()
        .unwrap()
        .click();
    h.run();
    let on = Some(serde_json::json!({"enabled": true}));
    assert_eq!(glint(h.state(), Kind::Txst), on);
    assert_eq!(glint(h.state(), Kind::Mato), on);
    h.state_mut().undo();
    settle(h.state_mut());
    assert_eq!(glint(h.state(), Kind::Txst), None);
    assert_eq!(glint(h.state(), Kind::Mato), None, "one step for both");
}

/// Note BM16: Unsync keeps the material object's own value through shared edits; Sync takes the shared one again;
/// the `unsynced` list never reaches the CS JSON.
#[test]
fn an_unsynced_material_object_keeps_its_own_value() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.add_mato_synced(ID);
    m.set_shared_value(ID, "glintParameters", Some(json!({"enabled": true})));
    m.set_cs_edids(ID, Kind::Mato, &["MyMato".into()]);
    settle(&mut m);
    let mut h = tall(m);
    h.run();
    h.get_by_label("Unsync").click();
    h.run();
    assert_eq!(
        h.state().cs_block(ID, Kind::Mato).unwrap().unsynced,
        ["glintParameters"]
    );
    h.state_mut()
        .set_shared_value(ID, "glintParameters.screenSpaceScale", Some(json!(2.5)));
    h.run();
    assert_eq!(
        glint(h.state(), Kind::Txst),
        Some(json!({"enabled": true, "screenSpaceScale": 2.5}))
    );
    assert_eq!(glint(h.state(), Kind::Mato), Some(json!({"enabled": true})));
    let files = sdc_gui::model::cs_pbr_export::prepare(h.state())
        .unwrap()
        .files;
    assert!(
        files.iter().all(|(_, t)| !t.contains("unsynced")),
        "{files:?}"
    );
    h.get_by_label("Sync Glint parameters").click();
    h.run();
    assert_eq!(glint(h.state(), Kind::Mato), glint(h.state(), Kind::Txst));
    assert!(h
        .state()
        .cs_block(ID, Kind::Mato)
        .unwrap()
        .unsynced
        .is_empty());
    assert!(has(&h, "Glint parameters: shared (above)"));
    h.state_mut().undo();
    settle(h.state_mut());
    assert_eq!(glint(h.state(), Kind::Mato), Some(json!({"enabled": true})));
}

/// Note BM16: blocks that already differ (an older project) load as unsynced and keep their values.
#[test]
fn differing_blocks_load_as_unsynced() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.set_cs_value(
        ID,
        Kind::Txst,
        "glintParameters",
        Some(json!({"enabled": true})),
    );
    m.set_cs_value(
        ID,
        Kind::Mato,
        "glintParameters",
        Some(json!({"enabled": false})),
    );
    settle(&mut m);
    let mut h = tall(m);
    h.run();
    assert!(has(&h, "Sync Glint parameters"));
    assert!(!has(&h, "Glint parameters: shared (above)"));
    assert_eq!(
        glint(h.state(), Kind::Mato),
        Some(json!({"enabled": false}))
    );
    assert_eq!(glint(h.state(), Kind::Txst), Some(json!({"enabled": true})));
}

/// Note HC5 (owner's screenshot): a lone `_f` picks the PBR shader, so its pill must not say vanilla. On Community
/// Shaders it is a JSON set (HL5), so the pill says "PBR → JSON".
#[test]
fn a_pbr_pick_without_a_pbr_albedo_is_not_called_vanilla() {
    use sdc_gui::model::sets::kind_text;
    let d = tempfile::tempdir().unwrap();
    let root = support::mod_folder(d.path());
    // Outside `landscape`: there the pick is PBR Landscape, and the pill says so.
    let r = root.join("armor");
    std::fs::create_dir_all(&r).unwrap();
    std::fs::copy(root.join("landscape/rock01.png"), r.join("lonely_f.png")).unwrap();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(d.path().join("export")),
        ..Default::default()
    };
    let mut m = sdc_gui::model::AppModel::new(settings, None, support::session());
    m.accept = engine::policy::AcceptSuggestions::High;
    m.open_folder(root);
    settle(&mut m);
    let v = set_views(&m)
        .into_iter()
        .find(|v| v.members.iter().any(|k| k.ends_with("lonely_f.png")))
        .expect("the lone _f's set");
    assert!(sdc_gui::model::also::is_pbr_set(&v), "{:?}", v.shader);
    assert!(!v.pbr, "no albedo, so no prefix owner");
    assert!(v.json, "Note HL5: a PBR pick writes JSON on CS");
    assert_eq!(kind_text(&m, &v), "PBR → JSON");
    assert!(!badge_text(&m, &v).contains("no JSON"));
    // A set the shader pick calls vanilla still says so.
    let mut other = v.clone();
    other.shader = None;
    other.json = false;
    assert_eq!(kind_text(&m, &other), "vanilla");
}

/// A plain PBR set keeps the collapsed "Advanced: CS PBR records" panel and no card.
#[test]
fn a_plain_pbr_set_still_reaches_the_advanced_records_panel() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.set_shader(ID, Some(Shader::Pbr));
    m.add_cs_block(ID, Kind::Txst); // explicit pbr beats the block
    settle(&mut m);
    assert_eq!(badge_text(&m, &view(&m)), "PBR → JSON");
    let mut h = tall(m);
    h.run();
    assert!(!has(&h, CARD));
    assert!(!has(&h, "Add PBR material object"), "collapsed");
    h.get_by_label(SECTION).click();
    h.run();
    assert!(has(&h, "Add PBR material object"));
    assert!(has(&h, "PGPatcher entry for statics:"));
}

/// An old project (a texture-set block, no shader key) loads as PBR Landscape and exports the same CS and PGPatcher
/// files as when the set is PBR.
#[test]
fn an_old_project_with_a_texture_set_block_exports_the_same_files() {
    use sdc_gui::model::{cs_pbr_export, pbr_export};
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.apply_cs_template(ID, Kind::Txst, "LandscapeMountainSlab")
        .unwrap();
    m.set_cs_statics(ID, Statics::Always);
    settle(&mut m);
    assert_eq!(view(&m).shader.unwrap().shader, Shader::PbrLandscape);
    let files = |m: &AppModel| {
        (
            cs_pbr_export::prepare(m).unwrap().files,
            pbr_export::prepare(m).map(|p| format!("{p:?}")),
        )
    };
    let landscape = files(&m);
    assert!(!landscape.0.is_empty());
    assert!(landscape.1.is_some());
    m.set_shader(ID, Some(Shader::Pbr));
    settle(&mut m);
    assert_eq!(view(&m).shader.unwrap().shader, Shader::Pbr);
    assert_eq!(files(&m), landscape);
}

/// Note BM: renders the PBR Landscape card (a template, EDIDs and a material object filled in) to
/// `SDC_PBR_LANDSCAPE_PNG` for the owner. Needs a GPU: `cargo test -p sdc-gui --test it pbr_landscape:: -- --ignored`.
#[test]
#[ignore = "needs a GPU; SDC_PBR_LANDSCAPE_PNG names the output file"]
fn render_the_card() {
    let out =
        std::env::var("SDC_PBR_LANDSCAPE_PNG").unwrap_or_else(|_| "pbr-landscape-card.png".into());
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.apply_cs_template(ID, Kind::Txst, "LandscapeMountainSlab")
        .unwrap();
    m.add_mato_synced(ID);
    m.set_cs_edids(ID, Kind::Mato, &["MyLandscapeMATO".into()]);
    settle(&mut m);
    let key = view(&m).key;
    m.select_set(&key);
    let scale = 1.5;
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1440.0, 2400.0))
        .with_pixels_per_point(scale)
        .wgpu()
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run_steps(6);
    // The set card's kind pill (layout v2 A5) reads the same; the editor's card is the right-most node.
    let top = h
        .query_all_by_label(CARD)
        .map(|n| n.rect())
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("the PBR Landscape card");
    let bottom = h
        .query_all_by_label("Add EDID")
        .map(|n| n.rect().bottom())
        .fold(top.bottom(), f32::max);
    let img = h.render().expect("render");
    let px = |v: f32| (v * scale).max(0.0) as u32;
    let x0 = px(top.left() - 12.0);
    let y0 = px(top.top() - 8.0);
    let crop = image::imageops::crop_imm(
        &img,
        x0,
        y0,
        img.width() - x0,
        (px(bottom + 60.0)).min(img.height()) - y0,
    )
    .to_image();
    crop.save(&out).expect("save png");
}

/// Note BM16: Sync replaces the material object's value: a glint number only it holds goes too, from the file CS reads.
#[test]
fn sync_drops_a_glint_number_the_texture_set_lacks() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.add_mato_synced(ID);
    m.set_shared_value(ID, "glintParameters", Some(json!({"enabled": true})));
    m.set_cs_edids(ID, Kind::Mato, &["MyMato".into()]);
    settle(&mut m);
    let mut h = tall(m);
    h.run();
    h.get_by_label("Unsync").click();
    h.run();
    h.state_mut().set_cs_value(
        ID,
        Kind::Mato,
        "glintParameters.screenSpaceScale",
        Some(json!(2.5)),
    );
    h.run();
    let own = Some(json!({"enabled": true, "screenSpaceScale": 2.5}));
    assert_eq!(glint(h.state(), Kind::Mato), own, "premise");
    h.get_by_label("Sync Glint parameters").click();
    h.run();
    assert_eq!(glint(h.state(), Kind::Mato), Some(json!({"enabled": true})));
    assert!(has(&h, "Glint parameters: shared (above)"));
    let files = sdc_gui::model::cs_pbr_export::prepare(h.state())
        .unwrap()
        .files;
    let (_, mato) = files.iter().find(|(p, _)| p.contains("MyMato")).unwrap();
    assert!(!mato.contains("screenSpaceScale"), "{mato}");
    h.state_mut().undo();
    settle(h.state_mut());
    assert_eq!(glint(h.state(), Kind::Mato), own, "one undo step");
}

/// Note HL6: a scan that finds no mesh keeps a PBR Landscape set's entry, and the line under the box says so.
#[test]
fn the_box_without_a_scan_does_not_say_the_entry_will_be_dropped() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.add_cs_block(ID, Kind::Txst);
    settle(&mut m);
    let mut h = tall(m);
    h.run();
    assert!(has(&h, "stays written after a scan"), "no such line");
    assert!(!has(&h, "until a scan finds no mesh"));
}

/// Note RS6, BM16: Sync changes the glint members Community Shaders reads; the user's own text stays.
#[test]
fn sync_keeps_the_hand_written_members_and_comments() {
    use sdc_gui::model::cs_pbr::mato_synced;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    let toml = format!(
        "[[sets]]\nid = \"{ID}\"\n\n[sets.cs_txst]\nedids = []\n\n[sets.cs_txst.glintParameters]\nenabled = true\n\n\
         [sets.cs_mato]\nedids = [\"MyMato\"]\nunsynced = [\"glintParameters\"]\n\n[sets.cs_mato.glintParameters]\n\
         enabled = true\nscreenSpaceScale = 2.5 # measured for this material\nmyNote = \"keep this\"\n"
    );
    std::fs::write(d.path().join("sdc-project.toml"), toml).unwrap();
    m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(d.path()));
    let before = m.sets_doc.as_ref().unwrap().text();
    m.set_mato_synced(ID, "glintParameters", true);
    let text = m.sets_doc.as_ref().unwrap().text();
    assert!(text.contains("myNote = \"keep this\""), "{text}");
    assert!(text.contains("# measured for this material"), "{text}");
    assert!(!text.contains("screenSpaceScale = 2.5"), "{text}");
    let txst = m.cs_block(ID, Kind::Txst);
    let mato = m.cs_block(ID, Kind::Mato).unwrap();
    assert!(
        mato_synced(txst.as_ref(), &mato, "glintParameters"),
        "{mato:?}"
    );
    let files = sdc_gui::model::cs_pbr_export::prepare(&m).unwrap().files;
    let (_, out) = files.iter().find(|(p, _)| p.contains("MyMato")).unwrap();
    assert!(
        out.contains("enabled") && !out.contains("screenSpaceScale"),
        "{out}"
    );
    m.undo();
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before);
}

/// Note HL6: a scan that finds no mesh keeps the entry, so no line asks it to find one.
#[test]
fn neither_no_scan_line_asks_for_a_mesh_to_be_found() {
    use sdc_gui::model::cs_pbr::{statics_text, StaticsStatus};
    let text = statics_text(&StaticsStatus::NoScan("No scan.".into()));
    assert!(!text.contains("finds meshes"), "{text}");
    assert!(
        text.contains("No PGPatcher entry is written until"),
        "{text}"
    );
}

/// Saved `sdc-project.toml` after `text` is put there and opened.
fn project_with(m: &mut AppModel, d: &std::path::Path, text: &str) {
    std::fs::write(d.join("sdc-project.toml"), text).unwrap();
    m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(d));
}

fn saved_text(m: &mut AppModel, d: &std::path::Path) -> String {
    m.save().unwrap();
    std::fs::read_to_string(d.join("sdc-project.toml")).unwrap()
}

/// Note RS6: the last `unsynced` entry goes, and the comments at it stay.
#[test]
fn sync_keeps_the_comments_of_the_unsynced_list() {
    for list in [
        "unsynced = [\"glintParameters\"] # until winter",
        "\"unsynced\" = [\n    # until winter\n    \"glintParameters\",\n]",
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::pbr_opened(d.path());
        let toml = format!(
            "[[sets]]\nid = \"{ID}\"\n\n[sets.cs_txst.glintParameters]\nenabled = true\n\n\
             [sets.cs_mato]\nedids = [\"MyMato\"]\n{list}\n\n[sets.cs_mato.glintParameters]\nenabled = false\n"
        );
        project_with(&mut m, d.path(), &toml);
        let before = saved_text(&mut m, d.path());
        m.set_mato_synced(ID, "glintParameters", true);
        let after = saved_text(&mut m, d.path());
        assert!(after.contains("# until winter"), "{after}");
        assert!(!after.contains("unsynced"), "{after}");
        m.undo();
        assert_eq!(saved_text(&mut m, d.path()), before);
        m.redo();
        assert_eq!(saved_text(&mut m, d.path()), after);
    }
}
