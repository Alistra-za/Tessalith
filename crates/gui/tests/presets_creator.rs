//! Note AM: the preset creator. Every test uses a temporary presets folder (or none); the real %APPDATA% is never
//! read or written.
use engine::config::{MipFilter, MipLevels, PresetCategory, ResizeMode, Subtype, Target};
use engine::presets::PresetRegistry;
use sdc_gui::model::presets::PresetsModel;
use serde_json::{json, Value};
use std::path::Path;

fn files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// What the Delete question holds (spec C12): the shown preset's file and its hash when the question opened.
fn seen(pm: &PresetsModel) -> (String, String) {
    pm.delete_seen().expect("a user preset")
}

fn copy_of_quality(dir: &Path) -> PresetsModel {
    let mut pm = PresetsModel::new(Some(dir.to_path_buf()), Target::Cs);
    pm.select("cs-quality");
    assert!(
        pm.draft.as_ref().unwrap().read_only,
        "a built-in is read-only"
    );
    pm.duplicate();
    assert_eq!(pm.id(), "cs-quality-copy");
    assert!(!pm.draft.as_ref().unwrap().read_only);
    pm
}

#[test]
fn a_duplicated_builtin_edits_saves_and_reloads_equal() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.set_id("my-cs");
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    pm.set_field(Subtype::Diffuse, "mips.levels", json!(5));
    assert_eq!(pm.status(), &Ok(()));
    let row = pm.row(Subtype::Normal).unwrap();
    assert_eq!(row.profile.as_ref().unwrap().resize, ResizeMode::Half);
    assert_eq!(row.base.as_ref().unwrap().resize, ResizeMode::None);
    let written = pm.draft.as_ref().unwrap().table.clone();
    let path = pm.save().expect("saved");
    assert_eq!(path, d.path().join("my-cs.toml"));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        toml::to_string(&written).unwrap()
    );
    // Through the loader the presets folder takes, as a plan loads it.
    let mut r = PresetRegistry::builtin().unwrap();
    assert!(r.add_dir(d.path()).is_empty());
    assert_eq!(r.table("my-cs"), Some(&written));
    // The model rescanned: the preset is listed and shown, saved.
    assert!(pm.list().contains(&("my-cs".to_string(), false)));
    assert_eq!(pm.id(), "my-cs");
    assert!(!pm.dirty() && pm.deletable());
    // A second save of the same preset rewrites its own file.
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    assert_eq!(pm.save().unwrap(), path);
    assert_eq!(files(d.path()), ["my-cs.toml"]);
}

#[test]
fn an_invalid_alias_is_refused_with_its_message() {
    let d = tempfile::tempdir().unwrap();
    let pm = copy_of_quality(d.path());
    let err = |a: &str, c: &str| pm.check_alias(a, c).unwrap_err();
    assert!(
        err("n", "n").contains("is a canonical suffix"),
        "{}",
        err("n", "n")
    );
    assert!(err("my_n", "n").contains("lower-case ASCII letters and digits"));
    assert!(err("Bump", "n").contains("lower-case ASCII letters and digits"));
    assert!(err("orm", "rmaos").contains("is an exporter vocabulary term"));
    assert!(pm.check_alias("bumpy", "n").is_ok());
}

#[test]
fn an_alias_declared_by_another_preset_conflicts() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.add_alias("bumpy", "n").unwrap();
    pm.save().unwrap();
    pm.new_preset(Target::Cs);
    pm.set_id("other");
    let e = pm.check_alias("bumpy", "n").unwrap_err();
    assert!(
        e.contains("already declared by preset 'cs-quality-copy'"),
        "{e}"
    );
    let e = pm.add_alias("bumpy", "n").unwrap_err();
    assert!(e.contains("already declared"), "{e}");
    assert!(!pm.toml_text().contains("bumpy"));
}

#[test]
fn the_format_list_follows_allowed_encodings() {
    let d = tempfile::tempdir().unwrap();
    let pm = copy_of_quality(d.path());
    // Note JG: the GUI's list (BC4 and R8 only on a grey map); Note NS11: each format once, as the pair that keeps the
    // profile's own tag where the format has it. Written out by hand for three types.
    let expect = |st: Subtype| -> Vec<serde_json::Value> {
        match st {
            Subtype::Envmask => vec![json!(["bc4", "unorm"]), json!(["r8", "unorm"])],
            _ => vec![],
        }
    };
    for row in pm.rows() {
        let p = row.profile.as_ref().unwrap();
        let offered: Vec<_> = sdc_gui::ui::presets::field_options("format", Target::Cs, p)
            .into_iter()
            .map(|(v, _)| v)
            .collect();
        if row.subtype == Subtype::Envmask {
            assert_eq!(offered, expect(row.subtype));
        }
        // Every pair is allowed, and no format is offered twice.
        let list = sdc_gui::model::format_rule::allowed(row.subtype, Target::Cs);
        let mut formats = vec![];
        for v in &offered {
            let e: (engine::config::Format, engine::config::ColorTag) =
                serde_json::from_value(v.clone()).unwrap();
            assert!(list.contains(&e), "{:?}: {v}", row.subtype);
            assert!(!formats.contains(&e.0), "{:?}: {v} twice", row.subtype);
            formats.push(e.0);
        }
        let mut all: Vec<_> = list.iter().map(|e| e.0).collect();
        all.dedup();
        assert_eq!(formats, all, "{:?}", row.subtype);
        if row.subtype == Subtype::Diffuse {
            eprintln!("DIFFUSE {offered:?}");
        }
    }
}
#[test]
fn reset_drops_the_override_so_the_base_shows_through() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    let before = pm.toml_text();
    // Note JG2: a grey type takes BC4 or R8 only, so the override is R8.
    pm.set_field(Subtype::Envmask, "format", json!(["r8", "unorm"]));
    assert_eq!(pm.field(Subtype::Envmask, "format"), Some(json!("r8")));
    let p = pm.row(Subtype::Envmask).unwrap().profile.clone().unwrap();
    assert_eq!(p.format, engine::config::Format::R8);
    pm.clear_field(Subtype::Envmask, "format");
    assert_eq!(pm.field(Subtype::Envmask, "format"), None);
    assert_eq!(pm.field(Subtype::Envmask, "color.tag"), None);
    assert_eq!(pm.toml_text(), before);
    let row = pm.row(Subtype::Envmask).unwrap();
    assert_eq!(row.profile.as_ref().ok(), row.base.as_ref());
    pm.set_field(Subtype::Diffuse, "resize", json!("half"));
    pm.reset_all();
    assert_eq!(pm.toml_text(), before);
}
#[test]
fn a_swizzle_remap_is_its_alias_branchs_channels() {
    // Note AP6: a remap is `channels.swizzle` in the alias's branch rule.
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.add_alias("dmask", "m").unwrap();
    pm.set_branch_field(Subtype::Envmask, "dmask", "channels.swizzle", json!("bgr1"));
    let t: toml::Table = toml::from_str(&pm.toml_text()).unwrap();
    assert_eq!(t["suffix_aliases"]["dmask"].as_str(), Some("m"));
    let rule = &t["rules"].as_array().unwrap()[0];
    assert_eq!(rule["match"]["glob"].as_str(), Some("*_dmask.*"));
    assert_eq!(rule["match"]["subtypes"][0].as_str(), Some("envmask"));
    assert_eq!(
        rule["overrides"]["channels"]["swizzle"].as_str(),
        Some("bgr1")
    );
    assert_eq!(pm.status(), &Ok(()));
    // Removing the alias removes its rule.
    pm.remove_alias("dmask");
    assert!(!pm.toml_text().contains("dmask"));
    assert!(!pm.toml_text().contains("rules"));
}

#[test]
fn an_invalid_preset_is_never_written() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    for (id, why) in [
        ("cs-quality", "already loaded"),
        ("sdc-base", "reserved"),
        ("My Preset", "lower-case letters"),
        ("", "Give the preset a name"),
    ] {
        pm.set_id(id);
        let e = pm.status().clone().unwrap_err();
        assert!(e.contains(why), "{id}: {e}");
        assert!(pm.save().unwrap_err().contains(why));
    }
    pm.set_id("fine");
    pm.set_base("no-such-preset");
    assert!(pm.status().is_err());
    assert!(pm.save().is_err());
    assert!(files(d.path()).is_empty(), "nothing was written");
}

#[test]
fn delete_removes_the_file_and_the_listing() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.save().unwrap();
    let (orig, sha) = seen(&pm);
    pm.delete(&orig, &sha).unwrap();
    assert!(files(d.path()).is_empty());
    assert!(!pm.list().iter().any(|(id, _)| id == "cs-quality-copy"));
    pm.select("cs-quality");
    assert!(!pm.deletable());
}

#[test]
fn without_a_presets_folder_nothing_is_written() {
    // AppModel::user_presets is None in tests: the creator then has no folder and never falls back on APPDATA.
    let mut pm = PresetsModel::new(None, Target::Cs);
    pm.new_preset(Target::Cs);
    pm.set_id("x");
    assert_eq!(pm.status(), &Ok(()));
    assert!(pm.save().unwrap_err().contains("No presets folder"));
}

#[test]
fn the_built_in_suffixes_come_from_the_engine() {
    use sdc_gui::model::presets::suffixes_of;
    assert_eq!(suffixes_of(Subtype::Rmaos, Target::Cs), ["rmaos"]);
    assert!(suffixes_of(Subtype::PbrNormal, Target::Cs).contains(&"n"));
    assert!(suffixes_of(Subtype::Envmask, Target::Cs).contains(&"m"));
    assert!(suffixes_of(Subtype::MsnSpecular, Target::Cs).contains(&"s"));
}

