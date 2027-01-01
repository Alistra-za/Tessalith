use engine::config::{Format, Target};
use engine::target_file::{Chosen, Swap, TargetId, TargetProblem, Targets};
use std::{fs, sync::Arc};

const CLASSIC: &str = r#"schema_version = 1
name = "Classic Skyrim"
based_on = "vanilla"
dx10_header = false

[formats]
allow = ["bc1", "bc3", "rgba8", "rgb8", "r8"]

[formats.replace]
bc7 = { opaque = "bc1", alpha = "bc3" }
bc5 = "bc1"
bc4 = "r8"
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
        &text.replace("bc4 = \"r8\"", "bc4 = \"bc1\""),
        12,
        &["gray"],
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

#[test]
fn no_usable_type_names_the_format_and_base() {
    for list in [r#""bc6h_uf16""#, r#""rgba16f", "bc6h_uf16""#] {
        let text = format!("schema_version=1\nname='Test'\nbased_on='vanilla'\ndx10_header=true\n[formats]\nallow=[\n{list}]");
        broken(
            &text,
            7,
            &[list.split('"').nth(1).unwrap(), "vanilla", "allow"],
        );
    }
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
    assert!(rules.legacy_only);
    use Format::*;
    assert_eq!(rules.allow, [Bc1, Bc3, Rgba8, Rgb8, R8].into());
    assert_eq!(
        rules.replace,
        [
            (
                Bc7,
                Swap::ByAlpha {
                    opaque: Bc1,
                    alpha: Bc3
                }
            ),
            (Bc5, Swap::One(Bc1)),
            (Bc4, Swap::One(R8))
        ]
        .into()
    );
    fs::write(file, "name = 42").unwrap();
    assert!(matches!(
        Targets::load(Some(dir.path())).choose(&key),
        Err(TargetProblem::Broken(_))
    ));
}

#[test]
fn keys_and_values_point_to_the_edit() {
    for (old, new, line, words) in [
        ("name =", "nickname =", 2, ["Remove", "nickname"]),
        ("allow =", "allows =", 7, ["Remove", "allows"]),
        ("opaque =", "solid =", 10, ["Remove", "solid"]),
        ("[formats]", "[[group]]\n[formats]", 6, ["Remove", "group"]),
        (
            "schema_version = 1",
            "schema_version = 2",
            1,
            ["schema_version", "1"],
        ),
        ("\"Classic Skyrim\"", "7", 2, ["name", "text"]),
        ("\"Classic Skyrim\"", "\"  \"", 2, ["name", "text"]),
        ("\"vanilla\"", "\"pc\"", 3, ["cs", "vanilla"]),
        ("false", "\"false\"", 4, ["true", "false"]),
        ("\"r8\"]", "\r\n\"l8\"]", 8, ["l8", "r8"]),
        ("bc4 =", "dxt1 =", 12, ["dxt1", "bc1"]),
        ("\"r8\"\n", "\"l8\"\n", 12, ["l8", "r8"]),
        (
            "\"bc1\", \"bc3\", \"rgba8\", \"rgb8\", \"r8\"",
            "",
            7,
            ["allow", "at least one"],
        ),
        ("alpha = \"bc3\"", "alpha = \"rgb8\"", 10, ["alpha", "rgb8"]),
        ("alpha = \"bc3\"", "alpha = \"bc1\"", 10, ["alpha", "bc1"]),
        ("bc5 = \"bc1\"", "bc5 = \"bc4\"", 11, ["allow", "bc4"]),
        ("bc5 = \"bc1\"", "bc5 = 3", 11, ["format", "alpha"]),
        (
            "bc7 = { opaque = \"bc1\", alpha = \"bc3\" }",
            "bc7 = \"bc1\"",
            10,
            ["diffuse", "alpha"],
        ),
        ("bc4 = \"r8\"", "bc4 = \"bc1\"", 12, ["gray", "bc4"]),
        ("bc5 = \"bc1\"", "", 7, ["generic_two_channel", "bc5"]),
        ("\"vanilla\"", "\"cs\"", 4, ["dx10_header", "vanilla"]),
    ] {
        assert!(CLASSIC.contains(old));
        broken(&CLASSIC.replace(old, new), line, &words);
    }
}

