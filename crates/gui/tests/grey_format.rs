//! Note JG (owner, 2026-11-15): a grey map (every sub-type of the Grayscale category) is BC4, R8 or L16, UNORM, in the
//! GUI. No picker offers another format, no GUI write lands one, and one already in the project or a preset resolves
//! itself on the settled plan, with an Info row. More generally, a (format, tag) pair the type does not allow is never
//! kept: an own pin is dropped so the type's default applies, else the best allowed format is pinned.
use crate::support;
use engine::config::{Category, ColorTag, Format, Subtype, Target};
use engine::presets::PresetRegistry;
use sdc_gui::model::bulk::BulkOp;
use sdc_gui::model::fields::encoding_options;
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use serde_json::json;
use std::path::Path;
use std::time::Duration;
use support::idle;

const SK: &str = "landscape/body_sk.png";
const NORMAL: &str = "landscape/rock01_normal.png";
const GREY_OK: [(Format, ColorTag); 3] = [
    (Format::Bc4, ColorTag::Unorm),
    (Format::R8, ColorTag::Unorm),
    (Format::L16, ColorTag::Unorm),
];

fn grey_types() -> impl Iterator<Item = Subtype> {
    Subtype::ALL
        .into_iter()
        .filter(|s| s.category() == Category::Grayscale)
}

/// The fixture folder plus a grey `body_sk.png`, with `sdc_toml` written first when given.
fn opened_with(dir: &Path, sdc_toml: Option<&str>) -> AppModel {
    let root = support::mod_folder(dir);
    image::ImageBuffer::from_fn(32, 32, |x, _| image::Luma([100u8 + x as u8]))
        .save(root.join(SK))
        .unwrap();
    if let Some(t) = sdc_toml {
        std::fs::write(root.join("sdc.toml"), t).unwrap();
    }
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, support::session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    idle(&mut m);
    m
}

#[test]
fn l16_bulk_depth_must_come_from_a_type_that_can_use_it() {
    use sdc_gui::model::bulk::bulk_encodings;
    let d = tempfile::tempdir().unwrap();
    let root = support::mod_folder(d.path());
    let height = "landscape/hill_p.png";
    image::ImageBuffer::from_fn(16, 16, |x, y| image::Luma([(x + y) as u8]))
        .save(root.join(height))
        .unwrap();
    image::ImageBuffer::from_fn(16, 16, |x, y| {
        image::Rgb([32768u16 + x as u16, 32768 + y as u16, 65535])
    })
    .save(root.join(NORMAL))
    .unwrap();
    std::fs::write(
        root.join("sdc.toml"),
        format!("[files.\"{NORMAL}\"]\nsubtype = \"pbr_normal\"\n[files.\"{height}\"]\nsubtype = \"height\"\n"),
    )
    .unwrap();
    let mut m = AppModel::new(GuiSettings::default(), None, support::session());
    m.open_folder(root);
    idle(&mut m);
    for (k, st, bits) in [
        (NORMAL, Subtype::PbrNormal, 16),
        (height, Subtype::Height, 8),
    ] {
        assert_eq!(pair(&m, k).0, st);
        assert_eq!(m.item(k).unwrap().source.as_ref().unwrap().bit_depth, bits);
    }
    let choices = bulk_encodings(&m, &[NORMAL.into(), height.into()]);
    assert!(choices.iter().any(|(f, _)| *f == Format::R8));
    assert!(
        !choices.iter().any(|(f, _)| *f == Format::L16),
        "{choices:?}"
    );
}

