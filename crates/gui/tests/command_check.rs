//! Note PX: what stops `sdc export` before it writes, each with the file and the key that end it. Every look is held
//! against the disk: nothing may change.
use crate::support;
use engine::api::CancelToken;
use engine::command_wire::{Issue, ScanState};
use engine::inventory::OutputState;
use engine::outcome::FileKind;
use engine::presets::AlsoTarget;
use engine::publish::sha256_hex;
use sdc_gui::model::command::check::{check, Checked};
use sdc_gui::model::command::inventory::{inspect, Inspected, ObservedFile};
use sdc_gui::model::cs_pbr::{Kind, Statics};
use sdc_gui::model::export_mode::ExportMode;
use sdc_gui::model::pbr_export::{json_entries, key_looks};
use sdc_gui::model::review::DiskState;
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::sets::member_game_path;
use sdc_gui::model::xpmf_json::owner_lists;
use sdc_gui::model::AppModel;
use sdc_gui::sets_doc::SlotSource;
use sdc_gui::settings::GuiSettings;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use support::idle_long;

const ROCK: &str = "landscape/rock01";

/// Every file, folder and link under `dir`, with its date and hash. A link is not followed.
pub(crate) fn disk(dir: &Path) -> BTreeMap<PathBuf, (SystemTime, Option<String>)> {
    let all = walkdir::WalkDir::new(dir).into_iter().map(|e| e.unwrap());
    all.map(|e| {
        let md = e.path().symlink_metadata().unwrap();
        let bytes = md.is_file().then(|| std::fs::read(e.path()).unwrap());
        let date = md.modified().unwrap();
        (e.into_path(), (date, bytes.map(|b| sha256_hex(&b))))
    })
    .collect()
}

/// `p` with the system's separators alone.
fn own(p: &Path) -> PathBuf {
    p.components().collect()
}

/// `mklink` takes a `/` in a path for a switch.
pub(crate) fn dir_link(link: &Path, target: &Path) {
    crate::export_shell::dir_link(&own(link), &own(target));
}

pub(crate) fn headless(root: &Path, out: Option<&Path>) -> AppModel {
    let mut m = AppModel::new(GuiSettings::default(), None, support::session());
    m.export_mode = Some(ExportMode {
        out: out.map(Path::to_path_buf),
        cancel: CancelToken::default(),
        events: None,
        foreign: false,
        ev: Default::default(),
        flags: Default::default(),
        settings: Default::default(),
        approvals: BTreeMap::new(),
    });
    m.open_folder(root.to_path_buf());
    m.refresh_known_paths();
    idle_long(&mut m);
    m.open_review();
    idle_long(&mut m);
    assert!(m.settled());
    m
}

/// What an export of `m` finds. The look leaves everything under `dir` as it is.
#[track_caller]
fn look_at(dir: &Path, m: &AppModel) -> (Inspected, Checked) {
    let before = disk(dir);
    let seen = inspect(m, &CancelToken::default()).unwrap();
    let said = check(m, &seen);
    assert_eq!(disk(dir), before);
    (seen, said)
}

/// What an export of `root` in the test folder `dir` finds. Opening, planning and looking leave the disk as it is.
#[track_caller]
fn look(dir: &Path, root: &Path, out: Option<&Path>) -> (Inspected, Checked) {
    let before = disk(dir);
    let m = headless(root, out);
    let all = look_at(dir, &m);
    drop(m);
    assert_eq!(disk(dir), before);
    all
}

/// The saved project of `m`.
pub(crate) fn saved(mut m: AppModel) -> PathBuf {
    idle_long(&mut m);
    m.save().unwrap();
    m.root.clone().unwrap()
}

/// The one reason that stops the export of `root`, which lists no output.
#[track_caller]
fn stop(dir: &Path, root: &Path, out: Option<&Path>) -> String {
    let (seen, said) = look(dir, root, out);
    assert!(seen.outputs.is_empty() && seen.json.is_empty(), "{seen:?}");
    assert!(said.blocks.is_empty() && said.questions.is_empty());
    let text = said.usage.expect("the export stops");
    assert!(text.starts_with("The export stops: "), "{text}");
    text
}

/// The one block of `root`'s export.
#[track_caller]
fn block(dir: &Path, root: &Path) -> Issue {
    let (_, said) = look(dir, root, None);
    assert_eq!(said.usage, None);
    let [one] = &said.blocks[..] else {
        panic!("{:#?}", said.blocks);
    };
    one.clone()
}

/// A project of one texture that needs no answer, `<dir>/mods/Mod`, with the two files' texts and `<dir>/out` as its
/// export folder when `project` names none.
pub(crate) fn small(dir: &Path, toml: &str, project: &str) -> PathBuf {
    let root = dir.join("mods/Mod");
    support::flat(&root.join("textures/a/wall_n.png"));
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    std::fs::write(root.join("sdc-project.toml"), project).unwrap();
    root
}

/// `[project]` with `key` = the path `p`, and `more`.
pub(crate) fn project(key: &str, p: &Path, more: &str) -> String {
    let p = toml::Value::String(p.to_string_lossy().into_owned());
    format!("[project]\n{key} = {p}\n{more}")
}

#[track_caller]
fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "no {part:?} in {text}");
    }
    // What a person clicks is no help to an agent.
    for word in ["click", "button", "card", "Settings…", "press "] {
        assert!(!text.contains(word), "{word:?} in {text}");
    }
}

/// Guard for every test below: a project with nothing wrong gets no reason, and its files are listed. Catches a check
/// that stops every export.
#[test]
fn a_clean_project_is_free_to_go() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let (seen, said) = look(d.path(), &root, None);
    assert_eq!(said.usage, None);
    assert_eq!(said.blocks, []);
    let new = OutputState::WillWrite { exists: false };
    assert!(seen.outputs.iter().any(|o| o.state == new), "{seen:?}");
    let kinds: Vec<_> = seen.json.iter().map(|f| f.kind).collect();
    assert_eq!(kinds, [FileKind::PgPatcher]);
    assert!(said.recovery.is_empty() && said.recovery_unread.is_empty());
    assert!(said.nif_drafts.is_empty());
    assert_eq!(said.scan, ScanState::None);
}

