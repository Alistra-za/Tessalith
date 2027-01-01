//! Note PV: no edit touches text of a project file that can't be used, and the user's comments stay.
use crate::skipped_settings::{
    blocks, harness, project, project_text, text_of, user_config, TYPED,
};
use crate::support;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use sdc_gui::model::AppModel;
use std::path::Path;
use support::{idle, ready_project};
/// The review of the first version, one text and one edit each: what stays is the text without the one line.
#[test]
fn an_edit_takes_only_its_own_setting() {
    type Edit = fn(&mut AppModel);
    const A: &str = "g/a.png";
    let normal = "\n[files.\"g/a_n.png\"]\nsubtype = \"normal\"\n";
    let cases: [(&str, String, Edit, &str); 3] = [
        (
            "Reset all of a texture whose type is its stem's",
            format!("[files.\"g/a\"]\nsubtype = \"diffuse\"\n\n[files.\"g/a.png\"]\nsubtype = \"Difuse\"\nformt = 1\n{normal}"),
            |m| m.reset_all_settings(&[A.into()]),
            "",
        ),
        (
            "Reset of the format, with a quoted key inside the tag",
            format!("[files.\"g/a.png\"]\nsubtype = \"diffuse\"\nformat = \"bc7\"\ncolor.tag = {{ \"future.key\" = 1 }} # mine\n{normal}"),
            |m| m.clear_field(A, "format"),
            "format = \"bc7\"\n",
        ),
        (
            "Reset all with a quoted key inside a setting",
            format!("[files.\"g/a.png\"]\nsubtype = \"diffuse\"\nformat = \"bc7\"\ncolor.tag = {{ \"future.key\" = 1 }} # mine\n{normal}"),
            |m| m.reset_all_settings(&[A.into()]),
            "subtype = \"diffuse\"\nformat = \"bc7\"\n",
        ),
    ];
    for (what, text, edit, gone) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), &text);
        edit(&mut m);
        assert_eq!(text_of(&m), text.replace(gone, ""), "{what}");
    }
}

/// Note RC7: a setting in a list that counts is edited like a named one, also in a file with something else to skip.
#[test]
fn a_listed_mip_setting_is_edited_beside_a_skipped_key() {
    let d = tempfile::tempdir().unwrap();
    let list = "mips = [\"full\", \"tent\", \"wrap\", false, 4, \"renormalize\", \"renormalize\", 0.25, true, \"auto\"]";
    let text =
        format!("[defaults]\nbogus = 1\n\n[files.\"g/a.png\"]\nsubtype = \"diffuse\"\n{list}\n\n[files.\"g/a_n.png\"]\nsubtype = \"normal\"\n");
    let mut m = project(d.path(), &text);
    m.set_field("g/a.png", "mips.levels", serde_json::json!(3));
    let named = "mips = { levels = 3, filter = \"tent\", edge = \"wrap\", anti_ringing = false, kaiser_width = 4, normal = \"renormalize\", normal_base = \"renormalize\", bake_clamp = 0.25, variance_bake = true, coverage = \"auto\" }";
    assert_eq!(text_of(&m), text.replace(list, named));
}

/// A reset in an inline table over several lines leaves its other lines as they are, as one in the preset editor does.
/// Catches a line of blanks in the place of the setting, and the next one with the wrong indent.
#[test]
fn a_reset_in_an_inline_table_over_lines_keeps_the_layout() {
    let d = tempfile::tempdir().unwrap();
    let text = "[files]\n\"g/a_n.png\" = { subtype = \"normal\" }\n\"g/a.png\" = {\n    subtype = \"diffuse\", # mine\n    resize = \"half\",\n    format = \"bc7\", # last\n}\n";
    let mut m = project(d.path(), text);
    m.clear_field("g/a.png", "resize");
    let want = text.replace("    resize = \"half\",\n", "");
    assert_eq!(text_of(&m), want);
}