#[test]
fn l16_is_offered_by_depth_or_current_choice_and_for_a_mixed_selection() {
    use sdc_gui::model::{bulk::bulk_encodings, fields::texture_encodings};
    let d = tempfile::tempdir().unwrap();
    let root = support::mod_folder(d.path());
    let deep = "landscape/deep_sk.png";
    let pinned = "landscape/pin_sk.png";
    for name in [SK, pinned] {
        image::ImageBuffer::from_fn(16, 16, |x, y| image::Luma([(x + y) as u8]))
            .save(root.join(name))
            .unwrap();
    }
    image::ImageBuffer::from_fn(16, 16, |x, y| image::Luma([0x4200 + (x + y) as u16]))
        .save(root.join(deep))
        .unwrap();
    let config = format!(
        r#"
[files."{SK}"]
subtype = "skin_sk"
[files."{deep}"]
subtype = "skin_sk"
[files."{pinned}"]
subtype = "skin_sk"
format = "l16"
"#
    );
    std::fs::write(root.join("sdc.toml"), config).unwrap();
    let mut m = AppModel::new(
        GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        },
        None,
        support::session(),
    );
    m.open_folder(root);
    idle(&mut m);
    let bulk = |keys: &[String]| {
        bulk_encodings(&m, keys)
            .iter()
            .any(|(f, _)| f.id() == "l16")
    };
    assert!(!bulk(&[SK.into()]));
    assert!(bulk(&[SK.into(), deep.into()]));
    assert!(bulk(&[pinned.into()]));
    for (key, want) in [(SK, false), (deep, true), (pinned, true)] {
        let i = m.item(key).unwrap();
        let options = texture_encodings(
            m.target,
            i.job.as_ref().unwrap(),
            i.analysis.as_deref(),
            i.source.as_ref(),
            false,
        );
        assert_eq!(
            options
                .iter()
                .any(|(_, l)| l == "L16 · linear (one channel, 16-bit, uncompressed)"),
            want,
            "{key}: {options:?}"
        );
    }
    m.apply_copy_settings(pinned, &[SK.to_string()], &["format".to_string()]);
    idle(&mut m);
    assert_eq!(pair(&m, SK).1, Format::L16);
    m.apply_bulk_edit(
        &[SK.into(), deep.into()],
        "format",
        BulkOp::Set(json!("l16")),
    );
    idle(&mut m);
    assert_eq!(pair(&m, deep).1, Format::L16);
}

fn pair(m: &AppModel, k: &str) -> (Subtype, Format, ColorTag) {
    let p = &m
        .item(k)
        .and_then(|i| i.job.as_ref())
        .expect("a job")
        .profile;
    (p.subtype, p.format, p.color.tag)
}

fn own(m: &AppModel, k: &str, f: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(k, f)
}

/// Note NS11: an undone fix leaves a grey map on BC7. Beside a BC7 albedo the bulk Format row still offers BC4 and R8:
/// BC7 is the albedo's alone, so the two share no format and every format either allows is listed. The grey map by
/// itself offers its own two. Catches a list built from the pair a picker shows only because it is the current one.
#[test]
fn the_bulk_format_row_keeps_a_grey_maps_formats_after_its_fix_is_undone() {
    use sdc_gui::model::bulk::{bulk_encodings, bulk_fields};
    const ALBEDO: &str = "landscape/rock01.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with(
        d.path(),
        Some(
            "[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\n\n[files.\"landscape/rock01.png\"]\nsubtype = \"pbr_albedo\"\nformat = \"bc7\"\n",
        ),
    );
    m.undo();
    idle(&mut m);
    assert_eq!(pair(&m, SK).1, Format::Bc7, "premise: the fix is undone");
    assert_eq!(
        pair(&m, ALBEDO),
        (Subtype::PbrAlbedo, Format::Bc7, ColorTag::Srgb)
    );
    let formats = |keys: &[String]| -> Vec<Format> {
        bulk_encodings(&m, keys).into_iter().map(|e| e.0).collect()
    };
    let keys = [SK.to_string(), ALBEDO.to_string()];
    let both = formats(&keys);
    for f in [Format::Bc4, Format::R8, Format::Bc7] {
        assert!(both.contains(&f), "{f:?}: {both:?}");
    }
    assert_eq!(formats(&[SK.into()]), [Format::Bc4, Format::R8]);
    let rows = bulk_fields(&m, &keys);
    let row = rows.iter().find(|r| r.field == "format").unwrap();
    assert_eq!(
        row.value,
        Some(json!("bc7")),
        "the row shows what both have"
    );
    for label in ["BC4", "R8", "BC7"] {
        let reach = row.option_reach.iter().find(|o| o.0 == label).map(|o| o.2);
        assert_eq!(reach, Some(1), "{label} reaches the one that allows it");
    }
}