/// Exit 2, by the texts of both files. Catches a reason that is only a block, one without its key, and a second fault that
/// is held back until the first is mended.
#[test]
fn a_file_or_setting_that_cant_be_used_stops_it() {
    let out = "[project]\nexport_folder = 'OUT'\n";
    for (toml, project, want) in [
        ("target = \n[", out, &["sdc.toml can't be used"][..]),
        ("", "[project\n", &["sdc-project.toml can't be used"]),
        (
            "targt = \"skyrim\"\n",
            out,
            &["sdc.toml", "target", "Write target = \"cs\""],
        ),
        (
            "preset = \"nobody\"\n",
            out,
            &["preset = nobody", "not installed", "write preset = "],
        ),
        (
            "targt = \"skyrim\"\npreset = \"nobody\"\n",
            out,
            &["target = \"cs\"", "preset = nobody"],
        ),
        (
            "",
            "[project]\nexport_folder = 'OUT'\njson_name = 5\n[[sets]]\nid = \"a/wall\"\nadd = 3\n",
            &["json_name = 5", "add = 3", "Correct it or remove it"],
        ),
        (
            "[export]\nalso = [\"cm\"]\n[export.names]\npbr = \"a/b\"\n",
            out,
            &["export.names.pbr", "Correct [export] in sdc.toml"],
        ),
        (
            "[export]\nalso = [\"cm\"]\n[export.legacy]\nbrightness = 9\n",
            out,
            &["export.legacy.brightness", "[export] in sdc.toml"],
        ),
        (
            "[export]\nalso = [\"cm\"]\n[export.names]\npbr = \"Mod CM\"\n",
            out,
            &["export.names.pbr", "[export] in sdc.toml"],
        ),
        (
            "target = \"vanilla\"\n[export]\nalso = [\"vanilla\"]\n",
            out,
            &["needs the cs mode", "set target = \"cs\""],
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let there = d.path().join("out");
        let project = project.replace("OUT", &there.to_string_lossy());
        let root = small(d.path(), toml, &project);
        let text = stop(d.path(), &root, None);
        has(&text, want);
        assert!(!text.contains("skipped \"json_name"), "{text}");
    }
}

/// Both destinations already failed planning with exit 2. Keep that reason even though
/// the command's later folder checks would also refuse them.
#[test]
fn a_plan_refusal_precedes_the_destination_check() {
    let d = tempfile::tempdir().unwrap();
    let root = small(d.path(), "", "[project]\nexport_folder=''\n");
    let before = disk(d.path());
    for (out, why) in [
        (None, "discover:"),
        (Some(root.join("_sdc")), "Tessalith's records (_sdc)"),
    ] {
        let m = headless(&root, out.as_deref());
        assert_eq!(m.plan_exit_code, Some(2));
        let (seen, said) = look_at(d.path(), &m);
        assert_eq!(disk(d.path()), before);
        assert!(seen.outputs.is_empty() && seen.json.is_empty());
        assert!(said.usage.is_none() && said.questions.is_empty());
        let [issue] = &said.blocks[..] else {
            panic!("{said:?}")
        };
        has(&issue.text, &["Planning failed: ", why]);
    }
}

/// Exit 2. Catches a check that reads `-o` alone or the saved folder alone, and one that asks only where nothing exists.
#[test]
fn a_destination_that_is_no_folder_stops_it() {
    let d = tempfile::tempdir().unwrap();
    let drive = d.path().ancestors().last().unwrap().to_path_buf();
    let also = "[export]\nalso = [\"vanilla\"]\n";
    let out = d.path().join("out");
    let saved = |p: &str| project("export_folder", Path::new(p), "");
    let both = |p: &str| {
        let more = project("also_location", Path::new(p), "");
        project(
            "export_folder",
            &out,
            more.strip_prefix("[project]\n").unwrap(),
        )
    };
    let whole = "Give the whole path of a folder";
    for (toml, project, given, want) in [
        (
            "",
            String::new(),
            None,
            ["-o <folder>", "export_folder in [project]"],
        ),
        (
            also,
            String::new(),
            None,
            ["-o <folder>", "export_folder in [project]"],
        ),
        ("", saved("  "), None, ["names no folder", whole]),
        ("", saved("out"), None, ["not a whole path", whole]),
        (
            "",
            saved(&drive.to_string_lossy()),
            None,
            ["a whole drive", whole],
        ),
        ("", saved("out"), Some(&drive), ["-o is", "a whole drive"]),
        (
            also,
            both("out"),
            None,
            ["also_location", "not a whole path"],
        ),
    ] {
        let root = small(d.path(), toml, &project);
        let text = stop(d.path(), &root, given.map(PathBuf::as_path));
        has(&text, &want);
    }
    // `-o` answers for both saved folders.
    let root = small(d.path(), also, &both("out"));
    let (_, said) = look(d.path(), &root, Some(&out));
    assert_eq!(said.usage, None);
}

/// Exit 2: the sources would be under the output. Catches a check of the typed path alone.
#[test]
fn an_export_folder_over_the_project_stops_it() {
    let d = tempfile::tempdir().unwrap();
    let root = small(d.path(), "", "");
    let link = d.path().join("link");
    dir_link(&link, &d.path().join("mods"));
    for out in [
        root.clone(),
        d.path().join("mods"),
        link.clone(),
        link.join("Mod"),
    ] {
        let text = stop(d.path(), &root, Some(&out));
        has(
            &text,
            &["The export folder must not be", "-o, or export_folder"],
        );
    }
    let root = small(d.path(), "[export]\nalso = [\"vanilla\"]\n", "");
    let text = stop(d.path(), &root, Some(&root));
    has(&text, &["Also export location", "also_location"]);
}

/// Design 6: exit 2 when a folder the export writes is the target mod's, seen through links. Catches a comparison of the
/// typed paths, one that leaves the `_sdc` folders out, and an Also export judged by its location.
#[test]
fn a_folder_in_the_target_mod_stops_it() {
    let also = "[export]\nalso = [\"vanilla\"]\n[export.names]\nvanilla = \"Target\"\n";
    type Make = fn(&Path) -> PathBuf;
    for (toml, make, named) in [
        ("", (|d| d.join("mods/Target")) as Make, "Target"),
        ("", |d| d.join("mods/Target/sub"), "sub"),
        (
            "",
            |d| {
                dir_link(&d.join("link"), &d.join("mods/Target"));
                d.join("link/new")
            },
            "new",
        ),
        (
            "",
            |d| {
                std::fs::create_dir_all(d.join("out")).unwrap();
                dir_link(&d.join("out/_sdc"), &d.join("mods/Target"));
                d.join("out")
            },
            "out",
        ),
        (
            "",
            |d| {
                dir_link(&d.join("mods/Mod/_sdc"), &d.join("mods/Target"));
                d.join("out")
            },
            "Mod",
        ),
        (also, |d| d.join("mods"), "Target"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("mods/Target");
        std::fs::create_dir_all(&target).unwrap();
        let root = small(d.path(), toml, &project("target_mod", &target, ""));
        let out = make(d.path());
        let text = stop(d.path(), &root, Some(&out));
        has(&text, &["the target mod", "target_mod in [project]", named]);
    }
    // One that holds the target mod, and not the project.
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    std::fs::create_dir_all(out.join("Target")).unwrap();
    let project = project("target_mod", &out.join("Target"), "");
    let text = stop(d.path(), &small(d.path(), "", &project), Some(&out));
    has(&text, &["out is the target mod, lies in it or holds it"]);
}

/// A project opened inside `textures`: its DDS files go to the export folder's own `textures`, and its JSON files beside
/// that. Catches a check of the engine's folders alone.
#[test]
fn a_json_folder_in_the_target_mod_stops_it() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("Src/textures");
    support::flat(&root.join("a/wall_n.png"));
    let out = d.path().join("Out");
    for (toml, target, named) in [
        ("", "PBRTextureSets", "Out is the target mod"),
        (
            "[export]\nalso = [\"vanilla\"]\n[export.names]\nvanilla = \"Van\"\n",
            "Van/SKSE",
            "Van is the target mod",
        ),
    ] {
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        let toml = |target: &Path| {
            let text = project("target_mod", target, "");
            std::fs::write(root.join("sdc-project.toml"), text).unwrap();
        };
        toml(&out.join(target));
        let text = stop(d.path(), &root, Some(&out));
        has(&text, &[named, "Correct target_mod"]);
        toml(&d.path().join("Other"));
        let (seen, said) = look(d.path(), &root, Some(&out));
        assert_eq!((said.usage, said.blocks), (None, vec![]));
        let below = |o: &engine::inventory::PlannedOutput| {
            let at = o.output.strip_prefix(&out).unwrap();
            at.iter().any(|p| p == "textures")
        };
        assert!(!seen.outputs.is_empty() && seen.outputs.iter().all(below));
    }
}

/// The folder of a JSON file or a copy can be a link of its own below an export folder that is fine. Catches a check of the
/// export's folders alone, and one of the PGPatcher JSON alone.
#[test]
fn a_json_or_copy_linked_into_the_target_mod_stops_it() {
    let pbr = |d: &Path| support::pbr_ready(d);
    let copy = |d: &Path| crate::pbr_export::vanilla_borrow(d).0;
    for (make, linked) in [
        (&pbr as &dyn Fn(&Path) -> AppModel, "PBRNIFPatcher"),
        (&copy, "landscape"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = saved(make(d.path()));
        let (target, out) = (d.path().join("Target"), d.path().join("out"));
        for folder in [&target, &out] {
            std::fs::create_dir_all(folder).unwrap();
        }
        protect(&root, &target);
        let (_, said) = look(d.path(), &root, Some(&out));
        assert_eq!((said.usage, said.blocks), (None, vec![]), "{linked}");
        let below = if linked == "landscape" {
            "textures"
        } else {
            ""
        };
        std::fs::create_dir_all(out.join(below)).unwrap();
        dir_link(&out.join(below).join(linked), &target);
        let text = stop(d.path(), &root, Some(&out));
        has(
            &text,
            &[
                linked,
                "is the target mod, lies in it",
                "Correct target_mod",
            ],
        );
    }
}

/// A `target_mod` line added to the saved project `root`.
pub(crate) fn protect(root: &Path, target: &Path) {
    let toml = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(text.contains("[project]\n"), "guard: {text}");
    let named = project("target_mod", target, "");
    std::fs::write(&toml, text.replacen("[project]\n", &named, 1)).unwrap();
}

/// The folder a DDS file goes to can be a link below an export folder that is fine, in each folder of an Also export too.
/// One that does not exist yet counts as its nearest parent. Catches a check of the roots alone, of the PBR folder alone,
/// and one that asks only for folders that are there.
#[test]
fn a_dds_linked_into_the_target_mod_stops_it() {
    let plain = |d: &Path| {
        let out = project("export_folder", &d.join("out"), "");
        small(d, "", &out)
    };
    let also = |d: &Path| {
        let mut m = crate::also_export::project(d);
        m.set_also_tick(AlsoTarget::Vanilla, true);
        m.set_also_tick(AlsoTarget::Cm, true);
        saved(m)
    };
    for (make, linked) in [
        (&plain as &dyn Fn(&Path) -> PathBuf, "textures"),
        (&plain, "textures/a"),
        (&also, "Mod PBR/textures/pbr"),
        // The engine copies `cup` from the PBR folder.
        (&also, "Mod Vanilla/textures/clutter"),
        (&also, "Mod CM/textures"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = make(d.path());
        let (target, other) = (d.path().join("Target"), d.path().join("other"));
        for folder in [&target.join("textures"), &other] {
            std::fs::create_dir_all(folder).unwrap();
        }
        protect(&root, &target);
        let link = d.path().join("out").join(linked);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        // A link to somewhere else is the user's own affair.
        dir_link(&link, &other);
        let (_, said) = look(d.path(), &root, None);
        assert_eq!((said.usage, said.blocks), (None, vec![]), "{linked}");
        std::fs::remove_dir(&link).unwrap();
        dir_link(&link, &target.join("textures"));
        // An output's path can have both separators.
        let stop = || stop(d.path(), &root, None).replace('/', "\\");
        let text = stop();
        let place = own(&link).display().to_string().replace('/', "\\");
        has(&text, &[&place, "is the target mod, lies in it"]);
        // Where a dead link leads to, nobody can say.
        std::fs::remove_dir(target.join("textures")).unwrap();
        has(&stop(), &[&place, "can't be resolved"]);
    }
}

/// Exit 2: nobody can say which folder it would be. Catches a check that goes on with the part it could resolve.
#[test]
fn a_folder_that_cant_be_resolved_stops_it() {
    let d = tempfile::tempdir().unwrap();
    let root = small(d.path(), "", "");
    let link = d.path().join("gone");
    dir_link(&link, &d.path().join("nowhere"));
    for out in [link.clone(), link.join("sub")] {
        let text = stop(d.path(), &root, Some(&out));
        has(&text, &["can't be resolved", "-o, or export_folder"]);
    }
    dir_link(&root.join("_sdc"), &d.path().join("nowhere"));
    let text = stop(d.path(), &root, Some(&d.path().join("out")));
    has(&text, &["_sdc can't be resolved"]);
    // Only the project's own stays where it is (D346).
    assert!(!text.contains("choose another folder"), "{text}");
}

/// Exit 2: a file stands where the export needs a folder, so the run would fail after its first file. Only the project's
/// own `_sdc` can't be mended with another export folder. Catches a check that takes whatever resolves for a folder.
#[test]
fn a_file_in_a_folders_place_stops_it() {
    let other = "or choose another folder: -o, or export_folder";
    for (file, out, mends) in [
        ("mods/Mod/_sdc", "out", false),
        ("out", "out", true),
        ("out", "out/deep/er", true),
        ("out/_sdc", "out", true),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = small(d.path(), "", "");
        let file = own(&d.path().join(file));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"").unwrap();
        let text = stop(d.path(), &root, Some(&d.path().join(out)));
        let text = text.replace('/', "\\");
        let file_name = file.display().to_string();
        has(&text, &[&file_name, "is not a folder", "Move or rename it"]);
        assert_eq!(text.contains(other), mends, "{text}");
        std::fs::remove_file(&file).unwrap();
        let (_, said) = look(d.path(), &root, Some(&d.path().join(out)));
        assert_eq!((said.usage, said.blocks), (None, vec![]));
    }
}

/// Allowed: a folder inside the project, and an Also location over the project and the target mod. Catches a check that
/// takes the location for a folder that is written.
#[test]
fn a_folder_inside_the_project_or_a_shared_location_is_fine() {
    let d = tempfile::tempdir().unwrap();
    let target = d.path().join("mods/Target");
    std::fs::create_dir_all(&target).unwrap();
    let project = project("target_mod", &target, "");
    let root = small(d.path(), "", &project);
    let (seen, said) = look(d.path(), &root, Some(&root.join("out")));
    assert_eq!((said.usage, seen.outputs.len()), (None, 1));
    let root = small(d.path(), "[export]\nalso = [\"vanilla\"]\n", &project);
    let (seen, said) = look(d.path(), &root, Some(&d.path().join("mods")));
    assert_eq!(said.usage, None);
    assert_eq!(said.blocks, []);
    assert!(!seen.outputs.is_empty());
}

/// The blocks of the window, each with the key of `sdc-project.toml` that ends it. Catches a fix that names no key, or
/// another feature's.
#[test]
fn each_block_names_its_key() {
    type Make = fn(&Path) -> AppModel;
    fn with(d: &Path, on: &[(&str, serde_json::Value)]) -> AppModel {
        let mut m = support::pbr_ready(d);
        for (key, v) in on {
            m.set_json_value(ROCK, key, Some(v.clone()));
        }
        m
    }
    fn zed(d: &Path, maps: [&str; 2]) -> AppModel {
        for map in ["", maps[0], maps[1]] {
            support::colour(&d.join(format!("textures/landscape/zed{map}.png")), 9);
        }
        support::pbr_ready(d)
    }
    let cases: [(Make, &str, &[&str]); 15] = [
        (
            |d| zed(d, ["_cnr", "_f"]),
            "_cnr and _f both use slot 7",
            &["remove", "[sets.borrow]"],
        ),
        (
            |d| {
                let mut m = zed(d, ["_sk", "_g"]);
                m.set_field("landscape/zed_sk.png", "subtype", json!("skin_sk"));
                m.set_field("landscape/zed_g.png", "subtype", json!("glow"));
                m
            },
            "_g and _sk both use slot 3",
            &["remove", "[sets.borrow]"],
        ),
        (
            |d| with(d, &[("emissive", json!(true))]),
            "emissive is on but",
            &["set emissive = false"],
        ),
        (
            |d| with(d, &[("parallax", json!(true))]),
            "parallax is on but",
            &["set parallax = false"],
        ),
        (
            |d| with(d, &[("subsurface", json!(true))]),
            "subsurface is on but",
            &["set subsurface = false"],
        ),
        (
            |d| with(d, &[("subsurface_foliage", json!(true))]),
            "subsurface foliage is on but",
            &["set subsurface_foliage = false"],
        ),
        (
            |d| {
                with(
                    d,
                    &[("multilayer", json!(true)), ("coat_normal", json!(true))],
                )
            },
            "coat normal is on but",
            &["set coat_normal = false"],
        ),
        (
            |d| {
                with(
                    d,
                    &[("fuzz_on", json!(true)), ("fuzz.texture", json!(true))],
                )
            },
            "fuzz texture is on but",
            &["set fuzz.texture = false"],
        ),
        (
            |d| with(d, &[("hair", json!(true)), ("glint_on", json!(true))]),
            "can't both be on",
            &["set hair = false or glint_on = false"],
        ),
        (
            |d| with(d, &[("rename", json!(r"..\escape"))]),
            "rename: ",
            &["correct rename"],
        ),
        (
            |d| with(d, &[("match1", json!("a:b"))]),
            "match1: ",
            &["correct match1"],
        ),
        (
            |d| with(d, &[("slot3", json!(r"..\g.dds"))]),
            "slot3: ",
            &["correct slot3"],
        ),
        (
            |d| {
                let height = engine::config::Subtype::Height;
                let height = [("bump_p.png", [128u8, 128, 128], height)];
                let mut m = support::no_albedo_pair_with(d, &height);
                // A PBR set's file would have a path (Note RL3).
                m.set_shader("arch/bump", Some(engine::shader::Shader::Default.into()));
                m.edit_docs("borrow", None, true, |_, s| {
                    s.set_borrow("arch/leaf", 4, Some("arch/bump"))
                });
                m
            },
            "borrows from arch/bump, which has no output path",
            &["[sets.borrow]"],
        ),
        (
            |d| {
                let mut m = support::pbr_ready(d);
                m.set_json_name("a/b");
                m
            },
            "JSON name",
            &["in [project], set json_name"],
        ),
        (
            |d| {
                let mut m = support::pbr_ready(d);
                m.set_field("landscape/leaf.png", "subtype", json!("pbr_albedo"));
                idle_long(&mut m);
                m.set_json_value("landscape/leaf", "match1", Some(json!(r"landscape\rock01")));
                m
            },
            "both write",
            &["give landscape/", "rename", "match1", "[sets.txst]"],
        ),
    ];
    for (make, text, fix) in cases {
        let d = tempfile::tempdir().unwrap();
        let root = saved(make(d.path()));
        let (_, said) = look(d.path(), &root, None);
        assert_eq!(said.usage, None);
        let one = said.blocks.iter().find(|b| b.text.contains(text));
        let one = one.unwrap_or_else(|| panic!("no {text:?} in {:#?}", said.blocks));
        has(&one.text, &[text]);
        has(&one.fix, fix);
        has(&one.fix, &["In sdc-project.toml, "]);
        match text {
            "JSON name" => assert!(one.sets.is_empty()),
            "both write" => assert_eq!(one.sets.len(), 2, "{one:?}"),
            _ => {
                assert_eq!(one.sets.len(), 1, "{one:?}");
                has(&one.fix, &[&format!("id = {:?}", one.sets[0])]);
            }
        }
    }
}

/// `ROCK` with its slot 7 at `path`, following the texture `file`.
pub(crate) fn linked(d: &Path, path: &str, file: &str) -> AppModel {
    let mut m = support::pbr_ready(d);
    let source = SlotSource::File(file.into());
    m.edit_docs("link", None, true, |_, s| {
        s.set_slot(ROCK, 7, Some(path), Some(&source))
    });
    m
}

/// Note RG2: the window leaves the set's entry out and says so; a command's caller may not look. Each half of the fix ends
/// it. Catches a link that is said twice or not at all, and one of a set outside the run.
#[test]
fn a_link_to_a_texture_that_is_gone_is_a_block() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(linked(
        d.path(),
        r"textures\gone_f.dds",
        "landscape/gone_f.png",
    ));
    let one = block(d.path(), &root);
    assert_eq!(one.sets, [ROCK]);
    has(
        &one.text,
        &[ROCK, "slot 7", "gone_f.png is no longer in this project"],
    );
    has(
        &one.fix,
        &[
            "In sdc-project.toml, ",
            &format!("id = {ROCK:?}"),
            "slot7",
            "[sets.slot_links]",
        ],
    );
    let file = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let blocks = |text: String| {
        std::fs::write(&file, text).unwrap();
        look(d.path(), &root, None).1.blocks
    };
    let other = text.replace("landscape/gone_f.png", "landscape/rock01.png");
    assert_ne!(other, text);
    assert_eq!(blocks(other), []);
    let lines = text.lines().filter(|l| !l.starts_with("slot7 = "));
    let without: String = lines.map(|l| format!("{l}\n")).collect();
    assert!(!without.contains("gone_f"), "{without}");
    assert_eq!(blocks(without), []);
    let out = format!("{text}\n[[groups]]\nname = \"g\"\nexcluded = true\nsets = [{ROCK:?}]\n");
    assert_eq!(blocks(out), []);
}

/// Note RG1: the string in `slotN` is only a guard and may be old; the path that counts is the texture's own, now. Here the
/// old one could not be written at all. Catches a check, or a cleaner, that goes by the string.
#[test]
fn a_followed_path_counts_as_it_is_now() {
    let d = tempfile::tempdir().unwrap();
    let old = r"..\old_f.dds";
    let root = saved(linked(d.path(), old, "landscape/rock01.png"));
    let m = headless(&root, None);
    assert_eq!(m.project_cleaned, Default::default());
    let now = member_game_path(&m, "landscape/rock01.png").unwrap();
    let entries = json_entries(&m);
    let e = entries.iter().find(|(v, _)| v.id == ROCK).unwrap();
    assert_eq!(e.0.settings["slot7"], json!(now));
    let (_, said) = look_at(d.path(), &m);
    assert_eq!((said.usage, said.blocks), (None, vec![]));

    let file = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("path = ", "path = 'p', was = ")).unwrap();
    has(&block(d.path(), &root).text, &["slot7: "]);
    std::fs::write(&file, text).unwrap();
    let mut m = headless(&root, None);
    crate::file_outcomes::export(&mut m);
    let json = std::fs::read_to_string(support::pgp_json_path(&m)).unwrap();
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    let mut slots = json["entries"].as_array().unwrap().iter();
    assert!(slots.any(|e| e["slot7"] == json!(now)), "{json:#}");
}

