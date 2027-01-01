//! Complex grass in the GUI (design `2026-10-12-complex-grass-design.md`, rulings R1, R12).
use engine::config::{Subtype, Target};
use sdc_gui::ui::settings_panel::{offered_groups, subtype_groups};

/// DECISIONS X3 (2026-10-13): outside a grass context no picker offers complex grass on any target (Note FC10); it
/// is grouped with the packed maps.
#[test]
fn pickers_never_offer_complex_grass() {
    for (t, want) in [(Target::Cs, false), (Target::Vanilla, false)] {
        let listed = offered_groups(t, false)
            .into_iter()
            .any(|(_, m)| m.contains(&Subtype::ComplexGrass));
        assert_eq!(listed, want, "{t:?}");
    }
    let groups = subtype_groups(|_| true);
    let (heading, _) = groups
        .iter()
        .find(|(_, m)| m.contains(&Subtype::ComplexGrass))
        .unwrap();
    assert_eq!(*heading, "Packed and data");
}

use crate::support;
use sdc_gui::model::bottom::{TAG_AS_GRASS_HOVER, TAG_AS_GRASS_HOVER_UNREAD};
use std::time::Duration;

/// A `w` x `2w` grass PNG (as the engine tests' `grass`): top colour with cutout dots, bottom unit normals, alpha 12.
pub(crate) fn grass_png(path: &std::path::Path, w: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::ImageBuffer::from_fn(w, 2 * w, |x, y| {
        if y < w {
            image::Rgba([
                64u8,
                128,
                38,
                if (x * 7 + y * 13) % 10 < 3 { 255 } else { 0 },
            ])
        } else {
            let t = (x as f32 / w as f32 - 0.5) * 0.8;
            let c = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u8;
            image::Rgba([c(t.sin()), 128, c(t.cos()), 12])
        }
    })
    .save(path)
    .unwrap();
}

/// A temp scan DB holding one GRAS record whose model `meshes/plants/tundra.nif` uses `tex` in slot 0. NIF rows go
/// through the store API; the scanner's plugin rows are written as the scanner would (schema v4).
fn gras_db(dir: &std::path::Path, tex: &str) -> std::path::PathBuf {
    use modscan::store::{CopyResult, OriginSpec, Store, KIND_MOD};
    let p = dir.join("scan.db");
    let mut s = Store::open(&p).unwrap();
    s.begin_scan().unwrap();
    let o = s
        .upsert_origin(&OriginSpec {
            kind: KIND_MOD,
            name: "Grass".into(),
            root: dir.join("mods/Grass").to_string_lossy().into_owned(),
            parent: None,
            priority: 0,
            derived_by: None,
            derived_state: None,
        })
        .unwrap();
    let mesh = "meshes/plants/tundra.nif";
    let scan = nif::scan::NifScan {
        bsver: 100,
        le_mesh: false,
        shapes: vec![support::lighting_shape(3, "Grass", &[tex])],
        problems: vec![],
        index3d: Default::default(),
        textures: vec![],
    };
    let id = s
        .upsert_copy(mesh, o, 1, 1, CopyResult::Scanned(scan))
        .unwrap();
    let pid = s.path_ids(&[mesh]).unwrap()[0];
    s.set_winners(&[(pid, (id, 1))].into_iter().collect(), &Default::default())
        .unwrap();
    let c = s.conn();
    c.execute(
        "INSERT INTO plugin (id, name, path, size, mtime, lo_index, light, flags, masters_json)
         VALUES (1, 'Skyrim.esm', 'Skyrim.esm', 1, 1, 0, 0, 1, '[]')",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO rec (formid, local, plugin_id, sig, edid, owner_ok) VALUES (2561, 2561, 1, 'GRAS', 'Tundra', 1)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO rec_winner (formid, plugin_id, n_overrides) VALUES (2561, 1, 0)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO model_ref (formid, local, plugin_id, slot, path_id) VALUES (2561, 2561, 1, 0, ?1)",
        [pid],
    )
    .unwrap();
    p
}

