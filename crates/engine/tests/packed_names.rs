//! Note PY7: a packed output has the folder and the base of its set's own diffuse, wherever its maps come from, and that
//! one name is its default path, its `[files]` key and what its settings are read under.
use engine::api::*;
use engine::codes::Code;
use engine::config::Target;
use engine::events::*;
use engine::pack::plan::{files_stem, name_path};
use engine::policy::ResolvedJob;
use engine::sets::SetEdit;
use image::{ImageBuffer, Luma};
use std::collections::BTreeMap;
use std::path::Path;
use tempfile::TempDir;

#[path = "common/plan_events.rs"]
mod plan_events;
use plan_events::plan_events;

fn grey(root: &Path, name: &str, v: u8) {
    let p = root.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_pixel(64, 64, Luma([v])).save(p).unwrap();
}

/// `in/` with these files (their grey values) and this `sdc.toml`.
fn project(files: &[(&str, u8)], toml: &str) -> TempDir {
    let d = tempfile::tempdir().unwrap();
    for (f, v) in files {
        grey(&d.path().join("in"), f, *v);
    }
    std::fs::write(d.path().join("in/sdc.toml"), toml).unwrap();
    d
}

fn request(d: &TempDir, target: Target, edits: &[SetEdit]) -> BatchRequest {
    let mut r = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), target);
    r.recursive = true;
    r.accept = engine::policy::AcceptSuggestions::High;
    r.set_edits = edits.to_vec();
    r.overrides = vec![engine::overrides::parse_set("format=rgba8").unwrap()];
    r
}

fn moved(file: &str, to: &str) -> SetEdit {
    SetEdit::Move {
        file: file.into(),
        to: to.into(),
    }
}

fn shared(file: &str, to: &str) -> SetEdit {
    SetEdit::Share {
        file: file.into(),
        to: to.into(),
    }
}

fn below(root: &Path, p: &Path) -> String {
    let p = p.strip_prefix(root).unwrap();
    p.to_string_lossy().replace('\\', "/")
}

fn packed(p: &Plan) -> impl Iterator<Item = &ResolvedJob> {
    p.jobs.iter().filter(|j| j.pack.is_some())
}

/// Each packed output of `p`: its path below `out/`, its `[files]` key, and its first source.
fn names(d: &TempDir, p: &Plan) -> Vec<[String; 3]> {
    let input = d.path().join("in");
    let mut v: Vec<_> = packed(p)
        .map(|j| {
            let kind = j.pack.as_ref().unwrap().kind;
            let key = name_path(j).with_file_name(files_stem(j, kind));
            [
                below(&d.path().join("out"), &j.output),
                below(&input, &key),
                below(&input, &j.input),
            ]
        })
        .collect();
    v.sort();
    v
}

fn unmatched(ev: &[EngineEvent]) -> Vec<String> {
    let keys = ev.iter().filter_map(|e| match &e.kind {
        EventKind::Warning(w) if w.code == Code::CfgFileUnmatched => w.data["key"].as_str(),
        _ => None,
    });
    keys.map(String::from).collect()
}

fn texel(d: &TempDir, name: &str) -> [u8; 4] {
    let f = std::fs::read(d.path().join("out").join(name)).unwrap();
    let f = engine::dds::read_dds(&f).unwrap();
    let (w, h, range) = f.levels[0].clone();
    match engine::decode::decode_level(f.format, w, h, &f.data[range]).unwrap() {
        engine::decode::Decoded::Ldr(px) => px[0],
        engine::decode::Decoded::Hdr(_) => panic!("{name}: not LDR"),
    }
}

