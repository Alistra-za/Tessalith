//! M6 Track F3a D2/D4/D5: every bulk command is one undo step and one plan.
use crate::support;
use image::{ImageBuffer, Rgb};
use sdc_gui::model::bulk::{plan_bulk_edit, BulkOp, Change};
use sdc_gui::model::*;
use sdc_gui::settings::GuiSettings;
use serde_json::json;
use std::path::{Path, PathBuf};
use support::idle_long;
use support::*;

const ROCK: &str = "landscape/rock01.png";
const LEAF: &str = "landscape/leaf.png";
const ODD: &str = "landscape/odd.png";
const NORMAL: &str = "landscape/rock01_normal.png";

fn file(m: &AppModel, k: &str, f: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(k, f)
}

fn strings(k: &[&str]) -> Vec<String> {
    k.iter().map(|s| s.to_string()).collect()
}

/// `n` small colour textures under `textures/many`, each its own set.
fn many(dir: &Path, n: usize) -> PathBuf {
    let r = dir.join("textures/many");
    std::fs::create_dir_all(&r).unwrap();
    for i in 0..n {
        ImageBuffer::from_fn(8, 8, |x, y| Rgb([(x * 30) as u8, (y * 30) as u8, i as u8]))
            .save(r.join(format!("t{i:03}.png")))
            .unwrap();
    }
    dir.join("textures")
}

#[test]
fn a_bulk_edit_of_300_textures_is_one_step_and_one_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_as_the_app(many(d.path(), 300), d.path().join("export"));
    m.select_all_visible();
    let keys = m.selected_items();
    assert_eq!(keys.len(), 300);
    let (steps, generation) = (m.history.undo.len(), m.generation());
    m.apply_bulk_edit(&keys, "format", BulkOp::Set(json!("bc1")));
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    assert_eq!(
        m.generation(),
        generation + 1,
        "one plan for the whole edit"
    );
    assert!(keys
        .iter()
        .all(|k| file(&m, k, "format") == Some(json!("bc1"))));
    assert_eq!(
        m.bulk.report.as_deref(),
        Some("Format: written to 300 of 300")
    );
    idle_long(&mut m);
    assert_eq!(m.selected_items().len(), 300, "the selection is kept");
    m.undo();
    assert!(keys.iter().all(|k| file(&m, k, "format").is_none()));
}

/// Two sets, each a diffuse and an `_n`; High suggestions not accepted (as `pbr_members.rs`).
fn two_sets(dir: &Path) -> AppModel {
    let r = dir.join("m");
    std::fs::create_dir_all(&r).unwrap();
    for s in ["rock01", "rock02"] {
        ImageBuffer::from_fn(64, 64, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 90u8]))
            .save(r.join(format!("{s}.png")))
            .unwrap();
        ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 255]))
            .save(r.join(format!("{s}_n.png")))
            .unwrap();
    }
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(dir.to_path_buf());
    idle_long(&mut m);
    m
}

#[test]
fn a_bulk_sub_type_runs_the_pbr_follow_per_set_and_one_undo_restores_both_files() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_sets(d.path());
    let diffuses = strings(&["m/rock01.png", "m/rock02.png"]);
    let normals = ["m/rock01_n.png", "m/rock02_n.png"];
    let steps = m.history.undo.len();
    m.apply_bulk_edit(&diffuses, "subtype", BulkOp::Set(json!("pbr_albedo")));
    assert_eq!(m.history.undo.len(), steps + 1);
    for n in normals {
        assert_eq!(file(&m, n, "subtype"), Some(json!("pbr_normal")), "{n}");
    }
    let mut auto = m.sets_doc.as_ref().unwrap().auto_pbr();
    auto.sort();
    assert_eq!(auto, strings(&normals));
    idle_long(&mut m);
    m.undo();
    for k in diffuses.iter().map(String::as_str).chain(normals) {
        assert_eq!(file(&m, k, "subtype"), None, "{k}");
    }
    assert!(
        m.sets_doc.as_ref().unwrap().auto_pbr().is_empty(),
        "Review Focus 4"
    );
    assert!(m.project.as_ref().unwrap().user_dirty());
    m.reload_documents();
    idle_long(&mut m);
    assert!(!m.unsaved());
}

/// Perf task 4 pin: a bulk Sub-type apply prunes `auto_pbr` entries whose file is gone and keeps live ones, with the
/// members it switches appended in order; a bulk reset reverts them and prunes again.
#[test]
fn a_bulk_sub_type_prunes_gone_auto_pbr_entries_and_keeps_live_ones() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("m")).unwrap();
    ImageBuffer::from_fn(64, 64, |_, _| Rgb([10u8, 20, 30]))
        .save(d.path().join("m/keep.png"))
        .unwrap();
    let mut m = two_sets(d.path());
    let (keep, n1, n2) = ("m/keep.png", "m/rock01_n.png", "m/rock02_n.png");
    let set_auto =
        |m: &mut AppModel, a: &[&str]| m.sets_doc.as_mut().unwrap().set_auto_pbr(&strings(a));
    let auto = |m: &AppModel| m.sets_doc.as_ref().unwrap().auto_pbr();
    set_auto(&mut m, &["m/gone_a.png", keep, "m/gone_b.png"]);
    let diffuses = strings(&["m/rock01.png", "m/rock02.png"]);
    m.apply_bulk_edit(&diffuses, "subtype", BulkOp::Set(json!("pbr_albedo")));
    assert_eq!(auto(&m), strings(&[keep, n1, n2]));
    assert_eq!(file(&m, n1, "subtype"), Some(json!("pbr_normal")));
    assert_eq!(file(&m, n2, "subtype"), Some(json!("pbr_normal")));
    assert_eq!(file(&m, keep, "subtype"), None);
    for k in &diffuses {
        assert_eq!(file(&m, k, "subtype"), Some(json!("pbr_albedo")), "{k}");
    }
    idle_long(&mut m);
    set_auto(&mut m, &[keep, n1, n2, "m/gone_c.png"]);
    m.apply_bulk_edit(&diffuses, "subtype", BulkOp::Clear);
    assert_eq!(auto(&m), strings(&[keep]));
    for k in diffuses.iter().map(String::as_str).chain([n1, n2, keep]) {
        assert_eq!(file(&m, k, "subtype"), None, "{k}");
    }
}

#[test]
fn a_read_only_sdc_toml_makes_every_bulk_write_a_no_op() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(LEAF, "format", json!("bc5"));
    idle_long(&mut m);
    std::fs::write(d.path().join("textures/sdc.toml"), "this is = [not toml").unwrap();
    m.reload_documents();
    idle_long(&mut m);
    assert!(m.project.as_ref().unwrap().read_only());
    let (steps, generation) = (m.history.undo.len(), m.generation());
    let ks = strings(&[ROCK, ODD]);
    m.apply_bulk_edit(&ks, "format", BulkOp::Set(json!("bc5")));
    m.apply_copy_settings(LEAF, &ks, &["format".to_string()]);
    m.reset_all_settings(&ks);
    assert_eq!((m.history.undo.len(), m.generation()), (steps, generation));
    assert_eq!(m.bulk.report, None);
}

#[test]
fn copy_from_active_lists_the_set_fields_and_writes_only_the_ticked_ones() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    // R13: a valid pair for the targets (BC1 linear is not one for a landscape diffuse).
    m.set_field(LEAF, "format", json!("bc7"));
    m.set_field(LEAF, "encoder.effort", json!("veryfast"));
    idle_long(&mut m);
    m.click_item(ROCK, false, false);
    m.click_item(ODD, true, false);
    m.click_item(LEAF, true, false);
    m.open_copy_settings();
    let Some(Dialog::CopySettings { from, to, fields }) = m.dialog.clone() else {
        panic!("expected the copy dialog, got {:?}", m.dialog);
    };
    assert_eq!(from, LEAF);
    assert_eq!(to, strings(&[ROCK, ODD]));
    assert_eq!(
        fields,
        vec![
            ("format".to_string(), true),
            ("encoder.effort".to_string(), true)
        ]
    );
    let steps = m.history.undo.len();
    m.apply_copy_settings(&from, &to, &["format".to_string()]);
    assert_eq!(m.dialog, None);
    assert_eq!(m.history.undo.len(), steps + 1);
    for k in [ROCK, ODD] {
        assert_eq!(file(&m, k, "format"), Some(json!("bc7")), "{k}");
        assert_eq!(file(&m, k, "encoder.effort"), None, "{k}: unticked");
    }
    assert_eq!(m.selected_items().len(), 3, "the selection is kept");
}

#[test]
fn reset_all_removes_the_entries_after_the_confirm_as_one_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(ROCK, "format", json!("bc5"));
    m.set_field(ODD, "encoder.effort", json!("veryfast"));
    idle_long(&mut m);
    m.click_item(ROCK, false, false);
    m.click_item(ODD, true, false);
    m.ask_reset_all();
    assert_eq!(
        m.dialog,
        Some(Dialog::ConfirmResetAll(strings(&[ROCK, ODD])))
    );
    let steps = m.history.undo.len();
    m.reset_all_settings(&strings(&[ROCK, ODD]));
    assert_eq!(m.dialog, None);
    assert_eq!(m.history.undo.len(), steps + 1);
    let keys = m.project.as_ref().unwrap().file_keys();
    assert!(!keys.iter().any(|k| k == ROCK || k == ODD), "{keys:?}");
}

/// R3: acknowledged warnings are decisions, not settings.
#[test]
fn reset_all_keeps_the_acknowledged_warnings() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(ROCK, "format", json!("bc5"));
    m.set_field(ROCK, "allow", json!(["CHAN-NOT-GRAY"]));
    idle_long(&mut m);
    assert_eq!(m.project.as_ref().unwrap().allow(ROCK).len(), 1, "fixture");
    m.reset_all_settings(&strings(&[ROCK]));
    assert_eq!(file(&m, ROCK, "format"), None);
    assert_eq!(
        m.project.as_ref().unwrap().allow(ROCK).len(),
        1,
        "allow kept"
    );
}

#[test]
fn the_report_says_how_many_were_written_and_why_the_rest_were_skipped() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.apply_bulk_edit(
        &strings(&[ROCK, NORMAL]),
        "mips.normal_base",
        BulkOp::Set(json!("keep")),
    );
    assert_eq!(
        m.bulk.report.as_deref(),
        Some("Normal base level: written to 1 of 2; locked on 1 of 2: normal maps only")
    );
    assert_eq!(file(&m, NORMAL, "mips.normal_base"), Some(json!("keep")));
    assert_eq!(file(&m, ROCK, "mips.normal_base"), None);
}

/// R6: a Clear reaches a locked field (a stale `[files]` entry must be removable); a Set does not.
#[test]
fn a_bulk_clear_is_not_blocked_by_a_field_lock() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let ks = strings(&[ROCK, NORMAL]);
    let set = plan_bulk_edit(&m, &ks, "mips.normal_base", &BulkOp::Set(json!("keep")));
    assert!(matches!(set[0].1, Change::Skip(_)), "{set:?}");
    let clear = plan_bulk_edit(&m, &ks, "mips.normal_base", &BulkOp::Clear);
    assert!(clear.iter().all(|(_, c)| *c == Change::Write), "{clear:?}");
}

/// R7: an unparsable value is reported and not written.
#[test]
fn an_invalid_set_value_is_reported_and_not_written() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let ks = strings(&[ROCK, ODD]);
    let steps = m.history.undo.len();
    m.apply_bulk_edit(&ks, "mips.filter", BulkOp::Set(json!("nonsense")));
    let report = m.bulk.report.clone().unwrap();
    assert!(report.contains("written to 0 of 2"), "{report}");
    assert!(report.contains("not a valid value"), "{report}");
    assert_eq!(file(&m, ROCK, "mips.filter"), None);
    assert_eq!(m.history.undo.len(), steps);
}

