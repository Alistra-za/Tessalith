//! Note GN: the Meshes view's Advanced Skin card (preview-only RFAOS / wetness picks and a wet amount slider).
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use modscan::store::{ModRow, NifRow, ShapeView};
use sdc_gui::model::meshes::skin_preview::{SkinMap, SkinPick};
use sdc_gui::model::meshes::MeshesModel;
use sdc_gui::model::viewport3d::{FileSource, MeshSpec};
use std::collections::HashMap;
use std::sync::Arc;

fn harness(m: MeshesModel) -> Harness<'static, MeshesModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 900.0))
        .build_ui_state(
            |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            m,
        );
    h
}

fn shape(block: u32, name: &str, shader_type: u32) -> ShapeView {
    ShapeView {
        block,
        name: Some(name.into()),
        kind: "BSTriShape".into(),
        shader_kind: 1,
        shader_type: Some(shader_type),
        slsf1: Some(0x8000_0101),
        slsf2: Some(0x21),
        textures: vec![
            Some("textures/a/body.dds".into()),
            Some("textures/a/body_msn.dds".into()),
        ],
        raw: vec![None; 2],
        alpha_flags: None,
        alpha_threshold: None,
        params: None,
        skinned: true,
        vertex_desc: None,
        num_vertices: Some(120),
        num_triangles: Some(80),
        index3d: Some(block),
    }
}

/// One LE mesh (nothing loads into the 3D view) with a default, a FaceGen and a FaceGen RGB tint shape.
fn model() -> MeshesModel {
    let mut m = MeshesModel::empty();
    m.mods = vec![ModRow {
        id: 1,
        name: "A".into(),
        kind: 1,
        priority: 0,
        derived: false,
        nifs: 1,
    }];
    m.selected_mod = Some(1);
    m.nifs = Arc::new(vec![NifRow {
        copy_id: 7,
        path: "meshes/x.nif".into(),
        wins: true,
        overridden_by: None,
        n_copies: 1,
        derived: false,
        le_mesh: true,
        problem: None,
        patched_in_game: false,
    }]);
    m.selected_nif = Some(7);
    m.shapes = vec![
        shape(3, "Hair", 0),
        shape(4, "Head", 4),
        shape(5, "Body", 5),
    ];
    m.shapes_col = true;
    m
}

#[test]
fn the_card_is_under_face_tint_and_skin_tint_shapes_only() {
    let mut h = harness(model());
    h.run();
    assert_eq!(
        h.query_all_by_label("Advanced Skin preview").count(),
        2,
        "types 4 and 5, not type 0"
    );
    h.get_by_label("Wet amount of block 4");
    h.get_by_label("Wet amount of block 5");
    assert!(h.query_by_label("Wet amount of block 3").is_none());
    h.get_by_label("Browse for the RFAOS of block 5");
    h.get_by_label("Browse for the Wetness map of block 4");
    // Auto until something is picked: no "back to Auto" button.
    assert!(h.query_by_label("RFAOS of block 5: back to Auto").is_none());
}

/// The renderer caches by key, so a file written again or the same path in another export folder is a new key; the
/// card still names the path alone.
#[test]
fn a_project_pick_of_a_changed_file_is_a_new_texture() {
    let dir = tempfile::tempdir().unwrap();
    let rel = "textures/a/body_wet.dds";
    let folder = |name: &str| {
        let tex = dir.path().join(name).join("textures").join("a");
        std::fs::create_dir_all(&tex).unwrap();
        std::fs::write(tex.join("body_wet.dds"), b"dds").unwrap();
        dir.path().join(name)
    };
    let (a, b) = (folder("a"), folder("b"));
    let mut m = model();
    let pick = |m: &mut MeshesModel, root: &std::path::Path| {
        m.nif_export_root = Some(root.to_path_buf());
        m.set_skin_map(5, SkinMap::Wetness, Some(SkinPick::Project(rel.into())))
            .unwrap();
        m.skin_entry(5).unwrap().preview.wet_map.clone().unwrap()
    };
    let first = pick(&mut m, &a);
    assert_eq!(pick(&mut m, &a), first, "the same file");
    std::fs::write(a.join(rel), b"dds, exported again").unwrap();
    let second = pick(&mut m, &a);
    assert_ne!(second, first, "written again");
    let other = pick(&mut m, &b);
    assert!(other != second && other != first, "another folder: {other}");
    let mut h = harness(m);
    h.run();
    h.get_by_label(&format!("Wetness map of block 5: {rel}"));
}