/// The report: two sets that each hold the other's roughness. Every file, its pixels, its recipe and fill, and the
/// manifest's record go by the set. Catches either set named after its first source, and one that reads the other's entry.
#[test]
fn two_sets_that_swap_a_map_keep_their_own_names() {
    let files = [
        ("south/old_ear.png", 10),
        ("south/old_ear_roughness.png", 40),
        ("north/ear.png", 20),
        ("north/ear_roughness.png", 200),
    ];
    let toml =
        "[files.\"south/old_ear_rfaos\"]\npacking.recipe = \"rfaos\"\npacking.fill.ao = 11\n\
                [files.\"north/ear_rmaos\"]\npacking.recipe = \"rmaos\"\npacking.fill.ao = 222\n";
    let d = project(&files, toml);
    let edits = [
        moved("north/ear_roughness.png", "south/old_ear"),
        moved("south/old_ear_roughness.png", "north/ear"),
    ];
    let (p, ev) = plan_events(request(&d, Target::Cs, &edits));
    let want = [
        [
            "north/ear_rmaos.dds",
            "north/ear_rmaos",
            "south/old_ear_roughness.png",
        ],
        [
            "south/old_ear_rfaos.dds",
            "south/old_ear_rfaos",
            "north/ear_roughness.png",
        ],
    ];
    assert_eq!(names(&d, &p), want);
    assert_eq!(unmatched(&ev), Vec::<String>::new());
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "names");
    let cancel = CancelToken::default();
    Engine::new().unwrap().run(p, &rep, &cancel).unwrap();
    let rg = |n: &str| [texel(&d, n)[0], texel(&d, n)[2]];
    assert_eq!(rg("south/old_ear_rfaos.dds"), [200, 11]);
    assert_eq!(rg("north/ear_rmaos.dds"), [40, 222]);
    // Up to date: the records hold the real sources under the new names.
    let mut again = request(&d, Target::Cs, &edits);
    again.on_existing = OnExisting::IfChanged;
    let (p, _) = plan_events(again);
    let sum = Engine::new().unwrap().run(p, &rep, &cancel).unwrap();
    assert_eq!((sum.converted, sum.failed), (0, 0), "{sum:?}");
}

/// The rule's cases. Catches the set's id taken for its name, a base cut twice, the diffuse's extension taken, and a name
/// respelled where the first source has the diffuse's folder and base already.
#[test]
fn the_diffuse_of_the_set_names_the_packed_output() {
    let create = SetEdit::Create {
        set: "mine/boulder".into(),
    };
    let rename = SetEdit::Rename {
        from: "a/rock".into(),
        to: "mine/boulder".into(),
    };
    let (rock, stone) = ("a/rock_rmaos", "b/stone_rmaos");
    const ROUGH: &str = "b/stone_roughness.png";
    // What, the files, the edits, `sdc.toml`, and the key; the file is `<key>.dds`.
    type Case<'a> = (&'a str, &'a [&'a str], Vec<SetEdit>, &'a str, &'a str);
    let cases: Vec<Case> = vec![
        (
            "own",
            &["a/rock_d.png", "a/rock_roughness.png"],
            vec![],
            "",
            rock,
        ),
        (
            "raw maps only",
            &["a/rock_roughness.png", "a/rock_ao.png"],
            vec![],
            "",
            rock,
        ),
        (
            "created",
            &["a/rock.png", "b/mask_roughness.png"],
            vec![
                create,
                moved("a/rock.png", "mine/boulder"),
                moved("b/mask_roughness.png", "mine/boulder"),
            ],
            "",
            rock,
        ),
        (
            "renamed",
            &["a/rock.png", "a/rock_roughness.png"],
            vec![rename],
            "",
            rock,
        ),
        (
            "added",
            &["a/rock_d.png", ROUGH],
            vec![moved(ROUGH, "a/rock")],
            "",
            rock,
        ),
        (
            "an added diffuse",
            &["a/rock_roughness.png", "b/stone_d.png"],
            vec![moved("b/stone_d.png", "a/rock")],
            "",
            stone,
        ),
        (
            "shared",
            &["a/rock.png", ROUGH, "b/stone.png"],
            vec![shared(ROUGH, "a/rock")],
            "",
            rock,
        ),
        (
            "one folder",
            &["a/rock.png", "a/stone_roughness.png"],
            vec![moved("a/stone_roughness.png", "a/rock")],
            "",
            rock,
        ),
        (
            "a base with a term",
            &["a/x_ao_d.png", ROUGH],
            vec![moved(ROUGH, "a/x_ao")],
            "",
            "a/x_ao_rmaos",
        ),
        (
            "letter case",
            &["A/Rock_d.png", ROUGH],
            vec![moved(ROUGH, "a/rock")],
            "",
            "A/Rock_rmaos",
        ),
        (
            "own and added, case kept",
            &["a/ROCK_d.png", "a/Rock_roughness.png", "b/stone_ao.png"],
            vec![moved("b/stone_ao.png", "a/rock")],
            "",
            "a/Rock_rmaos",
        ),
        (
            "a diffuse read as another",
            &["a/foo.png", ROUGH],
            vec![moved(ROUGH, "a/rock")],
            "[inputs.\"a/foo.png\"]\nas = \"a/rock.png\"\n",
            rock,
        ),
        (
            "no diffuse",
            &["a/rock_n.png", ROUGH],
            vec![moved(ROUGH, "a/rock")],
            "",
            stone,
        ),
        (
            "no diffuse, shared",
            &["a/rock_n.png", ROUGH, "b/stone.png"],
            vec![shared(ROUGH, "a/rock")],
            "",
            rock,
        ),
        (
            "a typed file is no diffuse",
            &["a/rock.png", "a/apple.png", ROUGH],
            vec![moved(ROUGH, "a/rock"), moved("a/apple.png", "a/rock")],
            "[files.\"a/apple.png\"]\nsubtype = \"normal\"\n",
            rock,
        ),
    ];
    for (what, files, edits, toml, key) in cases {
        let files: Vec<_> = files.iter().map(|f| (*f, 90)).collect();
        let d = project(&files, toml);
        let (p, _) = plan_events(request(&d, Target::Cs, &edits));
        let got = names(&d, &p);
        let ours: Vec<_> = got.iter().filter(|n| n[1] == key).collect();
        assert_eq!(ours.len(), 1, "{what}: {got:?}");
        assert_eq!(ours[0][0], format!("{key}.dds"), "{what}");
    }
}

