use engine::discover::*;
use engine::group::*;
use std::path::Path;

fn touch(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b"x").unwrap();
}

fn rels(files: &[InputFile]) -> Vec<String> {
    files
        .iter()
        .map(|f| f.rel.to_string_lossy().replace('\\', "/"))
        .collect()
}

#[test]
fn suffixes_longest_first_case_insensitive() {
    assert_eq!(
        split_suffix("wood01_n"),
        ("wood01".into(), Some("n".into()))
    );
    assert_eq!(
        split_suffix("Armor_RMAOS"),
        ("Armor".into(), Some("rmaos".into()))
    );
    assert_eq!(
        split_suffix("body_msn"),
        ("body".into(), Some("msn".into()))
    );
    assert_eq!(split_suffix("rock_em"), ("rock".into(), Some("em".into())));
    assert_eq!(
        split_suffix("hair_flow"),
        ("hair".into(), Some("flow".into()))
    );
    assert_eq!(split_suffix("plain"), ("plain".into(), None));
    assert_eq!(split_suffix("_n"), ("_n".into(), None));
}

#[test]
fn rfaos_and_envmask_are_recognised() {
    assert_eq!(
        split_suffix("cloth_rfaos"),
        ("cloth".into(), Some("rfaos".into()))
    );
    assert_eq!(
        split_suffix("Cloth_RFAOS"),
        ("Cloth".into(), Some("rfaos".into()))
    );
    assert_eq!(
        split_suffix("rock_envmask"),
        ("rock".into(), Some("envmask".into()))
    );
    assert_eq!(SUFFIXES.len(), 21);
}

/// Note GI: `_noise` is a §6.1 suffix, so `foo_noise.png` joins set `foo` as its projected-noise member.
#[test]
fn noise_files_group_into_their_set() {
    assert_eq!(
        split_suffix("Foo_NOISE"),
        ("Foo".into(), Some("noise".into()))
    );
    assert_eq!(split_suffix("_noise"), ("_noise".into(), None));
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    for f in ["foo.png", "foo_n.png", "foo_noise.png"] {
        touch(&src.join(f));
    }
    let files = discover(&[src], &d.path().join("out"), false).unwrap();
    let (sets, dups) = group_sets(&files);
    assert!(dups.is_empty());
    assert_eq!(
        sets.len(),
        1,
        "{:?}",
        sets.iter().map(|s| &s.key).collect::<Vec<_>>()
    );
    assert_eq!(sets[0].members.len(), 3);
    assert!(sets[0].key.ends_with("/foo") && sets[0].suffixes.contains("noise"));
}

#[test]
fn split_suffix_handles_non_ascii_stems() {
    assert_eq!(split_suffix("Ärmör_N"), ("Ärmör".into(), Some("n".into())));
    assert_eq!(
        split_suffix("鎧_rmaos"),
        ("鎧".into(), Some("rmaos".into()))
    );
    assert_eq!(split_suffix("鎧"), ("鎧".into(), None));
}

#[test]
fn discovers_mirrors_paths_and_finds_game_path() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("mod/textures/armor/iron");
    for f in [
        "iron_n.png",
        "iron.png",
        "iron_m.tga",
        "notes.txt",
        "old.dds",
        "sub/deep.png",
    ] {
        touch(&src.join(f));
    }
    let out = d.path().join("out");
    let files = discover(std::slice::from_ref(&src), &out, false).unwrap();
    assert_eq!(
        rels(&files),
        ["iron.png", "iron_m.tga", "iron_n.png", "old.dds"]
    );
    let n = files
        .iter()
        .find(|f| f.rel.as_path() == Path::new("iron_n.png"))
        .unwrap();
    assert_eq!(n.game_path, "textures/armor/iron/iron_n.png");
    assert_eq!(n.output, out.join("iron_n.dds"));
    assert_eq!(files.iter().filter(|f| f.kind == InputKind::Dds).count(), 1);
    assert_eq!(discover(&[src], &out, true).unwrap().len(), 5);
}