#[test]
fn wrong_types_give_examples_in_file_terms() {
    broken(
        &CLASSIC.replace("version = 1", "version = '1'"),
        1,
        &["schema_version", "1"],
    );
    broken(
        &CLASSIC.replace("allow = [", "allow = true #"),
        7,
        &["allow", "list"],
    );
    let (start, _) = CLASSIC.split_once("[formats.replace]").unwrap();
    broken(&format!("{start}replace = 1"), 9, &["formats.replace"]);
    let top = CLASSIC.split_once("[formats]").unwrap().0;
    broken(
        &format!("{top}formats = [['bc1','bc4','bc5','bc7']]"),
        6,
        &["formats", "allow"],
    );
}

/// Apply the edit printed in the error and check the whole file, including the other
/// types that take this replacement.
fn repair(text: &str, old: &str, expected: &str, add: Option<&str>) -> String {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("trial.toml");
    fs::write(&file, text).unwrap();
    let targets = Targets::load(Some(dir.path()));
    let reason = &targets.broken[0].reason;
    assert!(reason.contains(expected), "{reason}");
    assert!(!reason.contains("dx10_header"), "{reason}");
    let mut fixed = text.replace(old, expected);
    if let Some(format) = add {
        assert!(
            reason.contains(&format!("Add {format} to allow")),
            "{reason}"
        );
        fixed = fixed.replace("allow = [", &format!("allow = [\"{format}\", "));
    }
    fs::write(&file, &fixed).unwrap();
    let targets = Targets::load(Some(dir.path()));
    assert!(
        targets.choose(&id("trial")).is_ok(),
        "{reason}\n{fixed}\n{targets:?}"
    );
    reason.clone()
}