#[test]
fn a_saved_remap_reaches_the_plan_without_a_restart() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([x as u8, 10, 200]))
        .save(root.join("a/box_dmask.png"))
        .unwrap();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(d.path().join("export")),
        ..Default::default()
    };
    let mut m = sdc_gui::model::AppModel::new(
        settings,
        None,
        std::sync::Arc::new(engine::session::Session::new().unwrap()),
    );
    m.user_presets = Some(presets.clone());
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let swizzle = |m: &sdc_gui::model::AppModel| {
        m.items
            .iter()
            .find(|i| i.name.contains("box_dmask"))
            .and_then(|i| i.job.as_ref())
            .and_then(|j| j.profile.channels.swizzle.clone())
    };
    assert_eq!(swizzle(&m), None);
    m.open_presets();
    let pm = m.presets_model();
    pm.select("cs-quality");
    pm.duplicate();
    pm.add_alias("dmask", "m").unwrap();
    pm.set_branch_field(Subtype::Envmask, "dmask", "channels.swizzle", json!("bgr1"));
    pm.save().unwrap();
    // What the window does after a save. The opening recorded the file's accepted type (Note FC1); untouched, it
    // follows the alias (R5).
    m.presets_saved();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(swizzle(&m).as_deref(), Some("bgr1"));
    let key = m
        .items
        .iter()
        .find(|i| i.name.contains("box_dmask"))
        .unwrap()
        .key
        .clone();
    assert_eq!(
        m.project.as_ref().unwrap().file_value(&key, "subtype"),
        Some(json!("envmask"))
    );
}

#[test]
fn a_saved_preset_is_offered_in_the_header_and_picking_it_plans_with_it() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([x as u8, 10, 200]))
        .save(root.join("a/box.png"))
        .unwrap();
    let mut m = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        },
        None,
        std::sync::Arc::new(engine::session::Session::new().unwrap()),
    );
    m.user_presets = Some(d.path().join("presets"));
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(m.batch_preset, "cs-quality");
    let pm = m.presets_model();
    pm.select("cs-compact");
    pm.duplicate();
    pm.set_id("mine");
    pm.save().unwrap();
    let choices = m.preset_choices();
    assert!(choices.contains(&"mine".to_string()), "{choices:?}");
    // Only presets of this target.
    assert!(!choices.contains(&"vanilla-quality".to_string()));
    m.set_preset(Some("mine".into()));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(m.project_preset().as_deref(), Some("mine"));
    assert_eq!(m.batch_preset, "mine");
    m.set_preset(None);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(m.project_preset(), None);
}

#[test]
fn duplicate_drops_the_remap_rules_of_the_aliases_it_drops() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.add_alias("dmask", "m").unwrap();
    pm.set_branch_field(Subtype::Envmask, "dmask", "channels.swizzle", json!("bgr1"));
    pm.save().unwrap();
    pm.duplicate();
    let text = pm.toml_text();
    assert!(!text.contains("dmask"), "{text}");
    assert!(!text.contains("rules"), "{text}");
    assert_eq!(pm.status(), &Ok(()));
}

/// Note SE3: a rule listed as read-only is not changed or removed by Remove of an alias, Duplicate, Reset preset or a
/// pick on a branch beside it. Catches a rule dropped because its glob names the alias, whatever else it says.
#[test]
fn a_read_only_rule_survives_every_button() {
    let added = format!("{HEAD}\n[[rules]]\nmatch = {{ glob = \"*_FOO.*\", subtypes = [\"diffuse\", \"pbr_albedo\"] }}\noverrides = {{ resize = \"half\" }} # keep this\n");
    let d = tempfile::tempdir().unwrap();
    let mut pm = opened(d.path(), &added);
    pm.add_alias("foo", "d").unwrap();
    pm.save().unwrap();
    pm.remove_alias("foo");
    let file = pm.save().unwrap();
    assert_eq!(std::fs::read_to_string(file).unwrap(), added);

    let beside = "[[rules]]\nmatch = { glob = \"*_foo.*\", subtypes = [\"diffuse\"] }\noverrides = { mips = { levels = 3 } }\n";
    let shapes = [
        "match = { glob = \"*_foo.*\", subtypes = [\"diffuse\", \"pbr_albedo\"] }\noverrides = { resize = \"half\" }",
        "match = { glob = \"*_foo.*\", subtypes = [\"diffuse\"], set_has = \"n\" }\noverrides = { resize = \"half\" }",
        "match = { glob = \"*_FOO.*\" }\noverrides = { channels = { swizzle = \"bgr1\" } }",
        "match = { glob = \"*_foo.*\" }\noverrides = { resize = \"half\" }",
        "match = { glob = \"*_foo.*\" }\nsubtype = \"envmask\"\noverrides = { channels = { swizzle = \"bgr1\" } }",
    ];
    type Button = fn(&mut PresetsModel);
    let buttons: [(&str, Button); 4] = [
        ("remove", |pm| pm.remove_alias("foo")),
        ("duplicate", PresetsModel::duplicate),
        ("reset", PresetsModel::reset_all),
        ("pick", |pm| {
            pm.set_branch_field(Subtype::Diffuse, "foo", "mips.levels", json!(5))
        }),
    ];
    let rules = |text: &str| {
        let t: toml::Table = toml::from_str(text).unwrap();
        t.get("rules")
            .and_then(|r| r.as_array().cloned())
            .unwrap_or_default()
    };
    for shape in shapes {
        let block = format!("# theirs\n[[rules]]\n{shape}\n");
        let text = format!("{HEAD}\n[suffix_aliases]\nfoo = \"d\"\n\n{block}\n{beside}");
        let kept = rules(&block)[0].clone();
        for (name, button) in buttons {
            let d = tempfile::tempdir().unwrap();
            let mut pm = opened(d.path(), &text);
            assert_eq!(pm.hand_rules().len(), 1, "{shape}");
            button(&mut pm);
            let after = pm.toml_text();
            assert!(rules(&after).contains(&kept), "{name}: {after}");
            if name != "duplicate" {
                assert!(after.contains(&block), "{name}: {after}");
            }
        }
    }
    // The alias's remap in its exact shape (AM10) goes with it.
    let remap = "[[rules]]\nmatch = { glob = \"*_foo.*\" }\noverrides = { channels = { swizzle = \"bgr1\" } }\n";
    let d = tempfile::tempdir().unwrap();
    let mut pm = opened(
        d.path(),
        &format!("{HEAD}\n[suffix_aliases]\nfoo = \"d\"\n\n{remap}\n{beside}"),
    );
    pm.remove_alias("foo");
    assert!(rules(&pm.toml_text()).is_empty(), "{}", pm.toml_text());
}

#[test]
fn a_save_keeps_the_files_comments_and_order_and_writes_atomically() {
    let d = tempfile::tempdir().unwrap();
    let text = "# My preset, hand-written.\nschema_version = 1\nid = \"hand\"\nversion = \"1.0.0\"\nbase = \"cs-quality\" # the default\n\n# Normals at half size.\n[subtypes.normal]\nresize = \"half\" # small\n\n[subtypes.diffuse]\nresize = \"half\"\n";
    let path = d.path().join("handmade.toml");
    std::fs::write(&path, text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("hand");
    assert!(!pm.dirty());
    assert_eq!(
        pm.toml_text(),
        text,
        "an unchanged preset previews as its file"
    );
    pm.set_field(Subtype::Normal, "mips.levels", json!(5));
    pm.set_field(Subtype::Envmask, "resize", json!("half"));
    pm.clear_field(Subtype::Diffuse, "resize");
    assert_eq!(pm.save().unwrap(), path);
    let out = std::fs::read_to_string(&path).unwrap();
    for keep in [
        "# My preset, hand-written.",
        "base = \"cs-quality\" # the default",
        "# Normals at half size.",
        "resize = \"half\" # small",
    ] {
        assert!(out.contains(keep), "{keep} lost:\n{out}");
    }
    assert!(out.find("schema_version").unwrap() < out.find("id =").unwrap());
    assert!(!out.contains("subtypes.diffuse"), "{out}");
    let t: toml::Table = toml::from_str(&out).unwrap();
    assert_eq!(t["subtypes"]["envmask"]["resize"].as_str(), Some("half"));
    assert_eq!(
        t["subtypes"]["normal"]["mips"]["levels"].as_integer(),
        Some(5)
    );
    assert_eq!(
        files(d.path()),
        ["handmade.toml"],
        "no temporary file is left"
    );
}

#[test]
fn a_deleted_preset_named_in_sdc_toml_falls_back_with_a_banner() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([x as u8, 10, 200]))
        .save(root.join("a/box.png"))
        .unwrap();
    let mut m = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        },
        None,
        std::sync::Arc::new(engine::session::Session::new().unwrap()),
    );
    m.user_presets = Some(d.path().join("presets"));
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let pm = m.presets_model();
    pm.select("cs-quality");
    pm.duplicate();
    pm.set_id("gone");
    pm.save().unwrap();
    m.set_preset(Some("gone".into()));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(m.batch_preset, "gone");
    assert_eq!(m.banner, None);
    let (orig, sha) = seen(m.presets_model());
    m.presets_model().delete(&orig, &sha).unwrap();
    m.replan();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    // The plan still runs on the fallback for the views, but the export is blocked by a red row, not a banner
    // (Note FC1).
    assert!(m.dialog.is_none(), "no error dialog");
    assert_eq!(m.batch_preset, "cs-quality");
    assert_eq!(m.banner, None);
    // The gate's own refusal is pinned in auto_accept.rs.
    use sdc_gui::model::bottom::{problems, Fix, Level};
    assert!(problems(&m).iter().any(|p| p.level == Level::Blocks
        && p.text
            == "Preset gone is not installed. Until you pick a preset, Tessalith uses cs-quality."
        && p.fix == Some(Fix::ChoosePreset)));
    // sdc.toml keeps the name (the file may come back); picking another clears the block.
    assert_eq!(m.project_preset().as_deref(), Some("gone"));
    m.set_preset(None);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.skipped_settings().is_empty());
    assert!(!problems(&m)
        .iter()
        .any(|p| p.fix == Some(Fix::ChoosePreset)));
}