/// **Reset all settings** over commented entries with tables of their own finds the place of the comments in the document.
/// Catches a text of the whole file for each entry.
#[test]
fn a_reset_of_many_commented_entries_reads_the_file_no_more_often() {
    let parses = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        let names: Vec<String> = (0..n).map(|i| format!("t{i}.png")).collect();
        let entry = |f: &String| {
            format!("# above {f}\n[files.\"{f}\"]\nsubtype = \"diffuse\"\n\n# the mips of {f}\n[files.\"{f}\".mips]\nlevels = 1 # one\n\n")
        };
        let text: String = names.iter().map(entry).collect();
        let files: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut m = support::flat_fixture(d.path(), &files, &text);
        let before = sdc_gui::project::config_parses();
        m.reset_all_settings(&names);
        let parses = sdc_gui::project::config_parses() - before;
        let left = text_of(&m);
        assert!(!left.contains("levels"), "{left}");
        assert_eq!(left.matches('#').count(), 3 * n, "{left}");
        let at = |f: &str| left.find(&format!("above {f}\n"));
        assert!(names.windows(2).all(|w| at(&w[0]) < at(&w[1])), "{left}");
        parses
    };
    assert_eq!(parses(4), parses(40));
}

/// An `allow` written as tables, or as one text, has no place for a code, so the pick says so. Catches a list written
/// over it.
#[test]
fn an_acknowledgement_keeps_an_allow_that_is_no_list() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    for allow in [
        "\n[[files.\"g/a.png\".allow]]\ncode = \"MY-OLD-CODE\" # keep\n",
        "allow = \"DIM-NPOT\" # keep\n",
    ] {
        let text = format!("[files.\"g/a.png\"]\nsubtype = \"diffuse\"\n{allow}");
        project_text(&mut m, d.path(), &text);
        let before = text_of(&m);
        m.messages.clear();
        let answer = sdc_gui::model::Answer::Acknowledge(engine::codes::Code::DimSmall);
        m.decide("g/a.png", answer);
        assert_eq!(text_of(&m), before);
        let said: Vec<_> = m.messages.entries().map(|e| e.text.clone()).collect();
        assert!(said.concat().contains("can't be used"), "{said:?}");
    }
}

/// `g/chrome_e_*`: six files that make one cube, each entry `entry(face)`.
fn cube_project(dir: &Path, entry: impl Fn(&str) -> String) -> (AppModel, String) {
    let g = dir.join("textures/g");
    std::fs::create_dir_all(&g).unwrap();
    let mut text = String::new();
    for (i, f) in ["px", "nx", "py", "ny", "pz", "nz"].iter().enumerate() {
        image::RgbImage::from_pixel(16, 16, image::Rgb([30 + 40 * i as u8, 20, 10]))
            .save(g.join(format!("chrome_e_{f}.png")))
            .unwrap();
        text.push_str(&entry(f));
    }
    std::fs::write(dir.join("textures/sdc.toml"), &text).unwrap();
    let mut m = support::opened_as_the_app(dir.join("textures"), dir.join("export"));
    idle(&mut m);
    let px = m.item("g/chrome_e_px.png").unwrap();
    assert!(px.job.as_ref().is_some_and(|j| j.cube.is_some()), "guard");
    (m, text)
}

/// A key with a dot in it isn't the setting it looks like. Catches a comparison of joined names.
#[test]
fn a_cube_edit_reaches_the_faces_beside_a_quoted_key() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, text) = cube_project(d.path(), |f| {
        let quoted = if f == "px" {
            "\"cubemap.yaw\" = 180\n"
        } else {
            ""
        };
        format!(
            "[files.\"g/chrome_e_{f}.png\"]\nsubtype = \"cubemap\"\ncubemap.yaw = 0\n{quoted}\n"
        )
    });
    assert_eq!(text_of(&m), text, "guard");
    m.set_field("g/chrome_e_px.png", "cubemap.yaw", serde_json::json!(90));
    assert_eq!(text_of(&m), text.replace("yaw = 0", "yaw = 90"));
}