/// Every way a first source can come from elsewhere, on both targets. The entry under the source's name is reported.
#[test]
fn the_settings_are_read_under_that_name() {
    for (target, role, sfx) in [
        (Target::Cs, "roughness", "rmaos"),
        (Target::Vanilla, "metallic", "m"),
    ] {
        let map = format!("b/stone_{role}.png");
        let files = [("a/rock.png", 30), (map.as_str(), 60), ("b/stone.png", 90)];
        let toml = format!(
            "[files.\"a/rock_{sfx}\"]\nmips.filter = \"box\"\n[files.\"a/gone_{sfx}\"]\nmips.filter = \"box\"\n"
        );
        for (how, edit) in [
            ("moved", moved(&map, "a/rock")),
            ("shared", shared(&map, "a/rock")),
        ] {
            let d = project(&files, &toml);
            let (p, ev) = plan_events(request(&d, target, &[edit]));
            let j = packed(&p).find(|j| j.output.ends_with(format!("a/rock_{sfx}.dds")));
            let j = j.unwrap_or_else(|| panic!("{target:?} {how}: {:?}", names(&d, &p)));
            assert!(j.input.ends_with(&map), "{target:?} {how}");
            let filter = serde_json::to_value(j.profile.mips.filter).unwrap();
            assert_eq!(filter, "box", "{target:?} {how}");
            assert_eq!(
                unmatched(&ev),
                [format!("a/gone_{sfx}")],
                "{target:?} {how}"
            );
        }
    }
}

/// An explicit path moves the file and not the name its settings are read under.
#[test]
fn an_explicit_path_still_wins() {
    let files = [("a/rock.png", 30), ("b/stone_roughness.png", 60)];
    let d = project(&files, "[files.\"a/rock_rmaos\"]\npacking.fill.ao = 7\n");
    let mut r = request(&d, Target::Cs, &[moved(files[1].0, "a/rock")]);
    let packed = engine::sets::OutputKey::Packed {
        set: "a/rock".into(),
        suffix: "rmaos".into(),
    };
    r.output_paths = BTreeMap::from([(packed, "x/wall_rmaos.dds".into())]);
    let (p, ev) = plan_events(r);
    assert_eq!(
        names(&d, &p),
        [["x/wall_rmaos.dds", "a/rock_rmaos", files[1].0]]
    );
    assert_eq!(unmatched(&ev), Vec::<String>::new());
}

