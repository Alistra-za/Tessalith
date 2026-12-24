//! Note PV: the panel reads a setting of a loadable project as the engine does, and a list that changes keeps its elements
//! and their comments where they are.
use crate::skipped_settings::{harness, project_text, text_of, user_config, TYPED};
use crate::support;
use eframe::egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT as _, Queryable};
use engine::config::{ColorTag, Format, Target};
use engine::presets::AlsoTarget;
use sdc_gui::model::AppModel;
use sdc_gui::project::ProjectDoc;
use serde_json::json;
use support::{idle, ready_project};

fn opened(text: &str) -> (tempfile::TempDir, ProjectDoc) {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("sdc.toml"), text).unwrap();
    let p = ProjectDoc::open(d.path());
    assert!(!p.read_only(), "{text}");
    (d, p)
}

/// A key that decodes to a NUL is the user's like any other. Catches a probe that puts a table under its name.
#[test]
fn a_mode_pick_keeps_a_key_that_is_a_nul() {
    let kept = "\"\\u0000\" = \"keep this\"\n";
    let (d, mut p) = opened(&format!(
        "{kept}[target] # choose a mode\nvalue = \"vanilla\"\n"
    ));
    p.set_target(Target::Cs);
    p.save(false).unwrap();
    let now = std::fs::read_to_string(d.path().join("sdc.toml")).unwrap();
    assert_eq!(now, format!("{kept}# choose a mode\ntarget = \"cs\"\n"));
}

/// Between the braces of an inline table there is no line for a comment. Catches one inside a replaced list that goes with
/// it.
#[test]
fn a_comment_in_an_inline_table_goes_above_it() {
    const KEPT: &str = "# Check the original export before changing this\n";
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let entry = |format: &str| {
        format!("\"g/a.png\" = {{ subtype = \"diffuse\", format = {format} }}\n\"g/a_n.png\" = {{ subtype = \"normal\" }}\n")
    };
    let text = format!("[files]\n{}", entry(&format!("[\n  {KEPT}  \"bc7\"\n]")));
    project_text(&mut m, d.path(), &text);
    assert_eq!(text_of(&m), text, "guard");
    m.set_format("g/a.png", Format::Bc1, ColorTag::Unorm);
    assert_ne!(text_of(&m), text, "{:?}", m.messages.entries().next());
    m.save().unwrap();
    let now = std::fs::read_to_string(d.path().join("textures/sdc.toml")).unwrap();
    assert!(
        now.starts_with(&format!("[files]\n{KEPT}\"g/a.png\" = {{")),
        "{now}"
    );
    let p = ProjectDoc::open(&d.path().join("textures"));
    assert_eq!(p.file_value("g/a.png", "format"), Some(json!("bc1")));

    let (_d, mut p) = opened("export = { also = [ # why\n  3 ] }\n");
    let mut c = p.export_config();
    c.also = vec![AlsoTarget::Cm];
    p.set_export_config(&c);
    let now = p.text();
    assert!(now.contains("# why\n"), "{now}");
    let read: toml::Table = now.parse().unwrap();
    assert_eq!(read["export"]["also"].to_string(), "[\"cm\"]");
}

