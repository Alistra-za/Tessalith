use engine::config::Target;
use engine::target_file::{Chosen, TargetId, TargetProblem, Targets};
use std::{fs, sync::Arc};

const CLASSIC: &str = r#"schema_version = 1
name = "Classic Skyrim"
based_on = "vanilla"
newest_format = "bc3"
"#;

fn id(name: &str) -> TargetId {
    name.parse().unwrap()
}

#[test]
fn lookup_folds_case_but_saves_the_installed_spelling() {
    assert_eq!(id("éLITE-Sky"), id("Élite-sky"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Élite-Sky.toml");
    fs::write(&path, CLASSIC).unwrap();
    let targets = Targets::load(Some(dir.path()));
    let Chosen::Custom(rules) = targets.choose(&id("éLITE-Sky")).unwrap() else {
        panic!()
    };
    assert_eq!(rules.id.as_str(), "Élite-Sky");
    assert_eq!(serde_json::to_string(&rules.id).unwrap(), r#""Élite-Sky""#);
    assert!(Arc::ptr_eq(&rules, &targets.rules[&id("Élite-Sky")]));
}

#[test]
fn wrong_case_still_reports_the_broken_file_and_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Élite-Sky.toml");
    fs::write(&path, CLASSIC.replace("name =", "title =")).unwrap();
    let targets = Targets::load(Some(dir.path()));
    let Err(TargetProblem::Broken(e)) = targets.choose(&id("éLITE-sKY")) else {
        panic!("{targets:?}")
    };
    assert_eq!(e.id, "Élite-Sky");
    assert_eq!(e.file, path);
    assert_eq!(e.line, Some(2));
}

#[test]
fn builtin_names_always_win_and_resolve_to_lowercase() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("VANILLA.toml"), CLASSIC).unwrap();
    let t = Targets::load(Some(dir.path()));
    for (name, canonical, base) in [
        ("CS", "cs", Target::Cs),
        ("VANILLA", "vanilla", Target::Vanilla),
    ] {
        let key = id(name);
        assert!(matches!(t.choose(&key), Ok(Chosen::Builtin(t)) if t == base));
        assert_eq!(t.choose(&key).unwrap().id().as_str(), canonical);
        let read: TargetId = serde_json::from_value(serde_json::json!(name)).unwrap();
        assert_eq!(serde_json::to_value(read).unwrap(), name);
    }
    fs::write(
        dir.path().join("other.toml"),
        CLASSIC.replace("vanilla", "Vanilla"),
    )
    .unwrap();
    assert_eq!(
        Targets::load(Some(dir.path())).rules[&id("other")].base,
        Target::Vanilla
    );
}

#[test]
fn windows_bom_preserves_the_first_key_and_error_lines() {
    let dir = tempfile::tempdir().unwrap();
    let text = format!("\u{feff}{}", CLASSIC.replace('\n', "\r\n"));
    fs::write(dir.path().join("trial.toml"), &text).unwrap();
    let targets = Targets::load(Some(dir.path()));
    assert!(targets.choose(&id("trial")).is_ok(), "{targets:?}");
    broken(&text.replace("name =", "title ="), 2, &["title"]);
    broken(
        &text.replace("bc3", "bc6h_uf16"),
        4,
        &["bc3", "bc5", "bc7", "bc6h"],
    );
}

#[test]
fn a_dangling_targets_folder_is_broken() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("targets");
    let dest = dir.path().join("moved");
    fs::create_dir(&dest).unwrap();
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&path)
            .arg(&dest)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&dest, &path).unwrap();
    fs::remove_dir(dest).unwrap();
    let targets = Targets::load(Some(&path));
    let Err(TargetProblem::Broken(e)) = targets.choose(&id("trial")) else {
        panic!("{targets:?}");
    };
    assert_eq!(e.file, path);
    assert_eq!(e.line, None);
    assert!(e.reason.contains("folder"));
}

