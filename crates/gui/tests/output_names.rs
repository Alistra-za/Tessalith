//! M6 Track F3b Task 2: a set's outputs take a new base name (`output_name`), and a PBR set on CS renames through
//! its PGPatcher `rename` key (spec §3).
use crate::support;
use engine::config::Target;
use engine::sets::OutputKey;
use sdc_gui::model::sets::*;
use sdc_gui::model::AppModel;
use serde_json::json;
use std::path::PathBuf;
use support::idle;
use support::*;

fn key_of(m: &AppModel, name: &str) -> String {
    m.items
        .iter()
        .find(|i| i.name == name)
        .unwrap_or_else(|| panic!("no item {name}"))
        .key
        .clone()
}

fn output_of(m: &AppModel, name: &str) -> String {
    let it = m.items.iter().find(|i| i.name == name).unwrap();
    it.job
        .as_ref()
        .unwrap()
        .output
        .to_string_lossy()
        .replace('\\', "/")
}

fn entry(m: &AppModel, id: &str) -> sdc_gui::sets_doc::SetEntry {
    m.sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|&e| engine::sets::same_id(&e.id, id))
        .cloned()
        .unwrap_or_else(|| panic!("no entry {id}"))
}

#[test]
fn an_output_name_renames_a_plain_set_on_cs() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    seed_output_name(&mut m, "landscape/leaf", "maple");
    assert_eq!(
        entry(&m, "landscape/leaf").output_name.as_deref(),
        Some("maple")
    );
    assert_eq!(
        engine_inputs(&m)
            .1
            .get(&OutputKey::File(key_of(&m, "leaf.png"))),
        Some(&PathBuf::from("textures/landscape/maple.dds"))
    );
    assert!(output_of(&m, "leaf.png").ends_with("export/textures/landscape/maple.dds"));
    assert!(d.path().join("textures/landscape/leaf.png").exists());
    // One step back restores the mirrored name.
    m.undo();
    idle(&mut m);
    assert!(output_of(&m, "leaf.png").ends_with("export/textures/landscape/leaf.dds"));
}

#[test]
fn every_member_keeps_its_suffix_on_vanilla() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_target(Target::Vanilla);
    idle(&mut m);
    seed_output_name(&mut m, "landscape/rock01", "boulder");
    assert!(output_of(&m, "rock01.png").ends_with("export/textures/landscape/boulder.dds"));
    assert!(output_of(&m, "rock01_normal.png").ends_with("export/textures/landscape/boulder_n.dds"));
    // Planning again changes nothing: the name is applied to its own result idempotently.
    let before = engine_inputs(&m).1;
    m.replan();
    idle(&mut m);
    assert_eq!(engine_inputs(&m).1, before);
    // Clearing restores the mirrored names.
    m.set_output_name("landscape/rock01", None).unwrap();
    idle(&mut m);
    assert_eq!(entry(&m, "landscape/rock01").output_name, None);
    assert!(output_of(&m, "rock01.png").ends_with("export/textures/landscape/rock01.dds"));
}

/// Note HS2 pin (final review Issue 1): a PBR set's packed output keeps its item key and `[files]` key whatever
/// output path it has: the explicit `textures/pbr/…` path the prefix gives, and that path under a new name. A fill
/// set on the item reaches the job, and the key is not reported unmatched.
#[test]
fn a_fill_on_a_renamed_pbr_sets_packed_output_reaches_the_engine() {
    use engine::config::RawMap;
    use engine::pack::ChannelSource;
    const PACKED: &str = "landscape/rock01_rmaos";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    idle(&mut m);
    m.set_pack_fill(PACKED, RawMap::Metallic, Some(200));
    idle(&mut m);
    for (rename, out) in [
        (None, "export/textures/pbr/landscape/rock01_rmaos.dds"),
        (
            Some("steel"),
            "export/textures/pbr/landscape/steel_rmaos.dds",
        ),
    ] {
        if let Some(n) = rename {
            m.set_output_name("landscape/rock01", Some(n)).unwrap();
            idle(&mut m);
        }
        let job = m
            .item(PACKED)
            .unwrap_or_else(|| panic!("no item {PACKED}"))
            .job
            .clone()
            .unwrap();
        let written = job.output.to_string_lossy().replace('\\', "/");
        assert!(written.ends_with(out), "{written}");
        assert_eq!(
            job.pack.as_ref().unwrap().channels[1],
            ChannelSource::Fill {
                role: RawMap::Metallic,
                code: 200
            },
            "{out}"
        );
        assert!(m.unmatched_keys.is_empty(), "{:?}", m.unmatched_keys);
    }
}

