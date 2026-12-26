//! Item 9 (Task 12): "Open in Textures" on a Meshes-view texture path that is in the open folder.
use crate::support;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use modscan::store::{NifRow, ShapeView};
use sdc_gui::model::meshes::MeshesModel;
use sdc_gui::model::Selection;
use support::*;

const PATH: &str = "textures/landscape/leaf.dds";
const OUTSIDE: &str = "textures/other/rock.dds";

fn shape() -> ShapeView {
    ShapeView {
        block: 4,
        name: Some("Body".into()),
        kind: "BSTriShape".into(),
        shader_kind: 1,
        shader_type: Some(1),
        slsf1: None,
        slsf2: None,
        textures: vec![Some(PATH.into()), Some(OUTSIDE.into())],
        raw: vec![None; 2],
        alpha_flags: None,
        alpha_threshold: None,
        params: None,
        skinned: false,
        vertex_desc: None,
        num_vertices: None,
        num_triangles: None,
        index3d: Some(0),
    }
}

fn meshes() -> MeshesModel {
    let mut m = MeshesModel::empty();
    m.nifs = std::sync::Arc::new(vec![NifRow {
        copy_id: 7,
        path: "meshes/x.nif".into(),
        wins: true,
        overridden_by: None,
        n_copies: 1,
        derived: false,
        le_mesh: false,
        problem: None,
        patched_in_game: false,
    }]);
    m.selected_nif = Some(7);
    m.shapes = vec![shape()];
    m.shapes_col = true;
    m
}

#[test]
fn only_a_path_in_the_open_folder_has_the_button_and_a_click_asks_for_it() {
    let mut m = meshes();
    m.folder_items
        .insert(PATH.to_string(), "landscape/leaf.png".to_string());
    // The users list of a texture names it too.
    m.tex_users = Some((PATH.to_string(), vec![]));
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 800.0))
        .build_ui_state(
            |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            m,
        );
    h.run();
    assert_eq!(h.query_all_by_label("Open in Textures").count(), 2);
    h.query_all_by_label("Open in Textures")
        .next()
        .unwrap()
        .click();
    h.run();
    assert_eq!(
        h.state().open_in_textures.as_deref(),
        Some("landscape/leaf.png")
    );
}

fn report(paths: &[&str]) -> Option<render3d::LoadReport> {
    Some(render3d::LoadReport {
        missing_textures: paths.iter().map(|p| p.to_string()).collect(),
        ..Default::default()
    })
}

/// Both 3D panels, in `route_3d`'s order.
fn panels(app: &mut sdc_gui::app::SdcApp) -> [&mut sdc_gui::model::viewport3d::Viewport3d; 2] {
    [&mut app.meshes.v3, &mut app.state.set3d.v3]
}

#[test]
fn missing_links_follow_the_items_and_the_list() {
    use sdc_gui::app::SdcApp;
    use sdc_gui::model::nav::ITEM_LOOKUPS;
    const NONE: &str = "textures/none.dds";
    // The same length as NONE, so a key made of the list's length cannot tell them apart.
    const NONF: &str = "textures/nonf.dds";
    let leaf = || Some("landscape/leaf.png".to_string());
    let links = |app: &mut SdcApp| panels(app).map(|v| v.missing_items.clone());
    let d = tempfile::tempdir().unwrap();
    let mut app = SdcApp::new(opened(d.path()));
    let ctx = eframe::egui::Context::default();
    // The panels list the same paths in another order, so each keeps its own key.
    let [a, b] = panels(&mut app);
    a.report = report(&[PATH, NONE]);
    b.report = report(&[NONE, PATH]);
    app.route_3d(&ctx);
    assert_eq!(links(&mut app), [vec![leaf(), None], vec![None, leaf()]]);
    let before = ITEM_LOOKUPS.get();
    app.route_3d(&ctx);
    app.route_3d(&ctx);
    assert_eq!(
        ITEM_LOOKUPS.get(),
        before,
        "an unchanged frame looked paths up"
    );
    let mut extra = app.model.item("landscape/leaf.png").unwrap().clone();
    extra.key = "other/none.png".into();
    extra.job.as_mut().unwrap().game_path = NONE.into();
    app.model.items.push(extra);
    app.model.invalidate_views();
    app.route_3d(&ctx);
    let other = || Some("other/none.png".to_string());
    assert_eq!(
        links(&mut app),
        [vec![leaf(), other()], vec![other(), leaf()]]
    );
    // The item count stays; only its key changes.
    app.model
        .items
        .iter_mut()
        .find(|i| i.key == "other/none.png")
        .unwrap()
        .key = "third/none.png".into();
    app.model.invalidate_views();
    app.route_3d(&ctx);
    let third = || Some("third/none.png".to_string());
    assert_eq!(
        links(&mut app),
        [vec![leaf(), third()], vec![third(), leaf()]]
    );
    // One panel's path changes to another of the same length; the other panel's list is as it was.
    let [a, _] = panels(&mut app);
    a.report = report(&[PATH, NONF]);
    app.route_3d(&ctx);
    assert_eq!(links(&mut app), [vec![leaf(), None], vec![third(), leaf()]]);
}