#[test]
fn game_path_uses_last_textures_component_else_rel() {
    let abs = Path::new("C:/mods/Textures/x/textures/Armor/Iron_N.png");
    assert_eq!(
        game_path(abs, Path::new("Iron_N.png")),
        "textures/armor/iron_n.png"
    );
    let abs = Path::new("C:/art/wood/Wood_N.png");
    assert_eq!(
        game_path(abs, Path::new("Sub/Wood_N.png")),
        "sub/wood_n.png"
    );
}

#[test]
fn skips_sdc_and_output_root_and_unknown_extensions() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    touch(&src.join("a.png"));
    touch(&src.join("_sdc/manifest.png"));
    touch(&src.join("out/b.png"));
    touch(&src.join("sub/c.PNG"));
    touch(&src.join("sub/readme.md"));
    let files = discover(std::slice::from_ref(&src), &src.join("out"), true).unwrap();
    assert_eq!(rels(&files), ["a.png", "sub/c.PNG"]);
}

#[test]
fn output_root_match_is_case_insensitive_on_windows() {
    if !cfg!(windows) {
        eprintln!("skipped: Windows only (case-insensitive output root)");
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    touch(&src.join("a.png"));
    touch(&src.join("out/b.png"));
    let files = discover(std::slice::from_ref(&src), &src.join("OUT"), true).unwrap();
    assert_eq!(rels(&files), ["a.png"]);
}

#[test]
fn explicit_file_inputs_are_always_included() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("textures/odd.bmp");
    let g = d.path().join("textures/pre.dds");
    touch(&f);
    touch(&g);
    let out = d.path().join("out");
    let files = discover(&[f, g], &out, false).unwrap();
    assert_eq!(rels(&files), ["odd.bmp", "pre.dds"]);
    assert_eq!(files[0].kind, InputKind::Image);
    assert_eq!(files[1].kind, InputKind::Dds);
    assert_eq!(files[0].game_path, "textures/odd.bmp");
    assert_eq!(files[0].output, out.join("odd.dds"));
}

#[test]
fn non_ascii_paths_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("ソース/textures/鎧");
    touch(&src.join("鎧_n.png"));
    let files = discover(&[src], &d.path().join("出力"), false).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].game_path, "textures/鎧/鎧_n.png");
    assert_eq!(files[0].output, d.path().join("出力").join("鎧_n.dds"));
}

#[test]
fn groups_sets_and_flags_duplicates() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    for f in [
        "wood01.png",
        "wood01_n.png",
        "wood01_n.tga",
        "Wood01_RMAOS.png",
        "rock_n.png",
    ] {
        touch(&src.join(f));
    }
    let files = discover(&[src], &d.path().join("out"), false).unwrap();
    let (sets, dups) = group_sets(&files);
    let wood = sets.iter().find(|s| s.key.ends_with("/wood01")).unwrap();
    assert_eq!(wood.members.len(), 4);
    assert!(wood.suffixes.contains("rmaos") && wood.suffixes.contains("n"));
    assert_eq!(dups.len(), 1);
    assert_eq!(dups[0].len(), 2);
}

/// DECISIONS DS8: `x_e_posx` .. `x_e_negz` join set `x` as its `_e`; other face-tagged names are untouched.
#[test]
fn face_files_group_into_the_e_set() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    for f in ["chrome.png", "chrome_n.png", "rock_px.png"]
        .into_iter()
        .map(String::from)
        .chain(engine::cube::FACES.map(|f| format!("chrome_e_{f}.png")))
    {
        touch(&src.join(f));
    }
    let files = discover(&[src], &d.path().join("out"), false).unwrap();
    let (sets, dups) = group_sets(&files);
    assert!(dups.is_empty());
    let chrome: Vec<_> = sets.iter().filter(|s| s.key.ends_with("/chrome")).collect();
    assert_eq!(chrome.len(), 1);
    assert_eq!(chrome[0].members.len(), 8);
    assert_eq!(
        chrome[0]
            .suffixes
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["e", "n"]
    );
    let rock = sets.iter().find(|s| s.key.ends_with("/rock_px")).unwrap();
    assert_eq!(rock.members.len(), 1);
}