/// Rulings FR-b, PV: a user preset with a value no profile can hold is skipped. A project that names it reads "was
/// skipped: <reason>", not "is not installed", and that is the only row; one in no use has the file's row (Open folder).
#[test]
fn a_skipped_user_preset_names_its_reason() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([x as u8, 10, 200]))
        .save(root.join("a/box.png"))
        .unwrap();
    std::fs::write(root.join("sdc.toml"), "preset = \"oldy\"\n").unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(
        presets.join("oldy.toml"),
        "schema_version = 1\nid = \"oldy\"\nversion = \"1.0.0\"\nbase = \"cs-qualty\"\n",
    )
    .unwrap();
    let mut m = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        },
        None,
        std::sync::Arc::new(engine::session::Session::new().unwrap()),
    );
    m.user_presets = Some(presets.clone());
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.set_export_folder(d.path().join("export"));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    use sdc_gui::model::bottom::{problems, Fix, Level};
    let rows = problems(&m);
    let why = "unknown preset 'cs-qualty'";
    let blocks = rows
        .iter()
        .find(|p| p.level == Level::Blocks && p.text.starts_with("Preset oldy was skipped: "))
        .unwrap_or_else(|| panic!("{rows:#?}"));
    let gate = format!("Preset oldy was skipped: {why}");
    let meanwhile = "Until you pick a preset, Tessalith uses cs-quality.";
    assert_eq!(blocks.text, format!("{gate}. {meanwhile}"));
    assert!(
        !rows.iter().any(|p| p.text.contains("is not installed")),
        "{rows:#?}"
    );
    assert_eq!(m.review_gate(), Err(gate));
    let named = |p: &&sdc_gui::model::bottom::Problem| p.text.contains("oldy");
    assert_eq!(rows.iter().filter(named).count(), 1, "{rows:#?}");

    m.set_preset(None);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let rows = problems(&m);
    let file = rows
        .iter()
        .find(|p| p.text == format!("Preset file oldy.toml was skipped: {why}"))
        .unwrap_or_else(|| panic!("{rows:#?}"));
    assert_eq!(
        (file.level, file.fix.clone()),
        (Level::Warning, Some(Fix::OpenFolder(presets)))
    );
    assert_eq!(rows.iter().filter(named).count(), 1, "{rows:#?}");
}

/// Note PV: a user preset with one setting that can't be used is there for the project that names it, and in the creator's
/// list. Neither calls it missing or skipped.
#[test]
fn a_user_preset_with_a_bad_setting_is_installed() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([x as u8, 10, 200]))
        .save(root.join("a/box.png"))
        .unwrap();
    std::fs::write(root.join("sdc.toml"), "preset = \"oldy\"\n").unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(
        presets.join("oldy.toml"),
        "schema_version = 1\nid = \"oldy\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[subtypes.diffuse]\nresize = \"pot-down\"\n",
    )
    .unwrap();
    let mut m = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        },
        None,
        std::sync::Arc::new(engine::session::Session::new().unwrap()),
    );
    m.user_presets = Some(presets);
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.skipped_settings().iter().all(|s| !s.is_open()));
    assert_eq!(m.batch_preset, "oldy");
    assert!(m.skipped_user_presets.is_empty());
    m.open_presets();
    let creator = m.presets_model();
    assert!(creator.list().contains(&("oldy".to_string(), false)));
    assert_eq!(creator.skipped, []);
}

#[test]
fn a_startup_banner_survives_a_replan_until_dismissed() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([x as u8, 10, 200]))
        .save(root.join("a/box.png"))
        .unwrap();
    let mut m = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        },
        None,
        std::sync::Arc::new(engine::session::Session::new().unwrap()),
    );
    m.keep_banner("Settings were not read, defaults are used: bad".into());
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.replan();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(
        m.banner.as_deref(),
        Some("Settings were not read, defaults are used: bad")
    );
    // It survives the refresh a preset change makes (a missing preset is a Problems row since Note FC1).
    m.set_preset(Some("ghost".into()));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(
        m.banner.as_deref(),
        Some("Settings were not read, defaults are used: bad")
    );
    m.dismiss_kept_banner();
    assert_eq!(m.banner, None);
}

#[test]
fn rows_are_grouped_pbr_cs_then_vanilla_each_sub_type_once() {
    // Note AP9: the family comes from the engine's availability per target; the CPM family folded into Vanilla
    // (Note AZ).
    use sdc_gui::model::presets::{family_of, layout, FAMILIES};
    let names: Vec<&str> = FAMILIES.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, ["PBR / Community Shaders", "Vanilla"]);
    let l = layout();
    let order: Vec<&str> = l.iter().map(|(f, _, _)| *f).collect();
    let mut dedup = order.clone();
    dedup.dedup();
    assert_eq!(dedup, names, "families in order, each once");
    let all: Vec<Subtype> = l.iter().flat_map(|(_, _, s)| s.clone()).collect();
    assert_eq!(all.len(), Subtype::ALL.len());
    for st in Subtype::ALL {
        assert_eq!(all.iter().filter(|s| **s == st).count(), 1, "{st:?}");
    }
    assert!(
        l.iter().all(|(_, _, s)| !s.is_empty()),
        "no empty sub-group"
    );
    assert_eq!(family_of(Subtype::PbrEmissive), "PBR / Community Shaders");
    assert_eq!(family_of(Subtype::Glow), "Vanilla");
    assert_eq!(family_of(Subtype::ComplexMaterial), "Vanilla");
    assert_eq!(family_of(Subtype::Diffuse), "Vanilla");
    // By hand (AP9): a Community Shaders feature, though every target has it.
    assert_eq!(family_of(Subtype::ComplexGrass), "PBR / Community Shaders");
}

/// Audit 2026-10-15 item 4: Save does not write over a preset file edited by hand since it was picked.
#[test]
fn save_refuses_a_preset_file_changed_on_disk_until_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("hand.toml");
    let text = "schema_version = 1\nid = \"hand\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    std::fs::write(&path, text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("hand");
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    let edited = format!("{text}# a hand edit\n");
    std::fs::write(&path, &edited).unwrap();
    assert!(pm.save().is_err());
    assert!(pm.changed_on_disk);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
    pm.save_overwrite().unwrap();
    assert!(!pm.changed_on_disk);
    assert!(std::fs::read_to_string(&path).unwrap().contains("half"));
}

#[test]
fn reload_after_a_disk_change_drops_the_draft() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("hand.toml");
    let text = "schema_version = 1\nid = \"hand\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    std::fs::write(&path, text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("hand");
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    std::fs::write(&path, format!("{text}# a hand edit\n")).unwrap();
    assert!(pm.save().is_err());
    pm.reload_from_disk();
    assert!(!pm.dirty());
    assert!(!pm.changed_on_disk);
    assert!(pm.toml_text().contains("# a hand edit"));
}

/// Review minor 3: Reload of a preset whose file was deleted keeps the edits, says so, and Overwrite writes it back.
#[test]
fn reload_of_a_deleted_preset_file_keeps_the_edits() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("handmade.toml");
    let text = "schema_version = 1\nid = \"hand\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    std::fs::write(&path, text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("hand");
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    std::fs::remove_file(&path).unwrap();
    assert!(pm.save().is_err());
    pm.reload_from_disk();
    assert!(pm.dirty(), "the edits are kept");
    assert!(pm.changed_on_disk);
    let e = pm.error.clone().unwrap();
    assert!(e.ends_with("was deleted: kept your edits"), "{e}");
    pm.save_overwrite().unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("half"));
}

#[test]
fn reload_of_a_preset_file_that_no_longer_loads_keeps_the_edits() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("hand.toml");
    let text = "schema_version = 1\nid = \"hand\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    std::fs::write(&path, text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("hand");
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    std::fs::write(&path, "id = [broken").unwrap();
    pm.reload_from_disk();
    assert!(pm.dirty());
    let e = pm.error.clone().unwrap();
    assert!(e.ends_with("no longer loads: kept your edits"), "{e}");
}

/// Trace-debug 2026-10-16 #7: a preset edited on disk after the last rescan and then picked shows the edit, and a
/// save keeps it instead of writing the old value back.
#[test]
fn select_after_outside_edit_does_not_revert_it() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("hand.toml");
    let text = "schema_version = 1\nid = \"hand\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    std::fs::write(&path, text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    std::fs::write(&path, text.replace("1.0.0", "2.0.0")).unwrap();
    pm.select("hand");
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    pm.save().unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("2.0.0"), "{saved}");
    assert!(saved.contains("half"), "{saved}");
}

/// Trace-debug 2026-10-16 #46: saving a preset under a new id is refused while another user preset builds on the
/// old id (that preset would be skipped on the next load).
#[test]
fn renaming_a_preset_others_build_on_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.set_id("a");
    pm.save().unwrap();
    pm.new_preset(Target::Cs);
    pm.set_id("b");
    pm.set_base("a");
    pm.save().unwrap();
    pm.select("a");
    pm.set_id("a2");
    let e = pm.status().clone().unwrap_err();
    assert!(e.contains("'b'"), "{e}");
    assert!(pm.save().is_err());
    let mut names = files(d.path());
    names.sort();
    assert_eq!(names, ["a.toml", "b.toml"]);
}

#[test]
fn viewing_a_built_in_preset_shows_no_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut pm = PresetsModel::new(Some(dir.path().to_path_buf()), Target::Cs);
    pm.select("cs-quality");
    assert!(pm.draft.as_ref().unwrap().read_only);
    assert_eq!(
        pm.status(),
        &Ok(()),
        "a built-in is not checked as a new preset"
    );
}

#[test]
fn a_built_in_preset_is_never_saved() {
    let dir = tempfile::tempdir().unwrap();
    let mut pm = PresetsModel::new(Some(dir.path().to_path_buf()), Target::Cs);
    pm.select("cs-quality");
    assert!(pm.save().is_err());
    assert!(pm.save_overwrite().is_err());
    assert!(
        files(dir.path()).is_empty(),
        "nothing reaches the presets folder"
    );
}