/// Design §5 end to end in the model: the scan names the texture as a GRAS diffuse, the next plan tags it.
#[test]
fn a_gras_diffuse_from_the_scan_db_is_tagged_after_the_plan() {
    let d = tempfile::tempdir().unwrap();
    grass_png(&d.path().join("textures/plants/g.png"), 32);
    let mut m = support::opened(d.path());
    m.accept = engine::policy::AcceptSuggestions::High;
    let key = "plants/g.png";
    let subtype = |m: &sdc_gui::model::AppModel| {
        m.items
            .iter()
            .find(|i| i.key == key)
            .and_then(|i| i.job.as_ref())
            .map(|j| j.profile.subtype)
    };
    assert_ne!(
        subtype(&m),
        Some(Subtype::ComplexGrass),
        "no scan DB, no tag"
    );
    let dbdir = tempfile::tempdir().unwrap();
    m.scan_db = Some(gras_db(dbdir.path(), r"textures\plants\g.dds"));
    m.replan();
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not finish"
    );
    assert_eq!(
        m.gras_diffuses,
        ["textures/plants/g".to_string()].into_iter().collect()
    );
    assert_eq!(m.request().unwrap().gras_diffuses, m.gras_diffuses);
    assert_eq!(subtype(&m), Some(Subtype::ComplexGrass));
}

/// 2026-10-13: a tagged grass file is one Diffuse-slot card, filled, and the set auto-picks the complex_grass shader.
#[test]
fn a_grass_set_shows_one_filled_card_under_the_complex_grass_shader() {
    use sdc_gui::model::sets::{set_views, slot_row, SlotFill};
    let d = tempfile::tempdir().unwrap();
    grass_png(&d.path().join("textures/plants/g.png"), 32);
    let mut m = support::opened(d.path());
    m.accept = engine::policy::AcceptSuggestions::High;
    let dbdir = tempfile::tempdir().unwrap();
    m.scan_db = Some(gras_db(dbdir.path(), r"textures\plants\g.dds"));
    m.replan();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let v = set_views(&m)
        .into_iter()
        .find(|v| v.members.iter().any(|k| k == "plants/g.png"))
        .expect("the grass set");
    assert_eq!(
        v.shader.as_ref().map(|p| p.shader.clone()),
        Some(engine::shader::Shader::ComplexGrass.into())
    );
    let row = slot_row(v.shader.as_ref(), &v.slots);
    assert_eq!(row.len(), 1, "{row:?}");
    assert!(row[0].usable && matches!(row[0].fill, SlotFill::Own { .. }));
}