/// `canonicalise_outputs` renames only on an alias, a vocabulary term or a generated stem, so the six face outputs
/// stay distinct and no IN-DUPLICATE is raised before `plan_cubes`.
#[test]
fn face_outputs_survive_canonicalise() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    for f in engine::cube::FACES {
        touch(&src.join(format!("chrome_e_{f}.png")));
    }
    let mut files = discover(&[src], &d.path().join("out"), false).unwrap();
    let before: Vec<_> = files.iter().map(|f| f.output.clone()).collect();
    let reg = engine::presets::PresetRegistry::builtin().unwrap();
    canonicalise_outputs(&mut files, reg.alias_table());
    let after: Vec<_> = files.iter().map(|f| f.output.clone()).collect();
    assert_eq!(before, after);
    assert!(group_sets(&files).1.is_empty());
}

#[test]
fn sets_do_not_cross_directories_and_duplicates_ignore_case() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    for f in ["a/wood.png", "b/wood.png", "a/Rock.png", "a/rock.TGA"] {
        touch(&src.join(f));
    }
    let files = discover(&[src], &d.path().join("out"), true).unwrap();
    let (sets, dups) = group_sets(&files);
    assert_eq!(sets.iter().filter(|s| s.key.ends_with("/wood")).count(), 2);
    assert_eq!(dups.len(), 1);
    assert_eq!(dups[0].len(), 2);
}

#[test]
fn folders_discover_every_supported_image_extension() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("in");
    std::fs::create_dir_all(&t).unwrap();
    for n in [
        "a.png", "b.tga", "c.tif", "d.tiff", "e.exr", "f.hdr", "g.bmp", "h.jpg", "i.JPEG", "j.dds",
        "k.psd", "l.PSB", "n.webp", "o.kra", "p.ora", "m.txt",
    ] {
        std::fs::write(t.join(n), b"x").unwrap();
    }
    let found = engine::discover::discover(&[t], &d.path().join("out"), false).unwrap();
    let names: Vec<String> = found
        .iter()
        .map(|f| f.rel.to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 15, "{names:?}");
    assert!(!names.iter().any(|n| n.ends_with(".txt")));
}

#[test]
fn an_i_member_joins_its_set() {
    let (base, suffix) = engine::group::split_suffix("glass_i");
    assert_eq!((base.as_str(), suffix.as_deref()), ("glass", Some("i")));
    assert!(!engine::group::is_vocabulary("i"));
}

/// Audit 6 (DECISIONS Note Y4): an unreadable folder is skipped and reported; the rest is still found.
#[test]
fn an_unreadable_folder_is_skipped_not_fatal() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    let locked = src.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(src.join("a.png"), b"x").unwrap();
    std::fs::write(locked.join("b.png"), b"x").unwrap();
    // *S-1-1-0 is Everyone, whatever the system language.
    let icacls = |args: &[&str]| {
        let ok = std::process::Command::new("icacls")
            .arg(&locked)
            .args(args)
            .status()
            .unwrap();
        assert!(ok.success());
    };
    icacls(&["/deny", "*S-1-1-0:(OI)(CI)(RX)"]);
    let effective = std::fs::read_dir(&locked).is_err();
    let r = discover_reporting(
        std::slice::from_ref(&src),
        &d.path().join("out"),
        true,
        None,
    );
    icacls(&["/remove:d", "*S-1-1-0"]);
    if !effective {
        eprintln!("ACL deny had no effect for this account; skipping");
        return;
    }
    let (files, skipped) = r.unwrap();
    let rels: Vec<String> = files
        .iter()
        .map(|f| f.rel.to_string_lossy().into_owned())
        .collect();
    assert_eq!(rels, ["a.png"]);
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert!(skipped[0].contains("locked"), "{skipped:?}");
}