/// AM8: a new preset is never written over a file already in the folder, here one that did not load.
#[test]
fn a_new_preset_is_not_saved_over_a_file_that_did_not_load() {
    let dir = tempfile::tempdir().unwrap();
    let broken = dir.path().join("x.toml");
    std::fs::write(&broken, "not a preset [").unwrap();
    let mut pm = PresetsModel::new(Some(dir.path().to_path_buf()), Target::Cs);
    pm.new_preset(Target::Cs);
    pm.set_id("x");
    let e = pm.save().unwrap_err();
    assert!(e.contains("already exists"), "{e}");
    assert_eq!(std::fs::read(&broken).unwrap(), b"not a preset [");
    assert_eq!(files(dir.path()), ["x.toml"], "nothing else was written");
}

const HAND: &str =
    "schema_version = 1\nid = \"hand\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";

/// Spec C12: a new preset is published no-clobber, so a file another program puts at its name after the existence
/// check is kept. Catches the check, then `write_atomic`.
#[test]
fn two_new_presets_with_one_name_keep_the_first() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.set_id("twin");
    let path = d.path().join("twin.toml");
    let q = path.clone();
    let _hook =
        engine::publish::on_before_swap(&path, move || std::fs::write(&q, b"theirs").unwrap());
    let e = pm.save().unwrap_err();
    assert!(
        e.contains("already exists") && e.contains("choose another name"),
        "{e}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
    assert_eq!(files(d.path()), ["twin.toml"], "no temporary file is left");
}

/// Spec C12, review C5: Save is bound to the hash of the text the preset was loaded from, so an edit that keeps the
/// file's size and mtime is still seen. Catches the stamp-only check.
#[test]
fn saving_an_existing_preset_keeps_a_same_stamp_edit() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("hand.toml");
    std::fs::write(&path, HAND).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("hand");
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    let stamp = engine::policy::SourceStamp::of(&path);
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    let theirs = HAND.replace("1.0.0", "2.0.0");
    std::fs::write(&path, &theirs).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    assert_eq!(
        engine::policy::SourceStamp::of(&path),
        stamp,
        "the edit keeps size and mtime"
    );
    let e = pm.save().unwrap_err();
    assert!(e.contains("changed on disk"), "{e}");
    assert!(pm.changed_on_disk);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
}

/// Spec C12: Delete removes the file only while it holds the bytes it had when the question opened.
#[test]
fn deleting_a_replaced_preset_keeps_it() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("hand.toml");
    std::fs::write(&path, HAND).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("hand");
    let (orig, sha) = seen(&pm);
    let theirs = HAND.replace("1.0.0", "2.0.0");
    std::fs::write(&path, &theirs).unwrap();
    let e = pm.delete(&orig, &sha).unwrap_err();
    assert!(
        e.contains("changed on disk since you chose to delete it; not deleted"),
        "{e}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    assert_eq!(files(d.path()), ["hand.toml"]);
}

/// Review r3 I1: a changed preset whose name is taken while it is moved aside is kept under a `.kept-<n>` name, and
/// the error says where.
#[test]
fn a_delete_whose_name_is_retaken_names_where_the_file_went() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("hand.toml");
    std::fs::write(&path, HAND).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("hand");
    let (orig, sha) = seen(&pm);
    let theirs = HAND.replace("1.0.0", "2.0.0");
    std::fs::write(&path, &theirs).unwrap();
    let src = std::path::PathBuf::from(pm.source_file().unwrap());
    let q = src.clone();
    let _hook = engine::publish::on_after_aside(&src, move || std::fs::write(&q, b"new").unwrap());
    let e = pm.delete(&orig, &sha).unwrap_err();
    let kept = d.path().join("hand.toml.kept-1");
    assert!(
        e.contains(&format!("it is now at {}", kept.display())),
        "{e}"
    );
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), theirs);
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
}

/// FS-C96: an edit that lands between the folder scan and the read `select` makes is never approved and then reverted:
/// the editable table and the hash come from one read, so Save of another field keeps the edit. Catches a table from
/// the scan with the hash of a later read.
#[test]
fn an_edit_between_the_scan_and_the_read_survives_a_save() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("hand.toml");
    std::fs::write(&path, HAND).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    let theirs = HAND.replace("1.0.0", "2.0.0");
    let (q, t) = (path.clone(), theirs.clone());
    sdc_gui::model::presets::set_select_hook(Some(Box::new(move || {
        std::fs::write(&q, &t).unwrap()
    })));
    pm.select("hand");
    sdc_gui::model::presets::set_select_hook(None);
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    let saved = pm.save();
    let now = std::fs::read_to_string(&path).unwrap();
    assert!(now.contains("\"2.0.0\""), "{saved:?}: {now}");
}

/// Spec C12: `Remove aliases from {id}` is bound to the hash of the text it read, so an edit made before its swap is
/// kept. Catches a read, then `write_atomic`.
#[test]
fn alias_removal_keeps_a_concurrent_edit() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    let file = presets.join("b.toml");
    let text = format!("{HAND}\n[suffix_aliases]\nzz9 = \"n\"\n");
    std::fs::write(&file, &text).unwrap();
    let mut m = sdc_gui::model::AppModel::placeholder(sdc_gui::settings::GuiSettings::default());
    m.user_presets = Some(presets);
    let theirs = format!("{text}# their edit\n");
    let (q, t) = (file.clone(), theirs.clone());
    let _hook = engine::publish::on_before_swap(&file, move || std::fs::write(&q, &t).unwrap());
    let e = m.remove_preset_aliases(&file).unwrap_err();
    assert!(e.contains("changed on disk"), "{e}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
}

/// Note SE2: the other writer of a preset file keeps its line end too.
#[test]
fn alias_removal_keeps_the_line_end_of_the_file() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    let file = presets.join("b.toml");
    let text = |rest: &str| format!("{HAND}{rest}").replace('\n', "\r\n");
    std::fs::write(&file, text("\n[suffix_aliases]\nzz9 = \"n\"\n")).unwrap();
    let mut m = sdc_gui::model::AppModel::placeholder(sdc_gui::settings::GuiSettings::default());
    m.user_presets = Some(presets);
    m.remove_preset_aliases(&file).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text(""));
}

/// A preset with a fault of every kind the editor meets: at the top, in the defaults, beside a type's own setting, an
/// alias, a rule that goes whole between two branches, and a branch with nothing left.
const FAULTY: &str = r#"# mine
schema_version = 1
id = "mine"
version = "1.0.0"
base = "cs-quality"
shiny = 1 # kept 1

[defaults]
bogus = 2 # kept 2

[subtypes.normal]
resize = "half"
frmt = "bc7" # kept 3

[suffix_aliases]
bumpy = "n"
wrong = "nope" # kept 4

[[rules]] # goes first
match = { suffix = "n", subtypes = ["normal"] }
overrides = { mips = { levels = 3 } }

[[rules]] # kept 5
match = { glub = "x" }
overrides = { resize = "quarter" }

[[rules]] # kept 6
match = { suffix = "p", subtypes = ["height"] }
overrides = { bogus = 1 }

[[rules]] # stays
match = { suffix = "d", subtypes = ["diffuse"] }
overrides = { resize = "half", bogus = 1 }
"#;

fn opened(dir: &Path, text: &str) -> PresetsModel {
    std::fs::write(dir.join("mine.toml"), text).unwrap();
    let mut pm = PresetsModel::new(Some(dir.to_path_buf()), Target::Cs);
    pm.select("mine");
    assert_eq!(pm.id(), "mine", "{:?}", pm.skipped);
    pm
}

fn kept(text: &str, range: std::ops::RangeInclusive<u32>) {
    for n in range {
        assert_eq!(
            text.matches(&format!("# kept {n}\n")).count(),
            1,
            "{n}\n{text}"
        );
    }
}

/// Note PV: the rows show what a plan uses and Save writes the rest back. Catches a strict read in the rows or in Save,
/// rules counted without the dropped one, and an entry taken for a new fault because its rule moved up.
#[test]
fn a_preset_with_unknown_keys_opens_and_keeps_them() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = opened(d.path(), FAULTY);
    assert_eq!(pm.status(), &Ok(()));
    assert!(!pm.dirty());
    let resize = |pm: &PresetsModel, st| pm.row(st).unwrap().profile.as_ref().unwrap().resize;
    assert_eq!(resize(&pm, Subtype::Normal), ResizeMode::Half);
    let row = pm.row(Subtype::Diffuse).unwrap();
    let d_branch = row.branches.iter().find(|b| b.suffix == "d").unwrap();
    assert_eq!(d_branch.profile.as_ref().unwrap().resize, ResizeMode::Half);
    assert_eq!(d_branch.overrides, 1, "the unknown one is not counted");
    let row = pm.row(Subtype::Normal).unwrap();
    assert!(row.branches.iter().any(|b| b.suffix == "bumpy"));
    assert!(pm
        .aliases_for(Subtype::Normal)
        .iter()
        .all(|(a, _)| a != "wrong"));

    pm.set_field(Subtype::Diffuse, "mips.levels", json!(5));
    pm.set_branch_field(Subtype::Diffuse, "d", "resize", json!("quarter"));
    assert_eq!(pm.status(), &Ok(()));
    let path = pm.save().expect("saved");
    let text = std::fs::read_to_string(&path).unwrap();
    kept(&text, 1..=6);
    assert!(
        text.contains("# stays") && text.contains("bogus = 1 }"),
        "{text}"
    );
    assert_eq!(pm.status(), &Ok(()));

    // The rules behind it have other numbers now.
    pm.clear_branch_field(Subtype::Normal, "n", "mips.levels");
    assert_eq!(pm.status(), &Ok(()));
    pm.save().expect("saved without the first rule");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("# goes first"), "{text}");
    kept(&text, 1..=6);
    let row = pm.row(Subtype::Diffuse).unwrap();
    let d_branch = row.branches.iter().find(|b| b.suffix == "d").unwrap();
    assert_eq!(
        d_branch.profile.as_ref().unwrap().resize,
        ResizeMode::Quarter
    );

    // A copy holds the same text, so it can be saved as well.
    pm.duplicate();
    assert_eq!(pm.status(), &Ok(()));
    let copy = std::fs::read_to_string(pm.save().expect("a saved copy")).unwrap();
    assert!(
        copy.contains("shiny = 1") && copy.contains("glub"),
        "{copy}"
    );
}