/// A texture on a set's own output path. The names of both are said.
#[test]
fn a_texture_on_a_sets_path_is_a_block() {
    let d = tempfile::tempdir().unwrap();
    let other = "textures/pbr/landscape/rock01.png";
    support::colour(&d.path().join("textures").join(other), 40);
    let mut m = support::pbr_ready(d.path());
    m.set_field(other, "subtype", json!("diffuse"));
    let root = saved(m);
    let (_, said) = look(d.path(), &root, None);
    let text = "the same file textures/pbr/landscape/rock01.png is written to";
    let one = said.blocks.iter().find(|b| b.text.contains(text));
    let one = one.unwrap_or_else(|| panic!("{:#?}", said.blocks));
    assert_eq!(one.sets, [ROCK]);
    has(&one.fix, &[ROCK, "or rename the file", other]);
}

/// Two blocks export mode meets only for a value its cleaner lets through, so the window's model stands in for one.
#[test]
fn a_value_a_file_cant_hold_is_a_block() {
    let json: fn(&Path) -> AppModel = |d| {
        let mut m = support::pbr_ready(d);
        m.set_json_value(ROCK, "vertex_colors", Some(json!("bad")));
        m
    };
    let skin: fn(&Path) -> AppModel = |d| {
        let mut m = crate::cs_skin_json::skin_project(d, "textures/x", &["h"]);
        m.set_skin_value("textures/x/h", "Roughness", Some(json!("wet")));
        m
    };
    for (make, text, fix) in [
        (json, "does not validate", ["[[sets]]", "[[pgp_sections]]"]),
        (
            skin,
            "Skin value Roughness is",
            ["[sets.skin]", "correct Roughness"],
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = make(d.path());
        idle_long(&mut m);
        m.open_review();
        idle_long(&mut m);
        let (_, said) = look_at(d.path(), &m);
        let one = said.blocks.iter().find(|b| b.text.contains(text));
        let one = one.unwrap_or_else(|| panic!("{:#?}", said.blocks));
        has(&one.text, &[text]);
        has(&one.fix, &fix);
        has(&one.fix, &["In sdc-project.toml, "]);
    }
}

/// The plan on hand isn't the one for these sets. Catches a look that trusts the plan it finds.
#[test]
fn sets_that_changed_since_the_plan_are_a_block() {
    let d = tempfile::tempdir().unwrap();
    let mut m = headless(&saved(support::pbr_ready(d.path())), None);
    let doc = m.sets_doc.as_mut().unwrap();
    doc.set_value(ROCK, "match1", Some(json!(r"landscape\other")));
    let (_, said) = look_at(d.path(), &m);
    let text = "The sets changed while planning";
    let one = said.blocks.iter().find(|b| b.text.starts_with(text));
    let one = one.unwrap_or_else(|| panic!("{:#?}", said.blocks));
    has(&one.fix, &["In sdc-project.toml", "rename", "match1"]);
}

/// Exit with the plan's own code (`plan_exit_code`); the check says what failed and lists no file. Catches the blocks
/// of the plan before it.
#[test]
fn a_failed_plan_is_the_one_block() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let mut m = headless(&root, None);
    // A folder that is gone can't be planned.
    let moved = d.path().join("moved");
    std::fs::rename(&root, &moved).unwrap();
    m.replan();
    idle_long(&mut m);
    assert!(m.plan_exit_code.is_some(), "guard: {}", m.status_line);
    let (seen, said) = look_at(d.path(), &m);
    assert!(seen.outputs.is_empty() && seen.json.is_empty());
    let [one] = &said.blocks[..] else {
        panic!("{said:#?}");
    };
    assert!(one.text.starts_with("Planning failed: "), "{one:?}");
    has(
        &one.fix,
        &[
            "Restore the project folder",
            "current path",
            &root.display().to_string(),
        ],
    );
    assert!(!one.fix.contains("sdc.toml"), "{one:?}");
    assert!(said.questions.is_empty());
    std::fs::rename(&moved, &root).unwrap();
    m.replan();
    idle_long(&mut m);
    assert_eq!(look_at(d.path(), &m).1.blocks, []);
}

#[test]
fn an_empty_project_is_a_block() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("Mod");
    std::fs::create_dir(&root).unwrap();
    let out = d.path().join("out");
    std::fs::write(
        root.join("sdc-project.toml"),
        project("export_folder", &out, ""),
    )
    .unwrap();
    let one = block(d.path(), &root);
    assert_eq!(one.text, "Nothing to export");
    has(&one.fix, &["source textures in the project folder"]);
}

/// An output folder whose records can't be read: once for all its files. Catches a failed look shown as a file to write.
#[test]
fn a_folder_that_cant_be_looked_at_is_a_block() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::ready_project(d.path(), &["a", "b"]));
    let records = d.path().join("export/textures/_sdc/manifest.jsonl");
    let flat = d.path().join("export/_sdc/manifest.jsonl");
    std::fs::create_dir_all(records).unwrap();
    std::fs::create_dir_all(flat).unwrap();
    let one = block(d.path(), &root);
    has(&one.text, &["manifest.jsonl", "(and 3 more)"]);
    has(&one.fix, &["-o, or export_folder"]);
    assert_eq!(one.sets, ["g/a", "g/b"]);
}

/// The same with no texture that is ready, so that no output shows the failure. Catches a look that ends there, without the
/// questions.
#[test]
fn records_that_cant_be_read_are_a_block_without_outputs_too() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("Mod");
    support::colour(&root.join("textures/mystery_1.png"), 9);
    let out = d.path().join("out");
    let records = own(&out.join("_sdc/manifest.jsonl"));
    std::fs::create_dir_all(&records).unwrap();
    std::fs::write(
        root.join("sdc-project.toml"),
        project("export_folder", &out, ""),
    )
    .unwrap();
    let (_, said) = look(d.path(), &root, None);
    let [one] = &said.blocks[..] else {
        panic!("{said:#?}");
    };
    has(&one.text, &[&records.display().to_string()]);
    has(&one.fix, &["-o, or export_folder"]);
    assert_eq!(said.questions.len(), 1, "{said:#?}");
    std::fs::remove_dir(&records).unwrap();
    let (_, said) = look(d.path(), &root, None);
    assert_eq!((said.blocks.len(), said.questions.len()), (0, 1));
}