/// A `w` x `2w` grass PNG: top colour with cutout dots, bottom unit normals (as `complex_grass.rs`).
fn grass_png(path: &Path, w: u32) {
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

#[test]
fn the_shader_locked_sub_type_is_skipped_for_a_set_but_counted() {
    use engine::shader::Shader;
    let d = tempfile::tempdir().unwrap();
    grass_png(&d.path().join("textures/plants/g.png"), 32);
    ImageBuffer::from_fn(8, 8, |x, y| Rgb([(x * 30) as u8, (y * 30) as u8, 7u8]))
        .save(d.path().join("textures/plants/h.png"))
        .unwrap();
    let mut m = opened(d.path());
    let set = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.members.iter().any(|k| k == "plants/g.png"))
        .expect("the grass set")
        .id;
    // As a project from before Note PW has it: the shader without a written type.
    m.edit_docs("t", None, true, |_, s| {
        s.set_shader(&set, Some(Shader::ComplexGrass.into()))
    });
    idle_long(&mut m);
    let ks = strings(&["plants/g.png", "plants/h.png"]);
    m.apply_bulk_edit(&ks, "subtype", BulkOp::Set(json!("landscape_diffuse")));
    let report = m.bulk.report.clone().unwrap();
    assert!(
        report.starts_with("Texture type: written to 1 of 2; locked on 1 of 2: "),
        "{report}"
    );
    assert!(report.contains("Complex grass"), "{report}");
    assert_eq!(file(&m, "plants/g.png", "subtype"), None);
    assert_eq!(
        file(&m, "plants/h.png", "subtype"),
        Some(json!("landscape_diffuse"))
    );
}

/// Note NR5: a bulk BC1 write reaches a landscape diffuse by what its written alpha is: a swizzle that fills it from
/// red keeps it (skipped), an alpha of 255 everywhere is gone (written), as validation judges them.
#[test]
fn a_bulk_bc1_write_follows_the_written_alpha_of_a_landscape_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(&root).unwrap();
    let save = |name: &str, alpha: Option<u8>| match alpha {
        None => ImageBuffer::from_fn(64, 64, |x, y| Rgb([x as u8 * 4, y as u8 * 4, 70]))
            .save(root.join(name)),
        Some(a) => ImageBuffer::from_fn(64, 64, |x, y| {
            image::Rgba([x as u8 * 4, y as u8 * 4, 70, a])
        })
        .save(root.join(name)),
    };
    save("none.png", None).unwrap();
    save("swizzled.png", None).unwrap();
    save("white.png", Some(255)).unwrap();
    // An explicit `data`: a source with no alpha would resolve to `remove`, which drops a swizzled alpha too.
    let table = |n: &str, extra: &str| {
        format!(
            "[files.\"{n}\"]\nsubtype = \"landscape_diffuse\"\nalpha.policy = \"data\"\n{extra}\n"
        )
    };
    std::fs::write(
        root.join("sdc.toml"),
        table("none.png", "")
            + &table("swizzled.png", "channels.swizzle = \"rgbr\"")
            + &table("white.png", ""),
    )
    .unwrap();
    let mut m = AppModel::new(
        GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..GuiSettings::default()
        },
        None,
        session(),
    );
    m.open_folder(root);
    idle_long(&mut m);
    m.apply_bulk_edit(
        &strings(&["none.png", "swizzled.png", "white.png"]),
        "format",
        BulkOp::Set(json!("bc1")),
    );
    let written = |k| file(&m, k, "format").is_some();
    assert_eq!(
        [
            written("none.png"),
            written("swizzled.png"),
            written("white.png")
        ],
        [true, false, true]
    );
}

#[test]
fn a_bulk_write_that_changes_nothing_sets_no_report() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let keys = strings(&[ROCK, ODD]);
    m.apply_bulk_edit(&keys, "format", BulkOp::Set(json!("bc5")));
    m.bulk.report = None;
    m.apply_bulk_edit(&keys, "format", BulkOp::Set(json!("bc5")));
    assert_eq!(m.bulk.report, None, "same values: nothing was written");
    m.reset_all_settings(&strings(&[LEAF]));
    assert_eq!(m.bulk.report, None, "no entry to remove");
}

#[test]
fn one_texture_is_singular_in_the_step_label_and_report() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    // Note JG2: a landscape diffuse allows no BC1, so the write is BC5.
    m.apply_bulk_edit(&strings(&[ROCK]), "format", BulkOp::Set(json!("bc5")));
    assert_eq!(
        m.history.undo.last().unwrap().label,
        "Change Format on 1 texture"
    );
    m.reset_all_settings(&strings(&[ROCK]));
    assert_eq!(
        m.history.undo.last().unwrap().label,
        "Reset all settings on 1 texture"
    );
    assert_eq!(
        m.bulk.report.as_deref(),
        Some("Reset all settings on 1 texture")
    );
}

/// Task 9 merge, Note NS11: the bulk Format row offers the formats every texture allows (else, sharing none, every
/// format any allows), named alone, and a pick writes each texture's pair.
#[test]
fn the_bulk_format_row_offers_the_shared_formats_and_writes_the_pair() {
    use engine::config::Format;
    use sdc_gui::model::bulk::bulk_encodings;
    use sdc_gui::model::fields::{encoding_options, format_name};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    idle_long(&mut m);
    let opts = |m: &AppModel, k: &str| {
        let j = m.item(k).unwrap().job.clone().unwrap();
        let mut formats: Vec<Format> = vec![];
        for ((f, _), _) in encoding_options(m.target, &j.profile) {
            if !formats.contains(&f) {
                formats.push(f);
            }
        }
        formats
    };
    let named = |fs: &[Format]| -> Vec<(Format, String)> {
        fs.iter()
            .map(|&f| (f, format_name(f).to_string()))
            .collect()
    };
    let (rock, normal) = (opts(&m, ROCK), opts(&m, NORMAL));
    assert_eq!(bulk_encodings(&m, &strings(&[ROCK, ROCK])), named(&rock));
    let ks = strings(&[ROCK, NORMAL]);
    let shared: Vec<Format> = rock
        .iter()
        .copied()
        .filter(|f| normal.contains(f))
        .collect();
    let offered: Vec<Format> = bulk_encodings(&m, &ks).into_iter().map(|e| e.0).collect();
    assert_eq!(offered, shared, "the formats both allow");
    // The row's own entry is what a click writes: each texture takes it with its own pair.
    let (pick_format, pick) = offered
        .iter()
        .copied()
        .map(|f| (f, json!(f)))
        .find(|(_, v)| {
            plan_bulk_edit(&m, &ks, "format", &BulkOp::Set(v.clone()))
                .iter()
                .all(|(_, c)| *c == Change::Write)
        })
        .expect("an offered format both textures take");
    m.apply_bulk_edit(&ks, "format", BulkOp::Set(pick));
    for k in [ROCK, NORMAL] {
        assert_eq!(file(&m, k, "format"), Some(json!(pick_format)), "{k}");
    }
    assert_eq!(m.bulk.report.as_deref(), Some("Format: written to 2 of 2"));
}
/// R13: Copy settings copies the format with its tag (a pair, through `set_format`), and skips a texture whose
/// sub-type does not allow the pair.
#[test]
fn copy_settings_copies_the_format_pair_and_skips_where_not_allowed() {
    use engine::config::Format;
    use engine::policy::allowed_encodings;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    idle_long(&mut m);
    let allowed = |m: &AppModel, k: &str| {
        let st = m.item(k).unwrap().job.as_ref().unwrap().profile.subtype;
        allowed_encodings(st, m.target)
    };
    // A pair the two landscape diffuses allow and the TruePBR albedo does not. Not BC1: a landscape diffuse takes it
    // only with its alpha removed (Note NR5), which these two do not have.
    let (leaf, odd, rock) = (allowed(&m, LEAF), allowed(&m, ODD), allowed(&m, ROCK));
    let (f, t) = *leaf
        .iter()
        .find(|e| e.0 != Format::Bc1 && odd.contains(e) && !rock.contains(e))
        .expect("fixture: such a pair");
    m.set_format(LEAF, f, t);
    idle_long(&mut m);
    let to = strings(&[ODD, ROCK]);
    m.apply_copy_settings(LEAF, &to, &["format".to_string(), "color.tag".to_string()]);
    idle_long(&mut m);
    assert_eq!(file(&m, ODD, "format"), Some(json!(f)));
    assert_eq!(file(&m, ODD, "color.tag"), Some(json!(t)));
    assert_eq!(
        file(&m, ROCK, "format"),
        None,
        "not valid for a TruePBR albedo"
    );
    assert_eq!(
        file(&m, ROCK, "color.tag"),
        None,
        "the tag is not copied alone"
    );
    assert_eq!(
        m.bulk.report.as_deref(),
        Some("Format: written to 1 of 2; locked on 1 of 2: not valid for this map")
    );
}

/// Audit 2026-10-13b F-I1 (DECISIONS AF5): a bulk DDS tag write checks the tag against each texture's own format;
/// a pair its sub-type does not allow is skipped and counted.
#[test]
fn a_bulk_tag_skips_a_texture_whose_format_has_no_such_tag() {
    use engine::policy::allowed_encodings;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    idle_long(&mut m);
    let pair_ok = |m: &AppModel, k: &str, t: engine::config::ColorTag| {
        let p = &m.item(k).unwrap().job.as_ref().unwrap().profile;
        allowed_encodings(p.subtype, m.target).contains(&(p.format, t))
    };
    let t = [
        engine::config::ColorTag::Srgb,
        engine::config::ColorTag::Unorm,
    ]
    .into_iter()
    .find(|&t| pair_ok(&m, ROCK, t) && !pair_ok(&m, NORMAL, t))
    .expect("fixture: a tag the albedo takes and the normal map does not");
    let ks = strings(&[ROCK, NORMAL]);
    m.apply_bulk_edit(&ks, "color.tag", BulkOp::Set(json!(t)));
    idle_long(&mut m);
    assert_eq!(file(&m, NORMAL, "color.tag"), None);
    assert_eq!(
        m.bulk.report.as_deref(),
        Some("DDS tag: written to 1 of 2; locked on 1 of 2: not valid for this map")
    );
    // Copy settings with only the tag ticked takes the same rule.
    m.undo();
    idle_long(&mut m);
    m.set_field(ROCK, "color.tag", json!(t));
    idle_long(&mut m);
    m.apply_copy_settings(ROCK, &strings(&[NORMAL]), &["color.tag".to_string()]);
    idle_long(&mut m);
    assert_eq!(file(&m, NORMAL, "color.tag"), None, "copy skips it too");
    let report = m.bulk.report.clone().unwrap_or_default();
    assert!(report.contains("not valid for this map"), "{report}");
}

/// F3a ledger R15 (DECISIONS AF5): Copy with Format ticked from a source that has a tag but no format of its own
/// copies the tag (checked like a lone tag) instead of dropping it.
#[test]
fn copy_with_format_ticked_keeps_a_tag_only_source_tag() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    idle_long(&mut m);
    use engine::config::ColorTag;
    use engine::policy::allowed_encodings;
    let pair_ok = |m: &AppModel, k: &str, t: ColorTag| {
        let p = &m.item(k).unwrap().job.as_ref().unwrap().profile;
        allowed_encodings(p.subtype, m.target).contains(&(p.format, t))
    };
    let t = [ColorTag::Srgb, ColorTag::Unorm]
        .into_iter()
        .find(|&t| pair_ok(&m, ODD, t) && pair_ok(&m, LEAF, t))
        .expect("fixture: a tag both diffuses take");
    m.set_field(LEAF, "color.tag", json!(t));
    idle_long(&mut m);
    assert_eq!(file(&m, LEAF, "format"), None);
    m.apply_copy_settings(
        LEAF,
        &strings(&[ODD]),
        &["format".to_string(), "color.tag".to_string()],
    );
    idle_long(&mut m);
    assert_eq!(file(&m, ODD, "color.tag"), Some(json!(t)));
}

/// Whether `k`'s planned alpha policy is cutout or cutout + blend.
fn is_cutout(m: &AppModel, k: &str) -> bool {
    use engine::config::AlphaPolicy;
    let p = &m.item(k).unwrap().job.as_ref().unwrap().profile;
    matches!(
        p.alpha.policy,
        AlphaPolicy::Cutout | AlphaPolicy::CutoutBlend
    )
}

const KEEP_HIDDEN: &str = "alpha.keep_hidden_color";

fn hidden_source(dir: &Path) -> AppModel {
    let mut m = opened(dir);
    m.set_field(LEAF, "subtype", json!("diffuse"));
    m.set_field(LEAF, "alpha.policy", json!("cutout"));
    m.set_field(LEAF, KEEP_HIDDEN, json!(true));
    m.set_field(ROCK, "alpha.policy", json!("blend"));
    idle_long(&mut m);
    m
}

#[test]
fn hidden_colour_copy_rechecks_a_pending_policy() {
    let d = tempfile::tempdir().unwrap();
    let mut m = hidden_source(d.path());
    m.set_field(LEAF, "alpha.policy", json!("remove"));
    m.apply_copy_settings(
        LEAF,
        &strings(&[ROCK]),
        &strings(&[KEEP_HIDDEN, "alpha.policy"]),
    );
    assert_eq!(file(&m, ROCK, "alpha.policy"), Some(json!("remove")));
    assert_eq!(file(&m, ROCK, KEEP_HIDDEN), None);
}