/// Two folders that cannot be read are one entry each, with a path that exists: Problems' Open folder takes it from the
/// message.
#[test]
fn two_unreadable_folders_are_an_entry_each() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    let locked = ["locked", "shut"].map(|n| src.join(n));
    for l in &locked {
        std::fs::create_dir_all(l).unwrap();
    }
    std::fs::write(src.join("a.png"), b"x").unwrap();
    let icacls = |p: &Path, args: &[&str]| {
        let ok = std::process::Command::new("icacls")
            .arg(p)
            .args(args)
            .status()
            .unwrap();
        assert!(ok.success());
    };
    for l in &locked {
        icacls(l, &["/deny", "*S-1-1-0:(OI)(CI)(RX)"]);
    }
    let effective = locked.iter().all(|l| std::fs::read_dir(l).is_err());
    let r = discover_reporting(
        std::slice::from_ref(&src),
        &d.path().join("out"),
        true,
        None,
    );
    for l in &locked {
        icacls(l, &["/remove:d", "*S-1-1-0"]);
    }
    if !effective {
        eprintln!("skipped: ACL deny had no effect for this account");
        return;
    }
    let (_, skipped) = r.unwrap();
    assert_eq!(skipped.len(), 2, "{skipped:#?}");
    // Folders are listed in the file system's order.
    for l in &locked {
        let want = format!("{}: ", l.display());
        let found = skipped.iter().filter(|s| s.starts_with(&want)).count();
        assert_eq!(found, 1, "{want}{skipped:#?}");
    }
}

/// Audit §4.4 (Note FM5): a dangling link (a junction on Windows, a symlink elsewhere) is skipped as
/// `<link path>: <reason>`, not as walkdir's "IO error for operation on <link path>: ..." that the Problems row's
/// Open folder button cannot turn into a folder.
#[test]
fn a_dangling_link_is_skipped_as_its_path_then_the_reason() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    let (gone, link) = (d.path().join("gone"), src.join("link"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&gone).unwrap();
    std::fs::write(src.join("a.png"), b"x").unwrap();
    link_dir(&link, &gone);
    std::fs::remove_dir(&gone).unwrap();
    let (files, skipped) = discover_reporting(
        std::slice::from_ref(&src),
        &d.path().join("out"),
        true,
        None,
    )
    .unwrap();
    let rels: Vec<String> = files
        .iter()
        .map(|f| f.rel.to_string_lossy().into_owned())
        .collect();
    assert_eq!(rels, ["a.png"]);
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    let want = format!("{}: ", link.display());
    assert!(skipped[0].starts_with(&want), "{skipped:?}");
}

/// Note FM5: a link to an ancestor folder is skipped as `<link path>: file system loop to <ancestor>`.
#[test]
fn a_link_loop_is_skipped_as_its_path_then_the_loop() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    let link = src.join("loop");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.png"), b"x").unwrap();
    link_dir(&link, &src);
    let (files, skipped) = discover_reporting(
        std::slice::from_ref(&src),
        &d.path().join("out"),
        true,
        None,
    )
    .unwrap();
    let rels: Vec<String> = files
        .iter()
        .map(|f| f.rel.to_string_lossy().into_owned())
        .collect();
    assert_eq!(rels, ["a.png"]);
    let want = format!("{}: file system loop to {}", link.display(), src.display());
    assert_eq!(skipped, [want]);
}

/// A directory link `link` to `target`: a junction on Windows (no admin rights), a symlink elsewhere.
fn link_dir(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(ok.status.success(), "{ok:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// Audit 6: an unreadable input folder itself still fails (the child case is the test above).
#[test]
fn an_unreadable_root_is_still_an_error() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    let locked = src.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(src.join("a.png"), b"x").unwrap();
    let deny = |p: &Path, on: bool| {
        let args: &[&str] = if on {
            &["/deny", "*S-1-1-0:(OI)(CI)(RX)"]
        } else {
            &["/remove:d", "*S-1-1-0"]
        };
        let ok = std::process::Command::new("icacls")
            .arg(p)
            .args(args)
            .status()
            .unwrap();
        assert!(ok.success());
    };
    let out = d.path().join("out");
    deny(&src, true);
    let effective = std::fs::read_dir(&src).is_err();
    let root = discover_reporting(std::slice::from_ref(&src), &out, true, None);
    deny(&src, false);
    if !effective {
        eprintln!("ACL deny had no effect for this account; skipping");
        return;
    }
    assert!(root.is_err(), "an unreadable input folder must fail");
}

/// Audit REPORT #3 (Note BC): an output root equal to the input folder (in place), or one that contains it, skips
/// nothing; only an output root strictly inside the input is skipped.
#[test]
fn an_output_root_at_or_above_the_input_skips_nothing() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    touch(&src.join("a.png"));
    touch(&src.join("sub/b.png"));
    let files = discover(std::slice::from_ref(&src), &src, true).unwrap();
    assert_eq!(rels(&files), ["a.png", "sub/b.png"]);
    let files = discover(&[src.join("sub")], &src, true).unwrap();
    assert_eq!(rels(&files), ["b.png"]);
}