#[test]
fn a_pbr_set_on_cs_renames_through_pgpatcher_rename() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    idle(&mut m);
    m.set_output_name("landscape/rock01", Some("steel"))
        .unwrap();
    idle(&mut m);
    let e = entry(&m, "landscape/rock01");
    assert_eq!(e.output_name, None);
    assert_eq!(e.settings.get("rename"), Some(&serde_json::json!("steel")));
    let (_, paths) = engine_inputs(&m);
    assert_eq!(
        paths.get(&OutputKey::File(key_of(&m, "rock01.png"))),
        Some(&PathBuf::from("textures/pbr/landscape/steel.dds"))
    );
    assert_eq!(
        paths.get(&OutputKey::Packed {
            set: "landscape/rock01".into(),
            suffix: "rmaos".into()
        }),
        Some(&PathBuf::from("textures/pbr/landscape/steel_rmaos.dds"))
    );
    m.set_output_name("landscape/rock01", None).unwrap();
    idle(&mut m);
    assert_eq!(entry(&m, "landscape/rock01").settings.get("rename"), None);
}

#[test]
fn output_names_windows_cannot_use_or_that_end_in_a_suffix_are_refused() {
    for bad in [
        "wall_n", "x_rmaos", "CON", "com1.tga", "a/b", "a\\b", "x.", "x ", "x?y", "..",
    ] {
        assert!(check_output_name(bad).is_err(), "{bad}");
    }
    for good in ["steel", "iron_plate", "Boulder 02", "n"] {
        assert!(check_output_name(good).is_ok(), "{good}");
    }
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert!(m.set_output_name("landscape/leaf", Some("leaf_n")).is_err());
    assert_eq!(entry_or_none(&m, "landscape/leaf"), None);
    // HJ1: a valid name on a vanilla set is refused too, with the rule's text.
    assert_eq!(
        m.set_output_name("landscape/leaf", Some("maple")),
        Err("output names are for PGPatcher PBR sets".to_string())
    );
    assert_eq!(entry_or_none(&m, "landscape/leaf"), None);
}

fn entry_or_none(m: &AppModel, id: &str) -> Option<String> {
    m.sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|&e| engine::sets::same_id(&e.id, id))
        .cloned()
        .and_then(|e| e.output_name)
}

#[test]
fn renamed_output_keeps_folder_and_suffix() {
    assert_eq!(
        renamed_output("armor/wall_n.dds", "steel", Tails::Plain),
        Some(PathBuf::from("armor/steel_n.dds"))
    );
    assert_eq!(
        renamed_output("wall.dds", "steel", Tails::Plain),
        Some(PathBuf::from("steel.dds"))
    );
    assert_eq!(
        renamed_output("a/b/rock_rmaos.dds", "x", Tails::Plain),
        Some(PathBuf::from("a/b/x_rmaos.dds"))
    );
    // An exporter term an output keeps stays too, so it never lands on the diffuse's name.
    assert_eq!(
        renamed_output("a/rock01_roughness.dds", "x", Tails::Plain),
        Some(PathBuf::from("a/x_roughness.dds"))
    );
    // Final review I1: in an Advanced skin set the joined `_wet` and `_detail_n` are tails; elsewhere they are not.
    assert_eq!(
        renamed_output("a/body_wet.dds", "x", Tails::Skin),
        Some(PathBuf::from("a/x_wet.dds"))
    );
    assert_eq!(
        renamed_output("a/body_detail_n.dds", "x", Tails::Skin),
        Some(PathBuf::from("a/x_detail_n.dds"))
    );
    assert_eq!(
        renamed_output("a/body_detail_n.dds", "x", Tails::Plain),
        Some(PathBuf::from("a/x_n.dds"))
    );
}