/// In place, the second run finds the set's packed DDS beside the diffuse: it is the first run's export, no rival of the
/// generated AO from another folder that feeds it.
#[test]
fn a_moved_generated_ao_survives_its_own_export() {
    let files = [("c/slab.png", 30), ("a/rock_ao_generated.png", 60)];
    let d = project(&files, "");
    let plan = || {
        let mut r = request(&d, Target::Cs, &[moved(files[1].0, "c/slab")]);
        r.output_root = d.path().join("in");
        plan_events(r).0
    };
    let of = |p: &Plan| -> Vec<_> { packed(p).map(|j| j.output.clone()).collect() };
    let first = plan();
    let want = [d.path().join("in/c/slab_rmaos.dds")];
    assert_eq!(of(&first), want);
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "names");
    Engine::new()
        .unwrap()
        .run(first, &rep, &CancelToken::default())
        .unwrap();
    assert!(want[0].is_file(), "premise");
    let second = plan();
    assert_eq!(of(&second), want, "{:?}", second.skipped);
}

/// The reading of a set as Advanced Skin goes by its own entry too: a fuzz map from another folder, no shader picked and an
/// `rfaos` written on either name. Catches the entry looked up under the name of the member that is asked about.
#[test]
fn another_sets_recipe_makes_no_skin() {
    let files = [
        ("south/old_ear.png", 10),
        ("south/old_ear_roughness.png", 40),
        ("north/ear_fuzz.png", 200),
    ];
    for (name, want) in [("south/old_ear", "rfaos"), ("north/ear", "rmaos")] {
        let toml = format!("[files.\"{name}_rfaos\"]\npacking.recipe = \"rfaos\"\n");
        let d = project(&files, &toml);
        let edits = [moved("north/ear_fuzz.png", "south/old_ear")];
        let (p, _) = plan_events(request(&d, Target::Cs, &edits));
        let got = names(&d, &p);
        assert_eq!(got.len(), 1, "{name}: {got:?}");
        assert_eq!(got[0][1], format!("south/old_ear_{want}"), "{name}");
        let fuzz = packed(&p).any(|j| {
            let used = &j.pack.as_ref().unwrap().sources;
            used.iter().any(|s| s.path.ends_with("north/ear_fuzz.png"))
        });
        assert_eq!(fuzz, want == "rfaos", "{name}");
    }
}

fn convert(p: Plan) {
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "names");
    let sum = Engine::new()
        .unwrap()
        .run(p, &rep, &CancelToken::default())
        .unwrap();
    assert_eq!(sum.failed, 0, "{sum:?}");
}

/// Two folders below one parent: each ear's roughness is read under the other's folder and added there, and both share the AO and
/// the fuzz of the folder above. The base and the read-as folder agree with the diffuse's, so only the real folder tells
/// the two keys apart.
#[test]
fn the_ears_of_one_head_keep_their_names_and_settings() {
    const SKIN: &str = "textures/people/skin";
    let own = ["south/ear.png", "south/bake_roughness.png", "north/ear.png"];
    let more = ["north/old_ear_roughness.png", "ear_ao.png", "ear_fuzz.png"];
    let files: Vec<String> = (own.iter().chain(&more))
        .map(|f| format!("{SKIN}/{f}"))
        .collect();
    let values = [10, 40, 20, 200, 77, 99];
    let files: Vec<(&str, u8)> = files.iter().map(String::as_str).zip(values).collect();
    let toml: String = [
        (
            "north/old_ear_roughness.png",
            "south/ear_roughness.png",
            "south/ear",
            11,
        ),
        (
            "south/bake_roughness.png",
            "north/ear_roughness.png",
            "north/ear",
            222,
        ),
    ]
    .map(|(map, to, set, fill)| {
        format!(
            "[inputs.\"{SKIN}/{map}\"]\nas = \"{SKIN}/{to}\"\n\
             [files.\"{SKIN}/{set}_rfaos\"]\npacking.recipe = \"rfaos\"\npacking.fill.specular = {fill}\n"
        )
    })
    .concat();
    let d = project(&files, &toml);
    let at = |f: &str| format!("{SKIN}/{f}");
    let mut edits = vec![
        moved(&at("north/old_ear_roughness.png"), &at("south/ear")),
        moved(&at("south/bake_roughness.png"), &at("north/ear")),
    ];
    for set in ["south/ear", "north/ear"] {
        edits.extend(["ear_ao.png", "ear_fuzz.png"].map(|f| shared(&at(f), &at(set))));
    }
    let mut r = request(&d, Target::Cs, &edits);
    let skin = engine::shader::Shader::AdvancedSkin;
    // The folder above packs its fuzz map too: one its own set converts is no source of a borrower (`plan_packing`).
    r.set_shaders = ["ear", "south/ear", "north/ear"]
        .map(|s| (at(s), skin))
        .into();
    let (p, ev) = plan_events(r);
    let got = names(&d, &p);
    for (set, map) in [
        ("north/ear", "south/bake_roughness.png"),
        ("south/ear", "north/old_ear_roughness.png"),
    ] {
        let want = [
            format!("{SKIN}/{set}_rfaos.dds"),
            format!("{SKIN}/{set}_rfaos"),
            at(map),
        ];
        assert!(got.contains(&want), "{got:?}");
    }
    assert_eq!(unmatched(&ev), Vec::<String>::new());
    convert(p);
    assert_eq!(texel(&d, &at("south/ear_rfaos.dds")), [200, 99, 77, 11]);
    assert_eq!(texel(&d, &at("north/ear_rfaos.dds")), [40, 99, 77, 222]);
}