/// Without the records of the JSON files the next export takes them for someone else's. Catches a look at the outputs alone.
#[test]
fn json_records_that_cant_be_kept_are_a_block() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let records = own(&root.join("_sdc/generated.json"));
    std::fs::create_dir_all(records.parent().unwrap()).unwrap();
    std::fs::write(&records, b"{not json").unwrap();
    let one = block(d.path(), &root);
    let at = records.display().to_string();
    has(&one.text, &[&at]);
    has(&one.fix, &["Repair, move or remove", &at]);
    assert!(one.sets.is_empty());
    std::fs::remove_file(&records).unwrap();
    assert_eq!(look(d.path(), &root, None).1.blocks, []);
}

/// What each writer knows before the run that it will not write, for a set in the run: the set, the key that ends it (the
/// test writes it and looks again), and nothing for a set the user excluded. Catches a writer whose refusals are dropped,
/// and a fix that mends nothing.
#[test]
fn a_file_no_run_can_write_is_a_block() {
    type Make = fn(&Path) -> AppModel;
    type Mend = fn(&str) -> String;
    /// What it is, its project, the set, parts of the text and of the fix, and the fix applied to `sdc-project.toml`.
    type Case<'a> = (&'a str, Make, &'a str, &'a str, &'a [&'a str], Mend);
    fn leaf_borrows(m: &mut AppModel) {
        m.set_field("landscape/leaf.png", "subtype", json!("pbr_albedo"));
        m.edit_docs("borrow", None, true, |_, s| {
            s.set_borrow("landscape/leaf", 2, Some(ROCK))
        });
        idle_long(m);
    }
    fn exclude(m: &mut AppModel, set: &str) {
        m.move_to_group(&[set.into()], GroupTarget::New("Out".into()))
            .unwrap();
        m.set_group_excluded("Out", true).unwrap();
    }
    const LEAF: &str = "landscape/leaf";
    let include: Mend = |t| t.replace("excluded = true", "excluded = false");
    /// `LEAF` with ROCK's normal in a `slot2` of its own, which follows it or not.
    fn slot_of_its_own(d: &Path, follows: bool) -> AppModel {
        const NORMAL: &str = "landscape/rock01_normal.png";
        let mut m = support::pbr_ready(d);
        m.set_field("landscape/leaf.png", "subtype", json!("pbr_albedo"));
        idle_long(&mut m);
        let path = member_game_path(&m, NORMAL).unwrap();
        let source = follows.then(|| SlotSource::File(NORMAL.into()));
        m.edit_docs("slot", None, true, |_, s| {
            s.set_slot("landscape/leaf", 2, Some(&path), source.as_ref())
        });
        idle_long(&mut m);
        exclude(&mut m, ROCK);
        m
    }
    let no_slot2: Mend = |t| {
        let lines = t.lines().filter(|l| !l.starts_with("slot2 = "));
        lines.map(|l| format!("{l}\n")).collect()
    };
    let cases: [Case; 12] = [
        (
            "an entry whose slot2 follows a set outside the run",
            |d| slot_of_its_own(d, true),
            LEAF,
            "rock01",
            &["slot2", "with its line in [sets.slot_links]", "[[groups]]"],
            no_slot2,
        ),
        (
            "an entry whose slot2 names the path of a set outside the run",
            |d| slot_of_its_own(d, false),
            LEAF,
            "rock01",
            &["slot2", "with its line in [sets.slot_links]", "[[groups]]"],
            no_slot2,
        ),
        (
            "an XPMF profile without an editor ID",
            |d| {
                let mut m = crate::xpmf_export::opened(d);
                crate::xpmf_export::set_block(&mut m, Some(json!({"shelterFade": 40})));
                m.set_cs_edids(ROCK, Kind::Mato, &[]);
                m
            },
            ROCK,
            "no editorIds",
            &["editorIds in [sets.xpmf]", "edids in [sets.cs_mato]"],
            |t| t.replace("[sets.xpmf]\n", "[sets.xpmf]\neditorIds = [\"Rock\"]\n"),
        ),
        (
            "a profile with the texture of a set outside the run",
            |d| {
                let mut m = crate::xpmf_export::opened(d);
                let block = json!({"diffuseTexture": "textures/landscape/leaf.dds"});
                crate::xpmf_export::set_block(&mut m, Some(block));
                m.set_field("landscape/leaf.png", "subtype", json!("diffuse"));
                m.set_field("landscape/leaf.png", "alpha.policy", json!("cutout"));
                exclude(&mut m, LEAF);
                m
            },
            ROCK,
            "leaf.dds",
            &["[sets.xpmf]", "[[groups]]"],
            include,
        ),
        (
            "a complex material without its _m",
            |d| {
                let mut m = crate::cm_json::fixture(d, engine::config::Target::Cs);
                m.set_cm_export("m/bolt", true);
                m
            },
            "m/bolt",
            "no complex _m",
            &["export = false in [sets.cm]"],
            |t| t.replace("export = true", "export = false"),
        ),
        (
            "an entry that waits for a scan",
            crate::cs_pbr_export::with_blocks,
            ROCK,
            "scan",
            &["statics", "[sets.cs_txst]"],
            |t| t.replace("[sets.cs_txst]\n", "[sets.cs_txst]\nstatics = \"never\"\n"),
        ),
        (
            "an entry with a map of a set outside the run",
            |d| {
                let mut m = support::pbr_ready(d);
                leaf_borrows(&mut m);
                exclude(&mut m, ROCK);
                m
            },
            LEAF,
            "rock01",
            &["[sets.borrow]", "[[groups]]"],
            include,
        ),
        (
            "a copy of a map of a set outside the run",
            |d| {
                let mut m = crate::pbr_export::vanilla_borrow(d).0;
                exclude(&mut m, ROCK);
                m
            },
            "landscape/leaf-2",
            "rock01",
            &["[sets.borrow]", "[[groups]]"],
            include,
        ),
        (
            "an entry whose packed file is refused",
            crate::slot_links::refused_pack,
            crate::slot_links::B,
            "two packed files read one [files] key",
            &[
                "In sdc.toml",
                "[inputs.\"textures/s/other.png\"] with as = \"textures/b/cape_2.png\"",
                "\"textures/b/cape_2\"",
            ],
            |t| t.replace("\"textures/b/cape\"", "\"textures/b/cape_2\""),
        ),
        (
            "an entry whose packed sources differ in shape",
            |d| {
                let ao = d.join("textures/b/cape_ao.png");
                std::fs::create_dir_all(ao.parent().unwrap()).unwrap();
                let half = image::GrayImage::from_fn(64, 32, |x, _| image::Luma([x as u8 * 4]));
                half.save(ao).unwrap();
                let set = (crate::slot_links::B, &["", "_n", "_roughness"][..], "");
                crate::slot_links::cape_project(d, &[set])
            },
            crate::slot_links::B,
            "different aspect ratios",
            &["In [project] of sdc-project.toml", "no_set"],
            |t| {
                t.replace(
                    "[project]\n",
                    "[project]\nno_set = [\"textures/b/cape_ao.png\"]\n",
                )
            },
        ),
        (
            "an entry that needs a copy no run makes",
            |d| {
                let mut m = crate::slot_links::locked_height_project(d);
                m.save().unwrap();
                let root = m.root.clone().unwrap();
                let toml = root.join("sdc-project.toml");
                let text = std::fs::read_to_string(&toml).unwrap();
                // The lock would keep the slot out of the entry, and an export stops on the other line.
                let text = text.replace("lock_parallax = true\n", "");
                std::fs::write(&toml, text.replace("slot4 = false\n", "")).unwrap();
                m.open_folder(root);
                m
            },
            "textures/n/leaf",
            "stone_p.dds",
            &["[sets.borrow]", "textures\\arch\\stone_p.dds"],
            |t| t.replace("slot4 = \"arch/rock\"\n", ""),
        ),
        (
            "a hair JSON whose flow map has no name",
            crate::hair_json::refused_flow,
            "hår/x",
            "its flow map cannot be named",
            &["\"hår/x_flow.png\"", "remove"],
            |t| format!("{t}\n[[sets]]\nid = \"hår/x\"\nremove = [\"hår/x_flow.png\"]\n"),
        ),
    ];
    let mut wrong = vec![];
    for (what, make, set, text, fix, mend) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = make(d.path());
        idle_long(&mut m);
        let root = saved(m);
        let out = d.path().join("out");
        let toml = root.join("sdc-project.toml");
        let had = std::fs::read_to_string(&toml).unwrap_or_default();
        let blocks = |text: &str| {
            std::fs::write(&toml, text).unwrap();
            let (_, said) = look(d.path(), &root, Some(&out));
            assert_eq!(said.usage, None, "{what}");
            said.blocks
        };
        let all = blocks(&had);
        let mine: Vec<_> = all.iter().filter(|b| b.sets == [set]).collect();
        let [one] = mine[..] else {
            wrong.push(format!("{what}: {all:#?}"));
            continue;
        };
        let lacks = |text: &str, parts: &[&str]| parts.iter().any(|p| !text.contains(p));
        if lacks(&one.text, &[set, text]) || lacks(&one.fix, fix) {
            wrong.push(format!("{what}: {one:#?}"));
            continue;
        }
        if what.contains("refused") {
            let inputs = root.join("sdc.toml");
            let text = std::fs::read_to_string(&inputs).unwrap();
            std::fs::write(&inputs, text.replace("b/cape.png", "b/cape_2.png")).unwrap();
        }
        let left = blocks(&mend(&had));
        if !left.is_empty() {
            wrong.push(format!("{what}, mended: {left:#?}"));
        }
        if !had.contains("[[groups]]") && !what.contains("refused") {
            let group =
                format!("{had}\n[[groups]]\nname = \"Out\"\nexcluded = true\nsets = [{set:?}]\n");
            let left = blocks(&group);
            if !left.is_empty() {
                wrong.push(format!("{what}, excluded: {left:#?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The run lists it and writes the rest, as the window does. Catches a source that can't be read taken for an output that
/// can't.
#[test]
fn a_source_that_cant_be_read_is_no_block() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::ready_project(d.path(), &["a", "b"]));
    std::fs::write(root.join("g/a.png"), b"").unwrap();
    let (seen, said) = look(d.path(), &root, None);
    assert_eq!((said.usage, said.blocks), (None, vec![]));
    let of = |o: &&engine::inventory::PlannedOutput| o.source.ends_with("a.png");
    let bad = seen.outputs.iter().find(of).unwrap();
    let not_made = matches!(&bad.state, OutputState::NotMade { reason, .. } if !reason.is_empty());
    assert!(not_made, "{bad:?}");
}

/// Note GW1: the engine lists the losers of a set's one detail slot like those of a path, and each has a path of its own.
/// Catches the text and the fix of a shared path.
#[test]
fn two_detail_maps_of_one_set_are_a_block() {
    let d = tempfile::tempdir().unwrap();
    let land = d.path().join("textures/landscape");
    support::colour(&land.join("dirt.png"), 60);
    let maps = ["landscape/dirt_detail.png", "landscape/dirt_detailnorm.png"];
    for map in maps {
        support::flat(&d.path().join("textures").join(map));
    }
    let m = support::opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    let root = saved(m);
    let one = block(d.path(), &root);
    assert_eq!(one.sets, ["landscape/dirt"]);
    has(
        &one.text,
        &["one slot for a detail map and 2", maps[0], maps[1]],
    );
    let fix = format!("no_set = [\"{}\"]", maps[1]);
    has(&one.fix, &["[project] of sdc-project.toml", &fix]);
    let toml = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    let text = text.replacen("[project]", &format!("[project]\n{fix}"), 1);
    std::fs::write(&toml, text).unwrap();
    assert_eq!(look(d.path(), &root, None).1.blocks, []);
}

/// The three runs of a clash of two sets: both in it, `second` excluded, both excluded.
fn runs(m: AppModel, second: &str, both: &[&str]) -> [PathBuf; 3] {
    let root = saved(m);
    let text = std::fs::read_to_string(root.join("sdc-project.toml")).unwrap();
    let beside = |name: &str, out: &[&str]| {
        let at = root.parent().unwrap().join(name).join("textures");
        for e in walkdir::WalkDir::new(&root).into_iter().map(|e| e.unwrap()) {
            let to = at.join(e.path().strip_prefix(&root).unwrap());
            if e.file_type().is_dir() {
                std::fs::create_dir_all(to).unwrap();
            } else {
                std::fs::copy(e.path(), to).unwrap();
            }
        }
        let group =
            format!("{text}\n[[groups]]\nname = \"Out\"\nexcluded = true\nsets = {out:?}\n");
        std::fs::write(at.join("sdc-project.toml"), group).unwrap();
        at
    };
    let one = beside("one", &[second]);
    let none = beside("none", both);
    [root, one, none]
}

/// Windows has one file for both. Catches a comparison by case, an excluded set that is not named, and a clash of two
/// excluded sets that stops the others.
#[test]
fn two_sets_with_one_edid() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened_plain(d.path());
    let leaf = "landscape/leaf";
    for (set, edid) in [(ROCK, "LandscapeRock"), (leaf, "landscaperock")] {
        m.add_cs_block(set, Kind::Txst);
        m.set_cs_edids(set, Kind::Txst, &[edid.into()]);
        // Without a scan the entry of a set on Auto is a block of its own.
        m.set_cs_statics(set, Statics::Always);
    }
    let [both, one, none] = runs(m, leaf, &[ROCK, leaf]);
    let clash = |root: &Path| {
        let (_, said) = look(d.path(), root, None);
        assert_eq!(said.usage, None);
        said.blocks
    };
    let [said] = &clash(&both)[..] else {
        panic!("{:#?}", clash(&both));
    };
    assert_eq!(said.sets.iter().collect::<BTreeSet<_>>().len(), 2);
    has(&said.text, &[ROCK, leaf, "andscaperock"]);
    has(&said.fix, &["edids in [sets.cs_txst]", ROCK, leaf]);
    assert!(!said.text.contains("excluded"), "{said:?}");
    let [said] = &clash(&one)[..] else {
        panic!("{:#?}", clash(&one));
    };
    has(&said.text, &[ROCK, "(landscape/leaf is excluded"]);
    assert_eq!(clash(&none), []);
}

/// An editor ID that is no file name is one set's own fault.
#[test]
fn an_edid_that_is_no_file_name_is_a_block() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened_plain(d.path());
    m.add_cs_block(ROCK, Kind::Mato);
    m.set_cs_edids(ROCK, Kind::Mato, &["Bad:Name".into(), "Fine".into()]);
    let one = block(d.path(), &saved(m));
    assert_eq!(one.sets, [ROCK]);
    has(&one.text, &["Bad:Name"]);
    has(&one.fix, &["edids in [sets.cs_mato]", ROCK]);
}