/// Note GW1: `_detail` and `_detailnorm` are tails in a set that joined them, `_detail_n` in a landscape or skin set, `_wet` in a
/// skin set only.
#[test]
fn renamed_output_keeps_the_detail_names() {
    for tails in [Tails::Detail, Tails::Landscape, Tails::Skin] {
        for tail in ["detail", "detailnorm"] {
            assert_eq!(
                renamed_output(&format!("a/body_{tail}.dds"), "x", tails),
                Some(PathBuf::from(format!("a/x_{tail}.dds"))),
                "{tails:?} {tail}"
            );
        }
    }
    assert_eq!(
        renamed_output("a/body_detail_n.dds", "x", Tails::Landscape),
        Some(PathBuf::from("a/x_detail_n.dds"))
    );
    assert_eq!(
        renamed_output("a/body_wet.dds", "x", Tails::Landscape),
        Some(PathBuf::from("a/x.dds"))
    );
}

/// Note GW1 (fix round 1): a lone `rock_detail` is its own set, so its name has no tail; a joined detail member does.
#[test]
fn a_lone_detail_set_renames_without_a_tail_and_twice_is_stable() {
    let once = renamed_output("a/rock_detail.dds", "y", Tails::Plain).unwrap();
    assert_eq!(once, PathBuf::from("a/y.dds"));
    let twice = renamed_output(once.to_str().unwrap(), "y", Tails::Plain).unwrap();
    assert_eq!(twice, once);
    for tails in [Tails::Landscape, Tails::Skin] {
        let once = renamed_output("a/rock_detail.dds", "y", tails).unwrap();
        assert_eq!(once, PathBuf::from("a/y_detail.dds"), "{tails:?}");
        let twice = renamed_output(once.to_str().unwrap(), "y", tails).unwrap();
        assert_eq!(twice, once, "{tails:?}");
    }
}

#[test]
fn output_names_ending_in_a_detail_spelling_are_refused() {
    for bad in ["wall_detail", "wall_detailnorm", "Wall_Detail"] {
        assert!(check_output_name(bad).is_err(), "{bad}");
    }
    assert!(check_output_name("detail").is_ok());
    assert!(check_output_name("detailed").is_ok());
}

const SET: &str = "landscape/rock01";
const PACKED: &str = "landscape/rock01_rmaos";
const MOVED: &str = "landscape/eave_rmaos";

/// The texts of `sdc.toml` and `sdc-project.toml`.
fn texts(m: &AppModel) -> (String, String) {
    (
        m.project.as_ref().unwrap().text(),
        m.sets_doc.as_ref().unwrap().text(),
    )
}

#[track_caller]
fn has_the_fill(m: &AppModel, key: &str, what: &str) {
    use engine::config::RawMap;
    use engine::pack::ChannelSource;
    let keys: Vec<_> = m.items.iter().map(|i| i.key.as_str()).collect();
    let item = m.item(key);
    let job = item.unwrap_or_else(|| panic!("{what}: no {key}: {keys:?}"));
    assert_eq!(
        job.job.as_ref().unwrap().pack.as_ref().unwrap().channels[1],
        ChannelSource::Fill {
            role: RawMap::Metallic,
            code: 200
        },
        "{what}"
    );
}