#[test]
fn hidden_colour_copy_needs_the_new_types_policy() {
    for policy in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = hidden_source(d.path());
        let mut fields = strings(&["subtype", KEEP_HIDDEN]);
        if policy {
            fields.push("alpha.policy".into());
        }
        m.apply_copy_settings(LEAF, &strings(&[ROCK]), &fields);
        assert_eq!(file(&m, ROCK, "subtype"), Some(json!("diffuse")));
        assert_eq!(file(&m, ROCK, KEEP_HIDDEN), policy.then_some(json!(true)));
    }
}

#[test]
fn hidden_colour_bulk_note_counts_only_applicable_textures() {
    use sdc_gui::model::bulk::bulk_fields;
    let d = tempfile::tempdir().unwrap();
    let mut m = hidden_source(d.path());
    m.set_field(LEAF, "format", json!("bc1"));
    m.set_field(LEAF, "encoder.bc1_alpha", json!(true));
    m.set_field(ROCK, "format", json!("bc7"));
    idle_long(&mut m);
    let row = |m: &AppModel, keys: &[&str]| {
        bulk_fields(m, &strings(keys))
            .into_iter()
            .find(|r| r.field == KEEP_HIDDEN)
            .unwrap()
    };
    assert!(row(&m, &[LEAF]).hover.contains("BC1"));
    let mixed = row(&m, &[LEAF, ROCK]);
    assert_eq!(mixed.applies, 2);
    let set = m.set_of_item_probe(ROCK).unwrap().id;
    m.set_slot_lock(&set, 1, true).unwrap();
    idle_long(&mut m);
    let one = row(&m, &[LEAF, ROCK]);
    assert_eq!(one.applies, 1, "{}", one.hover);
    assert!(one.hover.contains("BC1"), "{}", one.hover);
    m.set_slot_lock(&set, 1, false).unwrap();
    let leaf = m.set_of_item_probe(LEAF).unwrap().id;
    m.set_slot_lock(&leaf, 1, true).unwrap();
    idle_long(&mut m);
    let unlocked = row(&m, &[LEAF, ROCK]);
    assert_eq!(unlocked.applies, 1, "{}", unlocked.hover);
    assert!(!unlocked.hover.contains("BC1"), "{}", unlocked.hover);
    assert!(!row(&m, &[LEAF]).hover.contains("BC1"));
    m.set_slot_lock(&leaf, 1, false).unwrap();
    idle_long(&mut m);
    m.set_field(LEAF, "subtype", json!("normal"));
    let wait = row(&m, &[LEAF]);
    assert!(wait.hover.starts_with("Wait"), "{}", wait.hover);
    assert!(!mixed.hover.contains("BC1"), "{}", mixed.hover);
    assert!(!wait.hover.contains("BC1"), "{}", wait.hover);
}

/// Note HS8 (I13): Copy settings plans the threshold against the target as the copied cutout policy leaves it.
#[test]
fn copy_settings_writes_a_field_that_another_copied_field_unlocks() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert!(!is_cutout(&m, ROCK), "precondition: ROCK is not cutout");
    m.set_field(LEAF, "alpha.policy", json!("cutout"));
    idle_long(&mut m);
    m.set_field(LEAF, "alpha.threshold", json!(100));
    m.set_field(LEAF, "alpha.keep_hidden_color", json!(true));
    idle_long(&mut m);
    let steps = m.history.undo.len();
    m.apply_copy_settings(
        LEAF,
        &strings(&[ROCK]),
        &[
            "alpha.policy".into(),
            "alpha.threshold".into(),
            "alpha.keep_hidden_color".into(),
        ],
    );
    idle_long(&mut m);
    assert_eq!(file(&m, ROCK, "alpha.policy"), Some(json!("cutout")));
    assert_eq!(file(&m, ROCK, "alpha.threshold"), Some(json!(100)));
    assert_eq!(file(&m, ROCK, "alpha.keep_hidden_color"), Some(json!(true)));
    let report = m.bulk.report.clone().unwrap();
    assert!(!report.contains("locked"), "{report}");
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
}

/// Note NS17: an enlarge reads the edge under Box, so a copy of the edge alone is written to a Box texture.
#[test]
fn copy_settings_writes_the_edge_on_a_box_filter() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(LEAF, "mips.edge", json!("clamp"));
    idle_long(&mut m);
    let rock = &m.item(ROCK).unwrap().job.as_ref().unwrap().profile;
    assert_eq!(rock.mips.filter, engine::config::MipFilter::Box, "fixture");
    m.apply_copy_settings(LEAF, &strings(&[ROCK]), &["mips.edge".into()]);
    idle_long(&mut m);
    assert_eq!(file(&m, ROCK, "mips.edge"), Some(json!("clamp")));
    assert_eq!(file(&m, ROCK, "mips.filter"), None);
    let report = m.bulk.report.clone().unwrap();
    assert!(!report.contains("locked"), "{report}");
}

/// The same for a bulk edit.
#[test]
fn a_bulk_edit_writes_the_edge_on_box_textures() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.apply_bulk_edit(
        &strings(&[ROCK, LEAF]),
        "mips.edge",
        BulkOp::Set(json!("clamp")),
    );
    for k in [ROCK, LEAF] {
        assert_eq!(file(&m, k, "mips.edge"), Some(json!("clamp")), "{k}");
    }
}

/// Note HS8 (Review Focus 1): the BC1 pair unlocks 1-bit alpha and the cutout policy unlocks the threshold, on a
/// BC7 target that is not cutout; all four land in one copy.
#[test]
fn copy_settings_lands_a_whole_unlock_chain() {
    use engine::config::Format;
    use engine::policy::allowed_encodings;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    // A landscape diffuse takes no BC1 under cs; a plain diffuse does.
    let both = strings(&[LEAF, ROCK]);
    m.apply_bulk_edit(&both, "subtype", BulkOp::Set(json!("diffuse")));
    idle_long(&mut m);
    m.set_field(ROCK, "format", json!("bc7"));
    idle_long(&mut m);
    let allowed = |m: &AppModel, k: &str| {
        let st = m.item(k).unwrap().job.as_ref().unwrap().profile.subtype;
        allowed_encodings(st, m.target)
    };
    let rock = allowed(&m, ROCK);
    let (f, t) = *allowed(&m, LEAF)
        .iter()
        .find(|e| e.0 == Format::Bc1 && rock.contains(e))
        .expect("fixture: a BC1 pair both allow");
    let p = &m.item(ROCK).unwrap().job.as_ref().unwrap().profile;
    assert_eq!(p.format, Format::Bc7, "precondition: ROCK is BC7");
    assert!(!is_cutout(&m, ROCK), "precondition: ROCK is not cutout");
    m.set_format(LEAF, f, t);
    idle_long(&mut m);
    m.set_field(LEAF, "encoder.bc1_alpha", json!(true));
    idle_long(&mut m);
    m.set_field(LEAF, "alpha.policy", json!("cutout"));
    idle_long(&mut m);
    m.set_field(LEAF, "alpha.threshold", json!(90));
    idle_long(&mut m);
    m.apply_copy_settings(
        LEAF,
        &strings(&[ROCK]),
        &[
            "format".into(),
            "color.tag".into(),
            "encoder.bc1_alpha".into(),
            "alpha.policy".into(),
            "alpha.threshold".into(),
        ],
    );
    idle_long(&mut m);
    assert_eq!(file(&m, ROCK, "format"), Some(json!(f)));
    assert_eq!(file(&m, ROCK, "color.tag"), Some(json!(t)));
    assert_eq!(file(&m, ROCK, "encoder.bc1_alpha"), Some(json!(true)));
    assert_eq!(file(&m, ROCK, "alpha.policy"), Some(json!("cutout")));
    assert_eq!(file(&m, ROCK, "alpha.threshold"), Some(json!(90)));
    let report = m.bulk.report.clone().unwrap();
    assert!(!report.contains("locked"), "{report}");
}

/// Note HS8 (final review Issue 4): a field unlocked by a field that is itself unlocked by the copy lands even when it
/// is ticked first: the BC1 format unlocks 1-bit alpha, which makes the blend policy cutout and unlocks the
/// threshold, so the threshold needs a second pass.
#[test]
fn copy_settings_lands_a_two_step_unlock_ticked_in_reverse() {
    use engine::config::Format;
    use engine::policy::allowed_encodings;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let both = strings(&[LEAF, ROCK]);
    m.apply_bulk_edit(&both, "subtype", BulkOp::Set(json!("diffuse")));
    idle_long(&mut m);
    m.set_field(ROCK, "format", json!("bc7"));
    idle_long(&mut m);
    let allowed = |m: &AppModel, k: &str| {
        let st = m.item(k).unwrap().job.as_ref().unwrap().profile.subtype;
        allowed_encodings(st, m.target)
    };
    let rock = allowed(&m, ROCK);
    let (f, t) = *allowed(&m, LEAF)
        .iter()
        .find(|e| e.0 == Format::Bc1 && rock.contains(e))
        .expect("fixture: a BC1 pair both allow");
    assert!(!is_cutout(&m, ROCK), "precondition: ROCK is not cutout");
    m.set_format(LEAF, f, t);
    idle_long(&mut m);
    m.set_field(LEAF, "encoder.bc1_alpha", json!(true));
    idle_long(&mut m);
    m.set_field(LEAF, "alpha.policy", json!("blend"));
    idle_long(&mut m);
    m.set_field(LEAF, "alpha.threshold", json!(90));
    idle_long(&mut m);
    m.apply_copy_settings(
        LEAF,
        &strings(&[ROCK]),
        &[
            "alpha.threshold".into(),
            "encoder.bc1_alpha".into(),
            "format".into(),
            "color.tag".into(),
            "alpha.policy".into(),
        ],
    );
    idle_long(&mut m);
    assert_eq!(file(&m, ROCK, "encoder.bc1_alpha"), Some(json!(true)));
    assert_eq!(file(&m, ROCK, "alpha.policy"), Some(json!("blend")));
    assert_eq!(file(&m, ROCK, "alpha.threshold"), Some(json!(90)));
    let report = m.bulk.report.clone().unwrap();
    assert!(!report.contains("locked"), "{report}");
}

/// Note HS8 guard (pin of existing behaviour): a field nothing in the copy unlocks is still skipped and reported.
#[test]
fn copy_settings_still_skips_a_field_nothing_in_the_copy_unlocks() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert!(!is_cutout(&m, ROCK), "precondition: ROCK is not cutout");
    m.set_field(LEAF, "alpha.policy", json!("cutout"));
    idle_long(&mut m);
    m.set_field(LEAF, "alpha.threshold", json!(100));
    idle_long(&mut m);
    m.apply_copy_settings(LEAF, &strings(&[ROCK]), &["alpha.threshold".into()]);
    idle_long(&mut m);
    assert_eq!(file(&m, ROCK, "alpha.threshold"), None);
    assert_eq!(
        m.bulk.report.as_deref(),
        Some("Threshold: written to 0 of 1; locked on 1 of 1: used only by cutout and cutout + blend")
    );
}

/// Trace #28: a write of the value already stored is no edit: no undo step, and the document stays clean.
#[test]
fn writing_an_equal_value_leaves_sdc_toml_clean() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(LEAF, "format", json!("bc5"));
    idle_long(&mut m);
    m.save().unwrap();
    assert!(!m.is_dirty());
    let steps = m.history.undo.len();
    m.set_field(LEAF, "format", json!("bc5"));
    assert_eq!(m.history.undo.len(), steps, "no undo step");
    assert!(!m.is_dirty(), "an equal write does not dirty the document");
    m.set_field(LEAF, "format", json!("bc3"));
    assert!(m.is_dirty(), "a change still dirties");
}

/// Fix D2 M3: a bulk-panel write of the value already stored (the `batch_edit` path) leaves the document clean.
#[test]
fn a_bulk_write_of_an_equal_value_leaves_the_documents_clean() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(LEAF, "format", json!("bc5"));
    idle_long(&mut m);
    m.save().unwrap();
    assert!(!m.is_dirty());
    let steps = m.history.undo.len();
    m.apply_bulk_edit(&strings(&[LEAF]), "format", BulkOp::Set(json!("bc5")));
    assert_eq!(m.history.undo.len(), steps, "no undo step");
    assert!(!m.is_dirty(), "an equal bulk write does not dirty anything");
    m.apply_bulk_edit(&strings(&[LEAF]), "format", BulkOp::Set(json!("bc3")));
    assert!(m.is_dirty(), "a change still dirties");
}