#[test]
fn advice_preserves_colour_two_channel_data_and_hdr_where_possible() {
    for (base, allow, expected) in [
        ("vanilla", "'bc4','bc5','bc7','rgba8'", r#"bc1 = "bc7""#),
        ("vanilla", "'bc1','bc4','bc7','rgba8'", r#"bc5 = "bc7""#),
        (
            "vanilla",
            "'bc1','bc4','bc7','rgba8','rg8'",
            r#"bc5 = "rg8""#,
        ),
        (
            "cs",
            "'bc1','bc3','bc4','bc5','bc7','rgba8','rgba16f'",
            r#"bc6h_uf16 = "bc7""#,
        ),
    ] {
        let text = format!("schema_version=1\nname='Trial'\nbased_on='{base}'\ndx10_header=true\n[formats]\nallow = [{allow}]\n[formats.replace]\n# fix");
        repair(&text, "# fix", expected, None);
    }
}

#[test]
fn advice_for_gray_replaces_the_pair_even_if_its_alpha_is_wrong() {
    let pair = r#"bc4 = { opaque = "r8", alpha = "bc1" }"#;
    let single = r#"bc4 = "r8""#;
    let why = repair(&CLASSIC.replace(single, pair), pair, single, None);
    assert!(!why.contains("Keep the full alpha"), "{why}");
    broken(
        &format!("{CLASSIC}bc1 = {{ opaque='bc1', alpha='bc1' }}"),
        13,
        &["alpha", "bc1"],
    );
}

#[test]
fn advice_for_vanilla_hdr_needs_the_right_base_and_header() {
    for format in ["bc6h_uf16", "rgba16f"] {
        let text = format!("schema_version=1\nname='Trial'\nbased_on='vanilla'\ndx10_header=false\n[formats]\nallow=['{format}']");
        broken(&text, 6, &[format, "based_on", "cs", "dx10_header = true"]);
    }
}

#[test]
fn advice_for_disallowed_full_alpha_format_only_explains_the_type_limit() {
    let text = "schema_version=1\nname='Trial'\nbased_on='cs'\ndx10_header=true\n[formats]\nallow=['bc1','bc3','bc4','bc5','bc6h_uf16','rgba8']\n[formats.replace]\nbc7={opaque='rgba8', alpha='bc3'}";
    let why = repair(
        text,
        "bc7={opaque='rgba8', alpha='bc3'}",
        r#"bc7 = "rgba8""#,
        None,
    );
    assert!(
        why.contains("hair_normal_flow") && !why.contains("Keep the full alpha"),
        "{why}"
    );
}

#[test]
fn gray_needs_one_format_instead_of_an_alpha_arm() {
    let pair = r#"bc4 = { opaque = "r8", alpha = "bc3" }"#;
    let single = r#"bc4 = "r8""#;
    let text = CLASSIC.replace(single, pair);
    repair(&text, pair, single, None);
    repair(&text.replace("false", "true"), pair, single, None);
    let cs = text
        .replace("false", "true")
        .replace("vanilla", "cs")
        .replace("allow = [", "allow = [\"bc6h_uf16\", ")
        .replace(
            "bc7 = { opaque = \"bc1\", alpha = \"bc3\" }",
            "bc7 = \"rgba8\"",
        );
    repair(&cs, pair, single, None);
}

#[test]
fn a_single_repair_must_fit_both_diffuse_and_hair_flow() {
    let text = CLASSIC
        .replace("false", "true")
        .replace("vanilla", "cs")
        .replace("allow = [", "allow = [\"bc6h_uf16\", ")
        .replace(
            "bc7 = { opaque = \"bc1\", alpha = \"bc3\" }",
            "bc7 = \"bc1\"",
        );
    repair(&text, "bc7 = \"bc1\"", "bc7 = \"rgba8\"", None);
}

#[test]
fn a_legacy_target_without_an_alpha_format_can_use_the_recommended_edit() {
    let text = "schema_version = 1\nname = 'Test'\nbased_on = 'vanilla'\ndx10_header = false\n[formats]\nallow = ['bc1','bc4','bc5']\n[formats.replace]\nbc7 = 'bc1'";
    broken(text, 8, &["diffuse", "alpha", "bc3", "allow"]);
    repair(text, "bc7 = 'bc1'", "bc7 = \"bc3\"", Some("bc3"));
}

#[test]
fn multi_line_swap_points_to_the_bad_arm() {
    let text = CLASSIC.replace("opaque = \"bc1\"", "\n opaque = \"r8\"");
    broken(&text, 11, &["normal", "bc7", "r8"]);
    let text = CLASSIC.replace("alpha = \"bc3\"", "\n alpha = \"rgb8\"");
    broken(&text, 11, &["alpha", "rgb8"]);
}

#[test]
fn missing_keys_point_to_the_containing_table() {
    for (key, line) in [
        ("schema_version", 1),
        ("name", 1),
        ("based_on", 1),
        ("dx10_header", 1),
        ("allow", 6),
    ] {
        let text = CLASSIC
            .lines()
            .filter(|l| !l.starts_with(key))
            .collect::<Vec<_>>()
            .join("\n");
        broken(&text, line, &["Add", key]);
    }
    broken(
        &CLASSIC.replace(", alpha = \"bc3\"", ""),
        10,
        &["Add", "alpha"],
    );
}

#[test]
fn every_allowed_format_needs_a_legacy_header() {
    for fmt in ["bc7", "bc6h_uf16", "rgba16f", "rg8"] {
        broken(
            &CLASSIC.replace("\"r8\"]", &format!("\"r8\",\n\"{fmt}\"]")),
            8,
            &[fmt, "dx10_header"],
        );
    }
}

#[test]
fn checks_compact_rules_and_the_base_of_each_chain() {
    let text = "schema_version = 1\nname = 'Test'\nbased_on = 'vanilla'\ndx10_header = true\n[formats]\nallow = ['bc4','bc5','bc7']";
    broken(text, 6, &["diffuse", "bc1"]);
    let all = text.replace("['bc4'", "['bc1','bc4'");
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("test.toml"), &all).unwrap();
    let targets = Targets::load(Some(dir.path()));
    assert!(targets.broken.is_empty(), "{targets:?}");
    assert!(!targets.rules[&id("test")].legacy_only);
    let cs = all.replace("vanilla", "cs");
    broken(&cs, 6, &["diffuse", "bc6h_uf16"]);
    fs::write(
        dir.path().join("test.toml"),
        cs.replace("['bc1'", "['bc6h_uf16','bc1'"),
    )
    .unwrap();
    assert!(Targets::load(Some(dir.path())).choose(&id("test")).is_ok());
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