#[test]
fn a_project_pick_shows_and_x_goes_back_to_auto() {
    let dir = tempfile::tempdir().unwrap();
    let tex = dir.path().join("textures").join("a");
    std::fs::create_dir_all(&tex).unwrap();
    std::fs::write(tex.join("body_wet.DDS"), b"dds").unwrap();
    std::fs::write(tex.join("body.png"), b"png").unwrap();
    let mut m = model();
    m.nif_export_root = Some(dir.path().to_path_buf());
    assert_eq!(m.project_textures(), ["textures/a/body_wet.DDS"]);
    m.set_skin_map(
        5,
        SkinMap::Wetness,
        Some(SkinPick::Project("textures/a/body_wet.DDS".into())),
    )
    .unwrap();
    let e = m.skin_entry(5).unwrap();
    assert_eq!(
        e.preview.wet_map.as_deref(),
        Some("project:textures/a/body_wet.DDS")
    );
    assert_eq!(
        e.sources,
        [(
            "project:textures/a/body_wet.DDS".to_string(),
            FileSource::Loose(tex.join("body_wet.DDS"))
        )]
    );
    let mut h = harness(m);
    h.run();
    h.get_by_label("Wetness map of block 5: textures/a/body_wet.DDS");
    h.get_by_label("Wetness map of block 5: back to Auto")
        .click();
    h.run();
    assert!(
        h.state().skin_entry(5).is_none(),
        "Auto and dry: the shape as loaded"
    );
    h.get_by_label("Wetness map of block 5: Auto");
}

/// A model over a real scan of mod A (x.nif, textures/old.dds) with `model()`'s shapes and selection on top.
fn scanned_model() -> (tempfile::TempDir, MeshesModel) {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    let game = r.join("Game");
    std::fs::create_dir_all(game.join("Data")).unwrap();
    std::fs::write(
        r.join("ModOrganizer.ini"),
        format!(
            "[General]\ngamePath=@ByteArray({})\nselected_profile=@ByteArray(Default)\n",
            game.display().to_string().replace('\\', "\\\\")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(r.join("overwrite")).unwrap();
    std::fs::create_dir_all(r.join("profiles/Default")).unwrap();
    std::fs::write(r.join("profiles/Default/modlist.txt"), "+A\n").unwrap();
    std::fs::write(
        r.join("profiles/Default/settings.ini"),
        "[General]\nLocalSettings=true\n",
    )
    .unwrap();
    std::fs::create_dir_all(r.join("mods/A/meshes")).unwrap();
    std::fs::create_dir_all(r.join("mods/A/textures")).unwrap();
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../nif/tests/fixtures/TestNifFile_Skinned_SE.nif"
        ),
        r.join("mods/A/meshes/x.nif"),
    )
    .unwrap();
    std::fs::write(r.join("mods/A/textures/old.dds"), b"dds").unwrap();
    let mut m = MeshesModel::new(
        Some(r.join("scan.db")),
        sdc_gui::settings::MeshesSettings::default(),
    );
    m.procs = sdc_gui::model::meshes::no_procs;
    m.activate_with(None);
    m.use_instance(r.to_path_buf(), "Default".into());
    rescan(&mut m);
    let a = m.mods.iter().find(|x| x.name == "A").unwrap().id;
    m.select_mod(a);
    let c = m.nifs[0].copy_id;
    m.select_nif(c);
    m.shapes = vec![shape(5, "Body", 5)];
    m.shapes_col = true;
    (d, m)
}