/// Review C8 (Note FB3, Review Focus 4): the document is clean when its text is the saved text, whichever way it got
/// there. Undo back to the saved state clears the dot; Redo sets it again; an edit after an Undo stays dirty.
#[test]
fn undo_back_to_the_saved_state_is_not_dirty() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(LEAF, "format", json!("bc5"));
    idle_long(&mut m);
    m.save().unwrap();
    assert!(!m.is_dirty(), "fixture: saved");
    let ks = strings(&[ROCK, ODD]);
    m.apply_bulk_edit(&ks, "format", BulkOp::Set(json!("bc5")));
    assert!(m.is_dirty());
    idle_long(&mut m);
    m.undo();
    assert!(!m.is_dirty(), "Undo to the saved text is clean");
    idle_long(&mut m);
    m.redo();
    assert!(m.is_dirty(), "Redo sets it again");
    idle_long(&mut m);
    m.undo();
    assert!(!m.is_dirty());
    idle_long(&mut m);
    // An edit, an Undo, then a different edit.
    m.set_field(LEAF, "format", json!("bc3"));
    assert!(m.is_dirty());
    idle_long(&mut m);
    m.undo();
    assert!(!m.is_dirty());
    idle_long(&mut m);
    m.apply_bulk_edit(&ks, "format", BulkOp::Set(json!("bc3")));
    assert!(m.is_dirty(), "a different edit after an Undo is dirty");
    idle_long(&mut m);
    // Saved, then Undo: the text now differs from the file.
    m.save().unwrap();
    assert!(!m.is_dirty());
    m.undo();
    assert!(
        m.is_dirty(),
        "Undo past the saved text is an unsaved change"
    );
}

/// Review C8: the result line belongs to the edit that made it, so Undo and Redo clear it, and so does a new
/// selection.
#[test]
fn the_bulk_notice_clears_on_undo_and_on_selection_change() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let ks = strings(&[ROCK, ODD]);
    m.apply_bulk_edit(&ks, "format", BulkOp::Set(json!("bc5")));
    assert!(m.bulk.report.is_some(), "fixture: a notice");
    idle_long(&mut m);
    m.undo();
    assert_eq!(m.bulk.report, None, "Undo clears the notice");
    idle_long(&mut m);
    m.bulk.report = Some("stale".into());
    m.redo();
    assert_eq!(m.bulk.report, None, "Redo clears it too");
    idle_long(&mut m);
    m.apply_bulk_edit(&ks, "format", BulkOp::Set(json!("bc3")));
    assert!(m.bulk.report.is_some());
    m.click_item(LEAF, false, false);
    m.click_item(ROCK, true, false);
    assert_eq!(m.bulk.report, None, "a new selection starts clean");
}

/// Plan C Task 5: a bulk write of the BC1/BC3 search writes BC1 and BC3 textures and skips the rest.
#[test]
fn a_bulk_bc1_search_skips_other_formats() {
    use engine::config::Format;
    use engine::policy::allowed_encodings;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    // Plain diffuses (not landscape ones, which refuse BC1), under the target that takes BC1.
    decide_all(&mut m);
    m.set_target(engine::config::Target::Vanilla);
    idle_long(&mut m);
    m.set_field(LEAF, "alpha.policy", json!("blend"));
    idle_long(&mut m);
    for (k, f) in [
        (ROCK, Format::Bc1),
        (LEAF, Format::Bc3),
        (NORMAL, Format::Bc7),
    ] {
        let st = m.item(k).unwrap().job.as_ref().unwrap().profile.subtype;
        let (f, t) = *allowed_encodings(st, m.target)
            .iter()
            .find(|(g, _)| *g == f)
            .unwrap_or_else(|| panic!("fixture: {k} takes {f:?}"));
        m.set_format(k, f, t);
        idle_long(&mut m);
    }
    let format_of = |m: &AppModel, k: &str| m.item(k).unwrap().job.as_ref().unwrap().profile.format;
    assert_eq!(format_of(&m, NORMAL), Format::Bc7, "fixture: a BC7 texture");
    let ks = strings(&[ROCK, LEAF, NORMAL]);
    let plan = plan_bulk_edit(&m, &ks, "encoder.bc1_search", &BulkOp::Set(json!("fast")));
    assert_eq!(plan[0].1, Change::Write);
    assert_eq!(plan[1].1, Change::Write);
    assert_eq!(plan[2].1, Change::Skip("BC1 and BC3 only".into()));
    m.apply_bulk_edit(&ks, "encoder.bc1_search", BulkOp::Set(json!("fast")));
    idle_long(&mut m);
    assert_eq!(file(&m, ROCK, "encoder.bc1_search"), Some(json!("fast")));
    assert_eq!(file(&m, LEAF, "encoder.bc1_search"), Some(json!("fast")));
    assert_eq!(file(&m, NORMAL, "encoder.bc1_search"), None);
    assert_eq!(
        m.bulk.report.as_deref(),
        Some("Effort: written to 2 of 3; locked on 1 of 3: BC1 and BC3 only")
    );
    // This is the raw search field's own path; the panel's Effort row over BC1 and BC3 writes through
    // `apply_bulk_effort` (`effort_search::a_mixed_bulk_effort_max_writes_the_bc3_max_pair`).
}

/// Review C8: a write that reaches some textures and not others leaves the row mixed, at once (the plan is still
/// running and the jobs are the old ones) and after the plan lands.
#[test]
fn a_partial_bulk_write_shows_mixed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(NORMAL, true, false);
    let ks = m.selected_items();
    assert_eq!(ks.len(), 2);
    let filter = |m: &mut AppModel| {
        let v = m.bulk_view();
        v.rows
            .iter()
            .find(|r| r.field == "mips.filter")
            .cloned()
            .unwrap()
    };
    let before = filter(&mut m);
    assert!(before.value.is_some(), "fixture: both start alike");
    // Kaiser is for sRGB colour: it reaches the albedo and is barred on the normal map.
    m.apply_bulk_edit(&ks, "mips.filter", BulkOp::Set(json!("kaiser")));
    assert_eq!(file(&m, ROCK, "mips.filter"), Some(json!("kaiser")));
    assert_eq!(file(&m, NORMAL, "mips.filter"), None);
    assert_eq!(filter(&mut m).value, None, "mixed while the plan runs");
    idle_long(&mut m);
    let after = filter(&mut m);
    assert_eq!(after.value, None, "mixed once it lands");
    assert_eq!(after.edited, 1);
}

/// Note NS11: the bulk Format row lists bare formats, and a pick writes each texture's own tag where its type allows
/// it, else the format's first allowed pair; a grey map is skipped.
#[test]
fn a_bulk_bare_format_pick_keeps_each_textures_tag() {
    use engine::config::{ColorTag, Format, Subtype};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.decide(LEAF, Answer::Subtype(Subtype::Diffuse));
    m.decide(ODD, Answer::Subtype(Subtype::Envmask));
    idle_long(&mut m);
    // BC7 sRGB (a PBR albedo) and BC1 UNORM (a cs diffuse is linear only).
    m.set_format(ROCK, Format::Bc7, ColorTag::Srgb);
    m.set_format(LEAF, Format::Bc1, ColorTag::Unorm);
    idle_long(&mut m);
    let ks = strings(&[ROCK, LEAF, ODD]);
    let rows = sdc_gui::model::bulk::bulk_fields(&m, &ks);
    let row = rows.iter().find(|r| r.field == "format").unwrap();
    // The row's own BC7 entry is what a click writes.
    let (label, value, _) = row
        .option_reach
        .iter()
        .find(|(l, _, _)| l.starts_with("BC7"))
        .expect("a BC7 entry");
    assert_eq!((label.as_str(), value), ("BC7", &json!("bc7")));
    let pick = BulkOp::Set(value.clone());
    let plan = plan_bulk_edit(&m, &ks, "format", &pick);
    assert_eq!(plan[0].1, Change::Write);
    assert_eq!(plan[1].1, Change::Write);
    assert_eq!(plan[2].1, Change::Skip("not valid for this map".into()));
    let steps = m.history.undo.len();
    m.apply_bulk_edit(&ks, "format", pick);
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    assert_eq!(file(&m, ROCK, "color.tag"), Some(json!("srgb")));
    assert_eq!(file(&m, LEAF, "format"), Some(json!("bc7")));
    assert_eq!(file(&m, LEAF, "color.tag"), Some(json!("unorm")));
    assert_eq!(file(&m, ODD, "format"), None);
    // Every texture takes BC7 whatever its tag, so the row reads one format, not a mix of pairs.
    let rows = sdc_gui::model::bulk::bulk_fields(&m, &ks[..2]);
    let row = rows.iter().find(|r| r.field == "format").unwrap();
    assert_eq!(row.value, Some(json!("bc7")));
}

/// Note NS11 (review I2): a bulk bare pick that changes the format goes through `set_format`, so the weighting the
/// new format ignores is cleared, as a single pick clears it.
#[test]
fn a_bulk_bare_pick_clears_the_weighting_the_new_format_ignores() {
    use engine::config::{ColorTag, Format, Subtype};
    use sdc_gui::model::fields::WEIGHTING;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.decide(LEAF, Answer::Subtype(Subtype::Diffuse));
    idle_long(&mut m);
    m.set_format(LEAF, Format::Bc7, ColorTag::Unorm);
    m.set_field(LEAF, WEIGHTING, json!("alpha4"));
    idle_long(&mut m);
    assert_eq!(file(&m, LEAF, WEIGHTING), Some(json!("alpha4")), "premise");
    let ks = strings(&[LEAF]);
    let rows = sdc_gui::model::bulk::bulk_fields(&m, &ks);
    let row = rows.iter().find(|r| r.field == "format").unwrap();
    let (_, bc3, _) = row.option_reach.iter().find(|o| o.0 == "BC3").unwrap();
    m.apply_bulk_edit(&ks, "format", BulkOp::Set(bc3.clone()));
    assert_eq!(file(&m, LEAF, "format"), Some(json!("bc3")));
    assert_eq!(file(&m, LEAF, WEIGHTING), None);
}

/// The counts one bulk call makes (Note PB5), read on this thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Work {
    cube_scans: usize,
    /// Of `sdc.toml`, of `sdc-project.toml`.
    doc_texts: [usize; 2],
    key_walks: usize,
    list_reads: usize,
    /// Of each list (`sets_doc::list_writes`).
    list_writes: [usize; sdc_gui::sets_doc::LIST_KEYS.len()],
    config_parses: usize,
}

fn work(m: &AppModel) -> Work {
    Work {
        cube_scans: m.cube_scans(),
        doc_texts: sdc_gui::project::doc_texts(),
        key_walks: sdc_gui::project::key_walks(),
        list_reads: sdc_gui::sets_doc::list_reads(),
        list_writes: sdc_gui::sets_doc::list_writes(),
        config_parses: sdc_gui::project::config_parses(),
    }
}

impl Work {
    fn since(self, before: Work) -> Work {
        Work {
            cube_scans: self.cube_scans - before.cube_scans,
            doc_texts: [0, 1].map(|i| self.doc_texts[i] - before.doc_texts[i]),
            key_walks: self.key_walks - before.key_walks,
            list_reads: self.list_reads - before.list_reads,
            list_writes: std::array::from_fn(|i| self.list_writes[i] - before.list_writes[i]),
            config_parses: self.config_parses - before.config_parses,
        }
    }

    /// Whether `self` is one batch's work, of any size: `few` is the same batch's on fewer textures.
    fn is_once(self, few: Work) -> bool {
        self.cube_scans == 1
            && self.doc_texts.iter().all(|n| *n <= 1)
            && self.key_walks == few.key_walks
            && self.list_reads == few.list_reads
            && self.list_writes == few.list_writes
            && self.list_writes.iter().all(|n| *n <= 1)
            && self.config_parses == few.config_parses
    }
}

/// How many of the textures have a `[files]` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keyed {
    None,
    Half,
    /// Every one, the last spelled in another case.
    All,
}

const COPY_SOURCE: &str = "many/source_d.png";