/// Catches a recovered text that is copied from face to face while it is put back.
#[test]
fn a_reload_puts_a_recovered_cube_back_as_it_was() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, text) = cube_project(d.path(), |f| {
        let more = if f == "nx" { ", \"DIM-NPOT\"" } else { "" };
        format!("[files.\"g/chrome_e_{f}.png\"]\nsubtype = \"cubemap\"\nallow = [\"DIM-SMALL\"{more}]\n\n")
    });
    let recovered = text.replacen("allow = [\"DIM-SMALL\"]\n", "", 1);
    let toml = d.path().join("textures/sdc.toml");
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    let file = std::fs::File::options().write(true).open(&toml).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    sdc_gui::crash_log::write_recovery_one(&toml, &recovered).unwrap();
    m.reload_documents();
    assert_eq!(text_of(&m), recovered);
}

/// What the engine takes is the last table with the field, whatever else is in the others. Catches a value read from the
/// first table alone, and a stop that leaves the DDS re-encoding.
#[test]
fn stop_reencoding_stops_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let dds = "g/z.dds";
    support::bc1_dds(&d.path().join("textures").join(dds));
    for own in [
        "formt = 1\n",
        "formt = 1\nmips.levels = 2\n",
        "reencode = true\n",
    ] {
        let stem = "[files.\"g/z\"]\nreencode = true\n";
        let text = format!("{stem}\n[files.\"{dds}\"]\n{own}");
        project_text(&mut m, d.path(), &text);
        // With the types recorded for the other files.
        let text = text_of(&m);
        let encoded = |m: &AppModel| m.item(dds).unwrap().job.is_some();
        assert_eq!((m.reencode_on(dds), encoded(&m)), (true, true), "{own}");
        m.set_reencode(&[dds.to_string()], false);
        idle(&mut m);
        let now = text_of(&m);
        assert_eq!((m.reencode_on(dds), encoded(&m)), (false, false), "{now}");
        assert!(now.starts_with(stem) && now.contains(own.trim_end_matches("reencode = true\n")));
        m.undo();
        assert_eq!(text_of(&m), text);
    }
}

/// Catches a batch that ends with nothing done and nothing said.
#[test]
fn accept_all_says_what_it_could_not_write() {
    let d = tempfile::tempdir().unwrap();
    support::write_auto_decidable(d.path());
    std::fs::write(d.path().join("sdc.toml"), "files = 5\n").unwrap();
    let mut m = AppModel::new(Default::default(), None, support::session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(d.path().to_path_buf());
    idle(&mut m);
    let open = m
        .undecided_keys()
        .iter()
        .filter(|k| m.subtype_question(k).flatten().is_some())
        .count();
    assert!(open > 0, "guard: a suggestion");
    m.messages.clear();
    m.accept_all_suggestions();
    let said: Vec<_> = m.messages.entries().map(|e| e.text.clone()).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    let said = &said[0];
    assert!(
        said.contains(&open.to_string()) && said.contains("\"files\""),
        "{said}"
    );
    assert_eq!(text_of(&m), "files = 5\n");
}

/// Catches the default of the mode shown before the last plan, and one shown in place of the user's preset.
#[test]
fn the_preset_shown_is_the_one_planned() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let text = format!("target = \"vanilla\"\npreset = 3\n{TYPED}");
    std::fs::write(d.path().join("textures/sdc.toml"), text).unwrap();
    m.open_folder(d.path().join("textures"));
    let row = |m: &AppModel| blocks(m)[0].text.clone();
    assert!(!row(&m).contains("-quality"), "{}", row(&m));
    idle(&mut m);
    assert!(row(&m).contains("vanilla-quality"), "{}", row(&m));

    project_text(
        &mut m,
        d.path(),
        &format!("target = \"cs\"\npreset = 3\n{TYPED}"),
    );
    user_config(&mut m, d.path(), "preset = \"cs-compact\"\n");
    assert_eq!(m.batch_preset, "cs-compact", "guard");
    let h = harness(m);
    h.get_by_role_and_label(Role::ComboBox, "Preset");
    assert!(h.query_all_by_value("cs-compact").next().is_some());
    assert!(h
        .query_all_by_value("cs-quality · default")
        .next()
        .is_none());
}