/// Presets whose base waits for a choice: the list says which, in which file and what to write. Catches "unknown preset" for a
/// file that is there, and a preset's own choice lost beside its base's.
#[test]
fn the_list_names_what_a_refused_base_waits_for() {
    let d = tempfile::tempdir().unwrap();
    let put = |id: &str, base: &str, rest: &str| {
        let head =
            format!("schema_version = 1\nid = \"{id}\"\nversion = \"1.0.0\"\nbase = \"{base}\"\n");
        std::fs::write(d.path().join(format!("{id}.toml")), head + rest).unwrap();
    };
    put("ground", "cs-quality", "target = \"skyrim\"\n");
    put("child", "ground", "");
    put("last", "child", "");
    put("own", "child", "[defaults]\nvalidation.mips = \"of\"\n");
    put("lone", "nowhere", "");
    let pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    let why = |id: &str| {
        let file = d.path().join(format!("{id}.toml")).display().to_string();
        let row = pm.skipped.iter().find(|(f, _)| *f == file);
        row.unwrap_or_else(|| panic!("{id}: {:?}", pm.skipped))
            .1
            .clone()
    };
    let ground = why("ground");
    assert!(
        ground.starts_with("\"target = skyrim\"") && ground.contains("write "),
        "{ground}"
    );
    let from_base = format!(
        "{}: skipped {ground}",
        d.path().join("ground.toml").display()
    );
    assert_eq!(why("child"), from_base);
    assert_eq!(why("last"), from_base);
    let own = why("own");
    let lines: Vec<&str> = own.lines().collect();
    assert!(
        lines.len() == 2 && lines[0].starts_with("\"validation.mips = of\""),
        "{own}"
    );
    assert_eq!(lines[1], from_base);
    assert_eq!(why("lone"), "unknown preset 'nowhere'");
}

/// Reset preset drops the branches Tessalith shows; a rule it can't use is no such branch, whatever its shape.
#[test]
fn reset_all_keeps_a_rule_it_cannot_use() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = opened(d.path(), FAULTY);
    let height = pm.row(Subtype::Height).unwrap();
    assert!(
        height.branches.iter().any(|b| b.suffix == "p"),
        "guard: a branch's shape"
    );
    pm.reset_all();
    assert_eq!(pm.status(), &Ok(()));
    let text = std::fs::read_to_string(pm.save().expect("saved")).unwrap();
    kept(&text, 1..=2);
    kept(&text, 4..=6);
    assert!(
        !text.contains("# goes first") && !text.contains("# stays"),
        "{text}"
    );
}

/// Note JG4 corrects a pair the type does not allow, but not one it can't read. Catches a correction that drops the text.
#[test]
fn the_format_correction_leaves_a_skipped_tag() {
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n";
    let grey = |tag: &str| format!("{head}[subtypes.height]\nformat = \"bc7\"\n{tag}");
    for tag in ["color.tag = \"unrom\" # mine\n", "color = 5 # mine\n"] {
        let d = tempfile::tempdir().unwrap();
        let text = grey(tag);
        let pm = opened(d.path(), &text);
        assert_eq!(pm.status(), &Ok(()));
        assert_eq!((pm.note(), pm.dirty()), (None, false), "{tag}");
        assert_eq!(pm.toml_text(), text);
    }
    let d = tempfile::tempdir().unwrap();
    let pm = opened(d.path(), &grey(""));
    assert!(
        pm.note().is_some() && pm.dirty(),
        "a readable pair is corrected"
    );
}

/// What the file had when it was opened is allowed, nothing else. Catches a Save that skips a fault the edit made.
#[test]
fn a_new_unusable_alias_or_value_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = opened(d.path(), FAULTY);
    assert!(pm.add_alias("other", "nope").is_err());
    assert!(pm.add_alias("rock", "nope").is_err());
    assert!(!pm.dirty());
    pm.set_field(Subtype::Diffuse, "resize", json!("tiny"));
    let e = pm.status().clone().unwrap_err();
    assert!(e.contains("resize = tiny"), "{e}");
    assert!(pm.save().is_err());
    let path = d.path().join("mine.toml");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), FAULTY);
    // The pick of a usable value, and of a usable alias under the skipped one's name, repairs its own text.
    pm.set_field(Subtype::Diffuse, "resize", json!("half"));
    pm.add_alias("wrong", "n").expect("the name is free");
    assert_eq!(pm.status(), &Ok(()));
    let text = std::fs::read_to_string(pm.save().unwrap()).unwrap();
    assert!(text.contains("wrong = \"n\""), "{text}");
}

/// A pick takes the place of text that stands where its table should be. Catches one that does nothing.
#[test]
fn a_pick_replaces_what_stands_in_its_place() {
    let d = tempfile::tempdir().unwrap();
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    let mut pm = opened(
        d.path(),
        &format!("{head}rules = 5\n\n[subtypes.diffuse]\nmips = 5\n"),
    );
    assert_eq!(pm.field(Subtype::Diffuse, "mips"), None);
    pm.set_field(Subtype::Diffuse, "mips.levels", json!(5));
    pm.set_branch_field(Subtype::Diffuse, "d", "resize", json!("half"));
    assert_eq!(pm.status(), &Ok(()));
    pm.save().expect("saved");
    assert_eq!(pm.field(Subtype::Diffuse, "mips.levels"), Some(json!(5)));
    let own = pm.branch_field(Subtype::Diffuse, "d", "resize");
    assert_eq!(own, Some(json!("half")));
}

/// The value and the base's of `field` in the row of `c` (Note RC6).
fn shown(pm: &PresetsModel, c: PresetCategory, field: &str) -> (Value, Value) {
    let row = pm.categories().iter().find(|r| r.category == c);
    let settings = row.expect("a row").settings.as_ref().expect("it loads");
    let s = settings.iter().find(|s| s.field == field).expect(field);
    (s.value.clone(), s.base.clone())
}

/// Note RC6: a category's setting reaches its types, with the category named as the origin of their hint, and a base's
/// own setting for a type stays over it. Save edits the file in place, and ↺ takes the table out again.
#[test]
fn a_category_setting_reaches_its_types_and_saves_in_place() {
    use PresetCategory::Color;
    let d = tempfile::tempdir().unwrap();
    let text = "# mine\nschema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\" # the base\n\n[subtypes.glow] # glow maps\nmips.levels = 5 # five\n\n[[rules]] # a rule\nmatch = { suffix = \"d\", subtypes = [\"diffuse\"] }\noverrides = { resize = \"half\" }\n";
    let mut pm = opened(d.path(), text);
    assert_eq!(
        shown(&pm, Color, "mips.levels"),
        (json!("full"), json!("full"))
    );
    pm.set_category_field(Color, "mips.levels", json!(3));
    assert_eq!(pm.status(), &Ok(()));
    assert_eq!(shown(&pm, Color, "mips.levels"), (json!(3), json!("full")));
    assert_eq!(pm.category_field(Color, "mips.levels"), Some(json!(3)));
    let levels = |st| {
        let row = pm.row(st).unwrap();
        let of = |p: &engine::config::Profile| p.mips.levels;
        (
            of(row.profile.as_ref().unwrap()),
            of(row.base.as_ref().unwrap()),
            row.base_name("mips.levels"),
        )
    };
    let (three, full) = (MipLevels::Count(3), levels(Subtype::Normal).0);
    let all = "All colour maps";
    assert_eq!(levels(Subtype::Diffuse), (three, three, all));
    assert_eq!(levels(Subtype::Glow), (MipLevels::Count(5), three, all));
    assert_eq!(levels(Subtype::Normal), (full, full, "base"));
    let (own, base, name) = levels(Subtype::UiSky);
    assert_eq!(
        serde_json::to_value([own, base]).unwrap(),
        json!(["none", "none"])
    );
    assert_eq!(name, "base", "`sdc-base` has it for this type");
    assert_eq!(
        pm.row(Subtype::Diffuse).unwrap().base_name("format"),
        "base"
    );

    let path = pm.save().expect("saved");
    let saved = std::fs::read_to_string(&path).unwrap();
    for kept in [
        "# mine\n",
        "# the base\n",
        "# glow maps\n",
        "# five\n",
        "# a rule\n",
    ] {
        assert!(saved.contains(kept), "{kept}: {saved}");
    }
    let loaded = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    let category = &loaded.registry().get("mine").unwrap().categories[&Color];
    assert_eq!(category, &json!({ "mips": { "levels": 3 } }), "{saved}");

    pm.set_category_field(Color, "mips.levels", json!(4));
    pm.clear_category_field(Color, "mips.levels");
    assert_eq!(pm.category_field(Color, "mips.levels"), None);
    pm.save().expect("saved");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
}