/// Note NS11: the closed bulk Format combo names the current format by its label although its list does not offer it.
#[test]
fn the_bulk_format_row_names_a_current_format_it_does_not_offer() {
    use eframe::egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    const OTHER: &str = "landscape/rock01.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with(
        d.path(),
        Some(
            "[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\n\n[files.\"landscape/rock01.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\n",
        ),
    );
    m.undo();
    idle(&mut m);
    m.click_item(SK, false, false);
    m.click_item(OTHER, true, false);
    support::open_texture_groups(&mut m);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1100.0, 1500.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    let shown: Vec<_> = h
        .query_all_by_role(Role::ComboBox)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("Format"))
        .map(|n| n.accesskit_node().value().unwrap_or_default().to_string())
        .collect();
    assert_eq!(shown, ["BC7"]);
    h.get_by_role_and_label(Role::ComboBox, "Format").click();
    h.run();
    let list: Vec<String> = h
        .query_all_by_label_contains(" bpp")
        .map(|n| n.accesskit_node().label().unwrap().to_string())
        .collect();
    assert!(
        list.iter().any(|l| l.starts_with("BC4")) && list.iter().any(|l| l.starts_with("R8")),
        "the open list offers the grey formats: {list:?}"
    );
    assert!(
        !list.iter().any(|l| l.starts_with("BC7")),
        "the open list leaves the current BC7 out: {list:?}"
    );
}

/// Both `[files]` and the type's layer give `body_sk.png` BC7, so its cleanup takes two rounds: clear, then pin.
const TWO_ROUNDS: &str =
    "[subtypes.skin_sk]\nformat = \"bc7\"\n\n[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\n";