/// The four textures of `SET` read as `base`, each with its own suffix.
fn all_as(base: &str) -> [(&'static str, String); 4] {
    [
        ("landscape/rock01.png", ""),
        ("landscape/rock01_normal.png", "_normal"),
        ("landscape/rock01_roughness.png", "_roughness"),
        ("landscape/rock01_ao.png", "_ao"),
    ]
    .map(|(k, tail)| (k, format!("{base}{tail}.png")))
}

fn read_all_as(m: &mut AppModel, base: &str) -> bool {
    let names = all_as(base);
    let names: Vec<_> = names.iter().map(|(k, n)| (*k, n.as_str())).collect();
    rename_inputs(m, &names)
}

type Route = (&'static str, &'static str, &'static str, fn(&mut AppModel));

/// However a set's textures get another name, the settings of the file packed from them go along, in the same step.
#[test]
fn a_new_input_name_takes_the_packed_files_settings_along() {
    let routes: [Route; 5] = [
        ("a pick", PACKED, MOVED, |m| {
            m.pick_match(SET, 2, "textures/landscape/eave_n").unwrap();
        }),
        // The key keeps the folder the textures are in.
        ("the name box", PACKED, MOVED, |m| {
            m.set_input_name(SET, "textures/arch/eave").unwrap();
        }),
        ("Rename inputs", PACKED, MOVED, |m| {
            assert!(read_all_as(m, "landscape/eave"));
        }),
        ("Clear input alias", MOVED, PACKED, |m| {
            let all = all_as("").map(|(k, _)| k.to_string());
            assert!(m.clear_input_alias(&all));
        }),
        ("one source alone", PACKED, MOVED, |m| {
            let one = [
                (
                    "landscape/rock01_roughness.png",
                    "landscape/eave_roughness.png",
                ),
                ("landscape/rock01_ao.png", "landscape/eave_ao.png"),
            ];
            assert!(rename_inputs(m, &one));
        }),
    ];
    for (what, from, to, rename) in routes {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        if from == MOVED {
            assert!(read_all_as(&mut m, "landscape/eave"), "{what}: premise");
            idle(&mut m);
        }
        m.set_pack_fill(from, engine::config::RawMap::Metallic, Some(200));
        idle(&mut m);
        has_the_fill(&m, from, what);
        let (before, steps) = (texts(&m), m.history.undo.len());
        rename(&mut m);
        idle(&mut m);
        has_the_fill(&m, to, what);
        let unread = &m.unmatched_keys;
        assert!(unread.is_empty(), "{what}: {unread:?}");
        assert_eq!(m.history.undo.len(), steps + 1, "{what}");
        m.undo();
        idle(&mut m);
        assert_eq!(texts(&m), before, "{what}");
        has_the_fill(&m, from, what);
        m.redo();
        idle(&mut m);
        has_the_fill(&m, to, what);
        m.save().unwrap();
        let mut again = AppModel::new(m.settings.clone(), None, session());
        again.open_folder(m.root.clone().unwrap());
        idle(&mut again);
        has_the_fill(&again, to, what);
    }
}

/// Every entry of the packed file goes as it is written, and no entry of a texture on disk does.
#[test]
fn the_entries_of_a_packed_file_move_as_they_are_written() {
    let entries = |base: &str, spelled: &str| {
        format!(
            "# mine\n[files.\"landscape/{base}_rfaos\"]\npacking.fill.fuzz = 7 # seven\n\n\
             # on disk\n[files.\"landscape/rock01_p\"]\nmips.levels = 1\n\n\
             # spelled out\n[files.\"{spelled}\"]\npacking.fill.metallic = 200\n"
        )
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let root = m.root.clone().unwrap();
    flat_png(&root.join("landscape"), "rock01_p.png", [90; 3]);
    m.save().unwrap();
    let toml = root.join("sdc.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    let old = entries("rock01", "Landscape/Rock01_RMAOS.png");
    std::fs::write(&toml, format!("{text}\n{old}")).unwrap();
    m.reload_documents();
    idle(&mut m);
    has_the_fill(&m, PACKED, "premise");
    m.set_input_name(SET, "textures/landscape/eave").unwrap();
    idle(&mut m);
    has_the_fill(&m, MOVED, "moved");
    let (now, _) = texts(&m);
    let want = entries("eave", "landscape/eave_rmaos.png");
    assert!(now.replace("\r\n", "\n").contains(&want), "{now}");
}

/// The entry of a packed file the target doesn't make waits for the target that does, so it goes along too.
#[test]
fn an_entry_that_waits_for_the_other_target_moves_too() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_pack_fill(PACKED, engine::config::RawMap::Metallic, Some(200));
    m.set_target(Target::Vanilla);
    idle(&mut m);
    assert!(m.item(PACKED).is_none(), "premise");
    m.set_input_name(SET, "textures/landscape/eave").unwrap();
    m.set_target(Target::Cs);
    idle(&mut m);
    has_the_fill(&m, MOVED, "cs again");
}

/// Two sets that swap names swap the keys of their packed files.
#[test]
fn a_swap_of_names_swaps_the_packed_files_settings() {
    use engine::config::RawMap;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let at = m.root.clone().unwrap().join("landscape");
    flat_png(&at, "leaf_roughness.png", [90; 3]);
    m.decide(
        "landscape/leaf.png",
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::PbrAlbedo),
    );
    idle(&mut m);
    m.set_pack_fill(PACKED, RawMap::Metallic, Some(200));
    m.set_pack_fill("landscape/leaf_rmaos", RawMap::Metallic, Some(100));
    idle(&mut m);
    // No file is read under the name another has on disk.
    let leaf = |base: &str| {
        let file = |tail: &str| format!("landscape/{base}{tail}.png");
        [
            ("landscape/leaf.png", file("")),
            ("landscape/leaf_roughness.png", file("_roughness")),
        ]
    };
    let read = |m: &mut AppModel, rock: &str, as_leaf: &str| {
        let names: Vec<_> = (all_as(&format!("landscape/{rock}")).into_iter())
            .chain(leaf(as_leaf))
            .collect();
        let names: Vec<_> = names.iter().map(|(k, n)| (*k, n.as_str())).collect();
        let done = rename_inputs(m, &names);
        idle(m);
        done
    };
    assert!(read(&mut m, "a", "b"), "{}", m.status_line);
    has_the_fill(&m, "landscape/a_rmaos", "the rock");
    assert!(read(&mut m, "b", "a"), "{}", m.status_line);
    has_the_fill(&m, "landscape/b_rmaos", "the rock again");
    let p = m.project.as_ref().unwrap();
    let field = "packing.fill.metallic";
    let leaf = p.file_value("landscape/a_rmaos", field);
    assert_eq!(leaf, Some(serde_json::json!(100)));
}

/// A set with a texture moved in by hand names its packed file after its own diffuse (Note PY7), so that one decides.
#[test]
fn the_settings_follow_the_diffuse_a_packed_file_is_named_after() {
    use sdc_gui::model::Answer;
    const LEAF: &str = "landscape/leaf";
    const GATE: &str = "landscape/gate_roughness.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let at = m.root.clone().unwrap().join("landscape");
    flat_png(&at, "gate_roughness.png", [90; 3]);
    let albedo = Answer::Subtype(engine::config::Subtype::PbrAlbedo);
    m.decide("landscape/leaf.png", albedo);
    idle(&mut m);
    let moved = m.drop_choice(GATE, LEAF, DropChoice::Move);
    assert_eq!(moved, DropOutcome::Joined, "premise");
    idle(&mut m);
    let key = "landscape/leaf_rmaos";
    m.set_pack_fill(key, engine::config::RawMap::Metallic, Some(200));
    idle(&mut m);
    has_the_fill(&m, key, "premise");
    let name = [("landscape/leaf.png", "landscape/eave.png")];
    assert!(rename_inputs(&mut m, &name), "{}", m.status_line);
    idle(&mut m);
    has_the_fill(&m, MOVED, "after the diffuse");
}

/// The packed file of a set that packs another set's texture is named after its own set, so the other's new name moves
/// nothing.
#[test]
fn a_packed_file_made_of_a_shared_texture_keeps_its_settings() {
    use sdc_gui::model::Answer;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let albedo = Answer::Subtype(engine::config::Subtype::PbrAlbedo);
    m.decide("landscape/leaf.png", albedo);
    idle(&mut m);
    let rough = "landscape/rock01_roughness.png";
    let shared = m.drop_choice(rough, "landscape/leaf", DropChoice::Share);
    assert_eq!(shared, DropOutcome::Joined, "premise");
    idle(&mut m);
    let key = "landscape/leaf_rmaos";
    m.set_pack_fill(key, engine::config::RawMap::Metallic, Some(200));
    idle(&mut m);
    has_the_fill(&m, key, "premise");
    m.set_input_name(SET, "textures/landscape/eave").unwrap();
    idle(&mut m);
    has_the_fill(&m, key, "the leaf's");
}

/// A key that has settings already is not taken, whether or not the set brings some along.
#[test]
fn a_name_whose_packed_file_has_settings_is_refused() {
    use engine::config::RawMap;
    const WHY: &str = "landscape/eave_rmaos already has settings in sdc.toml";
    for own in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        if own {
            m.set_pack_fill(PACKED, RawMap::Metallic, Some(200));
        }
        m.edit_docs("t", None, true, |p, _| {
            p.set_exact_file_value(MOVED, "packing.fill.metallic", &serde_json::json!(9));
        });
        idle(&mut m);
        let before = (texts(&m), m.history.undo.len());
        let pick = m.pick_match(SET, 2, "textures/landscape/eave_n");
        assert_eq!(pick, Err(WHY.into()), "{own}");
        let name = m.set_input_name(SET, "textures/landscape/eave");
        assert_eq!(name, Err(WHY.into()), "{own}");
        assert!(!read_all_as(&mut m, "landscape/eave"), "{own}");
        assert!(m.status_line.contains(WHY), "{own}: {}", m.status_line);
        assert_eq!((texts(&m), m.history.undo.len()), before, "{own}");
    }
}

/// `tables` at the end of `sdc.toml`, read again.
fn with_tables(m: &mut AppModel, tables: &str) {
    m.save().unwrap();
    let toml = m.root.clone().unwrap().join("sdc.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, format!("{text}\n{tables}")).unwrap();
    m.reload_documents();
    idle(m);
}

/// Two spellings of one packed file's key are one key after a rename, so they become one table with all they hold,
/// however each is written.
#[test]
fn two_spellings_of_a_packed_key_become_one_table() {
    const A: &str = "\"landscape/Rock01_rmaos\"";
    const B: &str = "\"landscape/rock01_rmaos\"";
    let header = |k: &str, note: &str, fields: &str| format!("# {note}\n[files.{k}]\n{fields}\n");
    let under = |k: &str, f: &str, v: &str| format!("[files.{k}.{f}]\n{v}\n");
    let forms = [
        (
            "headers",
            header(A, "mine", "packing.fill.metallic = 200 # shiny\nmips.levels = 1")
                + &header(B, "yours", "mips.levels = 1 # same\nencoder.rdo = \"light\""),
        ),
        (
            "tables inside",
            under(A, "packing.fill", "# mine\nmetallic = 200 # shiny")
                + &under(B, "mips", "# yours\nlevels = 1 # same")
                + &under(B, "encoder", "rdo = \"light\""),
        ),
        (
            "dotted",
            format!(
                "[files]\n# mine\n{A}.packing.fill.metallic = 200 # shiny\n# yours\n{B}.mips.levels = 1 # same\n\
                 {B}.encoder.rdo = \"light\"\n"
            ),
        ),
        (
            "in braces",
            format!(
                "[files]\n# mine\n{A} = {{ packing = {{ fill = {{ metallic = 200 }} }} }} # shiny\n\
                 # yours\n{B} = {{ mips = {{ levels = 1 }}, encoder = {{ rdo = \"light\" }} }} # same\n"
            ),
        ),
    ];
    for (what, tables) in forms {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        with_tables(&mut m, &tables);
        has_the_fill(&m, PACKED, &format!("{what}: premise"));
        let before = texts(&m);
        m.set_input_name(SET, "textures/landscape/eave").unwrap();
        idle(&mut m);
        let check = |m: &AppModel| {
            has_the_fill(m, MOVED, what);
            let p = m.project.as_ref().unwrap();
            for (field, value) in [("mips.levels", json!(1)), ("encoder.rdo", json!("light"))] {
                assert_eq!(p.effective_value(MOVED, field), Some(value), "{what}");
            }
            let text = p.text();
            for note in ["# mine", "# shiny", "# yours", "# same"] {
                assert_eq!(text.matches(note).count(), 1, "{what}: {note} in {text}");
            }
            let old = |k: &String| k.to_lowercase().contains("rock01_rmaos");
            assert!(!p.file_keys().iter().any(old), "{what}: {text}");
        };
        check(&m);
        m.save().unwrap();
        let mut again = AppModel::new(m.settings.clone(), None, session());
        again.open_folder(m.root.clone().unwrap());
        idle(&mut again);
        check(&again);
        m.undo();
        idle(&mut m);
        assert_eq!(texts(&m), before, "{what}");
    }
}

/// Where two spellings of one packed file's key say different things, a rename would have to drop one of them, so it
/// changes nothing and says which field it is.
#[test]
fn two_spellings_that_differ_stop_a_rename() {
    let two = |a: (&str, &str), b: (&str, &str)| {
        let table = |(k, f): (&str, &str)| format!("[files.\"{k}\"]\n{f}\n");
        table(a) + &table(b)
    };
    let (upper, lower) = ("landscape/Rock01_rmaos", "landscape/rock01_rmaos");
    let png = "Landscape/Rock01_RMAOS.png";
    let cases = [
        (
            "a value",
            two((upper, "mips.levels = 1"), (lower, "mips.levels = 2")),
            format!("sdc.toml sets mips.levels differently for {upper} and {lower}"),
        ),
        (
            "one setting under two names",
            two(
                (upper, "alpha.exact_opaque = true"),
                (lower, "encoder.channel_guard.a = false"),
            ),
            format!("sdc.toml sets alpha.exact_opaque differently for {upper} and {lower}"),
        ),
        (
            "text that can't be used",
            two((upper, "mips.levels = 1"), (lower, "encoder.rdo = 7")),
            format!(
                "\"files.{lower}\" in sdc.toml has a value that can't be used. Fix or remove it there, then click Reload."
            ),
        ),
        // The new keys sort the other way round, so the other one would decide.
        (
            "the last one decides",
            two((png, "mips.levels = 1"), (lower, "mips.levels = 2")),
            format!("sdc.toml sets mips.levels differently for {png} and {lower}"),
        ),
    ];
    let mut made = vec![];
    for (what, tables, why) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        with_tables(&mut m, &tables);
        let before = (texts(&m), m.history.undo.len());
        let pick = m.pick_match(SET, 2, "textures/landscape/eave_n");
        if pick != Err(why.clone()) {
            made.push(format!("{what}: {pick:?}"));
            continue;
        }
        let name = m.set_input_name(SET, "textures/landscape/eave");
        assert_eq!(name, Err(why.clone()), "{what}");
        assert!(!read_all_as(&mut m, "landscape/eave"), "{what}");
        assert!(m.status_line.contains(&why), "{what}: {}", m.status_line);
        assert_eq!((texts(&m), m.history.undo.len()), before, "{what}");
    }
    assert!(made.is_empty(), "{made:#?}");
}

/// A packed file whose own base looks like a packed file with an extension is another set's: a rename of `rock` leaves
/// the settings of `rock_rmaos.v2_rmaos` alone.
#[test]
fn a_rename_leaves_a_packed_file_with_a_dot_in_its_base_alone() {
    use engine::config::RawMap;
    const V2: &str = "landscape/rock_rmaos.v2_rmaos";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let at = m.root.clone().unwrap().join("landscape");
    for base in ["rock", "rock_rmaos.v2"] {
        flat_png(&at, &format!("{base}.png"), [120; 3]);
        flat_png(&at, &format!("{base}_roughness.png"), [90; 3]);
    }
    m.replan();
    idle(&mut m);
    for base in ["rock", "rock_rmaos.v2"] {
        let albedo = sdc_gui::model::Answer::Subtype(engine::config::Subtype::PbrAlbedo);
        m.decide(&format!("landscape/{base}.png"), albedo);
        idle(&mut m);
    }
    m.set_pack_fill(V2, RawMap::Metallic, Some(200));
    m.set_pack_fill("landscape/rock_rmaos", RawMap::Metallic, Some(200));
    idle(&mut m);
    has_the_fill(&m, V2, "premise");
    has_the_fill(&m, "landscape/rock_rmaos", "premise");
    let name = "textures/landscape/eave";
    m.set_input_name("landscape/rock", name).unwrap();
    idle(&mut m);
    has_the_fill(&m, V2, "the neighbour's");
    has_the_fill(&m, MOVED, "its own");
    let unread = &m.unmatched_keys;
    assert!(unread.is_empty(), "{unread:?}");
}

/// Nor do the settings of `eave_rmaos.v2_rmaos` stand in the way of the name `eave`.
#[test]
fn a_packed_key_with_a_dot_in_its_base_takes_no_other_name() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_pack_fill(PACKED, engine::config::RawMap::Metallic, Some(200));
    const V2: &str = "landscape/eave_rmaos.v2_rmaos";
    m.edit_docs("t", None, true, |p, _| {
        p.set_exact_file_value(V2, "packing.fill.metallic", &json!(9));
    });
    idle(&mut m);
    let pick = m.pick_match(SET, 2, "textures/landscape/eave_n");
    assert_eq!(pick, Ok(()));
    idle(&mut m);
    has_the_fill(&m, MOVED, "its own");
    let p = m.project.as_ref().unwrap();
    let kept = p.effective_value(V2, "packing.fill.metallic");
    assert_eq!(kept, Some(json!(9)));
}