/// A completed scan, waited for with its row read.
fn rescan(m: &mut MeshesModel) {
    m.request_scan();
    assert!(m.take_request());
    m.start();
    let t = std::time::Instant::now();
    m.poll();
    while m.scanning() || m.rows_loading() {
        assert!(t.elapsed().as_secs() < 60, "scan did not end");
        std::thread::sleep(std::time::Duration::from_millis(10));
        m.poll();
    }
    assert_eq!(m.error, None);
}

/// Note IW6: the skin card's Browse list follows the scan, not only the filter text.
#[test]
fn the_skin_card_browse_shows_a_texture_a_rescan_added() {
    let (d, m) = scanned_model();
    let mut h = harness(m);
    h.run();
    let browse = "Browse for the RFAOS of block 5";
    h.get_by_label(browse).click();
    h.run();
    h.get_by_label_contains("old.dds");
    h.get_by_label(browse).click(); // closed
    h.run();
    std::fs::write(d.path().join("mods/A/textures/added.dds"), b"dds").unwrap();
    let before = h.state().scan_rev();
    rescan(h.state_mut());
    assert_eq!(h.state().scan_rev(), before + 1, "a completed scan");
    h.state_mut().shapes = vec![shape(5, "Body", 5)]; // the reload read the file's own shapes
    h.run();
    h.get_by_label(browse).click();
    h.run();
    h.get_by_label_contains("added.dds");
}

/// Note IW6: the walk stops at `limit + 1` names, so the caller sees the list was cut; the names are sorted.
#[test]
fn the_project_walk_holds_one_past_the_limit_sorted() {
    let dir = tempfile::tempdir().unwrap();
    for n in ["e", "c", "a", "d", "b"] {
        std::fs::write(dir.path().join(format!("{n}.dds")), b"dds").unwrap();
    }
    let got = sdc_gui::model::meshes::skin_preview::dds_under(dir.path(), 3);
    assert_eq!(got.len(), 4, "limit + 1: more than the limit were found");
    assert!(got.windows(2).all(|w| w[0] < w[1]), "sorted: {got:?}");
    let all = sdc_gui::model::meshes::skin_preview::dds_under(dir.path(), 5);
    assert_eq!(all, ["a.dds", "b.dds", "c.dds", "d.dds", "e.dds"]);
    // The walk meets the root's z.dds before the nested file whatever order the filesystem lists names in.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("a")).unwrap();
    std::fs::write(dir.path().join("z.dds"), b"dds").unwrap();
    std::fs::write(dir.path().join("a").join("first.dds"), b"dds").unwrap();
    let got = sdc_gui::model::meshes::skin_preview::dds_under(dir.path(), 5);
    assert_eq!(got, ["a/first.dds", "z.dds"]);
}

/// What the Browse popup's project part is fed: the export root, the 10 s bucket, the list `make` returns, the query.
struct Probe {
    root: Option<String>,
    bucket: usize,
    list: Vec<String>,
    q: String,
}

fn probe(list: Vec<String>, q: &str) -> Harness<'static, Probe> {
    let p = Probe {
        root: Some("R".into()),
        bucket: 0,
        list,
        q: q.to_string(),
    };
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .build_ui_state(
            |ui, p: &mut Probe| {
                let list = &p.list;
                sdc_gui::ui::meshes::project_browse(ui, p.root.as_deref(), p.bucket, &p.q, || {
                    list.clone()
                });
            },
            p,
        )
}