/// A cancel while one manifest is read: the next is not opened. Catches the two that an Also export reads together, and
/// a folder's own right after its plan.
#[test]
fn a_cancel_in_a_manifest_reads_no_further_one() {
    use std::sync::{Arc, Mutex};
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::also_export::project(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_tick(AlsoTarget::Cm, true);
    let root = saved(m);
    let m = headless(&root, None);
    // Cancelled in the read number `last`, or before the first one for 0.
    let read = |last: Option<usize>| {
        let (cancel, seen) = (CancelToken::default(), Arc::new(Mutex::new(vec![])));
        if last == Some(0) {
            cancel.cancel();
        }
        let hooks = ["PBR", "Vanilla", "CM"].map(|name| {
            let manifest = format!("out/Mod {name}/_sdc/manifest.jsonl");
            let (cancel, seen) = (cancel.clone(), seen.clone());
            engine::publish::on_read(&d.path().join(manifest), move || {
                let mut seen = seen.lock().unwrap();
                seen.push(name);
                if Some(seen.len()) == last {
                    cancel.cancel();
                }
            })
        });
        let done = inspect(&m, &cancel).is_ok();
        drop(hooks);
        let seen = seen.lock().unwrap().clone();
        (done, seen)
    };
    let (done, all) = read(None);
    let pair = all.windows(2).any(|w| w == ["PBR", "Vanilla"]);
    assert!(done && pair && all.contains(&"CM"), "guard: {all:?}");
    for last in 0..=all.len() {
        assert_eq!(read(Some(last)), (false, all[..last].to_vec()), "{all:?}");
    }
}

/// Cancelled while the PBR folder's one due file is read: the DDS source of the project, which the run would look up in the
/// records, opens no manifest any more. Catches a dry run of a folder that starts after its list was cancelled.
#[test]
fn a_cancel_in_an_output_reads_no_further_manifest() {
    use std::sync::{Arc, Mutex};
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::also_export::project(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    crate::file_outcomes::export(&mut m);
    let root = saved(m);
    let pbr = d.path().join("out/Mod PBR");
    let cup = pbr.join("textures/clutter/cup.dds");
    std::fs::copy(&cup, root.join("textures/clutter/plate.dds")).unwrap();
    support::flat_png(&root.join("textures/clutter"), "cup.png", [10, 200, 30]);
    let m = headless(&root, None);
    let read = |cancels: bool| {
        let (cancel, seen) = (CancelToken::default(), Arc::new(Mutex::new(vec![])));
        let hooks = [(&cup, "cup"), (&pbr.join("_sdc/manifest.jsonl"), "records")];
        let hooks = hooks.map(|(path, name)| {
            let (cancel, seen) = (cancel.clone(), seen.clone());
            engine::publish::on_read(path, move || {
                seen.lock().unwrap().push(name);
                if cancels && name == "cup" {
                    cancel.cancel();
                }
            })
        });
        let done = inspect(&m, &cancel).is_ok();
        drop(hooks);
        let seen = seen.lock().unwrap().clone();
        (done, seen)
    };
    let (done, all) = read(false);
    let at = all.iter().position(|name| *name == "cup").unwrap();
    assert!(done && all[at..].contains(&"records"), "guard: {all:?}");
    // The one file's opens and reads end together; no manifest follows them.
    let end = at + all[at..].iter().take_while(|name| **name == "cup").count();
    assert_eq!(read(true), (false, all[..end].to_vec()), "{all:?}");
}

/// With a target mod each folder of a DDS is resolved, which can take long on a share. Catches a token that is asked before
/// the first of them alone.
#[test]
fn the_token_is_asked_before_each_folder_of_a_dds() {
    use std::cell::Cell;
    thread_local!(static LOOKS: Cell<usize> = const { Cell::new(0) });
    let looks = |folders: usize| {
        let d = tempfile::tempdir().unwrap();
        let out = project("export_folder", &d.path().join("out"), "");
        let root = small(d.path(), "", &out);
        for i in 1..folders {
            support::flat(&root.join(format!("textures/a{i}/wall_n.png")));
        }
        protect(&root, &d.path().join("Target"));
        let mut m = headless(&root, None);
        m.before_look = Some(|_| LOOKS.set(LOOKS.get() + 1));
        LOOKS.set(0);
        let seen = inspect(&m, &CancelToken::default()).unwrap();
        assert_eq!((seen.usage, seen.outputs.len()), (None, folders));
        LOOKS.get()
    };
    assert_eq!(looks(4), looks(1) + 3);
}

/// The Vanilla folder's profile names the Vanilla file of another set, which the run leaves out and which is not there,
/// though the PBR one is. The finisher writes no such profile. Catches a look that takes every path of the Vanilla folder
/// for one the run writes.
#[test]
fn a_vanilla_profile_without_its_texture_is_a_block() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::xpmf_export::opened_pbr_dir(d.path());
    let (set, lender) = (crate::xpmf_export::PBR_ID, "pbr/landscape/moss");
    let from = d.path().join("textures/pbr/landscape");
    for (file, subtype) in [("", "pbr_albedo"), ("_normal", "pbr_normal")] {
        std::fs::copy(
            from.join(format!("rock01{file}.png")),
            from.join(format!("moss{file}.png")),
        )
        .unwrap();
        m.set_field(&format!("{lender}{file}.png"), "subtype", json!(subtype));
    }
    idle_long(&mut m);
    m.edit_docs("borrow", None, true, |_, s| {
        s.set_borrow(set, 2, Some(lender));
        s.set_xpmf(set, json!({"shelterFade": 40}).as_object().cloned());
    });
    m.set_also_tick(AlsoTarget::Vanilla, true);
    crate::file_outcomes::export(&mut m);
    let vanilla = m.also_folders()[1].clone();
    let mut copies = walkdir::WalkDir::new(&vanilla)
        .into_iter()
        .map(|e| e.unwrap().into_path());
    let normal = copies.find(|p| p.ends_with("moss_n.dds")).unwrap();
    m.move_to_group(&[lender.into()], GroupTarget::New("Out".into()))
        .unwrap();
    m.set_group_excluded("Out", true).unwrap();
    let root = saved(m);
    let blocks = || {
        let (_, said) = look(d.path(), &root, None);
        assert_eq!(said.usage, None);
        said.blocks
    };
    assert_eq!(blocks(), []);
    std::fs::remove_file(&normal).unwrap();
    let [one] = &blocks()[..] else {
        panic!("{:#?}", blocks());
    };
    assert_eq!(one.sets, [set]);
    has(&one.text, &["XPMF profile", "moss_n.dds", lender]);
    has(&one.fix, &["[[groups]]", lender, "[sets.xpmf]"]);
    // Taken in, the run writes it.
    let toml = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, text.replace("excluded = true", "excluded = false")).unwrap();
    assert_eq!(blocks(), []);
}

#[test]
fn two_sets_with_one_xpmf_file_name() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, other) = crate::xpmf_json::two_sets(d.path());
    for id in [ROCK, &other] {
        let block = json!({ "editorIds": ["MatoC"] });
        let doc = m.sets_doc.as_mut().unwrap();
        doc.set_xpmf(id, block.as_object().cloned());
    }
    let [both, one, none] = runs(m, &other, &[ROCK, &other]);
    let clash = |root: &Path| {
        let (_, said) = look(d.path(), root, None);
        assert_eq!(said.usage, None);
        let of = |b: &Issue| b.text.contains("XPMF");
        said.blocks.into_iter().filter(of).collect::<Vec<_>>()
    };
    let [said] = &clash(&both)[..] else {
        panic!("{:#?}", clash(&both));
    };
    has(&said.text, &["tessalith_rock01.json", ROCK, &other]);
    has(&said.fix, &["remove [sets.xpmf]"]);
    assert_eq!(said.sets.len(), 2);
    let [said] = &clash(&one)[..] else {
        panic!("{:#?}", clash(&one));
    };
    has(&said.text, &[&format!("({other} is excluded")]);
    assert_eq!(clash(&none), []);
}