/// "Not a helper" on the diffuse is no other role. Catches the set named after its first source.
#[test]
fn a_diffuse_marked_no_helper_names_its_set() {
    let files = [
        ("south/old_ear.png", 10),
        ("north/ear.png", 20),
        ("north/ear_roughness.png", 200),
    ];
    let toml = "[files.\"south/old_ear.png\"]\nsubtype = \"skin_albedo\"\nhelper.role = \"none\"\n\
                [files.\"south/old_ear_rfaos\"]\npacking.fill.ao = 11\n[files.\"north/ear_rfaos\"]\npacking.fill.ao = 222\n";
    let d = project(&files, toml);
    let edits = [moved("north/ear_roughness.png", "south/old_ear")];
    let mut r = request(&d, Target::Cs, &edits);
    r.set_shaders = [("south/old_ear".into(), engine::shader::Shader::AdvancedSkin)].into();
    let (p, _) = plan_events(r);
    convert(p);
    let px = texel(&d, "south/old_ear_rfaos.dds");
    assert_eq!([px[0], px[2]], [200, 11]);
}

/// Two mods in one project have the same path from `textures` on. Catches the folders compared by game path.
#[test]
fn two_mods_with_the_same_game_paths_stay_apart() {
    let [south, north] = ["south", "north"].map(|m| format!("{m}/textures/ears/ear"));
    let names_of = |s: &str| [format!("{s}.png"), format!("{s}_roughness.png")];
    let files: Vec<String> = names_of(&south)
        .into_iter()
        .chain(names_of(&north))
        .collect();
    let files: Vec<(&str, u8)> = (files.iter().map(String::as_str))
        .zip([10, 40, 20, 200])
        .collect();
    let toml = format!(
        "[files.\"{south}_rmaos\"]\npacking.fill.ao = 11\n[files.\"{north}_rmaos\"]\npacking.fill.ao = 222\n"
    );
    let d = project(&files, &toml);
    let edits = [moved(files[3].0, &south), moved(files[1].0, &north)];
    let (p, _) = plan_events(request(&d, Target::Cs, &edits));
    convert(p);
    for (set, want) in [(&south, [200, 11]), (&north, [40, 222])] {
        let px = texel(&d, &format!("{set}_rmaos.dds"));
        assert_eq!([px[0], px[2]], want, "{set}");
    }
}

type Entry = Option<toml::Table>;

/// `r` with its `[files]` entry `key` set to `entry`, and that as the edit of a fast re-plan.
fn with_entry(r: &BatchRequest, key: &str, entry: &str) -> (BatchRequest, [(String, Entry); 1]) {
    let mut r = r.clone();
    let table: toml::Table = toml::from_str(entry).unwrap();
    let files = &mut r.project_config_inline.as_mut().unwrap().files;
    files.insert(key.into(), serde_json::to_value(&table).unwrap());
    (r, [(key.into(), Some(table))])
}

fn inline(d: &TempDir, target: Target, edits: &[SetEdit], toml: &str) -> BatchRequest {
    let mut r = request(d, target, edits);
    r.project_config_inline = Some(engine::presets::ConfigFile::parse(toml, "names").unwrap());
    r
}