fn broken(text: &str, line: usize, words: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trial.toml");
    fs::write(&path, text).unwrap();
    let targets = Targets::load(Some(dir.path()));
    assert!(targets.rules.is_empty(), "{text}");
    assert_eq!(targets.broken.len(), 1);
    let problem = &targets.broken[0];
    assert_eq!(problem.id, "trial");
    assert_eq!(problem.file, path);
    assert_eq!(problem.line, Some(line), "{text}\n{problem:?}");
    for word in words {
        assert!(
            problem.reason.contains(word),
            "missing {word:?} in {problem:?}"
        );
    }
    assert!(matches!(targets.choose(&id("trial")), Err(TargetProblem::Broken(e)) if &e == problem));
}

#[test]
fn chooses_by_file_stem_and_reloads_the_whole_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("classic-skyrim.toml");
    fs::write(&file, CLASSIC).unwrap();
    fs::write(dir.path().join("backup.toml.old"), "junk").unwrap();
    fs::write(dir.path().join("bad.toml"), "junk").unwrap();
    let targets = Targets::load(Some(dir.path()));
    assert_eq!(targets.broken.len(), 1, "{targets:?}");
    assert_eq!(targets.rules.len(), 1);
    let key = id("classic-skyrim");
    assert_eq!(serde_json::to_string(&key).unwrap(), r#""classic-skyrim""#);
    assert_eq!(
        serde_json::from_str::<TargetId>(r#""classic-skyrim""#).unwrap(),
        key
    );
    let Chosen::Custom(rules) = targets.choose(&key).unwrap() else {
        panic!()
    };
    assert!(Arc::ptr_eq(&rules, &targets.rules[&key]));
    assert_eq!(rules.id, key);
    assert_eq!(rules.name, "Classic Skyrim");
    assert_eq!(rules.base, Target::Vanilla);
    fs::write(file, "name = 42").unwrap();
    assert!(matches!(
        Targets::load(Some(dir.path())).choose(&key),
        Err(TargetProblem::Broken(_))
    ));
}

const DETAIL: &str = "[[group]]
id = 'detail'
name = 'Detail'
slots = [
    { suffix = '', type = 'diffuse', required = true },
    { suffix = '_N', type = 'normal' },
    { suffix = '_detail_N', type = 'normal', required = false },
]
";

#[test]
fn groups_can_share_endings_and_repeat_a_type_in_different_slots() {
    let d = tempfile::tempdir().unwrap();
    let other = DETAIL.replace("'detail'", "'second'");
    let text = format!("{CLASSIC}{DETAIL}{other}");
    fs::write(d.path().join("game.toml"), text).unwrap();
    fs::write(
        d.path().join("classic.toml"),
        include_str!("../../../targets/classic-skyrim.toml"),
    )
    .unwrap();
    let t = Targets::load(Some(d.path()));
    assert!(t.broken.is_empty(), "{t:?}");
    assert_eq!(t.rules.len(), 2);
    assert!(t.rules[&id("classic")].groups.is_empty());
    let groups = &t.rules[&id("game")].groups;
    assert_eq!(groups.len(), 2);
    assert_eq!(&*groups[0].id, "detail");
    assert_eq!(&*groups[1].id, "second");
    assert_eq!(groups[0].name, "Detail");
    for g in groups {
        let slots: Vec<_> = g
            .slots
            .iter()
            .map(|s| (s.suffix.as_str(), s.st.id(), s.required))
            .collect();
        assert_eq!(
            slots,
            [
                ("", "diffuse", true),
                ("_N", "normal", false),
                ("_detail_N", "normal", false)
            ]
        );
    }
}

#[test]
fn group_ids_and_names_point_to_the_group_at_fault() {
    for shader in engine::shader::Shader::ALL {
        broken(
            &format!(
                "{CLASSIC}{}",
                DETAIL.replace("'detail'", &format!("'{}'", shader.id()))
            ),
            6,
            &["id", shader.id()],
        );
    }
    broken(&format!("{CLASSIC}{DETAIL}{DETAIL}"), 14, &["id", "detail"]);
    for (from, to, n, word) in [
        ("'detail'", "' '", 6, "id"),
        ("'Detail'", "''", 7, "name"),
        ("id =", "typo =", 6, "typo"),
        ("name = 'Detail'", "", 5, "name"),
        ("'Detail'", "5", 7, "name"),
        ("true", "false", 8, "required"),
    ] {
        broken(
            &format!("{CLASSIC}{}", DETAIL.replace(from, to)),
            n,
            &[word],
        );
    }
    let group = format!("{CLASSIC}[[group]]\nid='detail'\nname='Detail'\n");
    broken(&group, 5, &["slots"]);
    broken(&format!("{group}slots=[]"), 8, &["required"]);
    broken(&format!("{group}slots=1"), 8, &["slots"]);
    broken(&format!("{CLASSIC}[group]\nid='detail'"), 5, &["[[group]]"]);
}

#[test]
fn group_ids_are_plain_lowercase_shader_ids() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("game.toml");
    let text = |name: &str| {
        format!(
            "{CLASSIC}{}",
            DETAIL.replace("'detail'", &format!("'{name}'"))
        )
    };
    for bad in [
        "",
        "9map",
        "_map",
        "-map",
        "Map",
        "PBR",
        "é",
        "a.B",
        "a b",
        "a=b",
        "a/",
        &"a".repeat(65),
    ] {
        broken(&text(bad), 6, &["id"]);
    }
    for good in ["a", "a-1_2", "auto", &"a".repeat(64)] {
        fs::write(&file, text(good)).unwrap();
        let t = Targets::load(Some(d.path()));
        assert!(t.broken.is_empty(), "{good}: {t:?}");
    }
    broken(
        &format!("{CLASSIC}{}", DETAIL.replace("_N'", "_'")),
        10,
        &["suffix"],
    );
}