/// Two textures on one path in the Vanilla folder alone, which no plan of the window compares. Catches a look at the first
/// folder only, and an owner that isn't written and isn't named.
#[test]
fn two_textures_on_one_vanilla_path() {
    let d = tempfile::tempdir().unwrap();
    let plain = d.path().join("mods/Mod/textures/arm/steel.png");
    support::colour(&plain, 60);
    let mut m = crate::also_export::project(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    let root = saved(m);
    let (seen, said) = look(d.path(), &root, None);
    assert_eq!(said.usage, None);
    let [one] = &said.blocks[..] else {
        panic!("{:#?}\n{seen:#?}", said.blocks);
    };
    let want = ["textures/arm/steel", "textures/pbr/arm/steel"];
    assert_eq!(one.sets, want);
    let files = ["textures/arm/steel.png", "textures/pbr/arm/steel.png"];
    has(&one.text, &["Mod Vanilla", files[0], files[1]]);
    has(&one.fix, &["In sdc.toml", "[inputs.\"", "as = \""]);

    // The fix works: the file gets another name.
    let toml = std::fs::read_to_string(root.join("sdc.toml")).unwrap();
    let other = "[inputs.\"textures/arm/steel.png\"]\nas = \"textures/arm/steel_2.png\"\n";
    std::fs::write(root.join("sdc.toml"), format!("{toml}\n{other}")).unwrap();
    assert_eq!(look(d.path(), &root, None).1.blocks, []);

    let mut m = headless(&root, None);
    m.export_mode = None;
    m.move_to_group(&[want[0].into()], GroupTarget::New("Out".into()))
        .unwrap();
    m.set_group_excluded("Out", true).unwrap();
    let root = saved(m);
    std::fs::write(root.join("sdc.toml"), &toml).unwrap();
    let (_, said) = look(d.path(), &root, None);
    let [one] = &said.blocks[..] else {
        panic!("{:#?}", said.blocks);
    };
    has(&one.text, &[files[0], files[1], "not written: excluded"]);
}

/// A borrowed copy where the set's own file goes. Catches a comparison of the outputs alone.
#[test]
fn a_borrowed_copy_on_an_outputs_path_is_a_block() {
    let d = tempfile::tempdir().unwrap();
    let (m, _, copy) = crate::pbr_export::vanilla_borrow(d.path());
    let root = saved(m);
    let (seen, said) = look(d.path(), &root, None);
    assert_eq!(said.blocks, [], "guard");
    let of = |f: &&ObservedFile| f.kind == FileKind::Copy;
    let listed: Vec<_> = seen.json.iter().filter(of).map(|f| &f.path).collect();
    assert_eq!(listed, [&copy], "guard");
    support::flat(&root.join("landscape/leaf_n.png"));
    let (_, said) = look(d.path(), &root, None);
    let [one] = &said.blocks[..] else {
        panic!("{:#?}", said.blocks);
    };
    has(
        &one.text,
        &["leaf_n.dds", "a borrowed copy of", "leaf_n.png"],
    );
    has(
        &one.fix,
        &["In sdc-project.toml", "[sets.borrow]", "remove"],
    );
}

/// Each kind of decision with the `[files]` text that answers it; writing it ends the question. Catches a fix in a form
/// `sdc.toml` doesn't take.
#[test]
fn each_undecided_texture_names_its_answer() {
    let key = "textures/a/room.png";
    let e = "textures/a/room_e.png";
    let rmaos = "textures/a/room_rmaos.png";
    type Paint = fn(&Path);
    let plain: Paint = |p| support::colour(p, 9);
    let half: Paint = support::half_alpha;
    let small: Paint = |p| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let img =
            image::RgbImage::from_fn(3, 3, |x, y| image::Rgb([x as u8 * 80, y as u8 * 80, 9]));
        img.save(p).unwrap();
    };
    for (paint, key, head, entry, said, fix, answer) in [
        (
            plain,
            "textures/mystery_1.png",
            "",
            "",
            "its type is not known",
            "subtype = \"",
            "subtype = \"diffuse\"",
        ),
        (
            half,
            key,
            "",
            "subtype = \"diffuse\"\n",
            "what its alpha means is not known (proposed: \"",
            "alpha.policy = \"",
            "alpha.policy = \"cutout\"",
        ),
        (
            plain,
            e,
            "",
            "subtype = \"cubemap\"\n",
            "six faces, a cross or a strip",
            "subtype = \"<type>\"",
            "subtype = \"diffuse\"",
        ),
        (
            small,
            key,
            "",
            "subtype = \"diffuse\"\n",
            "DIM-SMALL: ",
            "allow = [\"DIM-SMALL\"]",
            "allow = [\"DIM-SMALL\"]",
        ),
        (
            plain,
            rmaos,
            "target = \"vanilla\"\n",
            "subtype = \"rmaos\"\n",
            "CFG-UNAVAILABLE: ",
            "subtype = \"<type>\"",
            "subtype = \"diffuse\"",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Mod");
        paint(&root.join(key));
        let out = project("export_folder", &d.path().join("out"), "");
        std::fs::write(root.join("sdc-project.toml"), out).unwrap();
        let asked = |entry: &str| {
            let text = format!("{head}[files.\"{key}\"]\n{entry}");
            std::fs::write(root.join("sdc.toml"), text).unwrap();
            let (_, checked) = look(d.path(), &root, None);
            assert_eq!(checked.usage, None);
            assert_eq!(checked.blocks, []);
            checked.questions
        };
        let questions = asked(entry);
        let [one] = &questions[..] else {
            panic!("{key} {entry}: {questions:#?}");
        };
        has(&one.text, &[key, said]);
        let place = format!("In sdc.toml, in [files.\"{key}\"], write ");
        has(&one.fix, &[&place, fix, "--accept-questions"]);
        assert_eq!(one.sets.len(), 1, "{one:?}");
        let kept = match entry.contains("subtype") && answer.contains("subtype") {
            true => "",
            false => entry,
        };
        assert_eq!(asked(&format!("{kept}{answer}\n")), [], "{answer}");
    }
}

/// Each PGPatcher pitfall with its key. Catches one fix for all of them.
#[test]
fn each_pitfall_names_its_key() {
    for (set, text, fix) in [
        (
            "match1 = 'landscape\\rock01'\nmatch2 = 'landscape\\other_n'\n",
            "match slots point at different textures",
            "correct match1 to match8",
        ),
        (
            "lock_normal = true\nslot2 = 'textures\\x_n.dds'\n",
            "slot2 overrides the lock",
            "remove slot2 or lock_normal",
        ),
        ("match1 = ''\n", "matches nothing", "set match1"),
        (
            "alphaprop_delete = true\nalphaprop_thresh = 9\n",
            "Delete wins",
            "remove alphaprop_delete",
        ),
        (
            "alphaprop_thresh = 9\n",
            "only changes shapes that already have",
            "set alphaprop_create = true",
        ),
        (
            "match8 = 'landscape\\rock01_s'\n",
            "match8 does not strip _s",
            "match7",
        ),
        (
            "subsurface = true\nsubsurface_foliage = true\n",
            "both on",
            "keep one of subsurface and subsurface_foliage",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::pbr_opened_chosen_decided(d.path());
        idle_long(&mut m);
        let root = saved(m);
        let toml = root.join("sdc-project.toml");
        let had = std::fs::read_to_string(&toml).unwrap();
        assert!(!had.contains("[[sets]]"), "guard: {had}");
        std::fs::write(&toml, format!("{had}\n[[sets]]\nid = \"{ROCK}\"\n{set}")).unwrap();
        let (_, said) = look(d.path(), &root, None);
        assert_eq!(said.usage, None);
        let one = said.questions.iter().find(|q| q.text.contains(text));
        let one = one.unwrap_or_else(|| panic!("no {text:?} in {said:#?}"));
        assert_eq!(one.sets, [ROCK]);
        let place = format!("In sdc-project.toml, in the [[sets]] table with id = \"{ROCK}\"");
        has(&one.fix, &[&place, fix, "--accept-questions"]);
    }
}

/// Each kind of JSON file and the borrowed copy: its set, its state and the hash of the bytes on disk. Catches a kind that
/// is left out, a hash of another read than the state's, and the Vanilla folder's profile left out.
#[test]
fn every_file_of_the_finishers_is_looked_at() {
    for case in crate::file_outcomes::CASES {
        let d = tempfile::tempdir().unwrap();
        let mut m = (case.open)(d.path());
        idle_long(&mut m);
        m.open_review();
        let path = (case.path)(&m);
        let file = |m: &AppModel| {
            let before = disk(d.path());
            let seen = inspect(m, &CancelToken::default()).unwrap().json;
            assert_eq!(disk(d.path()), before);
            let here: Vec<_> = seen.iter().filter(|f| f.path == path).collect();
            let [one] = here[..] else {
                panic!("{:?} {}: {seen:#?}", case.kind, path.display());
            };
            assert_eq!((one.kind, one.set.as_deref()), (case.kind, case.set));
            (one.state, one.sha256.clone())
        };
        assert_eq!(file(&m), (DiskState::New, None), "{:?}", case.kind);
        crate::file_outcomes::export(&mut m);
        let hash = |p: &Path| Some(sha256_hex(&std::fs::read(p).unwrap()));
        assert_eq!(file(&m), (DiskState::Ours, hash(&path)), "{:?}", case.kind);
        std::fs::write(&path, b"mine").unwrap();
        assert_eq!(file(&m), (DiskState::Edited, hash(&path)));
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert_eq!(file(&m), (DiskState::Unreadable, None));
        // The write there fails, where a file that only can't be read is kept.
        let blocked = |m: &AppModel, at: &Path, what: &str| {
            let at = own(at).display().to_string();
            let (_, mut said) = look_at(d.path(), m);
            for b in &mut said.blocks {
                b.text = b.text.replace('/', "\\");
                b.fix = b.fix.replace('/', "\\");
            }
            let mine = said.blocks.iter().filter(|b| b.text.contains(&at));
            let [one] = mine.collect::<Vec<_>>()[..] else {
                panic!("{:?}: {:#?}", case.kind, said.blocks);
            };
            has(&one.text, &[what]);
            has(&one.fix, &["Move or rename", &at, "-o, or export_folder"]);
            assert_eq!(one.sets, Vec::from_iter(case.set), "{one:?}");
        };
        blocked(&m, &path, "is a folder");
        std::fs::remove_dir(&path).unwrap();
        let blocks = |m: &AppModel| look_at(d.path(), m).1.blocks;
        let free = blocks(&m);
        assert!(free.iter().all(|b| !b.text.contains("is a folder")));
        dir_link(&path, d.path());
        assert_eq!(file(&m), (DiskState::Link, None));
        assert_eq!(blocks(&m), free);
        if matches!(
            case.kind,
            FileKind::PgPatcher | FileKind::CsPbr | FileKind::Xpmf
        ) {
            std::fs::remove_dir(&path).unwrap();
            let folder = path.parent().unwrap();
            std::fs::remove_dir_all(folder).unwrap();
            std::fs::write(folder, b"").unwrap();
            blocked(&m, folder, "is not a folder");
        }
    }
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::xpmf_export::opened(d.path());
    crate::xpmf_export::set_block(&mut m, Some(json!({})));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    m.open_review();
    let seen = look_at(d.path(), &m).0.json;
    let xpmf = seen.iter().filter(|f| f.kind == FileKind::Xpmf);
    let folders = m.also_folders();
    let at: Vec<_> = xpmf.map(|f| f.path.starts_with(&folders[1])).collect();
    assert_eq!(at, [false, true], "{seen:#?}");
}

/// A project whose packed normal of an earlier export has lost its texture and its record, so only the manifest names it,
/// and the JSON of that normal. `sets`: more of `sdc-project.toml`.
pub(crate) fn lost_hair(d: &Path, sets: &str) -> (PathBuf, PathBuf) {
    let mut m = crate::hair_json::project(d, true);
    crate::file_outcomes::export(&mut m);
    let root = saved(m);
    let json = d.join("export/textures/hair/x_n.json");
    assert!(json.is_file(), "guard");
    std::fs::remove_file(root.join("_sdc/generated.json")).unwrap();
    let text = project("export_folder", &d.join("export"), "") + sets;
    std::fs::write(root.join("sdc-project.toml"), text).unwrap();
    for file in ["x.png", "x_n.png", "x_flow.png"] {
        std::fs::remove_file(root.join("hair").join(file)).unwrap();
    }
    support::flat(&root.join("hair/y_n.png"));
    (root, json)
}

/// Two editor IDs, whose files are looked at before the hair.
const TWO_EDIDS: &str =
    "\n[[sets]]\nid = \"hair/y\"\n[sets.cs_txst]\nedids = [\"A\", \"B\"]\nstatics = \"always\"\n";

/// The export writes the JSON of a normal that only the manifest names.
#[test]
fn a_hair_json_only_the_manifest_names_is_looked_at() {
    let d = tempfile::tempdir().unwrap();
    let (root, json) = lost_hair(d.path(), "");
    let (seen, _) = look(d.path(), &root, None);
    let hair: Vec<_> = seen
        .json
        .iter()
        .filter(|f| f.kind == FileKind::Hair)
        .collect();
    let [one] = hair[..] else {
        panic!("{seen:#?}");
    };
    assert_eq!((&one.path, one.state), (&json, DiskState::Edited));
    // An ordinary normal in its place has none.
    support::bc1_dds(&json.with_extension("dds"));
    let (seen, _) = look(d.path(), &root, None);
    assert!(seen.json.iter().all(|f| f.kind != FileKind::Hair));
}

/// A table in another spelling is applied after the one of the file's own name, so an answer beside it changes nothing.
/// Catches a fix that names the table by the texture's key.
#[test]
fn an_answer_goes_to_the_table_that_decides() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"textures/a/room_e.png\"]\nsubtype = \"cubemap\"\nallow = [\"DIM-NPOT\"]\n";
    let root = small(d.path(), toml, "");
    support::colour(&root.join("textures/a/Room_e.png"), 9);
    let out = d.path().join("out");
    let (_, said) = look(d.path(), &root, Some(&out));
    let [one] = &said.questions[..] else {
        panic!("{said:#?}");
    };
    has(&one.text, &["textures/a/Room_e.png"]);
    has(
        &one.fix,
        &["[files.\"textures/a/room_e.png\"]", "subtype = \"<type>\""],
    );
    let answer = toml.replace("cubemap", "diffuse");
    std::fs::write(root.join("sdc.toml"), answer).unwrap();
    assert_eq!(look(d.path(), &root, Some(&out)).1.questions, []);
}

/// An acknowledgement joins those the table has. Catches an `allow` that drops them, so that their question comes back.
#[test]
fn an_acknowledgement_keeps_the_others() {
    let d = tempfile::tempdir().unwrap();
    let head = "[files.\"textures/a/room.png\"]\nsubtype = \"diffuse\"\n";
    let root = small(d.path(), &format!("{head}allow = [\"DIM-NPOT\"]\n"), "");
    let img = image::RgbImage::from_fn(3, 3, |x, y| image::Rgb([x as u8 * 80, y as u8 * 80, 9]));
    img.save(root.join("textures/a/room.png")).unwrap();
    let out = d.path().join("out");
    let (_, said) = look(d.path(), &root, Some(&out));
    let [one] = &said.questions[..] else {
        panic!("{said:#?}");
    };
    let allow = "allow = [\"DIM-NPOT\", \"DIM-SMALL\"]";
    has(&one.fix, &[allow]);
    std::fs::write(root.join("sdc.toml"), format!("{head}{allow}\n")).unwrap();
    assert_eq!(look(d.path(), &root, Some(&out)).1.questions, []);
}

/// `σ` and `ς` are two editor IDs and one path. Catches the remedy of a borrowed copy for a file nobody borrows.
#[test]
fn two_json_files_on_one_path_name_their_own_key() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_ready(d.path());
    for (set, edid) in [(ROCK, "σ"), ("landscape/leaf", "ς")] {
        m.add_cs_block(set, Kind::Txst);
        m.set_cs_edids(set, Kind::Txst, &[edid.into()]);
        m.set_cs_statics(set, Statics::Always);
    }
    let root = saved(m);
    let one = block(d.path(), &root);
    assert_eq!(BTreeSet::from_iter(&one.sets).len(), 2, "{one:?}");
    has(
        &one.fix,
        &["edids in [sets.cs_txst]", ROCK, "landscape/leaf"],
    );
    assert!(!one.fix.contains("[sets.borrow]"), "{one:?}");
    let toml = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, text.replace('ς', "other")).unwrap();
    assert_eq!(look(d.path(), &root, None).1.blocks, []);
}