/// The outputs refused for their key, and the reason.
fn refused(d: &TempDir, p: &Plan) -> Vec<(String, String)> {
    let clash = |j: &&ResolvedJob| matches!(&j.status, engine::policy::JobStatus::Error { codes } if *codes == [Code::InDuplicate]);
    (p.jobs.iter().filter(clash))
        .map(|j| {
            let out = below(&d.path().join("out"), &j.output);
            (out, j.warnings[0].message.clone())
        })
        .collect()
}

/// A diffuse read in another folder keeps its real folder in its key, where another set can have that name. Catches one
/// entry that quietly sets both, also where the first map is shared from the diffuse's own folder, and the ordinary set
/// losing its own. The refused recipe failed: its report, the run and the list of what was not made say so.
#[test]
fn two_outputs_with_one_key_are_refused() {
    use engine::session::{Partial, Session};
    for (stone, edit) in [
        ("maps/stone", moved as fn(&str, &str) -> SetEdit),
        ("src/stone", shared),
    ] {
        let maps = ["ao", "roughness"].map(|r| format!("{stone}_{r}.png"));
        let files = [
            ("src/rock.png", 10),
            ("src/rock_roughness.png", 40),
            ("src/other.png", 20),
            (maps[0].as_str(), 90),
            (maps[1].as_str(), 200),
        ];
        let d = project(&files, "");
        let toml = "[inputs.\"src/other.png\"]\nas = \"b/rock.png\"\n[files.\"src/rock_rmaos\"]\npacking.fill.ao = 11\n";
        let edits = maps.each_ref().map(|m| edit(m, "b/rock"));
        let r = inline(&d, Target::Cs, &edits, toml);
        let sink = std::sync::Arc::new(VecSink::default());
        let rep = Reporter::new(sink.clone(), "names");
        let (session, cancel) = (Session::new().unwrap(), CancelToken::default());
        let p = session.plan_and_keep(r.clone(), &rep, &cancel).unwrap();
        let own = [
            "src/rock_rmaos.dds",
            "src/rock_rmaos",
            "src/rock_roughness.png",
        ];
        let got = names(&d, &p);
        assert!(got.contains(&own.map(String::from)), "{stone}: {got:?}");
        assert!(!got.iter().any(|g| g[0].starts_with("b/")), "{got:?}");
        let clash = refused(&d, &p);
        assert_eq!(clash.len(), 1, "{stone}: {clash:?}");
        assert_eq!(clash[0].0, "b/rock_rmaos.dds");
        let names_both = |why: &str| {
            for part in ["b/rock_rmaos.dds", "src/rock_rmaos.dds", "[inputs]"] {
                assert!(why.contains(part), "{stone}: {why}");
            }
        };
        names_both(&clash[0].1);
        let report = (sink.take().into_iter()).find_map(|e| match e.kind {
            EventKind::SetResolved { recipes, .. } if e.set.as_ref()?.ends_with("b/rock") => {
                recipes.into_iter().next()
            }
            _ => None,
        });
        let report = report.expect("the set's recipe");
        assert_eq!(report.status, RecipeStatus::Failed);
        names_both(&report.reason.unwrap());
        // Each map of a refused recipe that nothing else reads is listed.
        let unmade = p.not_run();
        let failed = (unmade.iter()).find(|u| u.why == engine::unmade::Why::Failed);
        names_both(&failed.expect("the refused output").reason);
        let left = unmade.iter().any(|u| {
            let input = u.input.as_ref();
            u.why == engine::unmade::Why::LeftOut
                && input.is_some_and(|i| maps.iter().any(|m| i.ends_with(m)))
        });
        assert_eq!(left, stone == "maps/stone", "{unmade:?}");
        // The settings of the one that writes can take it out of the way, which only a full plan sees.
        let (r, entry) = with_entry(&r, "src/rock_rmaos", "packing.enabled = false");
        let partial = session.replan_sets(&r, &entry, &rep, &cancel);
        assert!(matches!(partial, Err(Partial::NeedsFull(_))), "{stone}");
        let sum = Engine::new().unwrap().run(p, &rep, &cancel).unwrap();
        assert_eq!(sum.failed, 1, "{stone}: {sum:?}");
    }
}