/// 2026-10-13: the set shader drives the sub-type. complex_grass with no written type (a project from before Note PW)
/// locks the member's Sub-type row; another pick writes the type and frees the row, and Auto returns the ordinary one.
#[test]
fn the_set_shader_makes_the_member_complex_grass_and_locks_it() {
    use engine::shader::Shader;
    use sdc_gui::model::{fields::field_views, sets::set_views};
    let d = tempfile::tempdir().unwrap();
    grass_png(&d.path().join("textures/plants/g.png"), 32);
    let mut m = support::opened(d.path());
    let set = set_views(&m)
        .into_iter()
        .find(|v| v.members.iter().any(|k| k == "plants/g.png"))
        .expect("the set")
        .id;
    let row = |m: &sdc_gui::model::AppModel| {
        let job = m
            .items
            .iter()
            .find(|i| i.key == "plants/g.png")
            .and_then(|i| i.job.clone())
            .expect("job");
        let v = field_views(m.target, &job)
            .into_iter()
            .find(|f| f.field == "subtype")
            .unwrap();
        (job.profile.subtype, v.lock)
    };
    assert_ne!(row(&m).0, Subtype::ComplexGrass);
    m.edit_docs("t", None, true, |_, s| {
        s.set_shader(&set, Some(Shader::ComplexGrass.into()))
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    let (st, lock) = row(&m);
    assert_eq!(st, Subtype::ComplexGrass);
    assert!(
        lock.is_some_and(|l| l.contains("Complex grass")),
        "{lock:?}"
    );
    m.set_shader(&set, Some(Shader::Landscape.into()));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(row(&m), (Subtype::LandscapeDiffuse, None));
    m.set_shader(&set, None);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(row(&m).1, None);
    assert_ne!(row(&m).0, Subtype::ComplexGrass);
}

/// A hand-tagged complex_grass file (old `[files]` entry) keeps an editable row; no picker lists it unless it is
/// the current value.
#[test]
fn a_hand_tag_stays_editable_and_pickers_list_complex_grass_only_as_the_current_value() {
    use sdc_gui::model::fields::field_views;
    let d = tempfile::tempdir().unwrap();
    grass_png(&d.path().join("textures/plants/g.png"), 32);
    let mut m = support::opened(d.path());
    m.set_field(
        "plants/g.png",
        "subtype",
        serde_json::json!("complex_grass"),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    let job = m
        .items
        .iter()
        .find(|i| i.key == "plants/g.png")
        .and_then(|i| i.job.clone())
        .unwrap();
    assert_eq!(job.profile.subtype, Subtype::ComplexGrass);
    let v = field_views(m.target, &job)
        .into_iter()
        .find(|f| f.field == "subtype")
        .unwrap();
    assert_eq!(v.lock, None);
    for t in [Target::Cs, Target::Vanilla] {
        assert!(offered_groups(t, false)
            .iter()
            .all(|(_, m)| !m.contains(&Subtype::ComplexGrass)));
    }
}

/// Task 9 review I2 (Z11): a sub-type change no step caused (the scan DB names the file a GRAS diffuse) clears an
/// explicit encoding complex grass does not allow in its own "Encoding follows type" step; the last user step is
/// left as it was.
#[test]
fn a_scan_vote_retype_cleans_up_in_its_own_step() {
    use engine::config::{ColorTag, Format};
    let d = tempfile::tempdir().unwrap();
    grass_png(&d.path().join("textures/plants/g.png"), 32);
    let mut m = support::opened(d.path());
    // Allowed on the diffuse it is now (Note JG2), not on complex grass (BC7 linear only).
    m.set_format("plants/g.png", Format::Bc3, ColorTag::Unorm);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let mut last = m.history.undo.last().cloned().expect("a step");
    // Accepted from the scan's plan on: a High type accepted before it would be recorded, and a recorded type is the
    // project's, which the scan does not re-type (Note FC1, R1/R5): under accept High from the open this path cannot occur.
    m.accept = engine::policy::AcceptSuggestions::High;
    let dbdir = tempfile::tempdir().unwrap();
    m.scan_db = Some(gras_db(dbdir.path(), r"textures\plants\g.dds"));
    m.replan();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let p = m.project.as_ref().unwrap();
    assert_eq!(p.file_value("plants/g.png", "format"), None);
    let n = m.history.undo.len();
    assert_eq!(
        p.file_value("plants/g.png", "subtype"),
        Some(serde_json::json!("complex_grass"))
    );
    assert_eq!(
        p.file_value("plants/g.png", "alpha.policy"),
        Some(serde_json::json!("remove"))
    );
    assert_eq!(m.history.undo[n - 1].label, "Encoding follows type");
    let writes = [
        ("landscape/leaf.png", "subtype", "landscape_diffuse"),
        ("landscape/odd.png", "subtype", "landscape_diffuse"),
        ("landscape/rock01.png", "subtype", "landscape_diffuse"),
        ("landscape/rock01_normal.png", "subtype", "pbr_normal"),
        ("plants/g.png", "subtype", "complex_grass"),
        ("plants/g.png", "alpha.policy", "remove"),
    ]
    .map(|(key, field, value)| sdc_gui::project::AutoWrite {
        key: key.into(),
        table: key.into(),
        field,
        value: serde_json::json!(value),
        only_if: None,
    });
    for snapshot in [&mut last.before, &mut last.after] {
        snapshot.sdc_toml = sdc_gui::project::apply_auto(&snapshot.sdc_toml, &writes);
        snapshot
            .project
            .push_str("auto_normal = { \"landscape/rock01_normal.png\" = \"pbr_normal\" }\n");
    }
    assert_eq!(m.history.undo[n - 2], last);
}

/// Note FC1: with the scan database there at the first plan (accept High, as the app), the mesh vote's sub-type is
/// what gets recorded: the landscape colour map of a PBR grass set is written as `pbr_albedo`, not
/// `landscape_diffuse`.
#[test]
fn a_mesh_vote_at_the_first_plan_is_what_gets_recorded() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for (name, px) in [
        ("g.png", [64u8, 128, 38]),
        ("g_n.png", [128, 128, 255]),
        ("g_rmaos.png", [128, 0, 255]),
    ] {
        let p = root.join("landscape/grass").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(16, 16, |_, _| image::Rgb(px))
            .save(p)
            .unwrap();
    }
    let dbdir = tempfile::tempdir().unwrap();
    let db = gras_db(dbdir.path(), r"textures\landscape\grass\g.dds");
    modscan::store::Store::open(&db)
        .unwrap()
        .conn()
        .execute("UPDATE shape SET slsf2 = 8388608", [])
        .unwrap();
    let mut m = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        },
        None,
        support::session(),
    );
    assert_eq!(m.accept, engine::policy::AcceptSuggestions::High);
    m.scan_db = Some(db);
    m.open_folder(root);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let p = m.project.as_ref().unwrap();
    assert_eq!(
        p.file_value("landscape/grass/g.png", "subtype"),
        Some(serde_json::json!("pbr_albedo"))
    );
}