/// `n` textures `many/t000{suffix}.png` beside a Copy source with settings of its own, under the project settings
/// `inherited`; nothing is accepted, so each asks for its type.
fn bulk_project(
    dir: &Path,
    n: usize,
    suffix: &str,
    inherited: &str,
    keyed: Keyed,
) -> (AppModel, Vec<String>) {
    use std::fmt::Write as _;
    let root = dir.join("textures");
    std::fs::create_dir_all(root.join("many")).unwrap();
    let keys: Vec<String> = (0..n)
        .map(|i| format!("many/t{i:03}{suffix}.png"))
        .collect();
    // Only the files without a suffix have an alpha to keep, so BC3 stays BC3 on them.
    let alpha = |x: u32| {
        if suffix.is_empty() {
            (x * 30) as u8
        } else {
            255
        }
    };
    for k in keys.iter().map(String::as_str).chain([COPY_SOURCE]) {
        ImageBuffer::from_fn(8, 8, |x, y| {
            image::Rgba([(x * 30) as u8, (y * 30) as u8, 200, alpha(x)])
        })
        .save(root.join(k))
        .unwrap();
    }
    let mut toml = format!(
        "{inherited}[files.\"{COPY_SOURCE}\"]\nmips.filter = \"tent\"\nencoder.effort = \"fast\"\n"
    );
    let written = match keyed {
        Keyed::None => 0,
        Keyed::Half => n / 2,
        Keyed::All => n,
    };
    for (i, k) in keys.iter().enumerate().take(written) {
        let k = if i + 1 == n {
            k.to_uppercase()
        } else {
            k.clone()
        };
        let _ = write!(toml, "\n[files.\"{k}\"]\nmips.levels = 2\n");
    }
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    idle_long(&mut m);
    (m, keys)
}

/// A bulk command, and whether a texture holds what it writes.
type BulkRow = (
    &'static str,
    fn(&mut AppModel, &[String]),
    fn(&AppModel, &str) -> bool,
);

/// The work of each of `rows` on a project of `n`; every row must reach every texture and leave one undo step, which is
/// taken back.
fn rows_work(
    n: usize,
    suffix: &str,
    inherited: &str,
    keyed: Keyed,
    rows: &[BulkRow],
) -> Vec<(&'static str, Work)> {
    let d = tempfile::tempdir().unwrap();
    let (mut m, keys) = bulk_project(d.path(), n, suffix, inherited, keyed);
    let mut out = vec![];
    for (name, run, done) in rows {
        m.select_all_visible();
        m.click_item(COPY_SOURCE, true, false);
        let steps = m.history.undo.len();
        let before = work(&m);
        run(&mut m, &keys);
        let did = work(&m).since(before);
        let cleared_nothing = keyed == Keyed::None && name.starts_with("Reset");
        assert_eq!(
            m.history.undo.len(),
            steps + usize::from(!cleared_nothing),
            "{name}, {keyed:?}: {:?}",
            m.bulk.report
        );
        for k in &keys {
            assert!(done(&m, k), "{name}, {keyed:?}: {k}");
        }
        idle_long(&mut m);
        if !cleared_nothing {
            m.undo();
            idle_long(&mut m);
        }
        out.push((*name, did));
    }
    out
}

/// Note PB5: a bulk command scans the project for cubes once, compares each document's text once at its end, and walks
/// the `[files]` keys as often for 400 textures as for 40, whether they have an entry, half of them, or none. Catches
/// any of the three made per write again.
#[test]
fn every_bulk_row_does_its_project_wide_work_once() {
    use engine::config::{GreenConvention, Subtype};
    use sdc_gui::model::fields::{BC1_WEIGHTING, BC3_SEARCH};
    fn set(m: &mut AppModel, keys: &[String], field: &str, v: &str) {
        m.apply_bulk_edit(keys, field, BulkOp::Set(json!(v)));
    }
    fn has(m: &AppModel, k: &str, f: &str, v: &str) -> bool {
        file(m, k, f) == Some(json!(v))
    }
    let colour: [BulkRow; 10] = [
        (
            "Format",
            |m, k| set(m, k, "format", "bc7"),
            |m, k| has(m, k, "format", "bc7"),
        ),
        (
            "Mip filter",
            |m, k| set(m, k, "mips.filter", "tent"),
            |m, k| has(m, k, "mips.filter", "tent"),
        ),
        (
            "Effort",
            |m, k| m.apply_bulk_effort(k, "fast"),
            |m, k| {
                let fields = sdc_gui::model::fields::EFFORT_FIELDS;
                fields.iter().any(|f| has(m, k, f, "fast"))
            },
        ),
        (
            "Type",
            |m, k| set(m, k, "subtype", "diffuse"),
            |m, k| has(m, k, "subtype", "diffuse"),
        ),
        (
            "Type PBR",
            |m, k| set(m, k, "subtype", "pbr_albedo"),
            |m, k| has(m, k, "subtype", "pbr_albedo"),
        ),
        (
            "Decide",
            |m, k| m.decide_many(k, Subtype::Diffuse),
            |m, k| has(m, k, "subtype", "diffuse"),
        ),
        (
            "Accept all",
            |m, _| m.accept_all_suggestions(),
            |m, k| has(m, k, "subtype", "diffuse"),
        ),
        (
            "Copy settings",
            |m, k| {
                let fields = ["mips.filter".to_string(), "encoder.effort".to_string()];
                m.apply_copy_settings(COPY_SOURCE, k, &fields);
            },
            |m, k| has(m, k, "mips.filter", "tent") && has(m, k, "encoder.effort", "fast"),
        ),
        (
            "Reset levels",
            |m, k| m.apply_bulk_edit(k, "mips.levels", BulkOp::Clear),
            |m, k| file(m, k, "mips.levels").is_none(),
        ),
        (
            "Reset all",
            |m, k| m.reset_all_settings(k),
            |m, k| file(m, k, "mips.levels").is_none(),
        ),
    ];
    let bc3: [BulkRow; 2] = [
        (
            "BC3 Effort",
            |m, k| set(m, k, BC3_SEARCH, "max"),
            |m, k| {
                has(m, k, "encoder.bc45_search_radius", "max")
                    && has(m, k, "encoder.bc1_search", "default")
            },
        ),
        (
            "Weighting",
            |m, k| set(m, k, BC1_WEIGHTING, "perceptual"),
            |m, k| file(m, k, "encoder.perceptual") == Some(json!(true)),
        ),
    ];
    let green: [BulkRow; 1] = [(
        "Green",
        |m, k| {
            let wrote = m.decide_many_green(k, GreenConvention::Opengl);
            assert_eq!(wrote, Ok(k.len()));
        },
        |m, k| has(m, k, "channels.green_convention", "opengl"),
    )];
    // Inherited, so the textures have no entry but those `keyed` gives them.
    const BC3: &str = "[subtypes.diffuse]\nformat = \"bc3\"\nalpha.policy = \"blend\"\n\n";
    let mut bad = vec![];
    for keyed in [Keyed::None, Keyed::Half, Keyed::All] {
        let all = |n| {
            let mut out = rows_work(n, "_d", "", keyed, &colour);
            out.extend(rows_work(n, "", BC3, keyed, &bc3));
            out.extend(rows_work(n, "_n", "", keyed, &green));
            out
        };
        let (few, many) = (all(40), all(400));
        for ((name, few), (_, many)) in few.into_iter().zip(many) {
            println!("{keyed:?} {name}: 40 {few:?}, 400 {many:?}");
            if !few.is_once(few) || !many.is_once(few) {
                bad.push(format!("{keyed:?} {name}: 40 {few:?}, 400 {many:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Note DT31 in a batch (Note PB5): one bulk edit over six-file cubes writes all their faces, in one step that one Undo
/// takes back. Catches a batch that skips the per-write copy to the faces and never makes the one
/// at its end.
#[test]
fn a_bulk_edit_reaches_all_six_faces_of_a_cube() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures/a");
    std::fs::create_dir_all(&root).unwrap();
    let mut faces = vec![];
    for (c, cube) in ["chrome", "glass"].iter().enumerate() {
        for (i, f) in ["px", "nx", "py", "ny", "pz", "nz"].iter().enumerate() {
            let name = format!("{cube}_e_{f}.png");
            image::RgbImage::from_pixel(16, 16, Rgb([30 + 40 * i as u8, 20 + c as u8, 10]))
                .save(root.join(&name))
                .unwrap();
            faces.push(format!("a/{name}"));
        }
    }
    let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    let cubes: Vec<String> = m.items.iter().map(|i| i.key.clone()).collect();
    assert_eq!(cubes.len(), 2, "fixture: {cubes:?}");
    m.apply_bulk_edit(&cubes, "subtype", BulkOp::Set(json!("cubemap")));
    idle_long(&mut m);
    m.apply_bulk_edit(&cubes, "encoder.effort", BulkOp::Set(json!("slow")));
    idle_long(&mut m);
    let texts = |m: &AppModel| m.project.as_ref().unwrap().text();
    let (before, steps) = (texts(&m), m.history.undo.len());
    for f in &faces {
        assert_eq!(file(&m, f, "subtype"), Some(json!("cubemap")), "{f}");
    }
    // The faces take the values the batch ends with.
    m.reset_all_settings(&cubes);
    for f in &faces {
        assert_eq!(file(&m, f, "subtype"), None, "{f}");
        assert_eq!(file(&m, f, "encoder.effort"), None, "{f}");
    }
    assert_eq!(m.history.undo.len(), steps + 1);
    idle_long(&mut m);
    m.undo();
    assert_eq!(texts(&m), before);
    idle_long(&mut m);
}

/// Note IP3 in a batch: a locked texture, one the write guard refuses (its type changed since the plan) and one that
/// takes the format stay three groups of the report.
#[test]
fn a_bulk_report_keeps_its_three_groups() {
    use sdc_gui::model::bulk::MenuAction;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let set = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.members.iter().any(|k| k == ODD))
        .expect("the set of odd.png")
        .id;
    let lock = MenuAction::SlotLock {
        set,
        n: 1,
        on: true,
    };
    assert_eq!(m.run_menu(lock), None);
    idle_long(&mut m);
    m.set_field(ROCK, "subtype", json!("skin_sk"));
    m.apply_bulk_edit(
        &strings(&[ODD, ROCK, LEAF]),
        "format",
        BulkOp::Set(json!("bc3")),
    );
    let report = m.bulk.report.clone().unwrap();
    let groups: Vec<&str> = report.split("; ").collect();
    assert_eq!(groups.len(), 3, "{report}");
    assert_eq!(groups[0], "Format: written to 1 of 3");
    assert!(groups[1].contains("ocked"), "{report}");
    assert_eq!(groups[2], "locked on 1 of 3: not valid for this map");
    assert_eq!(file(&m, ODD, "format"), None);
    assert_eq!(file(&m, ROCK, "format"), None);
    assert_eq!(file(&m, LEAF, "format"), Some(json!("bc3")));
    idle_long(&mut m);
}

/// A batch whose text ends as it began leaves the document clean, and leaves a type claim that waits for Save waiting.
#[test]
fn an_equal_bulk_write_keeps_a_pending_type_claim() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(LEAF, "format", json!("bc5"));
    idle_long(&mut m);
    m.save().unwrap();
    let state = |m: &AppModel| {
        let p = m.project.as_ref().unwrap();
        (p.is_dirty(), p.user_dirty())
    };
    let equal = |m: &mut AppModel| {
        let steps = m.history.undo.len();
        m.apply_bulk_edit(&strings(&[LEAF]), "format", BulkOp::Set(json!("bc5")));
        assert_eq!(m.history.undo.len(), steps, "no undo step");
    };
    assert_eq!(state(&m), (false, false), "fixture: saved");
    equal(&mut m);
    assert_eq!(state(&m), (false, false));
    m.set_field(LEAF, "subtype", json!("diffuse"));
    idle_long(&mut m);
    m.undo();
    idle_long(&mut m);
    assert_eq!(state(&m), (false, true), "fixture: the claim waits");
    equal(&mut m);
    assert_eq!(state(&m), (false, true));
}

/// `n` sets of a diffuse, a normal and a glow map, the normals recorded by Tessalith (`auto_normal`), every second one
/// with the `data` a share wrote (`auto_data`), beside `n` recorded skins and `n` recorded PBR members of which the last
/// `n` name no file. Returns the diffuses and the normals.
fn recorded_sets(dir: &Path, n: usize) -> (AppModel, Vec<String>, Vec<String>) {
    use std::fmt::Write as _;
    let root = dir.join("textures");
    std::fs::create_dir_all(root.join("many")).unwrap();
    let key = |i: usize, suffix: &str| format!("many/t{i:03}{suffix}.png");
    let (mut toml, mut normals, mut data, mut skins, mut gone) =
        (String::new(), vec![], vec![], vec![], vec![]);
    for i in 0..n {
        for suffix in ["", "_n", "_g"] {
            ImageBuffer::from_fn(8, 8, |x, y| {
                image::Rgba([128u8, 100 + (i % 100) as u8, 255, (x * 30 + y) as u8])
            })
            .save(root.join(key(i, suffix)))
            .unwrap();
        }
        let k = key(i, "_n");
        let _ = write!(toml, "[files.\"{k}\"]\nsubtype = \"normal\"\n");
        normals.push(format!("\"{k}\" = \"normal\""));
        if i % 2 == 0 {
            toml += "alpha.policy = \"data\"\n";
            data.push(format!("\"{k}\""));
        }
        skins.push(format!("\"gone/s{i:03}.png\" = \"\""));
        gone.push(format!("\"gone/p{i:03}.png\""));
    }
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    let lists = format!(
        "[project]\nauto_pbr = [{}]\nauto_skin = {{ {} }}\nauto_normal = {{ {} }}\nauto_data = [{}]\n",
        gone.join(", "),
        skins.join(", "),
        normals.join(", "),
        data.join(", ")
    );
    std::fs::write(root.join("sdc-project.toml"), lists).unwrap();
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    idle_long(&mut m);
    let all = |suffix| (0..n).map(|i| key(i, suffix)).collect();
    (m, all(""), all("_n"))
}

/// Notes N-27, PB5: a bulk type change reads and writes the lists of what Tessalith wrote as often for 400 recorded
/// sets as for 40: a pick of the word already recorded, a change into PBR with the sets' normals and glow maps, and the
/// change back. Catches a list read or rewritten for each texture, and a batch that loses one of its edits.
#[test]
fn a_bulk_type_change_reads_the_recorded_lists_once() {
    let run = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        let (mut m, diffuses, normals) = recorded_sets(d.path(), n);
        let texts = |m: &AppModel| {
            (
                m.project.as_ref().unwrap().text(),
                m.sets_doc.as_ref().unwrap().text(),
            )
        };
        let lists = |m: &AppModel| {
            let s = m.sets_doc.as_ref().unwrap();
            let gone = |k: &String| k.starts_with("gone/");
            (
                s.auto_pbr().iter().filter(|k| !gone(k)).count(),
                s.auto_pbr().iter().filter(|k| gone(k)).count(),
                s.auto_skin().len(),
                s.auto_normal().into_values().collect::<Vec<_>>(),
            )
        };
        let mut out = vec![];
        let mut pick = |m: &mut AppModel, keys: &[String], st: &str| {
            let before = work(m);
            m.apply_bulk_edit(keys, "subtype", BulkOp::Set(json!(st)));
            out.push(work(m).since(before));
        };
        let start = texts(&m);
        assert_eq!(
            lists(&m),
            (0, n, n, vec!["normal".to_string(); n]),
            "fixture"
        );
        pick(&mut m, &normals, "normal");
        assert_eq!(lists(&m), (0, 0, n, vec![]), "the user's now");
        idle_long(&mut m);
        m.undo();
        idle_long(&mut m);
        assert_eq!(texts(&m), start, "one Undo");

        pick(&mut m, &diffuses, "pbr_albedo");
        assert_eq!(
            lists(&m),
            (n, 0, n, vec!["pbr_normal".to_string(); n]),
            "each glow map and normal follows"
        );
        for k in &normals {
            assert_eq!(file(&m, k, "subtype"), Some(json!("pbr_normal")), "{k}");
        }
        idle_long(&mut m);
        pick(&mut m, &diffuses, "diffuse");
        assert_eq!(
            lists(&m),
            (0, 0, n, vec!["normal".to_string(); n]),
            "and back"
        );
        assert_eq!(file(&m, "many/t000_g.png", "subtype"), None);
        idle_long(&mut m);
        m.undo();
        idle_long(&mut m);
        m.undo();
        idle_long(&mut m);
        assert_eq!(texts(&m), start, "two Undos");
        out
    };
    let (few, many) = (run(40), run(400));
    for (few, many) in few.iter().zip(&many) {
        println!("40 {few:?}, 400 {many:?}");
    }
    for (few, many) in few.iter().zip(&many) {
        assert!(few.is_once(*few), "40 {few:?}");
        assert!(many.is_once(*few), "40 {few:?}, 400 {many:?}");
    }
}

/// Notes E8, PB5: the note of the sets a bulk decision made looks up each texture and each earlier card once, not each
/// pair of them, and still names the new sets in plan order.
#[test]
fn the_note_of_new_sets_does_not_compare_every_pair() {
    let run = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        for f in ["new", "old"] {
            std::fs::create_dir_all(root.join(f)).unwrap();
        }
        let mut keys = vec![];
        for i in 0..n {
            keys.push(format!("new/t{i:03}_albedo2.png"));
            for k in [&keys[i], &format!("old/t{i:03}_d.png")] {
                image::RgbImage::from_pixel(8, 8, Rgb([i as u8, 90, 40]))
                    .save(root.join(k))
                    .unwrap();
            }
        }
        let mut m = opened_as_the_app(root, d.path().join("export"));
        // The order of the choices is not the plan's.
        keys.reverse();
        m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!("diffuse")));
        let start = sdc_gui::model::new_set_note::note_probes();
        idle_long(&mut m);
        let last = m.messages.entries().last().unwrap().text.clone();
        let want = format!(
            "{n} new sets: new/t000_albedo2, new/t001_albedo2, new/t002_albedo2 and {} more.",
            n - 3
        );
        assert_eq!(last, want);
        sdc_gui::model::new_set_note::note_probes() - start
    };
    let (few, many) = (run(40), run(400));
    assert!(many <= 11 * few, "{few} for 40, {many} for 400");
}