/// Notes NS12, NW8: a reload of either document between the two rounds of a cleanup starts it again on the documents
/// just read. A reread `sdc.toml` that holds the pin again gets the whole fix, and the fix is a step of its own, whose
/// Undo stays undone and keeps Redo. Catches a reload that leaves the round count: round 2 skips an own pin, and records
/// no judgement for its step.
#[test]
fn a_reload_between_the_rounds_starts_the_cleanup_again() {
    use sdc_gui::model::DocKind;
    let mut bad = vec![];
    for how in ["conflict dialog", "focus return", "sets document"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened_with(d.path(), None);
        let toml = m.root.clone().unwrap().join("sdc.toml");
        std::fs::write(&toml, TWO_ROUNDS).unwrap();
        m.hold_plan_results = true;
        m.reload_documents();
        let end = std::time::Instant::now() + Duration::from_secs(60);
        while own(&m, SK, "format").is_some() {
            assert!(std::time::Instant::now() < end, "round 1 never ran");
            m.poll();
            for x in m.take_held() {
                m.handle_held(x);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(m.full_plan_pending(), "premise: round 2 waits for its plan");
        let reread = format!("{TWO_ROUNDS}# by another editor\n");
        match how {
            "conflict dialog" => {
                std::fs::write(&toml, &reread).unwrap();
                assert!(m.save().is_err(), "premise: the save meets the edit");
                m.resolve_external_change(DocKind::SdcToml, false);
            }
            "focus return" => {
                m.save().unwrap();
                std::fs::write(&toml, &reread).unwrap();
                assert_eq!(m.check_sources(), 1, "premise: the hand edit is seen");
            }
            _ => {
                let path = m.sets_doc.as_ref().unwrap().path().to_path_buf();
                let mut text = std::fs::read_to_string(&path).unwrap_or_default();
                text.push_str("# by another editor\n");
                std::fs::write(&path, text).unwrap();
                m.resolve_external_change(DocKind::Project, false);
                let read = m.sets_doc.as_ref().unwrap().saved_text();
                assert!(
                    read.contains("# by another editor"),
                    "the reload read the changed file"
                );
            }
        }
        let pinned = how != "sets document";
        assert_eq!(own(&m, SK, "format").is_some(), pinned, "premise: {how}");
        m.hold_plan_results = false;
        for x in m.take_held() {
            m.handle_held(x);
        }
        idle(&mut m);
        let fixed = pair(&m, SK).1;
        m.undo();
        idle(&mut m);
        if fixed != Format::Bc4 || !m.can_redo() {
            bad.push((how, fixed, m.can_redo()));
        }
    }
    assert!(bad.is_empty(), "(path, format, Redo kept): {bad:?}");
}

/// `body_sk.png` typed `skin_sk` by hand, no format of its own: BC4 from the built-in preset.
fn typed_sk(dir: &Path) -> AppModel {
    opened_with(
        dir,
        Some("[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\n"),
    )
}

#[test]
fn every_grey_picker_lists_bc4_r8_and_l16_only() {
    let reg = PresetRegistry::builtin().unwrap();
    for t in [Target::Cs, Target::Vanilla] {
        for st in grey_types() {
            let p = reg.base_profile(t, st);
            let engine = engine::policy::allowed_encodings(st, t);
            let gui: Vec<_> = encoding_options(t, &p)
                .into_iter()
                .map(|(e, _)| e)
                .collect();
            assert!(
                gui.iter().all(|e| GREY_OK.contains(e)),
                "{st:?} under {t:?} offers {gui:?}"
            );
            if !engine.is_empty() {
                assert!(
                    gui.contains(&(Format::Bc4, ColorTag::Unorm)),
                    "{st:?} {t:?}"
                );
            }
        }
    }
}

/// The owner's project: `_sk` typed `skin_sk` and pinned BC7. Opening it resolves the pin away (BC4 from the type),
/// says so as an Info row, and leaves the project unsaved so Save writes it.
#[test]
fn a_bc7_pin_on_a_skin_sk_resolves_to_bc4_on_open() {
    let d = tempfile::tempdir().unwrap();
    let m = opened_with(
        d.path(),
        Some(
            "[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\ncolor.tag = \"unorm\"\n",
        ),
    );
    assert_eq!(
        pair(&m, SK),
        (Subtype::SkinSk, Format::Bc4, ColorTag::Unorm)
    );
    assert_eq!(own(&m, SK, "format"), None, "the pin is dropped");
    assert_eq!(own(&m, SK, "color.tag"), None);
    let (line, _) = m.encoding_note.clone().expect("an info note");
    assert!(line.contains("body_sk.png"), "{line}");
    assert!(line.contains("BC4"), "{line}");
    assert!(m.unsaved(), "Save writes the fix");
    // No user step caused it, so its Info row offers no Undo: the rule would only fix it again.
    let rows = sdc_gui::model::bottom::problems(&m);
    let row = rows
        .iter()
        .find(|p| p.text.contains("body_sk.png"))
        .expect("an Info row");
    assert_eq!(row.level, sdc_gui::model::bottom::Level::Info);
    assert!(row.fix.is_none(), "{:?}", row.fix);
}

/// A project preset layer that gives `skin_sk` BC7 has no `[files]` pin to drop: BC4 is pinned on the texture.
#[test]
fn a_layer_that_gives_a_grey_map_bc7_is_answered_with_a_bc4_pin() {
    let d = tempfile::tempdir().unwrap();
    let m = opened_with(
        d.path(),
        Some(
            "[subtypes.skin_sk]\nformat = \"bc7\"\n\n[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\n",
        ),
    );
    assert_eq!(
        pair(&m, SK),
        (Subtype::SkinSk, Format::Bc4, ColorTag::Unorm)
    );
    assert_eq!(own(&m, SK, "format"), Some(json!("bc4")));
}

#[test]
fn a_direct_format_write_of_bc7_on_a_grey_map_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let mut m = typed_sk(d.path());
    m.set_format(SK, Format::Bc7, ColorTag::Unorm);
    m.set_field(SK, "format", json!("bc7"));
    m.set_field(SK, "color.tag", json!("srgb"));
    idle(&mut m);
    assert_eq!(own(&m, SK, "format"), None);
    assert_eq!(own(&m, SK, "color.tag"), None);
    assert_eq!(pair(&m, SK).1, Format::Bc4);
    // R8 is also a grey format: it is written.
    m.set_format(SK, Format::R8, ColorTag::Unorm);
    idle(&mut m);
    assert_eq!(own(&m, SK, "format"), Some(json!("r8")));
}

#[test]
fn a_bulk_bc7_skips_the_grey_map() {
    let d = tempfile::tempdir().unwrap();
    let mut m = typed_sk(d.path());
    let keys = vec![SK.to_string(), NORMAL.to_string()];
    m.apply_bulk_edit(&keys, "format", BulkOp::Set(json!(["bc7", "unorm"])));
    idle(&mut m);
    assert_eq!(own(&m, SK, "format"), None);
    assert_eq!(pair(&m, SK).1, Format::Bc4);
    assert_eq!(own(&m, NORMAL, "format"), Some(json!("bc7")));
}

/// The owner's other suspect: Copy settings from a normal pinned BC7 ticks Format; the grey target skips it.
#[test]
fn copy_settings_never_lands_bc7_on_a_grey_map() {
    let d = tempfile::tempdir().unwrap();
    let mut m = typed_sk(d.path());
    m.set_format(NORMAL, Format::Bc7, ColorTag::Unorm);
    idle(&mut m);
    m.apply_copy_settings(NORMAL, &[SK.to_string()], &["format".to_string()]);
    idle(&mut m);
    assert_eq!(own(&m, SK, "format"), None);
    assert_eq!(pair(&m, SK).1, Format::Bc4);
}

/// A texture pinned BC7 as a colour map, then typed `skin_sk`: the pin goes and the type's BC4 applies.
#[test]
fn retyping_a_bc7_texture_to_a_grey_type_drops_the_pin() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with(d.path(), None);
    m.set_field(SK, "subtype", json!("diffuse"));
    idle(&mut m);
    m.set_format(SK, Format::Bc7, ColorTag::Unorm);
    idle(&mut m);
    assert_eq!(own(&m, SK, "format"), Some(json!("bc7")));
    let steps = m.history.undo.len();
    m.set_field(SK, "subtype", json!("skin_sk"));
    idle(&mut m);
    assert_eq!(
        pair(&m, SK),
        (Subtype::SkinSk, Format::Bc4, ColorTag::Unorm)
    );
    assert_eq!(own(&m, SK, "format"), None);
    assert_eq!(m.history.undo.len(), steps + 1, "one step with the edit");
}