/// Catches a list written anew, whose comments then stand beside another element.
#[test]
fn a_list_keeps_its_elements_where_they_are() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let vanilla = "  \"vanilla\", # Required by the Vanilla release\n";
    let text = format!("[export]\nalso = [\n{vanilla}]\n\n{TYPED}");
    project_text(&mut m, d.path(), &text);
    m.set_also_tick(AlsoTarget::Cm, true);
    let both = text.replace(vanilla, &format!("{vanilla}  \"cm\",\n"));
    let now = text_of(&m);
    assert!(
        now == both || now == both.replace("\"cm\",", "\"cm\""),
        "{now}"
    );
    m.set_also_tick(AlsoTarget::Vanilla, false);
    m.set_also_tick(AlsoTarget::Vanilla, true);
    let p = m.project.as_ref().unwrap();
    assert_eq!(p.export_config().also.len(), 2);
    assert!(
        text_of(&m).contains("# Required by the Vanilla release"),
        "{}",
        text_of(&m)
    );

    // The other way round in the file: a tick of one doesn't move the other.
    let text = format!("[export]\nalso = [\n  \"cm\", # mine\n]\n\n{TYPED}");
    project_text(&mut m, d.path(), &text);
    m.set_also_tick(AlsoTarget::Vanilla, true);
    assert!(text_of(&m).contains("\"cm\", # mine\n"), "{}", text_of(&m));

    let set = "[files.\"a.png\"]\nhelper.fills = [\n  \"rmaos.g\", # metal\n  \"rmaos.r\", # rough\n  \"rmaos.b\",\n]\n";
    let (_d, mut p) = opened(set);
    p.set_file_value(
        "a.png",
        "helper.fills",
        &json!(["rmaos.r", "rmaos.b", "rmaos.a"]),
    );
    let now = p.text();
    let line = |s: &str| now.lines().any(|l| l.trim() == s);
    assert!(line("\"rmaos.r\", # rough"), "{now}");
    assert!(now.contains("# metal"), "{now}");
    let want = json!(["rmaos.r", "rmaos.b", "rmaos.a"]);
    assert_eq!(p.file_value("a.png", "helper.fills"), Some(want));
}

/// Catches two elements on lines of their own taken for the same one.
#[test]
fn a_list_of_numbers_over_lines_takes_the_new_ones() {
    let list = |r: &str| {
        format!("[files.\"a.png\"]\ncubemap.tint = [\n  {r}, # red\n  20, # green\n  30,\n]\n")
    };
    let (_d, mut p) = opened(&list("10"));
    p.set_file_value("a.png", "cubemap.tint", &json!([15, 20, 30]));
    let now = p.text();
    let want = json!([15, 20, 30]);
    assert_eq!(p.file_value("a.png", "cubemap.tint"), Some(want), "{now}");
    assert!(now.contains("  20, # green\n  30,\n]"), "{now}");
    assert!(now.contains("# red"), "{now}");
}

/// Stop and Re-encode write where the engine looks last. Catches a stop that leaves a table no later Re-encode beats, and a
/// Re-encode that says nothing when it can't.
#[test]
fn re_encode_works_again_after_a_stop() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let dds = "A.dds";
    support::bc1_dds(&d.path().join("textures").join(dds));
    let text = format!(
        "[files.a]\nreencode = true\n\n[files.\"{dds}\"]\nsubtype = \"diffuse\"\n\n{TYPED}"
    );
    project_text(&mut m, d.path(), &text);
    for on in [false, true, false, true] {
        m.set_reencode(&[dds.to_string()], on);
        idle(&mut m);
        let encoded = m.item(dds).unwrap().job.is_some();
        assert_eq!((m.reencode_on(dds), encoded), (on, on), "{}", text_of(&m));
    }
    // An unusable value stands where the one that decides belongs.
    let text = text_of(&m);
    let blocked = format!("{text}\n[files]\n\"a.dds\" = 5\n")
        .replace("[files.\"a.dds\"]\nreencode = true\n", "")
        .replace("[files.a]\nreencode = true", "[files.a]\nreencode = false");
    project_text(&mut m, d.path(), &blocked);
    let before = text_of(&m);
    m.messages.clear();
    m.set_reencode(&[dds.to_string()], true);
    let said = m.messages.entries().count() + usize::from(!m.status_line.is_empty());
    assert!(m.reencode_on(dds) || said > 0, "{before}\n{}", text_of(&m));
}