/// PBR grass design §4.2, R5: a TruePBR GRAS shape is evidence for pbr_grass, and none for complex grass.
#[test]
fn a_pbr_set_whose_albedo_a_truepbr_gras_shape_uses_picks_pbr_grass() {
    use engine::shader::{AutoRule, Shader, ShaderOrigin};
    let d = tempfile::tempdir().unwrap();
    for (name, px) in [
        ("g.png", [64u8, 128, 38]),
        ("g_n.png", [128, 128, 255]),
        ("g_rmaos.png", [128, 0, 255]),
    ] {
        let p = d.path().join("textures/plants").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(16, 16, |_, _| image::Rgb(px))
            .save(p)
            .unwrap();
    }
    let mut m = support::opened(d.path());
    m.accept = engine::policy::AcceptSuggestions::High;
    let dbdir = tempfile::tempdir().unwrap();
    let db = gras_db(dbdir.path(), r"textures\plants\g.dds");
    modscan::store::Store::open(&db)
        .unwrap()
        .conn()
        .execute("UPDATE shape SET slsf2 = 8388608", [])
        .unwrap();
    m.scan_db = Some(db);
    m.replan();
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not finish"
    );
    assert!(
        m.gras_diffuses.is_empty(),
        "a TruePBR shape is no complex-grass evidence"
    );
    assert_eq!(
        m.gras_all_diffuses,
        ["textures/plants/g".to_string()].into_iter().collect()
    );
    assert_eq!(m.request().unwrap().gras_all_diffuses, m.gras_all_diffuses);
    let v = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "plants/g")
        .expect("the plants/g set");
    let p = v.shader.expect("a shader pick");
    assert_eq!(
        (p.shader, p.provenance),
        (
            Shader::PbrGrass.into(),
            ShaderOrigin::Auto(AutoRule::PbrGrass)
        )
    );
}

/// The hover of the `Tag as grass` row in Problems.
fn grass_hover(m: &sdc_gui::model::AppModel) -> String {
    let rows = sdc_gui::model::bottom::problems(m);
    let row = rows
        .iter()
        .find(|p| p.text.starts_with("Looks like complex grass"))
        .unwrap_or_else(|| panic!("premise: {rows:?}"));
    row.detail.clone().unwrap_or_default()
}

/// The hover of the `Tag as grass` row names no absent grass record when the scan did not read the plugins.
#[test]
fn tag_as_grass_claims_no_missing_record_after_a_cancelled_plugin_pass() {
    let d = tempfile::tempdir().unwrap();
    grass_png(&d.path().join("textures/plants/g.png"), 32);
    let mut m = support::opened(d.path());
    let inst = crate::target_mod::esm_instance();
    m.scan_db = Some(crate::target_mod::cancelled_plugin_scan(inst.path()));
    m.poll();
    assert_eq!(grass_hover(&m), TAG_AS_GRASS_HOVER_UNREAD);
}

/// Another window's cancelled scan: the hover follows the store, as the CS card does.
#[test]
fn tag_as_grass_follows_another_windows_cancelled_plugin_pass() {
    let d = tempfile::tempdir().unwrap();
    grass_png(&d.path().join("textures/plants/g.png"), 32);
    let mut m = support::opened(d.path());
    let inst = crate::target_mod::esm_instance();
    let off = std::sync::atomic::AtomicBool::new(false);
    crate::target_mod::run_scan(inst.path(), &off, &|_| {});
    let db = inst.path().join("scan.db");
    m.scan_db = Some(db.clone());
    m.set_known(sdc_gui::model::known_paths::read(&db).unwrap());
    m.poll();
    assert_eq!(grass_hover(&m), TAG_AS_GRASS_HOVER, "premise");
    crate::target_mod::cancelled_plugin_scan(inst.path());
    m.poll();
    assert_eq!(grass_hover(&m), TAG_AS_GRASS_HOVER_UNREAD);
}