/// Note RC6: a category's hint is what lies under the draft's own table, a base preset's category included, also while the
/// draft has the base's id. An `alpha_filter` entry is shown where it decides (Note NQ5), else nothing.
#[test]
fn a_category_shows_its_base_and_the_filter_that_decides() {
    use PresetCategory::Color;
    let d = tempfile::tempdir().unwrap();
    let ground = "schema_version = 1\nid = \"ground\"\nversion = \"1.0.0\"\nbase = \"cs-max\"\n[categories.color]\nmips.alpha_filter.cutout = \"tent\"\n";
    std::fs::write(d.path().join("ground.toml"), ground).unwrap();
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"ground\"\n";
    let mut pm = opened(d.path(), head);
    let (filter, cutout, blend) = (
        "mips.filter",
        "mips.alpha_filter.cutout",
        "mips.alpha_filter.blend",
    );
    let (kaiser, tent) = (json!("kaiser"), json!("tent"));
    assert_eq!(shown(&pm, Color, filter), (kaiser.clone(), kaiser.clone()));
    assert_eq!(shown(&pm, Color, cutout), (tent.clone(), tent.clone()));
    assert_eq!(shown(&pm, Color, blend), (Value::Null, Value::Null));
    assert_eq!(shown(&pm, Color, "mips.kaiser_width"), (json!(3), json!(3)));
    assert_eq!(
        shown(&pm, Color, "mips.edge"),
        (json!("wrap"), json!("wrap"))
    );

    // A filter in a later table beats the base's entry, and an entry in that same table beats the filter.
    pm.set_category_field(Color, filter, json!("box"));
    assert_eq!(shown(&pm, Color, filter), (json!("box"), kaiser));
    assert_eq!(shown(&pm, Color, cutout), (Value::Null, tent.clone()));
    pm.set_category_field(Color, blend, tent.clone());
    assert_eq!(shown(&pm, Color, blend), (tent, Value::Null));
    pm.set_id("ground");
    assert_eq!(shown(&pm, Color, filter), (json!("box"), json!("kaiser")));
}

/// Note RC6: the filter that a type's row and its branch show as used is the one the engine picks. A cutout takes the
/// category's entry for cutouts, and a rule that sets the filter after it wins, with box where that one can't be used.
#[test]
fn a_row_shows_the_filter_the_engine_picks() {
    let d = tempfile::tempdir().unwrap();
    let text = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[categories.color]\nmips = { filter = \"mitchell\", alpha_filter = { cutout = \"tent\" } }\n[subtypes.diffuse]\nalpha.policy = \"cutout\"\n[[rules]]\nmatch = { suffix = \"d\", subtypes = [\"diffuse\"] }\noverrides = { mips = { filter = \"mitchell\" } }\n";
    let pm = opened(d.path(), text);
    assert_eq!(pm.status(), &Ok(()));
    let row = pm.row(Subtype::Diffuse).unwrap();
    let branch = row.branches.iter().find(|b| b.suffix == "d").unwrap();
    let used = |f: Option<sdc_gui::model::presets::FilterFallback>| f.map(|f| f.to);
    assert_eq!(used(row.filter_fallback), Some(MipFilter::Tent));
    assert_eq!(used(branch.filter_fallback), Some(MipFilter::Box));
    let glow = pm.row(Subtype::Glow).unwrap();
    assert_eq!(
        glow.profile.as_ref().unwrap().mips.filter,
        MipFilter::Mitchell
    );
    assert_eq!(used(glow.filter_fallback), None);
}

/// Note RC6: Reset preset drops the categories with the types.
#[test]
fn reset_all_drops_the_categories() {
    let d = tempfile::tempdir().unwrap();
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    let mut pm = opened(
        d.path(),
        &format!("{head}[categories.data]\nmips.levels = 3\n"),
    );
    pm.reset_all();
    assert_eq!(pm.toml_text(), head);
}

/// Notes RC2, RC6: what an older preset has in `[defaults] mips` is named in the editor, with where it goes, and an edit of
/// a category leaves the text and its comment in the file. A value that can't be used is no value of the category.
#[test]
fn the_left_out_mips_of_an_older_preset_are_named_and_kept() {
    let d = tempfile::tempdir().unwrap();
    let old = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n[defaults]\nmips = { filter = \"tent\" } # my choice\n\n[categories.normal]\nmips.levels = \"ful\" # a slip\n";
    let mut pm = opened(d.path(), old);
    assert_eq!(pm.status(), &Ok(()));
    let said = |pm: &PresetsModel| -> Vec<String> {
        pm.left_out()
            .iter()
            .map(|s| s.text_in("mine.toml"))
            .collect()
    };
    let before = said(&pm);
    assert_eq!(before.len(), 2, "{before:?}");
    assert!(
        before[1].contains("skipped \"mips\": a preset sets its mipmaps in [categories.color]"),
        "{before:?}"
    );
    assert_eq!(
        pm.category_field(PresetCategory::Normal, "mips.levels"),
        None
    );
    let full = shown(&pm, PresetCategory::Normal, "mips.levels");
    assert_eq!(full, (json!("full"), json!("full")));

    pm.set_category_field(PresetCategory::Color, "mips.filter", json!("tent"));
    let path = pm.save().expect("saved");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("mips = { filter = \"tent\" } # my choice\n"),
        "{text}"
    );
    assert!(text.contains("# a slip\n"), "{text}");
    let mut again = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    again.select("mine");
    assert_eq!(said(&again), before);
    let own = again.category_field(PresetCategory::Color, "mips.filter");
    assert_eq!(own, Some(json!("tent")));
}

/// Note RC: the editor reads an older preset as a run does, so channels written in order are in use and not left out.
#[test]
fn only_the_retired_mips_are_left_out() {
    let d = tempfile::tempdir().unwrap();
    let old = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[defaults]\nmips.filter = \"box\"\n[subtypes.diffuse]\nchannels = [\"bgra\", false, false, \"r\"]\n";
    let mut pm = opened(d.path(), old);
    let paths = |pm: &PresetsModel| -> Vec<Vec<String>> {
        pm.left_out().iter().map(|s| s.path.clone()).collect()
    };
    let mips = [["defaults", "mips"]];
    assert_eq!(paths(&pm), mips);
    let swizzle = |pm: &PresetsModel| {
        let row = pm.row(Subtype::Diffuse).unwrap();
        row.profile.as_ref().unwrap().channels.swizzle.clone()
    };
    assert!(swizzle(&pm).is_some());
    pm.set_category_field(PresetCategory::Data, "mips.levels", json!(3));
    assert_eq!(pm.status(), &Ok(()));
    assert_eq!(paths(&pm), mips);
    assert!(swizzle(&pm).is_some());
}

/// Note RC6: a category's row reads the category alone, whatever one of its types does with the same setting.
#[test]
fn a_types_own_alpha_filters_change_no_category_row() {
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[categories.color]\nmips.alpha_filter.cutout = \"tent\"\n";
    for of_type in ["[]", "[\"kaiser\", \"kaiser\"]"] {
        let d = tempfile::tempdir().unwrap();
        let text = format!("{head}[subtypes.diffuse]\nmips.alpha_filter = {of_type}\n");
        let pm = opened(d.path(), &text);
        assert_eq!(pm.status(), &Ok(()));
        let row = |field| shown(&pm, PresetCategory::Color, field);
        let cutout = row("mips.alpha_filter.cutout");
        assert_eq!(cutout, (json!("tent"), json!(null)), "{of_type}");
        let blend = row("mips.alpha_filter.blend");
        assert_eq!(blend, (json!(null), json!(null)), "{of_type}");
    }
}

/// Note RC7: a list is read by its names and stays a list in the file until one of its settings is edited. The edit then
/// writes every entry by name, here and after a new start, and so does a reset.
#[test]
fn an_edit_of_a_listed_setting_keeps_its_other_entries() {
    use PresetCategory::{Color, Data};
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    let filters =
        "[categories.color]\n# above\nmips.alpha_filter = [\"tent\", \"kaiser\"] # beside\n";
    let whole = "[subtypes.glow]\nmips = [\"full\", \"tent\", \"wrap\", false, 4, \"renormalize\", \"renormalize\", 0.25, true, \"auto\"]\n";
    let d = tempfile::tempdir().unwrap();
    let mut pm = opened(d.path(), &format!("{head}{filters}{whole}"));
    assert_eq!((pm.status(), pm.left_out().len()), (&Ok(()), 0));
    assert!(!pm.dirty());
    let (cutout, blend) = ("mips.alpha_filter.cutout", "mips.alpha_filter.blend");
    let own = |pm: &PresetsModel| [cutout, blend].map(|f| pm.category_field(Color, f));
    assert_eq!(own(&pm), [Some(json!("tent")), Some(json!("kaiser"))]);
    let again = |pm: &mut PresetsModel| {
        let text = std::fs::read_to_string(pm.save().expect("saved")).unwrap();
        *pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
        pm.select("mine");
        text
    };

    pm.set_category_field(Data, "mips.levels", json!(3));
    let text = again(&mut pm);
    assert!(text.contains(filters) && text.contains(whole), "{text}");

    pm.set_category_field(Color, blend, json!("box"));
    let text = again(&mut pm);
    assert_eq!(
        own(&pm),
        [Some(json!("tent")), Some(json!("box"))],
        "{text}"
    );
    assert!(
        text.contains("# above\n") && text.contains("# beside\n"),
        "{text}"
    );
    assert!(text.contains(whole), "{text}");
    pm.clear_category_field(Color, blend);
    let text = again(&mut pm);
    assert_eq!(own(&pm), [Some(json!("tent")), None], "{text}");

    pm.set_field(Subtype::Glow, "mips.levels", json!(5));
    let text = again(&mut pm);
    let glow = |pm: &PresetsModel| {
        ["mips.levels", "mips.filter", "mips.kaiser_width"].map(|f| pm.field(Subtype::Glow, f))
    };
    assert_eq!(
        glow(&pm),
        [json!(5), json!("tent"), json!(4)].map(Some),
        "{text}"
    );
    pm.clear_field(Subtype::Glow, "mips.levels");
    let text = again(&mut pm);
    assert_eq!(
        glow(&pm),
        [None, Some(json!("tent")), Some(json!(4))],
        "{text}"
    );
}

/// Note RC7: an edit in a list names its settings and keeps the others as written, each with its comments.
#[test]
fn an_edit_of_a_list_keeps_the_other_settings_as_written() {
    use PresetCategory::Color;
    let list = r#"mips = [
    'full', 'tent', 'wrap', false, # no ringing
    # Leave this one alone
    0x04, # four is enough
    'renormalize', 'renormalize',
    2.50e-1, true, 'auto', # last
]
"#;
    let named = r#"mips = {
    levels = 3, filter = 'tent', edge = 'wrap', anti_ringing = false, # no ringing
    # Leave this one alone
    kaiser_width = 0x04, # four is enough
    normal = 'renormalize', normal_base = 'renormalize',
    bake_clamp = 2.50e-1, variance_bake = true, coverage = 'auto', # last
}
"#;
    let filters = "mips.alpha_filter = [\n    'tent', # leaves\n    'kaiser', # glass\n]\n";
    let text = |filters: &str, mips: &str| {
        format!("schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[categories.color]\n{filters}[subtypes.glow]\n{mips}")
    };
    let d = tempfile::tempdir().unwrap();
    let mut pm = opened(d.path(), &text(filters, list));
    let save = |pm: &mut PresetsModel| std::fs::read_to_string(pm.save().expect("saved")).unwrap();

    pm.set_field(Subtype::Glow, "mips.levels", json!(3));
    assert_eq!(save(&mut pm), text(filters, named));
    // Without a comma after the last one.
    let bare = |t: &str| text("", &t.replace("'auto', # last", "'auto'"));
    let other = tempfile::tempdir().unwrap();
    let mut shown = opened(other.path(), &bare(list));
    shown.set_field(Subtype::Glow, "mips.levels", json!(3));
    assert_eq!(save(&mut shown), bare(named));

    pm.set_category_field(Color, "mips.alpha_filter.blend", json!("box"));
    let edited =
        "mips.alpha_filter = {\n    cutout = 'tent', # leaves\n    blend = \"box\", # glass\n}\n";
    assert_eq!(save(&mut pm), text(edited, named));

    // A new setting comes after the comment of the last one, and a reset one leaves its neighbour's.
    pm.set_category_field(Color, "mips.alpha_filter.cutout_blend", json!("tent"));
    pm.clear_field(Subtype::Glow, "mips.normal");
    let saved = save(&mut pm);
    let more = "blend = \"box\", # glass\n    cutout_blend = \"tent\",";
    assert!(saved.contains(more), "{saved}");
    let width = "    # Leave this one alone\n    kaiser_width = 0x04, # four is enough\n";
    assert!(
        saved.contains(width) && !saved.contains("normal = "),
        "{saved}"
    );
    assert_eq!(pm.status(), &Ok(()));
}