#[test]
fn group_slot_errors_refuse_the_target_on_the_slot_line() {
    for bad in ["_n", "", "_ñ", "_a/b", "_a-b", "normal", "_a.b", "_a "] {
        let text = DETAIL.replace("_detail_N", bad);
        broken(&format!("{CLASSIC}{text}"), 11, &["suffix"]);
    }
    for (from, to, word) in [
        ("'normal'", "'not_a_type'", "not_a_type"),
        ("'normal'", "'pbr_normal'", "pbr_normal"),
        ("type = 'normal'", "kind = 'normal'", "kind"),
        (", type = 'normal'", "", "type"),
        ("suffix = '_N', ", "", "suffix"),
        ("'_N'", "false", "suffix"),
        ("'normal'", "3", "type"),
        ("'normal'", "'normal', required = 0", "required"),
    ] {
        broken(
            &format!("{CLASSIC}{}", DETAIL.replacen(from, to, 1)),
            10,
            &[word],
        );
    }
}

#[test]
fn strict_keys_and_values_name_the_edit() {
    for (old, new, line, words) in [
        (
            "version = 1",
            "version = 2",
            1,
            &["schema_version", "1"][..],
        ),
        ("version = 1", "version = '1'", 1, &["schema_version", "1"]),
        ("Classic Skyrim", " ", 2, &["name"]),
        ("vanilla", "custom", 3, &["based_on", "cs", "vanilla"]),
        (
            "vanilla",
            "cs",
            4,
            &["bc5", "bc7", "bc6h", "PBR", "sRGB", "DX10"],
        ),
        ("bc3", "bc4", 4, &["bc3", "bc5", "bc7", "bc6h"]),
        ("bc3", "BC5", 4, &["bc3", "bc5", "bc7", "bc6h"]),
        ("\"bc3\"", "5", 4, &["newest_format"]),
    ] {
        broken(&CLASSIC.replace(old, new), line, words);
    }
    for (key, value) in [
        ("allow", "[]"),
        ("replace", "{}"),
        ("dx10_header", "false"),
        ("other", "1"),
    ] {
        broken(&format!("{CLASSIC}{key} = {value}"), 5, &[key]);
    }
    broken(
        &format!("{CLASSIC}[formats.replace]\nbc7 = 'bc1'"),
        5,
        &["formats"],
    );
    for key in ["schema_version", "name", "based_on", "newest_format"] {
        let missing = CLASSIC
            .lines()
            .filter(|line| !line.starts_with(key))
            .collect::<Vec<_>>()
            .join("\n");
        broken(&missing, 1, &[key]);
    }
}