/// The Browse popup's project part over a list of `n` names `t/00000.dds`, filtered by `q`; the labels it draws.
fn project_part(n: usize, q: &str) -> Harness<'static, Probe> {
    let list: Vec<String> = (0..n).map(|i| format!("t/{i:05}.dds")).collect();
    let mut h = probe(list, q);
    h.run();
    h
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// H04: an open skin Browse over the 20,000-path list with a query that matches nothing filters once, not per frame.
#[test]
fn a_settled_project_browse_makes_no_filter_pass() {
    let before = sdc_gui::ui::meshes::project_filters();
    let mut h = project_part(20_000, "nomatch");
    h.get_by_label("No exported DDS matches.");
    assert_eq!(
        sdc_gui::ui::meshes::project_filters() - before,
        1,
        "one pass"
    );
    h.run_steps(5);
    assert_eq!(
        sdc_gui::ui::meshes::project_filters() - before,
        1,
        "settled frames filter again"
    );
}

/// D3, expiry (Note GN2): the next 10 s bucket reads the list again; a same-length list at the unchanged query shows
/// its own rows (the key is the list's generation, not its length).
#[test]
fn an_expired_project_list_is_filtered_again_even_at_the_same_length() {
    let mut h = probe(names(&["t/red1.dds", "t/blue.dds", "t/red2.dds"]), "red");
    h.run();
    h.get_by_label("t/red1.dds");
    h.get_by_label("t/red2.dds");
    let before = sdc_gui::ui::meshes::project_filters();
    let s = h.state_mut();
    s.list = names(&["t/blue.dds", "t/red3.dds", "t/blue2.dds"]);
    s.bucket = 1;
    h.run();
    h.get_by_label("t/red3.dds");
    assert!(h.query_by_label("t/red1.dds").is_none(), "the old list");
    assert!(h.query_by_label("t/blue.dds").is_none(), "an old index");
    assert_eq!(sdc_gui::ui::meshes::project_filters() - before, 1);
}

/// D3, root switch: another export root at the same bucket and query lists the new root's files.
#[test]
fn a_project_root_switch_replaces_the_list() {
    let mut h = probe(names(&["t/red1.dds", "t/blue.dds", "t/red2.dds"]), "red");
    h.run();
    h.get_by_label("t/red1.dds");
    let s = h.state_mut();
    s.list = names(&["t/blue.dds", "t/red3.dds", "t/blue2.dds"]);
    s.root = Some("Other".into());
    h.run();
    h.get_by_label("t/red3.dds");
    assert!(
        h.query_by_label("t/red1.dds").is_none(),
        "the old root's list"
    );
}

/// D3, the query: a new query at the same list filters again.
#[test]
fn a_new_project_query_filters_again() {
    let mut h = probe(names(&["t/red1.dds", "t/blue.dds"]), "red");
    h.run();
    h.get_by_label("t/red1.dds");
    h.state_mut().q = "blue".into();
    h.run();
    h.get_by_label("t/blue.dds");
    assert!(h.query_by_label("t/red1.dds").is_none());
}

/// Note IW6: a cut list says so above its rows, and an empty result of a cut list says so too, even for a query that
/// only the one name past the limit would match (it is not listed).
#[test]
fn the_cut_hint_is_drawn_above_rows_and_in_place_of_the_empty_line() {
    const HINT: &str =
        "Only the first 20,000 files are listed; the rest of the folder is not searched.";
    let h = project_part(20_001, "t/0000");
    h.get_by_label(HINT);
    h.get_by_label("t/00001.dds");
    let h = project_part(20_001, "t/20000");
    h.get_by_label(HINT);
    assert!(h.query_by_label("t/20000.dds").is_none(), "past the limit");
    assert!(h.query_by_label("No exported DDS matches.").is_none());
    let h = project_part(20_000, "t/20000");
    h.get_by_label("No exported DDS matches.");
    assert!(h.query_by_label(HINT).is_none(), "not cut");
    let h = project_part(20_000, "t/0000");
    assert!(h.query_by_label(HINT).is_none());
}

#[test]
fn the_cut_hint_shows_only_past_the_limit() {
    use sdc_gui::model::meshes::skin_preview::project_cut_hint;
    assert_eq!(
        project_cut_hint(20_001),
        Some("Only the first 20,000 files are listed; the rest of the folder is not searched.")
    );
    assert_eq!(project_cut_hint(20_000), None);
}