/// Note RC6: a changed value keeps the comments at it, and so do the settings around it.
#[test]
fn a_changed_value_keeps_its_comments() {
    use PresetCategory::Color;
    let text = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[categories.color.mips] # the mips\n# far away\nlevels = 3 # keep it stable\n# the border\nedge = \"clamp\" # no wrap\n[subtypes.glow]\nmips = { levels = 5, edge = \"clamp\" } # both\n[[rules]]\nmatch = { suffix = \"d\", subtypes = [\"diffuse\"] }\noverrides.resize = \"half\" # small\n";
    let d = tempfile::tempdir().unwrap();
    let mut pm = opened(d.path(), text);
    pm.set_category_field(Color, "mips.levels", json!(4));
    pm.set_field(Subtype::Glow, "mips.levels", json!(6));
    pm.set_branch_field(Subtype::Diffuse, "d", "resize", json!("quarter"));
    assert_eq!(pm.status(), &Ok(()));
    let saved = std::fs::read_to_string(pm.save().expect("saved")).unwrap();
    let want = (text.replace("levels = 3", "levels = 4"))
        .replace("levels = 5", "levels = 6")
        .replace("half", "quarter");
    assert_eq!(saved, want);
    // A new setting beside dotted ones.
    pm.set_field(Subtype::Glow, "mips.alpha_filter.cutout", json!("tent"));
    pm.set_category_field(Color, "mips.alpha_filter.cutout", json!("tent"));
    pm.save().expect("saved");
    pm.select("mine");
    let own = pm.category_field(Color, "mips.alpha_filter.cutout");
    assert_eq!((pm.status(), own), (&Ok(()), Some(json!("tent"))));
}

/// Revert on a Duplicate or a New preset gives back the draft as it began, still unsaved and savable, and a built-in that is
/// only shown stays saved. Catches an empty table to go back to, and one that makes the new draft count as saved.
#[test]
fn revert_on_an_unsaved_preset_goes_back_to_how_it_began() {
    let table = |pm: &PresetsModel| pm.draft.as_ref().unwrap().table.clone();
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    let began = table(&pm);
    pm.set_id("renamed");
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    assert_ne!(table(&pm), began, "premise: the edit landed");
    pm.revert();
    assert_eq!(table(&pm), began);
    assert_eq!(pm.status(), &Ok(()));
    assert!(pm.dirty(), "not saved yet");
    pm.save().expect("saved");
    assert!(!pm.dirty());

    pm.new_preset(Target::Cs);
    let began = table(&pm);
    pm.set_id("fresh");
    pm.set_field(Subtype::Normal, "resize", json!("half"));
    pm.revert();
    assert_eq!(table(&pm), began);
    assert!(pm.dirty());
    pm.set_id("fresh");
    assert_eq!(pm.status(), &Ok(()));
    pm.save().expect("saved");

    pm.select("cs-quality");
    assert!(!pm.dirty(), "a built-in has nothing to save");

    // A copy of a file with text that can't be used, which Save writes back.
    let mut pm = opened(d.path(), FAULTY);
    pm.duplicate();
    let began = table(&pm);
    pm.reset_all();
    pm.revert();
    assert_eq!(table(&pm), began);
    assert_eq!((pm.status(), pm.left_out().is_empty()), (&Ok(()), false));
    let copy = std::fs::read_to_string(pm.save().expect("saved")).unwrap();
    assert!(copy.contains("shiny = 1"), "{copy}");
}

/// `text` after `edit` and Save.
fn saved_after(text: &str, edit: impl FnOnce(&mut PresetsModel)) -> String {
    let d = tempfile::tempdir().unwrap();
    let mut pm = opened(d.path(), text);
    assert!(!pm.dirty(), "{text}");
    edit(&mut pm);
    assert_eq!(pm.status(), &Ok(()));
    std::fs::read_to_string(pm.save().expect("saved")).unwrap()
}

const HEAD: &str =
    "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";

/// Two rules match the same files and one goes: the other keeps its own text, whichever of them the editor removes. Catches
/// the rule that is left written into the text of the one that went. ↺ takes a setting out of each rule that holds it
/// (Note SE1), and a pick goes into the last that does.
#[test]
fn of_two_rules_on_one_matcher_the_one_left_keeps_its_text() {
    let matcher = "match = { suffix = \"d\", subtypes = [\"diffuse\"] }";
    let theirs = format!("# By hand\n[[rules]] # mine\n{matcher}\nnote = 'odd' # why\noverrides = {{ resize = 'half' }} # kept\n");
    let branch = format!(
        "# The branch\n[[rules]]\n{matcher}\noverrides = {{ mips = {{ levels = 3 }} }} # goes\n"
    );
    let unusable = format!("# Unknown\n[[rules]]\n{matcher}\noverrides = {{ bogus = 1 }} # b\n");
    let second =
        format!("# Another\n[[rules]]\n{matcher}\noverrides = {{ mips = {{ levels = 4 }} }} # 4\n");
    // A second rule of the branch without the setting that ↺ takes out, and what it is once it has `n` of it.
    let other = format!(
        "# Another\n[[rules]]\n{matcher}\noverrides = {{ mips = {{ edge = \"wrap\" }} }} # 4\n"
    );
    let with = |n: u8| other.replace("\"wrap\" }", &format!("\"wrap\" , levels = {n}}}"));
    let clear: fn(&mut PresetsModel) =
        |pm| pm.clear_branch_field(Subtype::Diffuse, "d", "mips.levels");
    let edit: fn(&mut PresetsModel) =
        |pm| pm.set_branch_field(Subtype::Diffuse, "d", "mips.levels", json!(5));
    let text = |rules: &[&str]| format!("{HEAD}\n{}", rules.join("\n"));
    for (rules, act, want) in [
        (vec![&theirs, &branch], clear, vec![&theirs]),
        (
            vec![&theirs, &branch],
            PresetsModel::reset_all,
            vec![&theirs],
        ),
        (vec![&branch, &theirs], clear, vec![&theirs]),
        (vec![&unusable, &branch], clear, vec![&unusable]),
        (vec![&branch, &other], clear, vec![&other]),
        (vec![&theirs, &branch, &other], clear, vec![&theirs, &other]),
        (vec![&branch, &second], clear, vec![]),
        (vec![&theirs, &branch, &second], clear, vec![&theirs]),
    ] {
        let rules: Vec<&str> = rules.iter().map(|r| r.as_str()).collect();
        let want: Vec<&str> = want.iter().map(|r| r.as_str()).collect();
        // With the last rule goes the blank line that stood above the first.
        let want = match want.is_empty() {
            true => HEAD.to_string(),
            false => text(&want),
        };
        assert_eq!(saved_after(&text(&rules), act), want);
    }
    // The first branch goes and the second is edited, in one Save.
    let both = saved_after(&text(&[&theirs, &branch, &other]), |pm| {
        clear(pm);
        edit(pm);
    });
    assert_eq!(both, text(&[&theirs, &with(5)]));
    // The one left is edited until it reads like the one that went: it keeps its own text.
    let kept_resize =
        format!("# Another\n[[rules]]\n{matcher}\noverrides = {{ resize = \"half\" }} # 4\n");
    let same = saved_after(&text(&[&branch, &kept_resize]), |pm| {
        clear(pm);
        pm.set_branch_field(Subtype::Diffuse, "d", "mips.levels", json!(3));
        pm.clear_branch_field(Subtype::Diffuse, "d", "resize");
    });
    let became = kept_resize.replace("resize = \"half\" }", "mips = { levels = 3 } }");
    assert_eq!(same, text(&[&became]));
    // The one left is then given what the one that went had, in a list too.
    let listed = |rule: &str, note: &str| format!("  # over {note}\n  {rule}, # {note}\n");
    let of =
        |levels: u8| format!("{{ {matcher}, overrides = {{ mips = {{ levels = {levels} }} }} }}");
    let list = |rules: &[String]| format!("{HEAD}rules = [\n{}]\n", rules.concat());
    let edge = |rest: &str| {
        format!("{{ {matcher}, overrides = {{ mips = {{ edge = \"wrap\"{rest} }} }} }}")
    };
    let (one, two) = (listed(&of(3), "one"), listed(&edge(""), "two"));
    let back: fn(&mut PresetsModel) = |pm| {
        pm.clear_branch_field(Subtype::Diffuse, "d", "mips.levels");
        pm.set_branch_field(Subtype::Diffuse, "d", "mips.levels", json!(3));
    };
    assert_eq!(
        saved_after(&text(&[&branch, &other]), back),
        text(&[&with(3)])
    );
    assert_eq!(
        saved_after(&list(&[one, two]), back),
        list(&[
            "  # over one\n  # one\n".into(),
            listed(&edge(" , levels = 3").replace("3 } }", "3} }"), "two")
        ])
    );
    // A branch is taken out and made anew: rules that are those of the file again leave it alone, else the new one has none
    // of the old one's comments. Revert brings the old one back.
    let anew = saved_after(&text(&[&theirs, &branch]), |pm| {
        pm.reset_all();
        pm.set_branch_field(Subtype::Diffuse, "d", "mips.levels", json!(3));
        assert!(!pm.dirty());
        assert_eq!(pm.toml_text(), text(&[&theirs, &branch]));
        edit(pm);
        assert!(!pm.toml_text().contains("# goes"));
        pm.revert();
        edit(pm);
        let edited = branch.replace("= 3 }", "= 5 }");
        assert_eq!(pm.toml_text(), text(&[&theirs, &edited]));
        pm.reset_all();
        edit(pm);
    });
    assert!(anew.starts_with(&text(&[&theirs])), "{anew}");
    assert!(!anew.contains("# goes") && !anew.contains("# The branch"));
    // An alias takes its rules along, those behind them stay.
    let head = format!("{HEAD}\n[suffix_aliases]\nfoo = \"d\"\n\n");
    let alias = "[[rules]]\nmatch = { glob = \"*_foo.*\", subtypes = [\"diffuse\"] }\noverrides = { mips = { levels = 4 } } # foo\n\n";
    let left = saved_after(&format!("{head}{alias}{branch}\n{other}"), |pm| {
        pm.remove_alias("foo");
        back(pm);
        pm.set_branch_field(Subtype::Diffuse, "d", "mips.levels", json!(4));
    });
    assert!(
        left.ends_with(&with(4)) && left.matches("[[rules]]").count() == 1,
        "{left}"
    );
    // None goes: each stays in its own place, also when the edit makes them alike.
    let alike = saved_after(&text(&[&branch, &second]), |pm| {
        pm.set_branch_field(Subtype::Diffuse, "d", "mips.levels", json!(3))
    });
    let edited = second.replace("= 4 }", "= 3 }");
    assert_eq!(alike, text(&[&branch, &edited]));
}