/// Notes NZ4, PB5: the set editor's rows find each texture's size tables by name, so 400 rows walk the `[files]` keys as
/// often as 40. Catches a walk over every key for each row.
#[test]
fn the_size_of_each_row_walks_the_keys_once_for_all() {
    let run = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        let (mut m, keys) = bulk_project(d.path(), n, "_d", "", Keyed::Half);
        // Owning and not owning a resize must both occur, whether or not the texture already has a [files] entry.
        let doc = m.project.as_mut().unwrap();
        for k in keys.iter().step_by(2) {
            doc.set_file_value(k, "resize", &json!("half"));
        }
        let before = sdc_gui::project::key_walks();
        let owns: Vec<bool> = keys.iter().map(|k| m.row_owns(k).resize).collect();
        let walks = sdc_gui::project::key_walks() - before;
        let want: Vec<bool> = (0..n).map(|i| i % 2 == 0).collect();
        assert_eq!(owns, want, "each row owns its resize, for {n}");
        walks
    };
    let (few, many) = (run(40), run(400));
    assert_eq!(few, many, "for 40 and for 400");
}

/// Note PB5: a batch that leaves the text as it was compares it with the saved one once, like any other. Catches the flag
/// put back through a second whole text.
#[test]
fn a_bulk_write_of_equal_values_compares_the_text_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let keys = strings(&[ROCK, LEAF]);
    let pick = |m: &mut AppModel| {
        let before = work(m);
        m.apply_bulk_edit(&keys, "mips.filter", BulkOp::Set(json!("tent")));
        work(m).since(before).doc_texts
    };
    for saved in [false, true] {
        pick(&mut m);
        idle_long(&mut m);
        if saved {
            m.save().unwrap();
        }
        let steps = m.history.undo.len();
        assert_eq!(pick(&mut m), [1, 0], "saved: {saved}");
        assert_eq!(m.history.undo.len(), steps);
        let p = m.project.as_ref().unwrap();
        assert_eq!((p.is_dirty(), p.user_dirty()), (!saved, !saved));
    }
}

/// Notes PB5, PB6: a bulk weighting pick over own weightings, a newer one while the full plan is out, a Copy of both
/// weighting and filter, and Reset all settings each write in one step and one plan, with the same project-wide work
/// for 40 textures as for 400. The last one wins on every texture.
#[test]
fn bulk_weighting_picks_are_one_step_of_flat_work() {
    use sdc_gui::worker::WorkerMsg;
    const ROW: &str = "encoder.bc7_weights";
    let run = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        let (mut m, keys) = bulk_project(
            d.path(),
            n,
            "_d",
            "[defaults]\nformat = \"bc7\"\nencoder.bc7_weights = \"alpha8\"\n",
            Keyed::None,
        );
        m.set_field(COPY_SOURCE, ROW, json!("alpha2"));
        m.apply_bulk_edit(&keys, ROW, BulkOp::Set(json!("alpha16")));
        idle_long(&mut m);
        m.hold_plan_results = true;
        let mut out = vec![];
        let mut step = |m: &mut AppModel, run: &dyn Fn(&mut AppModel), want: [Option<&str>; 2]| {
            let (before, steps, plans) = (work(m), m.history.undo.len(), m.generation());
            run(m);
            out.push(work(m).since(before));
            assert_eq!(m.history.undo.len(), steps + 1, "{want:?}: one step");
            assert_eq!(m.generation(), plans + 1, "{want:?}: one plan");
            let want = [
                want[0].map(|v| json!(v == "true")),
                want[1].map(|v| json!(v)),
            ];
            for k in &keys {
                let own = ["encoder.perceptual", ROW].map(|f| file(m, k, f));
                assert_eq!(own, want, "{k}");
            }
            // The fast re-plan lands, the full one stays out.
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
        };
        let off = Some("false");
        step(
            &mut m,
            &|m| m.apply_bulk_edit(&keys, ROW, BulkOp::Set(json!("linear"))),
            [off, Some("linear")],
        );
        step(
            &mut m,
            &|m| m.apply_bulk_edit(&keys, ROW, BulkOp::Set(json!("alpha4"))),
            [off, Some("alpha4")],
        );
        step(
            &mut m,
            &|m| {
                let fields = [ROW.to_string(), "mips.filter".to_string()];
                m.apply_copy_settings(COPY_SOURCE, &keys, &fields);
            },
            [off, Some("alpha2")],
        );
        step(&mut m, &|m| m.reset_all_settings(&keys), [None, None]);
        m.hold_plan_results = false;
        m.take_held();
        m.replan();
        idle_long(&mut m);
        out
    };
    let (few, many) = (run(40), run(400));
    for (i, (few, many)) in few.into_iter().zip(many).enumerate() {
        println!("{i}: 40 {few:?}, 400 {many:?}");
        assert!(
            few.is_once(few) && many.is_once(few),
            "{i}: {few:?}, {many:?}"
        );
    }
}

// ---- Note PP: a normal with a hair flow packed into it ----

const FLOW_ROLE: &str = "[files.\"x_flow.png\"]\nhelper.role = \"hairflow\"\n";
/// The fields the packed flow decides, and the hand-written spelling of the last one.
const FLOW_FIELDS: [&str; 5] = [
    "subtype",
    "alpha.policy",
    "alpha.exr_straight",
    "alpha.exact_opaque",
    "encoder.channel_guard.a",
];
const OWN: &str = "[files.\"x_n.png\"]\nsubtype = \"normal\"\nalpha.policy = \"data\"\nalpha.exr_straight = false\nalpha.exact_opaque = true\nencoder.channel_guard = { r = true, a = true }\n";

/// The set `x` with its flow packed into `x_n` (`own` is that file's entry), beside a plain normal `y_n`.
fn hair(dir: &Path, own: &str) -> AppModel {
    let files = ["x.png", "x_n.png", "x_flow.png", "y.png", "y_n.png"];
    let m = flat_fixture(dir, &files, &format!("{FLOW_ROLE}{own}"));
    let job = m.item("x_n.png").unwrap().job.as_ref().unwrap();
    assert!(job.fill.is_some(), "premise: packed, {:?}", job.status);
    m
}

fn flow_fields(m: &AppModel, k: &str) -> Vec<Option<serde_json::Value>> {
    FLOW_FIELDS.iter().map(|f| file(m, k, f)).collect()
}