#[test]
fn each_level_includes_exactly_the_older_formats() {
    use engine::config::Format::{self, *};
    let dir = tempfile::tempdir().unwrap();
    for (level, formats) in [
        ("bc3", &[Bc1, Bc3, Rgba8, Rgb8, R8][..]),
        ("bc5", &[Bc1, Bc3, Bc4, Bc5, Rgba8, Rgb8, R8, L16, Rg8]),
        ("bc7", &[Bc1, Bc3, Bc4, Bc5, Bc7, Rgba8, Rgb8, R8, L16, Rg8]),
        ("bc6h", &Format::ALL),
    ] {
        fs::write(dir.path().join("game.toml"), CLASSIC.replace("bc3", level)).unwrap();
        let targets = Targets::load(Some(dir.path()));
        let r = &targets.rules[&id("game")];
        assert_eq!(r.legacy_only(), level == "bc3");
        for f in Format::ALL {
            assert_eq!(r.allows(f), formats.contains(&f), "{level} {f:?}");
        }
    }
}

#[test]
fn a_missing_folder_only_has_the_builtins() {
    let dir = tempfile::tempdir().unwrap();
    for folder in [None, Some(dir.path().join("absent"))] {
        let t = Targets::load(folder.as_deref());
        assert_eq!(t.folder, folder);
        assert!(t.rules.is_empty() && t.broken.is_empty());
        assert!(matches!(
            t.choose(&id("cs")),
            Ok(Chosen::Builtin(Target::Cs))
        ));
        assert!(matches!(
            t.choose(&id("vanilla")),
            Ok(Chosen::Builtin(Target::Vanilla))
        ));
        let Err(TargetProblem::Missing(e)) = t.choose(&id("missing")) else {
            panic!()
        };
        assert!(e.file.ends_with("missing.toml"));
        assert_eq!(e.line, None);
        assert!(e.reason.contains("missing.toml"));
    }
}

#[test]
fn bad_file_names_cannot_shadow_builtins_or_escape_the_folder() {
    for name in ["", "..", ".", "a/b", r"a\b", "a:b", "nul", "bad.", "a?"] {
        assert!(name.parse::<TargetId>().is_err(), "{name}");
        assert!(serde_json::from_value::<TargetId>(serde_json::json!(name)).is_err());
    }
    let dir = tempfile::tempdir().unwrap();
    for name in ["cs", "VANILLA", "bad."] {
        fs::write(dir.path().join(format!("{name}.toml")), CLASSIC).unwrap();
    }
    let t = Targets::load(Some(dir.path()));
    assert!(t.rules.is_empty());
    assert_eq!(t.broken.len(), 3);
    for e in &t.broken {
        assert_eq!(e.line, None);
        assert!(e.reason.contains("Rename"), "{e:?}");
    }
    assert!(matches!(
        t.choose(&id("cs")),
        Ok(Chosen::Builtin(Target::Cs))
    ));
}

#[test]
fn unreadable_files_and_folder_errors_are_distinct_from_missing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("trial.toml");
    fs::write(&file, [0xff, 0xfe]).unwrap();
    for path in [dir.path(), file.as_path()] {
        let targets = Targets::load(Some(path));
        let Err(TargetProblem::Broken(e)) = targets.choose(&id("trial")) else {
            panic!("{targets:?}")
        };
        assert_eq!(e.file, file);
        assert_eq!(e.line, None);
        assert!(e.reason.contains("Check"), "{e:?}");
    }
}