/// Trace-debug #13 (Note BQ): a file reached through two inputs (a folder and a file in it, or a folder and its
/// subfolder) is discovered once, through the first input that reaches it.
#[test]
fn overlapping_inputs_yield_one_entry_per_file() {
    let d = tempfile::tempdir().unwrap();
    let tex = d.path().join("tex");
    touch(&tex.join("rock.png"));
    touch(&tex.join("sub/moss.png"));
    let out = d.path().join("out");
    let files = discover(&[tex.clone(), tex.join("rock.png")], &out, false).unwrap();
    assert_eq!(rels(&files), ["rock.png"]);
    let files = discover(&[tex.clone(), tex.join("sub")], &out, true).unwrap();
    assert_eq!(rels(&files), ["rock.png", "sub/moss.png"]);
}

/// Trace-debug #24 (Note BQ8): a `textures` folder nested under the mod's own `textures` stays in the game path, as
/// `nif::path::canon_texture` keeps it; the cut is at the first `textures` below the input root, and the root's own
/// `textures` counts only when none lies below it (owner, 2026-10-16).
#[test]
fn game_path_keeps_a_nested_textures_folder() {
    let abs = Path::new("C:/mods/Data/textures/armor/textures/foo_d.dds");
    assert_eq!(
        game_path(abs, Path::new("textures/armor/textures/foo_d.dds")),
        "textures/armor/textures/foo_d.dds"
    );
    // The input root is itself a `textures` folder: the one below it wins (BQ8, the container layout).
    assert_eq!(
        game_path(abs, Path::new("armor/textures/foo_d.dds")),
        "textures/foo_d.dds"
    );
}

/// Owner, 2026-10-16 (Note BQ8): an input root named `textures` that holds mod folders keys each file from the mod's
/// own `textures`, as before #24.
#[test]
fn game_path_of_a_textures_root_holding_mods_starts_at_the_mods_textures() {
    let abs = Path::new("D:/Textures/MyMod/textures/landscape/rock.png");
    assert_eq!(
        game_path(abs, Path::new("MyMod/textures/landscape/rock.png")),
        "textures/landscape/rock.png"
    );
    // No `textures` below the root: the root's own is the textures root.
    let abs = Path::new("D:/Textures/landscape/rock.png");
    assert_eq!(
        game_path(abs, Path::new("landscape/rock.png")),
        "textures/landscape/rock.png"
    );
}