/// The CS block gives the entry its glint, so `glint_on` beside it changes nothing. Catches a fix that names it.
#[test]
fn a_glint_clash_names_the_key_that_decides() {
    for in_block in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::pbr_ready(d.path());
        m.set_json_value(ROCK, "hair", Some(json!(true)));
        if in_block {
            m.add_cs_block(ROCK, Kind::Txst);
            m.set_cs_statics(ROCK, Statics::Always);
            m.set_cs_value(
                ROCK,
                Kind::Txst,
                "glintParameters.enabled",
                Some(json!(true)),
            );
        } else {
            m.set_json_value(ROCK, "glint_on", Some(json!(true)));
        }
        let root = saved(m);
        let one = block(d.path(), &root);
        let named = one
            .fix
            .contains("glintParameters.enabled = false in [sets.cs_txst]");
        assert_eq!(named, in_block, "{one:?}");
        assert_eq!(one.fix.contains("glint_on = false"), !in_block, "{one:?}");
        let toml = root.join("sdc-project.toml");
        let mut doc: toml::Table = std::fs::read_to_string(&toml).unwrap().parse().unwrap();
        let sets = doc["sets"].as_array_mut().unwrap();
        let set = sets.iter_mut().find(|s| s["id"].as_str() == Some(ROCK));
        let set = set.unwrap().as_table_mut().unwrap();
        if in_block {
            let glint = toml::toml! { enabled = false };
            let block = set["cs_txst"].as_table_mut().unwrap();
            block.insert("glintParameters".into(), glint.into());
        } else {
            set.insert("glint_on".into(), false.into());
        }
        std::fs::write(&toml, doc.to_string()).unwrap();
        assert_eq!(look(d.path(), &root, None).1.blocks, []);
    }
}

/// The work of a look and its check over `n` sets, with a profile each or none: ids folded, two for a comparison.
fn folds(n: usize, xpmf: bool) -> u64 {
    use std::fmt::Write;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("mods/Mod");
    let mut sets = String::new();
    let px = image::RgbImage::from_fn(4, 4, |x, y| image::Rgb([x as u8 * 60, y as u8 * 60, 9]));
    std::fs::create_dir_all(root.join("textures/landscape")).unwrap();
    for i in 0..n {
        let id = format!("textures/landscape/r{i:04}");
        px.save(root.join(format!("{id}.png"))).unwrap();
        writeln!(sets, "[[sets]]\nid = \"{id}\"\nshader = \"landscape\"").unwrap();
        if xpmf {
            writeln!(sets, "[sets.xpmf]\neditorIds = [\"R{i}\"]").unwrap();
        }
    }
    let toml = "[files.\"textures/landscape/*\"]\nsubtype = \"diffuse\"\nallow = [\"DIM-SMALL\"]\n";
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    std::fs::write(root.join("sdc-project.toml"), sets).unwrap();
    let m = headless(&root, Some(&d.path().join("out")));
    let before = engine::sets::id_folds();
    let seen = inspect(&m, &CancelToken::default()).unwrap();
    let said = check(&m, &seen);
    let folds = engine::sets::id_folds() - before;
    assert_eq!(
        (said.usage, &said.blocks[..], seen.outputs.len()),
        (None, &[][..], n)
    );
    let profiles = seen.json.iter().filter(|f| f.kind == FileKind::Xpmf);
    assert_eq!(profiles.count(), if xpmf { n } else { 0 });
    folds
}

/// The check asks each set a fixed number of questions. Catches a search through every set for every set.
#[test]
fn the_check_of_many_sets_is_linear() {
    for xpmf in [false, true] {
        let (few, many) = (folds(100, xpmf), folds(1_000, xpmf));
        eprintln!("xpmf {xpmf}: {few} folds at 100 sets, {many} at 1,000");
        assert!(
            many <= few * 11,
            "xpmf {xpmf}: {few} at 100, {many} at 1,000"
        );
    }
}

/// Named and left alone: they change neither the blocks nor the questions.
#[test]
fn waiting_edits_and_mesh_drafts_are_named() {
    use sdc_gui::crash_log::write_recovery_one;
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let (toml, project) = (root.join("sdc.toml"), root.join("sdc-project.toml"));
    let text = std::fs::read_to_string(&toml).unwrap();
    let (edits, _) = write_recovery_one(&toml, &format!("{text}# not saved\n")).unwrap();
    // An export reads past this key, and a backup that has it too holds nothing new.
    let same = std::fs::read_to_string(&project).unwrap() + "\n[[sets]]\nid = \"b\"\nmade_up = 1\n";
    std::fs::write(&project, &same).unwrap();
    // The two newest hold nothing the window would restore, and the one before them does.
    write_recovery_one(&project, &format!("{same}shader = \"pbr\" # mine\n")).unwrap();
    write_recovery_one(&project, &same).unwrap();
    write_recovery_one(&project, &format!("{same}# a comment\n")).unwrap();
    // Each one moved the one before it to another name.
    let files = std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().path());
    let mut mine = files.filter(|p| {
        let text = std::fs::read_to_string(p).unwrap_or_default();
        text.contains("# mine")
    });
    let older = mine.next().unwrap();
    let nif = root.join("_sdc/nif-edits/meshes/deep/a.nif.sdc-nifedit.toml");
    std::fs::create_dir_all(nif.parent().unwrap()).unwrap();
    std::fs::write(&nif, b"x = 1\n").unwrap();
    std::fs::write(nif.with_file_name("a.txt"), b"").unwrap();
    let (_, said) = look(d.path(), &root, None);
    assert_eq!(said.recovery, [edits.clone(), older.clone()]);
    std::fs::remove_file(older).unwrap();
    let left = look(d.path(), &root, None).1.recovery;
    assert_eq!(left, std::slice::from_ref(&edits));
    assert_eq!(said.nif_drafts, [nif]);
    assert_eq!((said.usage, said.blocks), (None, vec![]));
    assert_eq!(said.recovery_unread, Vec::<PathBuf>::new());
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let m = headless(&root, None);
        let before = disk(d.path());
        let mut alone = std::fs::File::options();
        let held = alone.read(true).share_mode(0).open(&edits).unwrap();
        let seen = inspect(&m, &CancelToken::default()).unwrap();
        let said = check(&m, &seen);
        drop(held);
        assert_eq!(disk(d.path()), before);
        assert_eq!(said.recovery_unread, [edits]);
    }
}

/// What Problems keeps as intended is answered: a pitfall, and one whose sentence is no longer the one marked asks again.
/// Catches a question that only `--accept-questions` ends.
#[test]
fn a_pitfall_marked_as_intended_is_no_question() {
    use sdc_gui::model::bottom::problems;
    let asked = |d: &Path, root: &Path| -> Vec<String> {
        let (_, said) = look(d, root, None);
        assert_eq!(said.usage, None);
        let of_rock = said.questions.iter().filter(|q| q.sets == [ROCK]);
        of_rock.map(|q| q.text.clone()).collect()
    };
    for (on, sentence) in [
        (
            [
                ("alphaprop_delete", json!(true)),
                ("alphaprop_thresh", json!(10)),
            ],
            "Delete wins; the other alpha keys of this entry do nothing",
        ),
        (
            [
                ("subsurface", json!(true)),
                ("subsurface_foliage", json!(true)),
            ],
            "subsurface and subsurface_foliage are both on; pick Standard or Foliage",
        ),
    ] {
        for marked in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let mut m = support::pbr_ready(d.path());
            for (key, value) in &on {
                m.set_json_value(ROCK, key, Some(value.clone()));
            }
            idle_long(&mut m);
            let rows = problems(&m);
            let row = rows.iter().find(|p| p.text.ends_with(sentence));
            let mark = row.expect("guard: the row").mark.clone().unwrap();
            if marked {
                m.mark_intended(mark, true, "row");
            }
            let root = saved(m);
            let said = asked(d.path(), &root);
            if !marked {
                assert_eq!(said, [format!("{ROCK}: {sentence}")]);
                continue;
            }
            assert_eq!(said, [""; 0], "{sentence}");
            if on[0].0 == "alphaprop_delete" {
                let toml = root.join("sdc-project.toml");
                let had = std::fs::read_to_string(&toml).unwrap();
                let now = had.replace("alphaprop_delete = true\n", "");
                assert_ne!(had, now, "guard");
                std::fs::write(&toml, now).unwrap();
                let said = asked(d.path(), &root);
                assert!(
                    matches!(&said[..], [one] if one.contains("alphaprop_create") || one.contains("NiAlphaProperty")),
                    "{said:?}"
                );
            }
        }
    }
}