/// The disagreement of two recipe entries names them as they are written: in the diffuse's real folder.
#[test]
fn a_recipe_conflict_names_the_entries_it_read() {
    let toml = "[inputs.\"a/rock.png\"]\nas = \"b/rock.png\"\n\
                [files.\"a/rock_rmaos\"]\npacking.recipe = \"rmaos\"\n[files.\"a/rock_rfaos\"]\npacking.recipe = \"rfaos\"\n";
    let d = project(
        &[("a/rock.png", 30), ("maps/stone_roughness.png", 60)],
        toml,
    );
    let edits = [moved("maps/stone_roughness.png", "b/rock")];
    let (p, _) = plan_events(request(&d, Target::Cs, &edits));
    let j = packed(&p).next().expect("the packed output");
    let w = (j.warnings.iter()).find(|w| w.code == Code::PackRecipeConflict);
    let said = &w.expect("the notice").message;
    for entry in ["a/rock_rfaos says rfaos", "a/rock_rmaos says rmaos"] {
        assert!(said.contains(entry), "{said}");
    }
}

/// The clash is one of keys: letters beyond ASCII and an explicit path on either output don't hide it.
#[test]
fn a_key_clash_is_seen_under_any_letters_and_paths() {
    for (base, moved_file) in [
        ("rock", None),
        ("\u{c9}p\u{e9}e", Some("src")),
        ("rock", Some("b")),
    ] {
        let at = |end: &str| format!("src/{base}{end}.png");
        let (rock, rough) = (at(""), at("_roughness"));
        let files = [
            (rock.as_str(), 10),
            (rough.as_str(), 40),
            ("src/other.png", 20),
            ("maps/stone_roughness.png", 200),
        ];
        let toml = format!(
            "[inputs.\"src/other.png\"]\nas = \"b/{}.png\"\n",
            base.to_lowercase()
        );
        let d = project(&files, &toml);
        let set = format!("b/{}", base.to_lowercase());
        let mut r = request(&d, Target::Cs, &[moved("maps/stone_roughness.png", &set)]);
        if let Some(folder) = moved_file {
            let packed = engine::sets::OutputKey::Packed {
                set: format!("{folder}/{}", base.to_lowercase()),
                suffix: "rmaos".into(),
            };
            r.output_paths = BTreeMap::from([(packed, "x/wall_rmaos.dds".into())]);
        }
        let (p, _) = plan_events(r);
        let got = names(&d, &p);
        assert_eq!(got.len(), 1, "{base} {moved_file:?}: {got:?}");
        assert_eq!(got[0][2], rough, "{base} {moved_file:?}");
        let wall = got[0][0] == "x/wall_rmaos.dds";
        assert_eq!(wall, moved_file == Some("src"), "{base} {moved_file:?}");
    }
}

/// A map that is typed packs nothing, so there is no clash until the type goes. Catches a fast re-plan that lets both
/// outputs through.
#[test]
fn a_fast_replan_sees_a_new_key_clash() {
    use engine::session::{Partial, Session};
    for (stone, edit) in [
        (
            "maps/stone_metallic.png",
            moved as fn(&str, &str) -> SetEdit,
        ),
        ("src/stone_metallic.png", shared),
    ] {
        let files = [
            ("src/rock.png", 10),
            ("src/rock_metallic.png", 40),
            ("src/other.png", 20),
            (stone, 200),
        ];
        let d = project(&files, "");
        let toml = format!("[inputs.\"src/other.png\"]\nas = \"b/rock.png\"\n[files.\"{stone}\"]\nsubtype = \"diffuse\"\n");
        let edits = [edit(stone, "b/rock")];
        let rep = Reporter::new(std::sync::Arc::new(NullSink), "names");
        let (session, cancel) = (Session::new().unwrap(), CancelToken::default());
        let r = inline(&d, Target::Vanilla, &edits, &toml);
        let p = session.plan_and_keep(r.clone(), &rep, &cancel).unwrap();
        assert_eq!(names(&d, &p).len(), 1, "premise");
        assert!(p.skipped.is_empty(), "{:?}", p.skipped);
        let (r, entry) = with_entry(&r, stone, "mips.filter = \"box\"");
        match session.replan_sets(&r, &entry, &rep, &cancel) {
            Err(Partial::NeedsFull(why)) => assert_eq!(why, "output writer clash"),
            Err(Partial::Err(e)) => panic!("{e}"),
            Ok(p) => panic!("scoped: {:?}", names(&d, &p.plan)),
        }
    }
}