/// A pair the type does not allow resolves on any type, not only grey ones: a normal pinned BC4 on disk.
#[test]
fn a_disallowed_pair_on_any_type_resolves_on_open() {
    let d = tempfile::tempdir().unwrap();
    let m = opened_with(
        d.path(),
        Some("[files.\"landscape/rock01_normal.png\"]\nsubtype = \"normal\"\nformat = \"bc4\"\n"),
    );
    let (st, f, t) = pair(&m, NORMAL);
    assert_eq!(st, Subtype::Normal);
    assert!(
        engine::policy::allowed_encodings(st, m.target).contains(&(f, t)),
        "{f:?} {t:?}"
    );
    assert_eq!(own(&m, NORMAL, "format"), None);
    assert!(m.encoding_note.is_some());
}

#[test]
fn the_presets_tab_never_keeps_bc7_on_a_grey_type() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("presets");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("mine.toml"),
        "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n[subtypes.skin_sk]\nformat = \"bc7\"\n",
    )
    .unwrap();
    let mut pm = sdc_gui::model::presets::PresetsModel::new(Some(dir), Target::Cs);
    pm.select("mine");
    let row = pm.row(Subtype::SkinSk).expect("a row");
    let p = row.profile.as_ref().expect("a profile");
    assert!(
        GREY_OK.contains(&(p.format, p.color.tag)),
        "{:?}",
        (p.format, p.color.tag)
    );
    assert!(pm.dirty(), "Save writes the fix");
    assert!(
        pm.note().is_some_and(|n| n.contains("BC7")),
        "{:?}",
        pm.note()
    );
    pm.set_field(Subtype::SkinSk, "format", json!(["bc7", "unorm"]));
    let p = pm.row(Subtype::SkinSk).unwrap().profile.clone().unwrap();
    assert_ne!(
        p.format,
        Format::Bc7,
        "the editor never writes BC7 on a grey type"
    );
}