/// Every edit that can reach the normal's entry leaves the packed fields as they are and still does the rest.
#[test]
fn edits_leave_a_packed_normals_own_type_and_alpha_alone() {
    let d = tempfile::tempdir().unwrap();
    // `y_n` chooses BC7: `alpha.exact_opaque` is BC7's alone, and BC5 is the PBR default (Note SG).
    let own = format!("{OWN}[files.\"y_n.png\"]\nformat = \"bc7\"\n");
    let mut m = hair(d.path(), &own);
    let (x, y) = ("x_n.png", "y_n.png");
    let before = flow_fields(&m, x);
    assert!(before.iter().all(Option::is_some), "premise: {before:?}");
    let steps = m.history.undo.len();
    let values = [
        json!("pbr_normal"),
        json!("remove"),
        json!(true),
        json!(false),
    ];
    for (f, v) in FLOW_FIELDS.into_iter().zip(&values) {
        m.set_field(x, f, v.clone());
        m.clear_field(x, f);
    }
    assert_eq!(flow_fields(&m, x), before, "single edits");
    assert_eq!(m.history.undo.len(), steps, "no empty steps");
    m.clear_field(x, sdc_gui::model::fields::CHANNEL_GUARD);
    idle_long(&mut m);
    assert_eq!(flow_fields(&m, x), before, "the guard row's reset");
    assert_eq!(file(&m, x, "encoder.channel_guard.r"), None);

    let both = strings(&[x, y]);
    let why = "set by the flow packed into this texture";
    // Straight alpha is no bulk field.
    let bulk = ["subtype", "alpha.policy", "alpha.exact_opaque"];
    for (f, v) in bulk.into_iter().zip([&values[0], &values[1], &values[3]]) {
        m.apply_bulk_edit(&both, f, BulkOp::Set(v.clone()));
        idle_long(&mut m);
        assert_eq!(flow_fields(&m, x), before, "bulk {f}");
        assert_eq!(file(&m, y, f), Some(v.clone()), "bulk {f} on {y}");
        let report = m.bulk.report.clone().unwrap();
        assert!(report.contains(why), "{report}");
    }
    m.set_field(y, "encoder.effort", json!("fast"));
    idle_long(&mut m);
    let mut fields = strings(&FLOW_FIELDS[..4]);
    fields.push("encoder.effort".into());
    m.apply_copy_settings(y, &strings(&[x]), &fields);
    idle_long(&mut m);
    assert_eq!(flow_fields(&m, x), before, "Copy settings");
    assert_eq!(file(&m, x, "encoder.effort"), Some(json!("fast")));

    for f in bulk {
        m.apply_bulk_edit(&both, f, BulkOp::Clear);
        assert_eq!(file(&m, y, f), None, "bulk Clear of {f} on {y}");
        idle_long(&mut m);
        assert_eq!(flow_fields(&m, x), before, "bulk Clear of {f}");
        let recorded = (f == "subtype").then(|| json!("normal"));
        assert_eq!(file(&m, y, f), recorded, "after recording {f} on {y}");
    }
    m.reset_all_settings(&both);
    idle_long(&mut m);
    assert_eq!(flow_fields(&m, x), before, "Reset all");
    assert_eq!(file(&m, x, "encoder.effort"), None, "Reset all");
}