#[test]
fn a_mod_pick_not_in_the_scan_changes_nothing() {
    let mut m = model();
    let e = m.set_skin_map(
        4,
        SkinMap::Rfaos,
        Some(SkinPick::Mod(r"a\head_rfaos.dds".into())),
    );
    assert!(e.is_err());
    assert!(m.skin_entry(4).is_none());
}

/// The render thread applies the picks to the loaded shape, applies them again after a reload of the same model, and
/// drops them for another model (WARP, stand-in shaders).
#[test]
fn the_render_thread_applies_the_picks_and_keeps_them_across_a_reload() {
    use nif::material::{MaterialState, SkinPreview};
    use render3d::ShapeId;
    use sdc_gui::model::viewport3d::{Content, SkinEntry, Viewport3d};
    use std::time::{Duration, Instant};
    let standin = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../render3d/tests/fixtures/standin"
    ));
    let cache = tempfile::tempdir().unwrap();
    let mut v = Viewport3d::new();
    v.use_shader_folder(standin);
    v.cache_dir = Some(cache.path().to_path_buf());
    let mut mat = MaterialState::builtin_default();
    mat.shader_type = 5;
    // DO_ALPHA_TEST: the stand-in's pixel permutation compiles.
    mat.alpha = Some(nif::props::Alpha {
        flags: 0x200,
        threshold: 0,
    });
    let content = |key: u64| {
        Some(Content::Builtin {
            key,
            shape: render3d::builtin::Builtin::Sphere,
            material: mat.clone(),
            textures: Arc::new(HashMap::new()),
        })
    };
    let wait = |v: &mut Viewport3d, wet: f32| {
        let t = Instant::now();
        while v.shapes.first().map(|s| s.material.skin().wet) != Some(wet) {
            v.poll();
            v.request_frame(64, 64);
            assert!(t.elapsed().as_secs() < 60, "stuck, wanted wet {wet}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    v.set_content(content(1), false);
    wait(&mut v, 0.0);
    let entry = SkinEntry {
        preview: SkinPreview {
            wet: 0.5,
            ..Default::default()
        },
        sources: vec![],
    };
    v.set_skin_preview(ShapeId(0), Some(entry));
    wait(&mut v, 0.5);
    // The same model reloaded (an edit's new bytes): the picks are applied again.
    v.set_content(content(2), true);
    v.request_frame(64, 64);
    v.shapes.clear();
    wait(&mut v, 0.5);
    // Another model: none.
    v.set_content(content(3), false);
    assert!(v.skin_preview(ShapeId(0)).is_none());
    wait(&mut v, 0.0);
}

#[test]
fn the_wet_amount_is_kept_per_shape_and_another_mesh_resets_every_pick() {
    let mut m = model();
    m.set_skin_wet(4, 0.5);
    m.set_skin_wet(5, 2.0);
    assert_eq!(m.skin_entry(4).unwrap().preview.wet, 0.5);
    assert_eq!(m.skin_entry(5).unwrap().preview.wet, 1.0, "clamped");
    m.set_skin_wet(4, 0.0);
    assert!(m.skin_entry(4).is_none(), "back to the shape as loaded");
    m.v3.set_mesh(Some(MeshSpec {
        key: 8,
        nif: FileSource::Loose("other.nif".into()),
        textures: HashMap::new(),
        le_mesh: false,
        head_part: false,
        txst: Default::default(),
    }));
    assert!(m.skin_entry(5).is_none(), "picks reset with another mesh");
}

/// The scan holds the path as text, so a pick under a folder with a letter outside ASCII is found.
#[test]
fn a_mod_pick_outside_ascii_is_found_in_the_scan() {
    let (d, mut m) = scanned_model();
    let dir = d.path().join("mods/A/textures/häuser");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("wall.dds"), b"dds").unwrap();
    rescan(&mut m);
    m.shapes = vec![shape(5, "Body", 5)];
    let pick = SkinPick::Mod("textures/häuser/wall.dds".into());
    m.set_skin_map(5, SkinMap::Rfaos, Some(pick)).unwrap();
    assert_eq!(
        m.skin_entry(5).unwrap().preview.rfaos.as_deref(),
        Some("textures/häuser/wall.dds")
    );
}

/// A scan database that cannot be read is not the same as a texture that is not in the scan.
#[test]
fn a_store_error_under_a_skin_pick_is_said() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("scan.db");
    drop(modscan::store::Store::open(&db).unwrap());
    let mut m = MeshesModel::new(Some(db.clone()), Default::default());
    m.activate_with(None);
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("DROP TABLE tex_winner")
        .unwrap();
    let err = m
        .set_skin_map(
            4,
            SkinMap::Rfaos,
            Some(SkinPick::Mod("textures/a/x.dds".into())),
        )
        .unwrap_err();
    assert!(err.starts_with("Scan database:"), "{err}");
}