/// Note RU4: a set without a diffuse packs a map from another folder, whose role was set by hand: the packed file is
/// beside that map with and without an output name.
#[test]
fn an_output_name_leaves_a_packed_file_in_its_folder() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"b/gray_x.png\"]\nhelper.role = \"roughness\"\n";
    let files = ["a/wall_ao.png", "b/gray.png", "b/gray_x.png"];
    let mut m = textures_fixture(d.path(), &files, toml);
    accept_drop(&mut m, "b/gray_x.png", "a/wall", DropChoice::Move).unwrap();
    m.set_target(Target::Vanilla);
    idle(&mut m);
    complex_material(&mut m, "a/wall");
    let packed = |m: &AppModel| {
        let mut jobs = m.items.iter().filter_map(|i| i.job.as_ref());
        let job = jobs.find(|j| j.pack.is_some()).expect("a packed output");
        job.output.to_string_lossy().replace('\\', "/")
    };
    assert!(packed(&m).ends_with("/b/wall_m.dds"), "{}", packed(&m));
    seed_output_name(&mut m, "a/wall", "maple");
    assert!(packed(&m).ends_with("/b/maple_m.dds"), "{}", packed(&m));
    m.set_output_name("a/wall", None).unwrap();
    idle(&mut m);
    assert!(packed(&m).ends_with("/b/wall_m.dds"), "{}", packed(&m));
}