/// NB-11: a second window opened while the scan is incomplete reads its evidence again, once, when another window's
/// scan is whole, so the warning does not go away before the picks are right.
#[test]
fn a_second_window_reads_the_evidence_again_after_another_windows_full_scan() {
    use engine::shader::Shader;
    use sdc_gui::model::bottom::problems;
    let d = tempfile::tempdir().unwrap();
    let plants = d.path().join("textures/plants");
    std::fs::create_dir_all(&plants).unwrap();
    for (name, px) in [
        ("g.png", [64u8, 128, 38]),
        ("g_n.png", [128, 128, 255]),
        ("g_rmaos.png", [128, 0, 255]),
        ("h.png", [90, 90, 90]),
    ] {
        image::ImageBuffer::from_fn(16, 16, |_, _| image::Rgb(px))
            .save(plants.join(name))
            .unwrap();
    }
    let dbdir = tempfile::tempdir().unwrap();
    let db = gras_db(dbdir.path(), r"textures\plants\g.dds");
    // What another window's scan commits, checkpointed so that the file's stamp moves.
    let commit = |sql: &str| {
        let s = modscan::store::Store::open(&db).unwrap();
        s.conn().execute(sql, []).unwrap();
        s.conn()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
    };
    commit("UPDATE shape SET slsf2 = 8388608");
    // A scan stopped before it enabled its origins again.
    commit("UPDATE origin SET enabled = 0");

    let mut m = support::opened(d.path());
    m.accept = engine::policy::AcceptSuggestions::High;
    m.scan_db = Some(db.clone());
    m.poll();
    m.replan();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let set = |m: &sdc_gui::model::AppModel, id: &str| {
        sdc_gui::model::sets::set_views(m)
            .into_iter()
            .find(|v| v.id == id)
            .expect("the set")
    };
    let pick = |m: &sdc_gui::model::AppModel, id: &str| set(m, id).shader.map(|p| p.shader.clone());
    m.set_shader(&set(&m, "plants/h").id, Some(Shader::Pbr.into()));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let warned = |m: &sdc_gui::model::AppModel| {
        problems(m).iter().any(|p| {
            p.text
                .starts_with("The latest mod scan has no complete results")
        })
    };
    assert!(warned(&m), "premise");
    assert_eq!(pick(&m, "plants/g"), Some(Shader::Pbr.into()), "premise");
    let undo = m.history.undo.len();

    commit("UPDATE origin SET enabled = 1");
    m.poll();
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.poll();
    assert!(!warned(&m));
    assert_eq!(pick(&m, "plants/g"), Some(Shader::PbrGrass.into()));
    assert_eq!(
        pick(&m, "plants/h"),
        Some(Shader::Pbr.into()),
        "the hand pick stays"
    );
    assert_eq!(m.history.undo.len(), undo, "no undo step lost or added");

    let until = std::time::Instant::now() + Duration::from_secs(10);
    while m.known.textures.is_empty() && std::time::Instant::now() < until {
        m.poll();
        std::thread::yield_now();
    }
    assert!(m.known.textures.contains_key("textures/plants/g.dds"));

    // A later checkpoint changes which model wins without another unread frame.
    commit("DELETE FROM model_ref");
    m.poll();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m.gras_all_diffuses.is_empty(), "the later winner counts");
    assert_eq!(pick(&m, "plants/g"), Some(Shader::Pbr.into()));
}

#[test]
fn a_new_scan_does_not_disprove_grass_while_the_old_plan_is_shown() {
    let d = tempfile::tempdir().unwrap();
    grass_png(&d.path().join("textures/plants/g.png"), 32);
    let mut m = support::opened(d.path());
    let dir = tempfile::tempdir().unwrap();
    let db = gras_db(dir.path(), r"textures\plants\g.dds");
    let store = modscan::store::Store::open(&db).unwrap();
    let enable = |on: bool| {
        store
            .conn()
            .execute("UPDATE origin SET enabled = ?1", [on])
            .unwrap();
        store
            .conn()
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
    };
    enable(false);
    m.scan_db = Some(db.clone());
    m.set_known(sdc_gui::model::known_paths::read(&db).unwrap());
    m.poll();
    m.replan();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(grass_hover(&m), TAG_AS_GRASS_HOVER_UNREAD);
    enable(true);
    m.poll();
    assert_eq!(grass_hover(&m), TAG_AS_GRASS_HOVER_UNREAD);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m.gras_all_diffuses.contains("textures/plants/g"));
}