/// Catches one name of the guard's A read without the other, where another entry holds that one.
#[test]
fn a_copy_takes_the_guard_the_engine_takes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "b"]);
    let text = "[files.\"g/a\"]\nalpha.exact_opaque = true\n\n[files.\"g/a.png\"]\nsubtype = \"diffuse\"\nformat = \"bc7\"\nencoder.channel_guard.a = false\n\n[files.\"g/b.png\"]\nsubtype = \"diffuse\"\nformat = \"bc7\"\n";
    project_text(&mut m, d.path(), text);
    let exact = |m: &AppModel, k: &str| {
        let job = m.item(k).unwrap().job.as_ref().unwrap();
        job.profile.alpha.exact_opaque
    };
    assert_eq!(
        serde_json::to_value(exact(&m, "g/a.png")).unwrap(),
        json!(false)
    );
    for f in ["alpha.exact_opaque", "encoder.channel_guard.a"] {
        let p = m.project.as_ref().unwrap();
        assert_eq!(p.effective_value("g/a.png", f), Some(json!(false)), "{f}");
    }
    m.apply_copy_settings(
        "g/a.png",
        &["g/b.png".into()],
        &["alpha.exact_opaque".into()],
    );
    idle(&mut m);
    assert_eq!(
        serde_json::to_value(exact(&m, "g/b.png")).unwrap(),
        json!(false),
        "{}",
        text_of(&m)
    );
}

/// A table with nothing in it sets nothing. Catches one that hides the value of another entry.
#[test]
fn an_empty_table_hides_no_setting() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let dds = "A.dds";
    support::bc1_dds(&d.path().join("textures").join(dds));
    let text = "[files.\"A.dds\"]\nreencode = true\n\n[files.\"a.dds\"]\nreencode = {}\n";
    project_text(&mut m, d.path(), text);
    assert!(m.skipped_settings().is_empty(), "guard: it loads");
    assert!(m.item(dds).unwrap().job.is_some(), "guard");
    assert!(m.reencode_on(dds));
}

/// The one preset Tessalith plans with: the closed list's text and the entry marked in it.
#[test]
fn the_preset_list_marks_the_preset_it_shows() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let default = "cs-quality · default";
    for (user, preset, shown) in [
        ("", "\"ghost\"", default),
        ("preset = \"cs-compact\"\n", "3", "cs-compact"),
        ("preset = \"cs-compact\"\n", "\"ghost\"", ""),
    ] {
        let text = format!("target = \"cs\"\npreset = {preset}\n{TYPED}");
        project_text(&mut m, d.path(), &text);
        user_config(&mut m, d.path(), user);
        let default_id = engine::presets::default_preset_for(m.target);
        let shown = match (shown, m.batch_preset.as_str()) {
            ("", id) if id == default_id => default.to_string(),
            ("", id) => id.to_string(),
            (s, _) => s.to_string(),
        };
        let mut h = harness(m);
        let combo = h.get_by_role_and_label(Role::ComboBox, "Preset");
        assert_eq!(combo.value().as_deref(), Some(&*shown), "{user}{preset}");
        combo.click();
        h.run_steps(3);
        let on = |n: &egui_kittest::Node| {
            n.accesskit_node().toggled() == Some(Toggled::True)
                || n.accesskit_node().is_selected() == Some(true)
        };
        let marked: Vec<String> = h
            .get_all_by_role(Role::Button)
            .filter(|n| on(n))
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| l.contains("cs-"))
            .collect();
        assert_eq!(marked, [shown], "{user}{preset}");
        m = h.into_state();
    }
}

/// Catches an index of every texture for a row that names none.
#[test]
fn a_preset_row_indexes_no_texture() {
    use sdc_gui::model::{hot_calls, Hot};
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let calls = |m: &mut AppModel, text: &str| {
        project_text(m, d.path(), text);
        let before = hot_calls(Hot::NameIndexes);
        m.set_field("g/a.png", "mips.levels", json!(1));
        let rows = sdc_gui::model::bottom::choice_rows(m).len();
        (rows, hot_calls(Hot::NameIndexes) - before)
    };
    assert_eq!(calls(&mut m, &format!("preset = 3\n{TYPED}")), (1, 0));
    let fills = format!("{TYPED}helper.fills = 5\n");
    let (rows, indexes) = calls(&mut m, &fills);
    assert!(rows == 1 && indexes <= 1, "{rows} {indexes}");
}