/// A stored `output_name` on a set without a PGPatcher `rename` is the key to change.
#[test]
fn a_path_clash_of_an_output_name_names_that_key() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    seed_output_name(&mut m, "landscape/leaf", "rock01");
    let clashes = sdc_gui::model::pbr_export::path_collisions(&m);
    let text: Vec<&str> = clashes.iter().map(|c| c.toml.as_str()).collect();
    assert!(
        text.iter().any(|t| t.contains("another output_name (")),
        "{text:?}"
    );
}

/// Two owners of one path, only one of them with a stored output name: each is told its own key.
#[test]
fn a_path_clash_of_two_sets_names_each_ones_key() {
    let d = tempfile::tempdir().unwrap();
    let gate = crate::pbr_folder::GATE;
    let sets: [(&str, &[&str], &str); 2] = [
        (gate, &["_n", "_roughness", "_ao"], ""),
        ("textures/kit/p", &["_n"], ""),
    ];
    let mut m = crate::slot_links::cape_project(d.path(), &sets);
    // A plain normal, so its set renames no outputs.
    let normal = "textures/kit/p_n.png";
    m.set_field(normal, "subtype", json!("normal"));
    crate::slot_links::settle(&mut m);
    m.set_output_name(gate, Some(r"pbr\kit\rip")).unwrap();
    crate::slot_links::settle(&mut m);
    seed_output_name(&mut m, "textures/kit/p", "rip");
    let clashes = sdc_gui::model::pbr_export::path_collisions(&m);
    let text: Vec<&str> = clashes.iter().map(|c| c.toml.as_str()).collect();
    let told = |set: &str, key: &str| {
        let advice = format!("give {set} a path of its own in its [[sets]] table: another {key} ");
        (text.iter()).any(|t| t.to_lowercase().contains(&advice.to_lowercase()))
    };
    assert!(told("textures/kit/p", "output_name"), "{text:?}");
    assert!(told(gate, "rename"), "{text:?}");
}