/// A backup that holds only what the app chose by itself since: the window offers it, since it looks before it plans.
/// Catches a comparison with the text as the plan changed it.
#[test]
fn a_backup_of_automatic_choices_is_named() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    support::flat(&root.join("a/rock_n.png"));
    let toml = root.join("sdc.toml");
    std::fs::write(&toml, "").unwrap();
    let out = d.path().join("out");
    let m = headless(&root, Some(&out));
    let chosen = m.project.as_ref().unwrap().text();
    assert!(!m.choices_made().is_empty() && !chosen.is_empty(), "guard");
    let (edits, _) = sdc_gui::crash_log::write_recovery_one(&toml, &chosen).unwrap();
    let (_, said) = look(d.path(), &root, Some(&out));
    assert_eq!(said.recovery, [edits]);
}

/// Catches a database of another version read as none, and one that is dated by the clock.
#[test]
fn the_scan_says_where_it_is_from() {
    let d = tempfile::tempdir().unwrap();
    let mut m = headless(&small(d.path(), "", ""), Some(&d.path().join("out")));
    let db = d.path().join("scan.db");
    m.scan_db = Some(db.clone());
    // Beside the database SQLite may leave its two side files.
    let scan = |m: &AppModel| look_at(&d.path().join("mods"), m).1.scan;
    assert_eq!(scan(&m), ScanState::None);
    drop(modscan::store::Store::open(&db).unwrap());
    let day = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    let date = || {
        let f = std::fs::File::options().write(true).open(&db).unwrap();
        f.set_modified(day).unwrap();
    };
    date();
    let modified = "1970-01-02T00:00:00.000Z".to_string();
    assert_eq!(scan(&m), ScanState::From { modified });
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute_batch("PRAGMA user_version = 1").unwrap();
    drop(c);
    assert_eq!(scan(&m), ScanState::OtherVersion);
}

/// A cancel ends the look; the command then has nothing to list.
#[test]
fn a_cancel_ends_the_look() {
    let d = tempfile::tempdir().unwrap();
    let m = headless(&small(d.path(), "", ""), Some(&d.path().join("out")));
    let cancel = CancelToken::default();
    cancel.cancel();
    let before = disk(d.path());
    assert!(inspect(&m, &cancel).is_err());
    assert_eq!(disk(d.path()), before);
}

/// Cancelled between two files: the next one is not read, whatever it is for. Cancelled after the last one: the look still
/// fails. Catches a loop that asks only before it starts, one that reads the hair normals to the end, and a look that ends
/// well because nothing was left to read.
#[test]
fn a_cancel_during_the_look_reads_no_further_file() {
    use sdc_gui::model::{hot_calls, Hot};
    use std::cell::Cell;
    thread_local! {
        static LOOKS: Cell<usize> = const { Cell::new(0) };
        static LAST: Cell<usize> = const { Cell::new(0) };
        // The first look behind the hair normal, and the normals read before the run.
        static BEHIND: Cell<usize> = const { Cell::new(0) };
        static HAD: Cell<u64> = const { Cell::new(0) };
    }
    let d = tempfile::tempdir().unwrap();
    let (root, _) = lost_hair(d.path(), TWO_EDIDS);
    // Where the look ends when it is cancelled before its file last, and the hair normals it has read by then.
    let run = |last: usize| {
        let mut m = headless(&root, None);
        m.before_look = Some(|m| {
            LOOKS.set(LOOKS.get() + 1);
            if BEHIND.get() == 0 && hot_calls(Hot::HairFileReads) > HAD.get() {
                BEHIND.set(LOOKS.get());
            }
            if LOOKS.get() == LAST.get() {
                m.export_mode.as_ref().unwrap().cancel.cancel();
            }
        });
        LOOKS.set(0);
        LAST.set(last);
        let cancel = m.export_mode.as_ref().unwrap().cancel.clone();
        let normals = hot_calls(Hot::HairFileReads);
        HAD.set(normals);
        let done = inspect(&m, &cancel);
        (
            done.map(|seen| seen.json.len()).ok(),
            LOOKS.get(),
            hot_calls(Hot::HairFileReads) - normals,
            m,
        )
    };
    let (files, all, normals, m) = run(0);
    // The two editor IDs and the normal's JSON.
    assert_eq!((files, normals), (Some(3), 1), "guard");
    assert!(all > 3 + 1, "one look behind the last file: {all}");
    let behind = BEHIND.get();
    assert!((3..all).contains(&behind), "guard: {behind} of {all}");
    let nif = root.join("_sdc/nif-edits/a.nif.sdc-nifedit.toml");
    std::fs::create_dir_all(nif.parent().unwrap()).unwrap();
    std::fs::write(&nif, b"x = 1\n").unwrap();
    assert_eq!(check(&m, &Inspected::default()).nif_drafts, [nif]);
    for last in 1..=all {
        let (done, looks, normals, m) = run(last);
        assert_eq!((done, looks), (None, last));
        assert_eq!(normals, u64::from(last >= behind), "{last} of {all}");
        assert_eq!(
            check(&m, &Inspected::default()).nif_drafts,
            Vec::<PathBuf>::new()
        );
    }
}

/// The hair normals are known by the records of the folder. Catches records that can't be read taken for none.
#[test]
fn hair_without_readable_records_is_a_block() {
    let d = tempfile::tempdir().unwrap();
    let (root, _) = lost_hair(d.path(), TWO_EDIDS);
    let mut m = headless(&root, None);
    // After the engine's own look, which reads the same file.
    m.before_look = Some(|m| {
        let records = m.output_root().join("textures/_sdc/manifest.jsonl");
        if records.is_file() {
            std::fs::remove_file(&records).unwrap();
            std::fs::create_dir(&records).unwrap();
        }
    });
    let seen = inspect(&m, &CancelToken::default()).unwrap();
    let said = check(&m, &seen);
    let [one] = &said.blocks[..] else {
        panic!("{said:#?}");
    };
    has(&one.text, &["manifest.jsonl"]);
    has(&one.fix, &["-o, or export_folder"]);
}

/// The editor IDs of `[sets.cs_txst]` below a folder named as the material objects' own (D345). Catches a fix that names
/// `[sets.cs_mato]` for any part of the path.
#[test]
fn a_folder_named_as_the_material_objects_above_changes_no_fix() {
    for (kind, table) in [
        (Kind::Txst, "[sets.cs_txst]"),
        (Kind::Mato, "[sets.cs_mato]"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::pbr_ready(d.path());
        for (set, edid) in [(ROCK, "σ"), ("landscape/leaf", "ς")] {
            m.add_cs_block(set, kind);
            m.set_cs_edids(set, kind, &[edid.into()]);
            m.set_cs_statics(set, Statics::Always);
        }
        let out = d.path().join("PBRMaterialObjects/out");
        let (_, said) = look(d.path(), &saved(m), Some(&out));
        let [one] = &said.blocks[..] else {
            panic!("{said:#?}");
        };
        has(&one.fix, &[&format!("edids in {table}")]);
    }
}

/// The items gone past, and the set ids folded, to say why each of `n` refused packs has no PGPatcher entry.
fn refused_looks(n: usize) -> (u64, u64) {
    let d = tempfile::tempdir().unwrap();
    let ids: Vec<String> = (0..n).map(|i| format!("textures/b/c{i:02}")).collect();
    let half = image::GrayImage::from_fn(64, 32, |x, _| image::Luma([x as u8 * 4]));
    std::fs::create_dir_all(d.path().join("textures/b")).unwrap();
    for id in &ids {
        half.save(d.path().join(format!("{id}_ao.png"))).unwrap();
    }
    let tails: &[&str] = &["", "_n", "_roughness"];
    let sets: Vec<(&str, &[&str], &str)> = ids.iter().map(|id| (&id[..], tails, "")).collect();
    let root = saved(crate::slot_links::cape_project(d.path(), &sets));
    let m = headless(&root, Some(&d.path().join("out")));
    let before = (key_looks(), engine::sets::id_folds());
    let seen = inspect(&m, &CancelToken::default()).unwrap();
    let looks = (key_looks() - before.0, engine::sets::id_folds() - before.1);
    let said = |i: &&Issue| i.text.contains("different aspect ratios");
    assert_eq!(
        seen.refused.iter().filter(said).count(),
        n,
        "{:#?}",
        seen.refused
    );
    looks
}

/// D344. Catches a walk through all items for each refused pack.
#[test]
fn the_reasons_of_many_refused_packs_are_found_at_once() {
    let (few, many) = (refused_looks(20), refused_looks(40));
    eprintln!("(items, folds): {few:?} at 20 refused packs, {many:?} at 40");
    assert!(few.0 > 0 && few.1 > 0, "nothing counted: {few:?}");
    assert!(
        many.0 <= few.0 * 2 && many.1 <= few.1 * 2,
        "{few:?} at 20, {many:?} at 40"
    );
}

/// The lists of owners built for one XPMF file name that `n` sets share.
fn owner_lists_of(n: usize) -> u64 {
    use std::fmt::Write;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("mods/Mod");
    let px = image::RgbImage::from_fn(4, 4, |x, y| image::Rgb([x as u8 * 60, y as u8 * 60, 9]));
    let mut sets = String::new();
    for i in 0..n {
        let id = format!("textures/landscape/d{i:02}/rock");
        std::fs::create_dir_all(root.join(format!("textures/landscape/d{i:02}"))).unwrap();
        px.save(root.join(format!("{id}.png"))).unwrap();
        writeln!(sets, "[[sets]]\nid = \"{id}\"\nshader = \"landscape\"").unwrap();
        writeln!(sets, "[sets.xpmf]\neditorIds = [\"R{i}\"]").unwrap();
    }
    let toml =
        "[files.\"textures/landscape/**\"]\nsubtype = \"diffuse\"\nallow = [\"DIM-SMALL\"]\n";
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    std::fs::write(root.join("sdc-project.toml"), sets).unwrap();
    let m = headless(&root, Some(&d.path().join("out")));
    let before = owner_lists();
    let seen = inspect(&m, &CancelToken::default()).unwrap();
    let lists = owner_lists() - before;
    let said = check(&m, &seen);
    let [clash] = &said.blocks[..] else {
        panic!("{:#?}", said.blocks);
    };
    assert_eq!(clash.sets.len(), n, "{clash:?}");
    lists
}

/// D344. Catches the list built again for each set that shares the name.
#[test]
fn the_owners_of_a_shared_xpmf_name_are_listed_once() {
    let (few, many) = (owner_lists_of(20), owner_lists_of(40));
    assert_eq!((few, many), (1, 1));
}

/// PX31: the inventory holds what Review lists, here a flow map added beside a blocked model-space normal, which only the
/// run puts on disk.
#[test]
fn a_hair_json_the_run_gives_a_flow_map_is_looked_at() {
    let d = tempfile::tempdir().unwrap();
    let root = crate::hair_json::blocked_msn_with_a_new_flow(d.path());
    let (seen, _) = look(d.path(), &root, Some(&d.path().join("export")));
    let hair = seen.json.iter().filter(|f| f.kind == FileKind::Hair);
    assert_eq!(hair.count(), 1, "{seen:#?}");
}

/// A removed set's JSON is gone and its DDS is another program's: the export writes none, so none is looked at.
#[test]
fn a_hair_json_beside_a_foreign_normal_of_a_removed_set_is_not_looked_at() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::hair_json::project(d.path(), true);
    crate::file_outcomes::export(&mut m);
    let root = saved(m);
    let json = d.path().join("export/textures/hair/x_n.json");
    std::fs::remove_file(&json).unwrap();
    std::fs::write(json.with_extension("dds"), b"another program's").unwrap();
    for file in ["x.png", "x_n.png", "x_flow.png"] {
        std::fs::remove_file(root.join("hair").join(file)).unwrap();
    }
    support::flat(&root.join("hair/y_n.png"));
    let (seen, _) = look(d.path(), &root, Some(&d.path().join("export")));
    let hair = seen.json.iter().filter(|f| f.kind == FileKind::Hair);
    assert_eq!(hair.count(), 0, "{seen:#?}");
}