/// A rule goes from a list written `rules = [...]`: every comment stays with the rule it is about, and those of the rule that
/// went are on lines of their own. Catches the comment beside it taken for the one of the rule before.
#[test]
fn a_rule_that_goes_from_a_list_leaves_no_comment_to_its_neighbour() {
    let rule = |suffix: &str, st: &str| {
        format!("{{ match = {{ suffix = \"{suffix}\", subtypes = [\"{st}\"] }}, overrides = {{ resize = \"half\" }} }}")
    };
    let (a, b, c) = (rule("d", "diffuse"), rule("n", "normal"), rule("g", "glow"));
    let list = |body: String| format!("{HEAD}rules = [\n{body}]\n");
    let clear = |st, suffix: &'static str| {
        move |pm: &mut PresetsModel| pm.clear_branch_field(st, suffix, "resize")
    };
    let normal = clear(Subtype::Normal, "n");
    for (before, want) in [
        // In the middle, with and without comments around it.
        (
            format!("  {a},\n  {b}, # normals\n  {c},\n"),
            format!("  {a},\n  # normals\n  {c},\n"),
        ),
        (
            format!("  {a}, # colour\n  {b}, # normals\n  # above c\n  {c}, # glow\n"),
            format!("  {a}, # colour\n  # normals\n  # above c\n  {c}, # glow\n"),
        ),
        (
            format!("  {a}, # colour\n  # above b\n  {b}, # normals\n  {c},\n"),
            format!("  {a}, # colour\n  # above b\n  # normals\n  {c},\n"),
        ),
        (
            format!("  {a}, # colour\n  {b},\n  {c}, # glow\n"),
            format!("  {a}, # colour\n  {c}, # glow\n"),
        ),
        // The first and the last.
        (
            format!("  {b}, # normals\n  {c},\n"),
            format!("  # normals\n  {c},\n"),
        ),
        (
            format!("  {a},\n  {b}, # normals\n"),
            format!("  {a},\n  # normals\n"),
        ),
        (
            format!("  {a},\n  {b} # normals\n"),
            format!("  {a}\n   # normals\n"),
        ),
        // On the line of another one the comment is about both.
        (
            format!("  {a}, {b}, # these\n  {c},\n"),
            format!("  {a}, # these\n  {c},\n"),
        ),
    ] {
        assert_eq!(
            saved_after(&list(before.clone()), normal),
            list(want),
            "{before}"
        );
    }
}

/// A reset takes its setting out of a `[table]` and leaves the comments above and beside it, each on a line of its own, and
/// nothing else changes: with a setting after it, before another table, as the only one of its table, in a rule's own table,
/// and an alias. Catches comments that go along, and those of a last setting that end up in the next table.
#[test]
fn a_reset_in_a_table_keeps_the_comments_around_the_setting() {
    use PresetCategory::Color;
    let text = HEAD.to_string()
        + r#"
[categories.color] # colour
# Both for the rocks
mips.edge = "clamp" # no wrap
mips.levels = 3

[subtypes.diffuse] # rocks
# Sizes of the whole pack
resize = "half" # small
mips.levels = 5 # five

# Normals next
[subtypes.normal]
resize = "half" # last

# Only this one
[subtypes.glow] # glow maps
encoder.effort = "max" # slow

[suffix_aliases]
# From the old pack
foo = "d" # colour
bar = "n"

[[rules]]
match = { suffix = "d", subtypes = ["diffuse"] }
[rules.overrides]
# Files with a suffix
resize = "quarter" # tiny
mips.levels = 4 # four
"#;
    type Edit = fn(&mut PresetsModel);
    let edits: [(Edit, &str, &str); 8] = [
        (
            |pm| pm.clear_category_field(Color, "mips.edge"),
            "mips.edge = \"clamp\" # no wrap\n",
            "# no wrap\n",
        ),
        (
            |pm| pm.clear_field(Subtype::Diffuse, "resize"),
            "resize = \"half\" # small\n",
            "# small\n",
        ),
        (
            |pm| pm.clear_field(Subtype::Diffuse, "mips.levels"),
            "mips.levels = 5 # five\n",
            "# five\n",
        ),
        (
            |pm| pm.clear_field(Subtype::Normal, "resize"),
            "[subtypes.normal]\nresize = \"half\" # last\n",
            "# last\n",
        ),
        (
            |pm| pm.clear_field(Subtype::Glow, "encoder.effort"),
            "[subtypes.glow] # glow maps\nencoder.effort = \"max\" # slow\n",
            "# glow maps\n# slow\n",
        ),
        (
            |pm| pm.remove_alias("foo"),
            "foo = \"d\" # colour\n",
            "# colour\n",
        ),
        (
            |pm| pm.clear_branch_field(Subtype::Diffuse, "d", "resize"),
            "resize = \"quarter\" # tiny\n",
            "# tiny\n",
        ),
        (
            |pm| pm.clear_branch_field(Subtype::Diffuse, "d", "mips.levels"),
            "mips.levels = 4 # four\n",
            "# four\n",
        ),
    ];
    for (edit, from, to) in edits {
        assert_eq!(text.matches(from).count(), 1, "premise: {from}");
        assert_eq!(saved_after(&text, edit), text.replace(from, to));
    }
    // The text for the preview keeps no books of the document it is made with.
    let d = tempfile::tempdir().unwrap();
    let mut pm = opened(d.path(), &text);
    edits[..6].iter().for_each(|(edit, ..)| edit(&mut pm));
    let texts = sdc_gui::project::doc_texts();
    assert!(!pm.toml_text().contains("mips.edge"));
    assert_eq!(sdc_gui::project::doc_texts(), texts);
    // All in one Save, with a new setting in the place of the old ones.
    let all = saved_after(&text, |pm| {
        for (edit, ..) in &edits[..6] {
            edit(pm);
        }
        pm.set_field(Subtype::Diffuse, "encoder.effort", json!("max"));
    });
    let comments = |t: &str| -> Vec<String> {
        let of = |l: &str| Some(l.split_once('#')?.1.to_string());
        t.lines().filter_map(of).collect()
    };
    assert_eq!(comments(&all), comments(&text), "{all}");
    let (rules, was) = (all.find("[[rules]]"), text.find("[[rules]]"));
    assert_eq!(all[rules.unwrap()..], text[was.unwrap()..]);

    // Reset preset takes the tables out, and what the user wrote around them stays. A rule goes with its own.
    let reset = saved_after(&text, PresetsModel::reset_all);
    assert_eq!(comments(&reset)[..11], comments(&text)[..11], "{reset}");
    assert!(!reset.contains("[categories") && !reset.contains("[subtypes"));
    assert!(
        !reset.contains("rules") && !reset.contains("# four"),
        "{reset}"
    );
}