#[test]
fn revert_fixes_again_and_a_new_draft_drops_the_note() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("presets");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("mine.toml"),
        "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n[subtypes.skin_sk]\nformat = \"bc7\"\n",
    )
    .unwrap();
    let mut pm = sdc_gui::model::presets::PresetsModel::new(Some(dir), Target::Cs);
    pm.select("mine");
    pm.revert();
    let p = pm.row(Subtype::SkinSk).unwrap().profile.clone().unwrap();
    assert!(
        GREY_OK.contains(&(p.format, p.color.tag)),
        "revert restores the file's BC7, and it is fixed again: {:?}",
        (p.format, p.color.tag)
    );
    assert!(pm.note().is_some(), "the fix is shown again");
    pm.new_preset(Target::Cs);
    assert_eq!(pm.note(), None, "a new preset has nothing fixed");
}

/// No built-in preset gives any sub-type a pair the GUI does not keep, so opening a healthy project fixes nothing.
#[test]
fn every_built_in_default_is_a_pair_the_gui_keeps() {
    let d = tempfile::tempdir().unwrap();
    let mut pm =
        sdc_gui::model::presets::PresetsModel::new(Some(d.path().join("none")), Target::Cs);
    let ids: Vec<String> = pm
        .list()
        .into_iter()
        .filter(|(_, b)| *b)
        .map(|(id, _)| id)
        .collect();
    assert!(!ids.is_empty());
    let mut bad = vec![];
    for id in ids {
        pm.select(&id);
        for st in Subtype::ALL {
            let Some(p) = pm.row(st).and_then(|r| r.profile.as_ref().ok()) else {
                continue;
            };
            let list = sdc_gui::model::format_rule::allowed(st, pm.target);
            if !list.is_empty() && !list.contains(&(p.format, p.color.tag)) {
                bad.push(format!("{id} {st:?}: {:?}", (p.format, p.color.tag)));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A healthy project opens with no fix: no history step, no note, nothing unsaved.
#[test]
fn a_healthy_grey_map_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let m = typed_sk(d.path());
    assert_eq!(
        pair(&m, SK),
        (Subtype::SkinSk, Format::Bc4, ColorTag::Unorm)
    );
    assert_eq!(m.encoding_note, None);
    assert!(!m.can_undo());
}

/// Round 2: the own BC7 pin is cleared, the layer still gives BC7, so BC4 is pinned. One step, one Info row.
#[test]
fn clear_then_pin_is_one_step_and_one_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with(
        d.path(),
        Some(
            "[subtypes.skin_sk]\nformat = \"bc7\"\n\n[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\n",
        ),
    );
    assert_eq!(
        pair(&m, SK),
        (Subtype::SkinSk, Format::Bc4, ColorTag::Unorm)
    );
    assert_eq!(own(&m, SK, "format"), Some(json!("bc4")));
    let rows = sdc_gui::model::bottom::problems(&m);
    assert_eq!(
        rows.iter()
            .filter(|p| p.text.contains("body_sk.png"))
            .count(),
        1,
        "{:?}",
        rows.iter().map(|p| &p.text).collect::<Vec<_>>()
    );
    // One undo goes straight back to the file's BC7; two steps would stop at the cleared pin.
    m.undo();
    assert_eq!(
        own(&m, SK, "format"),
        Some(json!("bc7")),
        "the clear and the pin were one step"
    );
}

/// Note NS12: Undo of the open-time fix brings the BC7 pin back and it stays; the fix is not applied again, so Redo
/// survives.
#[test]
fn undoing_the_open_fix_stays_undone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with(
        d.path(),
        Some("[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\n"),
    );
    m.undo();
    idle(&mut m);
    let (st, format, _) = pair(&m, SK);
    assert_eq!((st, format), (Subtype::SkinSk, Format::Bc7));
    assert_eq!(own(&m, SK, "format"), Some(json!("bc7")));
    assert!(m.can_redo());
}

/// Lets the parked plans land one at a time until `done`; what is parked after that stays so.
fn land_until(m: &mut AppModel, done: impl Fn(&AppModel) -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while !done(m) {
        m.poll();
        for x in m.take_held() {
            m.handle_held(x);
            if done(m) {
                return;
            }
        }
        assert!(std::time::Instant::now() < end, "it never came");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Marks some row as intended: a step that plans nothing.
fn mark(m: &mut AppModel) {
    let key = sdc_gui::sets_doc::IntendedKey {
        code: "CHK-Z-SIGN".into(),
        subject: "texture:landscape/rock01.png".into(),
        sentence: "a row".into(),
    };
    let steps = m.history.undo.len();
    m.mark_intended(key, true, "a row");
    assert_eq!(m.history.undo.len(), steps + 1, "the mark is a step");
}

/// Note PB6: the cleanup clears a pin, the user marks a problem as intended, then the cleanup's second round pins the
/// best format. The mark's step stays the user's: each Undo takes back one thing, the pin stays away and Redo is kept.
/// Catches a second round that folds into whatever step is on top, and one whose own step holds nothing when undone.
#[test]
fn a_mark_between_the_two_rounds_keeps_its_own_step() {
    let d = tempfile::tempdir().unwrap();
    let root = support::mod_folder(d.path());
    image::ImageBuffer::from_fn(32, 32, |x, _| image::Luma([100u8 + x as u8]))
        .save(root.join(SK))
        .unwrap();
    std::fs::write(
        root.join("sdc.toml"),
        "[subtypes.skin_sk]\nformat = \"bc7\"\n\n[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\n",
    )
    .unwrap();
    let mut m = AppModel::new(GuiSettings::default(), None, support::session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.hold_plan_results = true;
    m.open_folder(root);
    land_until(&mut m, |m| m.can_undo());
    assert_eq!(own(&m, SK, "format"), None, "premise: round 1 cleared it");
    mark(&mut m);
    m.hold_plan_results = false;
    idle(&mut m);
    assert_eq!(own(&m, SK, "format"), Some(json!("bc4")), "round 2 pinned");
    let marks = |m: &AppModel| m.sets_doc.as_ref().unwrap().intended().len();
    m.undo();
    idle(&mut m);
    assert_eq!(own(&m, SK, "format"), None, "no new fix");
    assert!(m.can_redo(), "the undone pin is still on Redo");
    assert_eq!(marks(&m), 1, "the mark has its own step");
    m.undo();
    idle(&mut m);
    assert_eq!(marks(&m), 0);
    assert_eq!(own(&m, SK, "format"), None, "no new fix");
    assert!(m.can_redo());
    m.redo();
    m.redo();
    idle(&mut m);
    assert_eq!(own(&m, SK, "format"), Some(json!("bc4")), "Redo of both");
    assert_eq!(marks(&m), 1);
}

/// Note PB6: the cleanup of a user's type pick lands, the user marks a problem, and the second round finds nothing: the
/// cleanup's Problems row offers no Undo, which would take back the mark.
#[test]
fn a_mark_never_gets_the_cleanups_undo() {
    use sdc_gui::model::bottom::{problems, Fix};
    for marked in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened_with(
            d.path(),
            Some("[files.\"landscape/body_sk.png\"]\nsubtype = \"diffuse\"\nformat = \"bc7\"\n"),
        );
        assert_eq!(own(&m, SK, "format"), Some(json!("bc7")), "premise");
        m.hold_plan_results = true;
        m.set_field(SK, "subtype", json!("skin_sk"));
        land_until(&mut m, |m| own(m, SK, "format").is_none());
        if marked {
            mark(&mut m);
        }
        m.hold_plan_results = false;
        idle(&mut m);
        let rows = problems(&m);
        let row = rows
            .iter()
            .find(|p| p.text.contains("format reset to the default"))
            .expect("the cleanup's row");
        assert!(m.can_undo());
        let want = (!marked).then_some(Fix::UndoLast);
        assert_eq!(row.fix, want, "marked: {marked}");
    }
}

/// Note PB6: the user changes a type, then marks a problem before the plan that cleans up the old format lands. The
/// cleanup is a step of its own, as no step that caused it is on top: each Undo takes back one thing, the undone cleanup
/// stays undone with Redo kept, and its Problems row offers no Undo. Catches a first round that folds into the mark.
#[test]
fn a_mark_before_the_cleanup_keeps_its_own_step() {
    use sdc_gui::model::bottom::problems;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with(
        d.path(),
        Some("[files.\"landscape/body_sk.png\"]\nsubtype = \"diffuse\"\nformat = \"bc7\"\n"),
    );
    let steps = m.history.undo.len();
    m.hold_plan_results = true;
    m.set_field(SK, "subtype", json!("skin_sk"));
    mark(&mut m);
    m.hold_plan_results = false;
    idle(&mut m);
    assert_eq!(own(&m, SK, "format"), None, "premise: cleaned up");
    assert_eq!(m.history.undo.len(), steps + 3, "type, mark, cleanup");
    let marks = |m: &AppModel| m.sets_doc.as_ref().unwrap().intended().len();
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| p.text.contains("format reset to the default"))
        .expect("the cleanup's row");
    assert_eq!(row.fix, None);
    m.undo();
    idle(&mut m);
    assert_eq!(own(&m, SK, "format"), Some(json!("bc7")), "no new fix");
    assert_eq!(marks(&m), 1);
    assert!(m.can_redo());
    m.undo();
    idle(&mut m);
    assert_eq!(marks(&m), 0);
    assert_eq!(own(&m, SK, "format"), Some(json!("bc7")), "no new fix");
    assert!(m.can_redo());
    m.redo();
    m.redo();
    idle(&mut m);
    assert_eq!((own(&m, SK, "format"), marks(&m)), (None, 1));
}

/// Notes BF, PB6: a file renamed only in case between the two rounds is the same texture: the second round still pins the
/// best format, under the new spelling, and the note names the format the texture got. Catches a pending fix looked up by
/// its old spelling.
#[test]
fn a_case_only_rename_between_the_rounds_is_still_cleaned_up() {
    const NOW: &str = "landscape/Body_sk.png";
    for (toml, second) in [
        (TWO_ROUNDS, true),
        (
            "[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\n",
            false,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = support::mod_folder(d.path());
        image::ImageBuffer::from_fn(32, 32, |x, _| image::Luma([100u8 + x as u8]))
            .save(root.join(SK))
            .unwrap();
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        let mut m = AppModel::new(GuiSettings::default(), None, support::session());
        m.accept = engine::policy::AcceptSuggestions::None;
        m.hold_plan_results = true;
        m.open_folder(root.clone());
        land_until(&mut m, |m| m.can_undo());
        std::fs::rename(root.join(SK), root.join(NOW)).unwrap();
        m.hold_plan_results = false;
        m.replan();
        idle(&mut m);
        assert!(m.item(NOW).is_some(), "premise: the new spelling");
        assert_eq!(own(&m, NOW, "format"), second.then(|| json!("bc4")));
        let (note, _) = m.encoding_note.clone().expect("the cleanup's note");
        let end = if second {
            "format set to BC4"
        } else {
            "format reset to the default (BC4"
        };
        assert!(note.contains(end), "{note}");
    }
}