/// Catches one sentence for every fault of `[export]`.
#[test]
fn a_leftover_export_key_does_not_say_also_export_is_off() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    for (export, off) in [
        ("also = [\"vanilla\"]\nbogus = 1\n", false),
        ("also = \"vanilla\"\n", true),
    ] {
        project_text(&mut m, d.path(), &format!("[export]\n{export}\n{TYPED}"));
        let row = blocks(&m)[0].text.clone();
        assert_eq!(row.contains("without Also export"), off, "{row}");
    }
}

/// The own size is measured from the texture itself, but not by writing over text there. Catches the pick without its
/// question.
#[test]
fn an_own_size_keeps_the_text_of_what_it_is_measured_from() {
    use engine::config::{ResizeMode, ResizeRelativeTo};
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let line = "resize_relative_to = \"slot9\" # mine\n";
    let typed = TYPED.replace("\"normal\"\n", &format!("\"normal\"\n{line}"));
    let text = format!("[defaults]\nresize_relative_to = \"slot1\"\n\n{typed}");
    project_text(&mut m, d.path(), &text);
    let job = |m: &AppModel| m.item("g/a_n.png").unwrap().job.clone().unwrap();
    assert_ne!(job(&m).profile.resize_relative_to, ResizeRelativeTo::Own);
    m.set_own_size("g/a_n.png", ResizeMode::Half);
    assert_eq!(text_of(&m), format!("{text}resize = \"half\"\n"));
}

/// Whether the lines of `text` without one of `names`, but headers, stand in `now` in their order, and all its comments.
pub(crate) fn keeps(text: &str, now: &str, names: &[&str]) -> bool {
    let own = |line: &str| {
        let l = line.trim();
        l.is_empty() || l.starts_with('[') || names.iter().any(|n| l.contains(n))
    };
    let mut lines = now.lines();
    let kept = (text.lines().filter(|l| !own(l))).all(|l| lines.any(|n| n == l));
    let mut notes = text.lines().filter_map(|l| l.rsplit_once(" # "));
    kept && notes.all(|(_, note)| now.contains(&format!("# {note}")))
}

/// A fault of the engine's tests in the entry `key`, with a comment on every line.
pub(crate) fn noted(text: &str, key: &str) -> String {
    let text = ["\"a.png\"", "\"a/b.png\"", "\"wall.png\""]
        .iter()
        .fold(text.to_owned(), |t, k| t.replace(k, &format!("\"{key}\"")));
    let lines: Vec<String> = (text.lines().enumerate())
        .map(|(n, l)| format!("{l} # n{n}.\n"))
        .collect();
    lines.concat()
}

/// The places of the project file that can't be used.
pub(crate) fn skipped_paths(m: &AppModel) -> Vec<Vec<String>> {
    let p = m.project.as_ref().unwrap();
    p.skipped().iter().map(|s| s.path.clone()).collect()
}

/// The value at `path` of `text`, as TOML spells it.
pub(crate) fn spelled_in(text: &str, path: &[String]) -> Option<String> {
    let table: toml::Value = toml::from_str(text).unwrap();
    let at = path.iter().try_fold(&table, |v, k| match v {
        toml::Value::Array(a) => a.get(k.parse::<usize>().ok()?),
        v => v.get(k),
    });
    at.map(toml::Value::to_string)
}

/// Those of `paths` whose value isn't the same in `now` as in `text`.
fn changed_at<'a>(text: &str, now: &str, paths: &'a [Vec<String>]) -> Vec<&'a Vec<String>> {
    let same = |p: &&Vec<String>| spelled_in(text, p) == spelled_in(now, p);
    paths.iter().filter(|p| !same(p)).collect()
}

/// Whether `p` is one of the two names of the guard's A in a `text` that has both: each is a fault only beside the other.
pub(crate) fn twin(text: &str, p: &[String]) -> bool {
    let at = p.join(".");
    let both = text.contains("exact_opaque") && text.contains("channel_guard");
    both && ["alpha.exact_opaque", "encoder.channel_guard.a"]
        .iter()
        .any(|name| at.ends_with(name))
}