#[test]
fn open_in_textures_switches_the_view_selects_and_reveals_the_texture() {
    use sdc_gui::app::SdcApp;
    let d = tempfile::tempdir().unwrap();
    let mut app = SdcApp::new(opened(d.path()));
    app.meshes.shapes = vec![shape()];
    let ctx = eframe::egui::Context::default();
    sdc_gui::ui::header::set_meshes_view(&ctx, true);
    app.route_3d(&ctx);
    assert_eq!(
        app.meshes.folder_items.get(PATH).map(String::as_str),
        Some("landscape/leaf.png")
    );
    assert!(!app.meshes.folder_items.contains_key(OUTSIDE));
    app.meshes.open_in_textures = Some("landscape/leaf.png".into());
    app.route_3d(&ctx);
    assert!(!sdc_gui::ui::header::meshes_view_active(&ctx));
    assert_eq!(
        app.model.selection,
        Selection::Item("landscape/leaf.png".into())
    );
    assert_eq!(
        app.model.nav.reveal_item.as_deref(),
        Some("landscape/leaf.png")
    );
    assert!(app.meshes.open_in_textures.is_none());
}

/// A DDS kept as it is has no job, but its place in the game is known: a mesh that lists it finds it.
#[test]
fn a_kept_dds_is_found_by_its_game_path() {
    let d = tempfile::tempdir().unwrap();
    // The project folder is the mod folder, so its keys start at `textures`; or `textures` itself; or one inside it.
    for root in ["mod", "mod/textures", "mod/textures/armor"] {
        let d = d.path().join(root.replace('/', "_"));
        bc1_dds(&d.join("mod/textures/armor/plate.dds"));
        bc1_dds(&d.join("mod/textures/armor/other/plate.dds"));
        let m = opened_as_the_app(d.join(root), d.join("export"));
        let found = |p: &str| {
            let k = m.item_for_game_path(p)?;
            assert!(m.item(&k).unwrap().kept_dds());
            Some(k)
        };
        for p in ["textures/armor/plate.dds", r"Textures\Armor\Plate.dds"] {
            let k = found(p).unwrap_or_else(|| panic!("{root}: {p}"));
            assert!(k.ends_with("plate.dds") && !k.contains("other"), "{k}");
        }
        assert_eq!(found("textures/plate.dds"), None, "{root}");
        assert_eq!(found("textures/mor/plate.dds"), None, "{root}");
    }
}

/// Notes BQ8, BF1: a kept DDS is found by its whole game path as the engine reads it. That starts at the first `textures`
/// below the project, so a file in a nested one is another texture, and it folds ASCII letters alone.
#[test]
fn a_kept_dds_is_found_by_the_engines_game_path() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("mod");
    let nested = "textures/a/textures/armor/plate.dds";
    let plain = "textures/armor/plate.dds";
    // The name stays as it is on disk; the exported copy is `boot_n.dds`.
    let normal = "textures/armor/boot_normal.dds";
    for f in [nested, plain, normal, "textures/\u{c9}tain.dds"] {
        bc1_dds(&root.join(f));
    }
    let m = opened_as_the_app(root, d.path().join("export"));
    for f in [plain, nested, normal] {
        assert_eq!(m.item_for_game_path(f).as_deref(), Some(f));
    }
    assert_eq!(
        m.item_for_game_path("Textures/\u{c9}TAIN.dds").as_deref(),
        Some("textures/\u{c9}tain.dds")
    );
}