/// Two tables name one normal and the engine lets the stem's win, so what Reset all keeps stays in the table that holds
/// it, byte for byte. Catches a kept value written back through the lookup, which finds the stem once the first table is
/// gone, and an `allow` cleared there. `y_n` has no flow and keeps its `allow` alone.
#[test]
fn reset_all_keeps_what_it_keeps_in_its_own_table() {
    let mut wrong = vec![];
    for (k, first, stem, policy, allow) in [
        ("x_n.png", "X_n.png", "x_n", true, true),
        ("x_n.png", "X_n.png", "x_n", true, false),
        ("y_n.png", "Y_n.png", "y_n", false, true),
    ] {
        let policy = if policy {
            "alpha.policy = \"remove\" # mine\n"
        } else {
            ""
        };
        let allow = if allow {
            "allow = [ \"DIM-SMALL\" ]\n"
        } else {
            ""
        };
        let own = format!(
            "\n[files.\"{first}\"]\n{policy}encoder.effort = \"fast\"\n{allow}\n[files.{stem}]\nalpha.policy = \"data\"\nallow = [\"TAG-UNORM-PBR\"]\n"
        );
        let d = tempfile::tempdir().unwrap();
        let mut m = hair(d.path(), &own);
        let doc = |m: &AppModel| m.project.as_ref().unwrap().text();
        let (before, steps) = (doc(&m), m.history.undo.len());
        m.reset_all_settings(&strings(&[k]));
        idle_long(&mut m);
        // The recorder gives `y_n` its type again (TY3).
        let want = before.replace("encoder.effort = \"fast\"\n", "");
        if doc(&m) != want {
            wrong.push((want, doc(&m)));
        }
        assert_eq!(m.history.undo.len(), steps + 1, "one step");
        m.undo();
        assert_eq!(doc(&m), before);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A type picked by hand has no flow file behind it: a value its entry should not hold can still be cleared.
#[test]
fn a_hand_picked_flow_types_stale_alpha_settings_clear() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"x_n.png\"]\nsubtype = \"hair_normal_flow\"\nalpha.exr_straight = false\nalpha.exact_opaque = true\n";
    let mut m = flat_fixture(d.path(), &["x.png", "x_n.png"], toml);
    let k = strings(&["x_n.png"]);
    let guard = "alpha.exact_opaque";
    m.apply_bulk_edit(&k, guard, BulkOp::Set(json!(false)));
    assert_eq!(file(&m, &k[0], guard), Some(json!(true)), "off");
    m.apply_bulk_edit(&k, guard, BulkOp::Clear);
    assert_eq!(file(&m, &k[0], guard), None);
    idle_long(&mut m);
    m.clear_field(&k[0], "alpha.exr_straight");
    assert_eq!(file(&m, &k[0], "alpha.exr_straight"), None);
    idle_long(&mut m);
    m.apply_bulk_edit(&k, "subtype", BulkOp::Set(json!("normal")));
    assert_eq!(file(&m, &k[0], "subtype"), Some(json!("normal")));
}

/// The document says `normal`, which takes BC5, BC3 and any header; the packed type does not. (BC5 is also hidden from a
/// single pick by another rule, so BC3 is the one that tells the two types apart there.)
#[test]
fn a_packed_normals_format_tag_and_header_are_judged_as_the_packed_type() {
    use engine::config::{ColorTag, Format};
    for own in ["", "[files.\"x_n.png\"]\nsubtype = \"normal\"\n"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = hair(d.path(), own);
        let k = strings(&["x_n.png"]);
        let entry = |m: &AppModel| m.project.as_ref().unwrap().entry_fields("x_n.png");
        let before = entry(&m);
        m.set_format(&k[0], Format::Bc5, ColorTag::Unorm);
        for (f, v) in [
            ("format", "bc5"),
            ("format", "bc3"),
            ("color.tag", "srgb"),
            ("header", "legacy"),
        ] {
            m.set_field(&k[0], f, json!(v));
            assert_eq!(entry(&m), before, "{f}, {own}");
            m.apply_bulk_edit(&k, f, BulkOp::Set(json!(v)));
            assert_eq!(entry(&m), before, "bulk {f}, {own}");
            let report = m.bulk.report.take().unwrap();
            assert!(report.contains("on 1 of 1: "), "{report}");
        }
        m.set_field(&k[0], "header", json!("dx10"));
        assert_eq!(file(&m, &k[0], "header"), Some(json!("dx10")));
        m.set_format(&k[0], Format::Rgba8, ColorTag::Unorm);
        idle_long(&mut m);
        assert_eq!(file(&m, &k[0], "format"), Some(json!("rgba8")));
        m.set_field(&k[0], "header", json!("legacy"));
        assert_eq!(file(&m, &k[0], "header"), Some(json!("legacy")));
    }
}

/// A header is judged with the format and tag the copy writes beside it, by the plan and the write alike.
#[test]
fn a_copied_header_is_judged_on_the_copied_format() {
    // (the source's entry, the packed normal's, the format and header it ends with, what the report says)
    let rgba8 = "format = \"rgba8\"\ncolor.tag = \"unorm\"\nheader = \"legacy\"\n";
    let bc7 = "format = \"bc7\"\ncolor.tag = \"unorm\"\nheader = \"legacy\"\n";
    let cases = [
        (
            rgba8,
            "format = \"bc7\"\nheader = \"dx10\"\n",
            ("rgba8", Some("legacy")),
            "written to 1 of 1",
        ),
        (
            bc7,
            "format = \"rgba8\"\n",
            ("bc7", None),
            "this format has no legacy header",
        ),
    ];
    let mut wrong = vec![];
    for (from, to, (format, header), said) in cases {
        for fields in [["header", "format"], ["format", "header"]] {
            let d = tempfile::tempdir().unwrap();
            let own = format!("[files.\"x_n.png\"]\n{to}[files.\"y_n.png\"]\n{from}");
            let mut m = hair(d.path(), &own);
            m.apply_copy_settings("y_n.png", &strings(&["x_n.png"]), &strings(&fields));
            assert_eq!(file(&m, "x_n.png", "format"), Some(json!(format)));
            let got = file(&m, "x_n.png", "header");
            if got != header.map(|h| json!(h)) {
                wrong.push((format, fields, got));
                continue;
            }
            let report = m.bulk.report.clone().unwrap();
            let line = report
                .lines()
                .find(|l| l.starts_with("DDS header"))
                .unwrap();
            assert!(line.contains(said), "{report}");
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Note PV: a bulk type change, its follow-ons and Undo leave a list of what Tessalith wrote that can't be read, and an
/// element of one, as the user wrote them.
#[test]
fn a_bulk_type_change_leaves_a_list_it_cannot_read() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, diffuses, _) = recorded_sets(d.path(), 2);
    let project = d.path().join("textures/sdc-project.toml");
    let theirs = "[project]\nauto_pbr = 3 # mine\nauto_normal = [\"many/t000_n.png\"] # mine\nauto_data = \"later\" # mine\n";
    std::fs::write(&project, theirs).unwrap();
    m.reload_documents();
    idle_long(&mut m);
    let text = |m: &AppModel| m.sets_doc.as_ref().unwrap().text();
    for st in ["pbr_albedo", "diffuse"] {
        m.apply_bulk_edit(&diffuses, "subtype", BulkOp::Set(json!(st)));
        idle_long(&mut m);
        assert_eq!(
            file(&m, &diffuses[0], "subtype"),
            Some(json!(st)),
            "premise"
        );
        assert_eq!(text(&m), theirs, "{st}");
    }
    m.undo();
    idle_long(&mut m);
    assert_eq!(text(&m), theirs, "Undo");

    let theirs = "[project]\nauto_pbr = [7]\nauto_normal = { \"x.png\" = 3 }\n";
    std::fs::write(&project, theirs).unwrap();
    m.reload_documents();
    idle_long(&mut m);
    m.apply_bulk_edit(&diffuses, "subtype", BulkOp::Set(json!("pbr_albedo")));
    idle_long(&mut m);
    let now = text(&m);
    assert!(now.contains("auto_pbr = [") && now.contains("7"), "{now}");
    assert!(now.contains("\"x.png\" = 3"), "{now}");
    assert!(!m.sets_doc.as_ref().unwrap().auto_pbr().is_empty(), "{now}");
    m.apply_bulk_edit(&diffuses, "subtype", BulkOp::Set(json!("diffuse")));
    idle_long(&mut m);
    assert!(text(&m).contains("auto_pbr = [7]\n"), "{}", text(&m));
}

/// While a texture's own type change is being planned, every row judged by its type waits, not the bake rows alone
/// (backlog L56). A copy onto it waits too, unless it writes the type itself. Once the plan lands, both write.
#[test]
fn a_planned_type_change_makes_every_row_wait() {
    use sdc_gui::model::bulk::plan_bulk_effort;
    use sdc_gui::model::fields::{all_fields, PLAN_WAIT, WEIGHTING};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_field(ROCK, "encoder.effort", json!("fast"));
    idle_long(&mut m);
    m.set_field(NORMAL, "subtype", json!("normal"));
    let wait = Change::Skip(PLAN_WAIT.to_string());
    let ks = strings(&[NORMAL]);
    let rows = [
        ("mips.normal_base", json!("keep")),
        (WEIGHTING, json!("alpha4")),
        ("mips.levels", json!("none")),
    ];
    let listed = all_fields();
    for (f, v) in &rows {
        assert!(listed.iter().any(|r| r.0 == *f), "premise: {f} is a row");
        let plan = plan_bulk_edit(&m, &ks, f, &BulkOp::Set(v.clone()));
        assert_eq!(plan[0].1, wait, "{f}");
    }
    assert_eq!(plan_bulk_effort(&m, &ks, "fast")[0].1, wait, "Effort");
    let copy = strings(&["encoder.effort"]);
    m.apply_copy_settings(ROCK, &ks, &copy);
    let report = m.bulk.report.clone().unwrap();
    assert!(report.contains(PLAN_WAIT), "{report}");
    assert_eq!(file(&m, NORMAL, "encoder.effort"), None);

    idle_long(&mut m);
    for (f, v) in &rows {
        let plan = plan_bulk_edit(&m, &ks, f, &BulkOp::Set(v.clone()));
        assert_eq!(plan[0].1, Change::Write, "{f}");
    }
    m.apply_copy_settings(ROCK, &ks, &copy);
    assert_eq!(file(&m, NORMAL, "encoder.effort"), Some(json!("fast")));
}

/// Green waits per texture as the other rows do, on the Green row and in Copy settings: a normal changed to another type
/// whose plan failed keeps its old job (backlog L56).
#[test]
fn green_waits_for_a_planned_type_change() {
    use sdc_gui::model::fields::GREEN_FIELD;
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    const AGAIN: &str = "The plan must run again first.";
    let toml = "[files.\"a_n.png\"]\nsubtype = \"normal\"\n\
        [files.\"b_n.png\"]\nsubtype = \"normal\"\n\
        [files.\"c_n.png\"]\nsubtype = \"normal\"\nchannels.green_convention = \"opengl\"\n";
    // `b_n.png` changed to a diffuse whose plan failed: every write starts a plan, so each path has its own project.
    let failed = |d: &std::path::Path| {
        let mut m = flat_fixture(d, &["a_n.png", "b_n.png", "c_n.png"], toml);
        for (n, k) in ["a_n.png", "b_n.png"].into_iter().enumerate() {
            m.click_item(k, n > 0, false);
        }
        let (partial, _full) = held_edit(&mut m, |m| {
            m.set_field("b_n.png", "subtype", json!("diffuse"));
        });
        m.handle_held(WorkerMsg::Planned {
            generation: m.generation(),
            result: Err(PlanFailure {
                exit_code: 2,
                message: "the input folder is gone".into(),
            }),
        });
        m.handle_held(partial);
        m.dialog = None;
        m
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = failed(d.path());
    let both = strings(&["a_n.png", "b_n.png"]);
    let view = m.bulk_view();
    assert_eq!(view.green.note, "applies to 1 of 2");
    assert!(view.green.hover.contains(AGAIN), "{}", view.green.hover);
    let alone = sdc_gui::model::bulk::green_reach(&m, &strings(&["b_n.png"]));
    let row = (alone.label.as_str(), alone.note.as_str(), alone.wait);
    assert_eq!(row, ("Green", "applies to 0 of 1", Some(AGAIN)));
    let done = m.decide_many_green(&both, engine::config::GreenConvention::Directx);
    assert_eq!(done, Ok(1));
    assert_eq!(file(&m, "b_n.png", "channels.green_convention"), None);
    let d = tempfile::tempdir().unwrap();
    let mut m = failed(d.path());
    m.apply_copy_settings("c_n.png", &both, &strings(&[GREEN_FIELD.0]));
    let report = m.bulk.report.clone().unwrap();
    assert!(report.starts_with("Green: written to 1 of 2; "), "{report}");
    assert!(report.contains(AGAIN), "{report}");
    assert_eq!(file(&m, "b_n.png", "channels.green_convention"), None);
}

/// The type a packed flow gives its normal is no pending change, whatever the normal's own entry says; a hand-picked
/// Hair normal + flow is one (backlog L56, Note PP).
#[test]
fn a_packed_flow_makes_no_row_wait() {
    use sdc_gui::model::fields::PLAN_WAIT;
    let d = tempfile::tempdir().unwrap();
    let mut m = hair(d.path(), OWN);
    let levels = |m: &AppModel, k: &str| {
        let pick = BulkOp::Set(json!("none"));
        plan_bulk_edit(m, &strings(&[k]), "mips.levels", &pick)[0]
            .1
            .clone()
    };
    m.set_field("x_n.png", "mips.filter", json!("box"));
    assert_eq!(levels(&m, "x_n.png"), Change::Write);
    idle_long(&mut m);
    m.set_field("y_n.png", "subtype", json!("hair_normal_flow"));
    assert_eq!(levels(&m, "y_n.png"), Change::Skip(PLAN_WAIT.into()));
    idle_long(&mut m);
}

/// A copy of Format and DDS header onto a packed normal with two hand-written tables reports only what the engine then
/// applies (backlog L65).
#[test]
fn a_copy_onto_two_tables_reports_what_the_plan_takes() {
    let two = "[files.\"X_n.png\"]\nheader = \"dx10\"\n[files.x_n]\nformat = \"bc7\"\n\
        [files.\"y_n.png\"]\nsubtype = \"normal\"\nformat = \"rgba8\"\nheader = \"legacy\"\n";
    let d = tempfile::tempdir().unwrap();
    let mut m = hair(d.path(), two);
    m.apply_copy_settings(
        "y_n.png",
        &strings(&["x_n.png"]),
        &strings(&["format", "header"]),
    );
    idle_long(&mut m);
    let report = m.bulk.report.clone().unwrap();
    let p = &m.item("x_n.png").unwrap().job.as_ref().unwrap().profile;
    let p = serde_json::to_value(p).unwrap();
    for (label, field, want) in [
        ("Format", "format", "rgba8"),
        ("DDS header", "header", "legacy"),
    ] {
        let line = report.lines().find(|l| l.starts_with(label));
        let line = line.unwrap_or_else(|| panic!("{label}: {report}"));
        assert!(line.contains("written to 1 of 1"), "{report}");
        assert_eq!(p[field], json!(want), "{label}: {report}\n{p}");
    }
}

/// A green write refused by text that can't be used is not counted as written, by the Green row or a copy (backlog
/// T113).
#[test]
fn a_refused_green_is_not_reported_as_written() {
    use engine::config::GreenConvention;
    let toml = "[files.\"a_n.png\"]\nsubtype = \"normal\"\nchannels = \"opengl\"\n\
        [files.\"b_n.png\"]\nsubtype = \"normal\"\n\
        [files.\"c_n.png\"]\nsubtype = \"normal\"\nchannels.green_convention = \"opengl\"\n";
    let d = tempfile::tempdir().unwrap();
    let mut m = flat_fixture(d.path(), &["a_n.png", "b_n.png", "c_n.png"], toml);
    for (n, k) in ["a_n.png", "b_n.png"].into_iter().enumerate() {
        m.click_item(k, n > 0, false);
    }
    let view = m.bulk_view();
    assert_eq!(view.green.note, "applies to 1 of 2");
    let done = m.decide_many_green(&strings(&["a_n.png", "b_n.png"]), GreenConvention::Opengl);
    assert_eq!(done, Ok(1));
    assert_eq!(
        m.bulk.report.as_deref(),
        Some("Green: OpenGL written to 1 of 2")
    );
    idle_long(&mut m);
    m.apply_copy_settings(
        "c_n.png",
        &strings(&["a_n.png"]),
        &strings(&["channels.green_convention"]),
    );
    let report = m.bulk.report.clone().unwrap();
    assert!(report.starts_with("Green: written to 0 of 1; "), "{report}");
}

/// A pending type change between types that take no green brings up no Green row (backlog L56).
#[test]
fn a_pending_colour_type_change_shows_no_green_row() {
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    let toml =
        "[files.\"a.png\"]\nsubtype = \"diffuse\"\n[files.\"b.png\"]\nsubtype = \"diffuse\"\n";
    let d = tempfile::tempdir().unwrap();
    let mut m = flat_fixture(d.path(), &["a.png", "b.png"], toml);
    let (partial, _full) = held_edit(&mut m, |m| {
        m.set_field("b.png", "subtype", json!("glow"));
    });
    let both = strings(&["a.png", "b.png"]);
    let running = |m: &AppModel| sdc_gui::model::bulk::green_reach(m, &both).label;
    assert_eq!(running(&m), "", "running");
    m.handle_held(WorkerMsg::Planned {
        generation: m.generation(),
        result: Err(PlanFailure {
            exit_code: 2,
            message: "the input folder is gone".into(),
        }),
    });
    m.handle_held(partial);
    let plan = plan_bulk_edit(&m, &both, "mips.levels", &BulkOp::Set(json!("none")));
    let again = Change::Skip("The plan must run again first.".to_string());
    assert_eq!(plan[1].1, again, "premise: b.png waits");
    assert_eq!(running(&m), "", "failed");
}

/// A selection of cubemaps only says on its Filter and Edge rows that they change no pixel; the rows still write.
#[test]
fn a_selection_of_cubes_says_the_filter_and_edge_do_nothing() {
    use sdc_gui::model::bulk::bulk_fields;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    for k in [ROCK, LEAF] {
        m.set_field(k, "subtype", json!("cubemap"));
        m.set_field(k, "alpha.policy", json!("blend"));
        idle_long(&mut m);
    }
    assert!(bulk_fields(&m, &strings(&[ROCK, LEAF]))
        .iter()
        .all(|r| r.field != KEEP_HIDDEN));
    let idle = |m: &AppModel, keys: &[&str]| {
        bulk_fields(m, &strings(keys))
            .into_iter()
            .filter(|r| r.hover.starts_with("no effect on a cubemap"))
            .map(|r| {
                assert!(r.applies > 0, "{}", r.field);
                r.field
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(idle(&m, &[ROCK, LEAF]), ["mips.filter", "mips.edge"]);
    assert_eq!(idle(&m, &[ROCK, LEAF, NORMAL]), [""; 0]);
    assert_eq!(idle(&m, &[NORMAL, ROCK]), [""; 0]);
}

#[test]
fn bulk_format_and_tag_follow_a_failed_mode_switch() {
    use engine::config::{ColorTag, Format, Target};
    use sdc_gui::model::bulk::bulk_fields;
    let choices =
        [Target::Vanilla, Target::Cs].map(|to| {
            let d = tempfile::tempdir().unwrap();
            let mut m = support::textures_fixture(d.path(), &["a.png", "b.png"],
            "[files.\"a.png\"]\nsubtype = \"diffuse\"\n[files.\"b.png\"]\nsubtype = \"diffuse\"\n");
            let keys = strings(&["a.png", "b.png"]);
            if to == Target::Cs {
                m.set_target(Target::Vanilla);
            } else {
                for k in &keys {
                    m.decide(k, Answer::Subtype(engine::config::Subtype::PbrAlbedo));
                }
            }
            idle_long(&mut m);
            assert_ne!(m.target, to);
            m.hold_plan_results = true;
            m.set_target(to);
            crate::sets_model::fail_the_plan(&mut m);
            m.hold_plan_results = false;
            let rows = bulk_fields(&m, &keys);
            let options = |f| &rows.iter().find(|r| r.field == f).unwrap().option_reach;
            let hdr = options("format")
                .iter()
                .any(|(_, v, _)| *v == json!(Format::Rgba16f));
            let tag = json!(if to == Target::Cs {
                ColorTag::Unorm
            } else {
                ColorTag::Srgb
            });
            let reach = options("color.tag")
                .iter()
                .find(|(_, v, _)| v == &tag)
                .map(|r| r.2);
            let op = BulkOp::Set(tag.clone());
            let writes = plan_bulk_edit(&m, &keys, "color.tag", &op)
                .iter()
                .filter(|(_, c)| *c == Change::Write)
                .count();
            let before = m.project.as_ref().unwrap().text();
            m.apply_bulk_edit(&keys, "color.tag", op);
            let written = if to == Target::Cs {
                keys.iter()
                    .all(|k| file(&m, k, "color.tag").as_ref() == Some(&tag))
            } else {
                m.project.as_ref().unwrap().text() == before
            };
            m.apply_bulk_edit(&keys, "format", BulkOp::Set(json!(Format::Rgba16f)));
            if to == Target::Cs {
                for key in &keys {
                    assert_eq!(file(&m, key, "format"), Some(json!(Format::Rgba16f)));
                    assert_eq!(
                        file(&m, key, "color.tag"),
                        Some(json!(ColorTag::NotApplicable))
                    );
                }
            } else {
                assert_eq!(m.project.as_ref().unwrap().text(), before);
            }
            (hdr, reach, writes, written)
        });
    assert_eq!(choices, [(false, None, 0, true), (true, Some(2), 2, true)]);
}

#[test]
fn copy_retries_the_tag_under_the_new_mode() {
    use engine::config::Target;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::textures_fixture(
        d.path(),
        &["a.png", "b.png"],
        "[files.\"a.png\"]\nsubtype = \"diffuse\"\n[files.\"b.png\"]\nsubtype = \"diffuse\"\n",
    );
    m.set_target(Target::Vanilla);
    idle_long(&mut m);
    assert_eq!(m.target, Target::Vanilla);
    m.hold_plan_results = true;
    m.set_target(Target::Cs);
    m.edit_docs("Source", None, true, |p, _| {
        p.set_file_value("a.png", "subtype", &json!("pbr_albedo"));
        p.set_file_value("a.png", "color.tag", &json!("srgb"));
    });
    crate::sets_model::fail_the_plan(&mut m);
    m.apply_copy_settings(
        "a.png",
        &strings(&["b.png"]),
        &strings(&["subtype", "color.tag"]),
    );
    assert_eq!(file(&m, "b.png", "subtype"), Some(json!("pbr_albedo")));
    assert_eq!(file(&m, "b.png", "color.tag"), Some(json!("srgb")));
}