/// A directory link `link` -> `target`: a symlink, else (Windows, no privilege) a junction. `false` when neither can
/// be made here.
fn make_dir_link(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
            || std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .is_ok_and(|o| o.status.success())
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

/// A file link `link` -> `target`. `false` when none can be made here.
fn link_file(target: &Path, link: &Path) -> bool {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

/// Note HR3: a file link whose target lies in the output folder is not an input.
#[test]
fn a_file_link_into_the_output_folder_is_skipped() {
    let d = tempfile::tempdir().unwrap();
    let (input, out) = (d.path().join("in"), d.path().join("in/out"));
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(input.join("a.png"), b"x").unwrap();
    std::fs::write(out.join("b.dds"), b"x").unwrap();
    if !link_file(&out.join("b.dds"), &input.join("link.dds")) {
        eprintln!("skipped: cannot create a file symlink here (Windows without Developer Mode)");
        return;
    }
    let (files, skipped) =
        discover_reporting(std::slice::from_ref(&input), &out, true, None).unwrap();
    let rels: Vec<_> = files.iter().map(|f| f.rel.clone()).collect();
    assert_eq!(rels, [std::path::PathBuf::from("a.png")]);
    assert!(skipped.is_empty(), "{skipped:?}");
}

/// Note HR3, Review Focus 7: in place skips nothing, a file link included. A pin of existing behaviour (it passes on
/// the old code); it does not guard `skip_real`: the link's target is inside the input, and the BQ1 dedup hides the
/// difference.
#[test]
fn an_in_place_run_still_reads_a_file_link() {
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("in");
    std::fs::create_dir_all(input.join("sub")).unwrap();
    std::fs::write(input.join("a.png"), b"x").unwrap();
    std::fs::write(input.join("sub/b.dds"), b"x").unwrap();
    if !link_file(&input.join("sub/b.dds"), &input.join("link.dds")) {
        eprintln!("skipped: cannot create a file symlink here (Windows without Developer Mode)");
        return;
    }
    // The link and its target are one file (BQ1 keeps the first seen).
    let (files, _) = discover_reporting(std::slice::from_ref(&input), &input, true, None).unwrap();
    let rels: Vec<_> = files
        .iter()
        .map(|f| f.rel.to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(files.len(), 2, "{rels:?}");
    assert!(rels.contains(&"a.png".to_string()), "{rels:?}");
    assert!(
        rels.iter().any(|r| r == "link.dds" || r == "sub/b.dds"),
        "{rels:?}"
    );
}

/// Trace-debug #27 (Note CV): recursive discovery follows directory links, and a link loop is reported, not dropped.
#[test]
fn recursive_discovery_follows_links_and_reports_a_loop() {
    let d = tempfile::tempdir().unwrap();
    let real = d.path().join("real");
    let input = d.path().join("in");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(real.join("a.png"), b"x").unwrap();
    if !make_dir_link(&input.join("link"), &real) {
        eprintln!("SKIPPED: cannot create a directory link here (no privilege)");
        return;
    }
    let (files, skipped) = discover_reporting(
        std::slice::from_ref(&input),
        &d.path().join("out"),
        true,
        None,
    )
    .unwrap();
    let rels: Vec<_> = files.iter().map(|f| f.rel.clone()).collect();
    assert_eq!(rels, vec![Path::new("link").join("a.png")], "{skipped:?}");
    assert!(skipped.is_empty(), "{skipped:?}");

    // A link back up to its own ancestor is a loop: one warning line, and the walk ends.
    assert!(make_dir_link(&real.join("up"), &input));
    let (_, skipped) = discover_reporting(&[input], &d.path().join("out"), true, None).unwrap();
    assert!(!skipped.is_empty(), "a link loop was dropped silently");
}

/// Trace-debug #27 follow-up: a link inside the input that points at the output folder must not feed the outputs
/// back in as inputs.
#[test]
fn a_link_to_the_output_folder_is_not_read_back() {
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("in");
    let out = d.path().join("out");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(input.join("a.png"), b"x").unwrap();
    std::fs::write(out.join("made.png"), b"x").unwrap();
    if !make_dir_link(&input.join("back"), &out) {
        eprintln!("SKIPPED: cannot create a directory link here (no privilege)");
        return;
    }
    let (files, _) = discover_reporting(std::slice::from_ref(&input), &out, true, None).unwrap();
    let rels: Vec<_> = files.iter().map(|f| f.rel.clone()).collect();
    assert_eq!(rels, vec![Path::new("a.png")]);
}

/// Note DY: a helper joins the set of its own stem without the last segment, also when it is in that set already.
#[test]
fn a_helper_in_a_numbered_set_stays_there() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    for n in ["rock.png", "rock_01.png", "rock_01_detail.png"] {
        touch(&src.join(n));
    }
    let files = discover(&[src], &d.path().join("out"), false).unwrap();
    let helper = (files.iter())
        .position(|f| f.rel.ends_with("rock_01_detail.png"))
        .unwrap();
    let (mut sets, _) = group_sets(&files);
    let one = sets
        .iter()
        .position(|s| s.key.ends_with("/rock_01"))
        .unwrap();
    // As the planner has it after the step that joins a detail map (Note GW1).
    for s in &mut sets {
        s.members.retain(|&m| m != helper);
    }
    sets[one].members.push(helper);
    sets[one].members.sort_unstable();
    sets.retain(|s| !s.members.is_empty());
    join_helpers(&mut sets, &files, &Default::default(), |i| i == helper);
    let held = (sets.iter()).find(|s| s.members.contains(&helper)).unwrap();
    assert!(held.key.ends_with("/rock_01"), "{}", held.key);
}