/// A type that takes the diffuse out of its role, or puts it there, renames the packed output. Catches the fast re-plan
/// keeping the name.
#[test]
fn a_diffuse_type_change_plans_in_full() {
    use engine::session::{Partial, Session};
    let d = project(&[("a/rock.png", 30), ("b/stone_metallic.png", 60)], "");
    let edits = [moved("b/stone_metallic.png", "a/rock")];
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "names");
    let (session, cancel) = (Session::new().unwrap(), CancelToken::default());
    let base = inline(&d, Target::Vanilla, &edits, "");
    let of = |st: &str| with_entry(&base, "a/rock.png", &format!("subtype = \"{st}\""));
    for (from, to, key) in [
        ("diffuse", "normal", "b/stone_m"),
        ("normal", "diffuse", "a/rock_m"),
    ] {
        session.plan_and_keep(of(from).0, &rep, &cancel).unwrap();
        let (r, edit) = of(to);
        let partial = session.replan_sets(&r, &edit, &rep, &cancel);
        let why = match partial {
            Err(Partial::NeedsFull(why)) => why,
            Err(Partial::Err(e)) => panic!("{e}"),
            Ok(p) => panic!("scoped: {:?}", names(&d, &p.plan)),
        };
        assert_eq!(why, "diffuse type change", "{to}");
        let full = session.plan_and_keep(r, &rep, &cancel).unwrap();
        assert_eq!(names(&d, &full)[0][1], key, "{to}");
    }
}

/// A pack refused for its sources' sizes still has its name. Catches the correct entry reported and the old one not.
#[test]
fn a_refused_pack_keeps_its_name_for_the_unmatched_check() {
    let toml = "[files.\"a/rock_rmaos\"]\npacking.fill.metallic = 9\n[files.\"b/stone_rmaos\"]\npacking.fill.metallic = 9\n";
    let d = project(&[("a/rock.png", 30), ("b/stone_roughness.png", 60)], toml);
    let ao = d.path().join("in/a/rock_ao.png");
    ImageBuffer::from_pixel(64, 32, Luma([90u8]))
        .save(ao)
        .unwrap();
    let edits = [moved("b/stone_roughness.png", "a/rock")];
    let (p, _) = plan_events(request(&d, Target::Cs, &edits));
    assert_eq!(packed(&p).count(), 0, "premise: the pack is refused");
    assert_eq!(p.unmatched_keys, ["b/stone_rmaos"]);
}

/// A list that names one channel under both names says once that it is lost.
#[test]
fn a_lost_channel_under_both_names_is_said_once() {
    let toml = "[files.x_ao]\nhelper.fills = [\"rmaos.r\"]\n\
                [files.x_roughness]\nhelper.fills = [\"rmaos.r\", \"rfaos.r\", \"rmaos.a\"]\n";
    let d = project(
        &[("x.png", 10), ("x_ao.png", 40), ("x_roughness.png", 90)],
        toml,
    );
    let (p, _) = plan_events(request(&d, Target::Cs, &[]));
    let h = (p.helpers.iter()).find(|h| h.path.ends_with("x_roughness.png"));
    let lost: Vec<_> = (h.unwrap().skipped_targets.iter())
        .map(|(t, _)| t.id())
        .collect();
    assert_eq!(lost, ["rmaos.r"]);
}

/// A new name with a dot in it doesn't stand for the part before the dot, so the entry the set left behind is reported.
#[test]
fn a_dotted_name_hides_no_old_entry() {
    let toml = "[files.\"a/rock_rmaos\"]\npacking.fill.ao = 7\n[files.\"a/rock_rmaos.v2_rmaos\"]\npacking.fill.ao = 9\n";
    let files = [("a/rock_rmaos.v2.png", 30), ("a/rock_roughness.png", 60)];
    let d = project(&files, toml);
    let edits = [moved("a/rock_roughness.png", "a/rock_rmaos.v2")];
    let (p, ev) = plan_events(request(&d, Target::Cs, &edits));
    let got = names(&d, &p);
    assert_eq!(got[0][1], "a/rock_rmaos.v2_rmaos", "premise: {got:?}");
    assert_eq!(unmatched(&ev), ["a/rock_rmaos"]);
}