/// Note OE1: the Wet box takes typed text when it is left, and not when Esc left it.
#[test]
fn a_typed_wet_amount_is_taken_on_enter_and_dropped_on_escape() {
    use eframe::egui::{self, accesskit::Role};
    for (end, wet) in [(egui::Key::Enter, 0.5), (egui::Key::Escape, 0.0)] {
        let mut h = harness(model());
        h.run();
        // The sliders' value boxes, in block order.
        h.query_all_by_role(Role::SpinButton)
            .next()
            .expect("the number box")
            .focus();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.event(egui::Event::Text("0.5".into()));
        h.run_steps(1);
        h.key_press(end);
        h.run_steps(4);
        let got = h.state().skin_entry(4).map_or(0.0, |e| e.preview.wet);
        assert_eq!(got, wet, "{end:?}");
    }
}

/// Each card's Browse keeps its own rows of the project list: switching between them filters nothing again.
#[test]
fn each_browse_popup_keeps_its_own_hits() {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .build_ui(|ui| {
            for (salt, q) in [("a", "one"), ("b", "two")] {
                ui.push_id(salt, |ui| {
                    sdc_gui::ui::meshes::project_browse(ui, Some("R"), 0, q, || {
                        names(&["one.dds", "two.dds"])
                    });
                });
            }
        });
    h.run();
    let before = sdc_gui::ui::meshes::project_filters();
    h.run_steps(3);
    assert_eq!(sdc_gui::ui::meshes::project_filters(), before);
}

const CUT: &str = "The first 200 matches; type more to narrow them.";

/// Exactly the limit is the whole list: only one more says it was cut.
#[test]
fn the_project_part_says_only_when_it_is_cut() {
    for (n, cut) in [(199, false), (200, false), (201, true)] {
        let h = project_part(n, "");
        assert_eq!(h.query_by_label(CUT).is_some(), cut, "{n}");
        assert_eq!(
            h.query_all_by_label_contains(".dds").count(),
            n.min(200),
            "{n}"
        );
    }
}

/// The mod list's half of the Browse popup, the same; `old.dds` is the fixture's own.
#[test]
fn the_mod_list_part_says_only_when_it_is_cut() {
    for (n, cut) in [(199, false), (200, false), (201, true)] {
        let (d, mut m) = scanned_model();
        for i in 1..n {
            std::fs::write(
                d.path().join(format!("mods/A/textures/t{i:05}.dds")),
                b"dds",
            )
            .unwrap();
        }
        rescan(&mut m);
        m.shapes = vec![shape(5, "Body", 5)];
        let mut h = harness(m);
        h.run();
        h.get_by_label("Browse for the RFAOS of block 5").click();
        h.run();
        h.get_by_label_contains("old.dds");
        assert_eq!(h.query_by_label(CUT).is_some(), cut, "{n}");
        assert_eq!(
            h.query_all_by_label_contains("textures/t0").count(),
            // `old.dds` sorts first and takes one of the rows.
            n.min(200) - 1,
            "{n}"
        );
    }
}