/// The table test's own check. Catches one that looks at the names and the comments alone.
#[test]
fn a_changed_value_that_cannot_be_used_is_seen() {
    let text = "[files.\"g/a.png\"]\nformt = 1 # n1.\n";
    let now = text.replace("= 1", "= 2");
    assert!(keeps(text, &now, &["="]), "the comments are the same");
    let path = ["files", "g/a.png", "formt"].map(String::from).to_vec();
    let paths = [path];
    assert_eq!(changed_at(text, &now, &paths), [&paths[0]]);
    assert!(changed_at(text, text, &paths).is_empty());

    let guard = |c: &str| {
        let at = ["files", "g/a.png", "encoder", "channel_guard", c];
        at.map(String::from).to_vec()
    };
    let text = "[files.\"g/a.png\"]\nalpha.exact_opaque = true\nencoder.channel_guard.a = false\n";
    assert!(twin(text, &guard("a")));
    assert!(!twin(text, &guard("r")), "R has one name");
    assert!(!twin("encoder.channel_guard.a = [\"?\"]", &guard("a")));
}

/// Every kind of edit over every fault the engine's tests know, and over each setting with a value none takes. The lines
/// the edit isn't for stay, in their order, with their comments; Undo, Redo and the recovery put the text back whole.
#[test]
fn every_edit_keeps_the_text_it_is_not_for() {
    use sdc_gui::project::ProjectDoc;
    type Edit = fn(&mut AppModel);
    const A: &str = "g/a.png";
    let edits: [(&str, Edit, &[&str]); 6] = [
        (
            "pick",
            |m| m.set_field(A, "alpha.threshold", serde_json::json!(90)),
            &["threshold", "alpha.policy = \"cutout\""],
        ),
        ("reset", |m| m.clear_field(A, "format"), &["format", "tag"]),
        ("reset all", |m| m.reset_all_settings(&[A.into()]), &[]),
        (
            "re-encode",
            |m| m.set_reencode(&[A.into()], true),
            &["reencode"],
        ),
        (
            "stop",
            |m| m.set_reencode(&[A.into()], false),
            &["reencode"],
        ),
        (
            "allow",
            |m| {
                let small = engine::codes::Code::DimSmall;
                m.decide(A, sdc_gui::model::Answer::Acknowledge(small));
            },
            &["allow", "\"DIM-SMALL\""],
        ),
    ];
    let mut faults: Vec<String> =
        serde_json::from_str(include_str!("../../engine/tests/config_faults.json")).unwrap();
    let known = faults.len();
    for field in engine::overrides::FIELD_PATHS.iter().chain(&["allow"]) {
        faults.push(format!("[files.\"a.png\"]\n{field} = [\"?\"]\n"));
    }

    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let toml = d.path().join("textures/sdc.toml");
    let mut loads = 0;
    for (n, fault) in faults.iter().enumerate() {
        let text = noted(fault, A);
        assert!(text.parse::<toml::Table>().is_ok(), "{text}");

        // Another face's change, copied onto this entry.
        std::fs::write(
            &toml,
            format!("{text}\n[files.\"g/b.png\"]\nmips.levels = 1\n"),
        )
        .unwrap();
        let mut p = ProjectDoc::open(&d.path().join("textures"));
        if p.file_value("g/b.png", "mips.levels").is_some() {
            let (whole, before) = (p.text(), p.entry_fields("g/b.png"));
            let spared = p.entry_has_skipped(A);
            p.set_file_value("g/b.png", "alpha.threshold", &serde_json::json!(91));
            let alone = p.text();
            p.copy_entry_changes("g/b.png", &before, &[A.into()]);
            assert!(!spared || p.text() == alone, "{whole}\n{}", p.text());
            assert!(keeps(&whole, &p.text(), &["threshold"]), "{}", p.text());
        }

        std::fs::write(&toml, &text).unwrap();
        m.reload_documents();
        idle(&mut m);
        let text = text_of(&m);
        let bad = skipped_paths(&m);
        if fault.starts_with("target = {") {
            assert!(m.toml_unusable(), "{text}");
            assert_eq!(std::fs::read_to_string(&toml).unwrap(), text);
            continue;
        }
        assert!(!m.toml_unusable(), "guard: {text}");
        if bad.is_empty() {
            // The cleaner knows it, but the file loads as it stands.
            assert!(engine::presets::ConfigFile::parse(&text, "sdc.toml").is_ok());
            loads += 1;
            continue;
        }
        let round = |m: &mut AppModel, what: &str, edit: &dyn Fn(&mut AppModel)| {
            let steps = m.history.undo.len();
            edit(m);
            let now = text_of(m);
            if m.history.undo.len() > steps {
                m.undo();
                assert_eq!(text_of(m), text, "Undo of {what}");
                m.redo();
                assert_eq!(text_of(m), now, "Redo of {what}");
                m.undo();
            }
            assert_eq!(text_of(m), text, "after {what}");
            now
        };
        for (what, edit, names) in &edits {
            let now = round(&mut m, what, edit);
            let file = d.path().join("now");
            std::fs::create_dir_all(&file).unwrap();
            std::fs::write(file.join("sdc.toml"), &now).unwrap();
            let p = ProjectDoc::open(&file);
            let left: Vec<_> = p.skipped().iter().map(|s| s.path.clone()).collect();
            let twin = |p: &[String]| twin(&text, p);
            let field = match *what {
                "pick" => "alpha.threshold",
                "reset all" => "none",
                _ => names[0],
            };
            let edited = |p: &[String]| p.len() > 2 && p[2..].join(".").starts_with(field);
            assert!(
                bad.iter().all(|p| left.contains(p) || twin(p) || edited(p)),
                "{what}\n{text}\n{now}"
            );
            let changed = changed_at(&text, &now, &bad);
            assert!(changed.iter().all(|p| twin(p) || edited(p)), "{changed:?}");
            if *what == "reset all" {
                assert!(keeps(&text, &now, &["="]), "{what}\n{text}\n{now}");
            } else {
                assert!(keeps(&text, &now, names), "{what}\n{text}\n{now}");
            }
        }
        for path in &bad {
            let now = round(&mut m, "Use the default", &|m| m.use_default(path));
            assert_ne!(now, text, "{path:?}");
            // The setting's own name (a list element's is its list's), and those of all that is in it.
            let table: toml::Value = toml::from_str(&text).unwrap();
            let named = path.iter().rfind(|k| k.parse::<usize>().is_err());
            let mut names = vec![named.unwrap().clone()];
            let at = path.iter().try_fold(&table, |v, k| match v {
                toml::Value::Array(a) => a.get(k.parse::<usize>().ok()?),
                v => v.get(k),
            });
            let mut open: Vec<&toml::Value> = at.into_iter().collect();
            while let Some(v) = open.pop() {
                match v {
                    toml::Value::Table(t) => {
                        names.extend(t.keys().cloned());
                        open.extend(t.values());
                    }
                    toml::Value::Array(a) => open.extend(a),
                    _ => {}
                }
            }
            let names: Vec<String> = names.iter().map(|n| format!("{n:?}")).collect();
            let names: Vec<&str> = names.iter().map(|n| n.trim_matches('"')).collect();
            assert!(keeps(&text, &now, &names), "{path:?}\n{text}\n{now}");
        }
        if n % 8 == 0 {
            let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
            std::fs::write(&toml, "# saved\n").unwrap();
            let file = std::fs::File::options().write(true).open(&toml).unwrap();
            file.set_modified(old).unwrap();
            drop(file);
            sdc_gui::crash_log::write_recovery_one(&toml, &text).unwrap();
            m.reload_documents();
            assert_eq!(text_of(&m), text, "recovery");
            m.undo();
            assert_eq!(text_of(&m), "# saved\n");
        }
    }
    assert!(known > 250 && loads < known / 10, "{known}, {loads} load");
}
