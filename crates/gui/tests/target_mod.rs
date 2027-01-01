#[allow(
    clippy::allow_attributes_without_reason,
    reason = "the NIF team's test helper; its own allows are theirs, and their crates do not opt in to the workspace lints"
)]
#[path = "../../esp/tests/common/mod.rs"]
mod b;
#[allow(
    clippy::allow_attributes_without_reason,
    reason = "the NIF team's test helper; its own allows are theirs, and their crates do not opt in to the workspace lints"
)]
#[path = "../../modscan/tests/common/mod.rs"]
mod scan_fixture;
use crate::support;
use engine::config::{GreenConvention, Subtype, Target};
use image::{ImageBuffer, Rgb};
use sdc_gui::model::cs_skin_json::fnv1a64;
use sdc_gui::model::{Answer, AppModel};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use support::idle;
use support::*;

fn png(dir: &Path, name: &str, rgb: [u8; 3]) {
    ImageBuffer::from_fn(64, 64, |_, _| Rgb(rgb))
        .save(dir.join(name))
        .unwrap();
}

/// A Skyrim-shaped project: a PBR set with albedo + normal + rmaos, a vanilla set, and a PBR set with only `_n` +
/// `_rmaos` (no albedo), target CS, no scan, no target mod.
fn skyrim_shaped(dir: &Path) -> AppModel {
    let r = dir.join("textures/arch");
    std::fs::create_dir_all(&r).unwrap();
    for (n, c) in [
        ("wall.png", [90, 90, 90]),
        ("wall_rmaos.png", [200, 20, 255]),
        ("rock.png", [60, 120, 30]),
        ("leaf_rmaos.png", [100, 50, 255]),
    ] {
        png(&r, n, c);
    }
    for n in ["wall_n.png", "rock_n.png", "leaf_n.png"] {
        png(&r, n, [128, 128, 255]);
    }
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    m.decide("arch/wall.png", Answer::Subtype(Subtype::PbrAlbedo));
    m.decide("arch/wall_n.png", Answer::Subtype(Subtype::PbrNormal));
    m.decide("arch/wall_n.png", Answer::Green(GreenConvention::Directx));
    m.decide("arch/rock.png", Answer::Subtype(Subtype::Diffuse));
    m.decide("arch/rock_n.png", Answer::Subtype(Subtype::Normal));
    m.decide("arch/rock_n.png", Answer::Green(GreenConvention::Directx));
    m.decide("arch/leaf_n.png", Answer::Subtype(Subtype::PbrNormal));
    m.decide("arch/leaf_n.png", Answer::Green(GreenConvention::Directx));
    idle(&mut m);
    let ids: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .filter(|v| v.key.ends_with("wall") || v.key.ends_with("leaf"))
        .map(|v| v.id.clone())
        .collect();
    for id in ids {
        m.set_shader(&id, Some(engine::shader::Shader::Pbr.into()));
        idle(&mut m);
    }
    m
}

fn files_under(root: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(root).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_under(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// `{ "json": <PGPatcher JSON, entries sorted by match1>, "dds": { rel path: fnv1a64 hex } }`.
fn collect(m: &AppModel) -> Value {
    let mut json: Value =
        serde_json::from_slice(&std::fs::read(pgp_json_path(m)).expect("the PGPatcher JSON"))
            .unwrap();
    if let Some(a) = json["entries"].as_array_mut() {
        a.sort_by_key(|e| e["match1"].as_str().unwrap_or_default().to_string());
    }
    let root = m.export_root();
    let mut all = vec![];
    files_under(&root, &mut all);
    let dds: BTreeMap<String, String> = all
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "dds"))
        .map(|p| {
            let rel = p
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            (rel, format!("{:016x}", fnv1a64(&std::fs::read(p).unwrap())))
        })
        .collect();
    json!({ "json": json, "dds": dds })
}

/// Entries (by `match1`) the later tasks add on purpose; the pin ignores them. Task 4 adds the no-albedo set's.
const NEW_ENTRIES: &[&str] = &["arch\\leaf.dds"];

#[test]
fn a_skyrim_shaped_project_keeps_its_output() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skyrim_shaped(d.path());
    // The pin holds BC7 `_n` bytes, and BC5 is the PBR default (Note SG).
    for n in ["arch/wall_n.png", "arch/leaf_n.png"] {
        m.set_field(n, "format", serde_json::json!("bc7"));
        idle(&mut m);
    }
    export_through(&mut m);
    idle(&mut m);
    let mut got = collect(&m);
    assert!(
        !got["dds"].as_object().unwrap().is_empty(),
        "no DDS written"
    );
    let pin = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/skyrim_shaped_pin.json");
    if std::env::var_os("SDC_BLESS_PIN").is_some() {
        std::fs::create_dir_all(pin.parent().unwrap()).unwrap();
        std::fs::write(&pin, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
        let shown = pin.display();
        eprintln!("SDC_BLESS_PIN is set: wrote {shown}, compared nothing");
        return;
    }
    // Note HL5: the no-albedo `leaf` set now has its entry.
    assert!(
        got["json"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["match1"] == "arch\\leaf.dds"),
        "{}",
        got["json"]
    );
    if let Some(a) = got["json"]["entries"].as_array_mut() {
        a.retain(|e| !NEW_ENTRIES.contains(&e["match1"].as_str().unwrap_or_default()));
    }
    let want: Value = serde_json::from_slice(&std::fs::read(&pin).expect("the pin file")).unwrap();
    assert_eq!(got, want);
}

// ---- the target mod setting and reader (Note HL) ----

use sdc_gui::model::bottom::{problems, Level};
use sdc_gui::model::known_paths::{KnownPaths, TxstRecord};
use sdc_gui::model::target_mod::{FileBase, TARGET_IS_EXPORT};

fn trec(edid: &str, plugin: &str, formid: &str, slots: &[(u8, &str)]) -> TxstRecord {
    TxstRecord {
        plugin: plugin.into(),
        winner: plugin.into(),
        formid: formid.into(),
        edid: edid.into(),
        slots: slots.iter().map(|(n, p)| (*n, p.to_string())).collect(),
    }
}

fn scan(m: &mut AppModel, records: Vec<TxstRecord>) {
    m.set_known(KnownPaths {
        records,
        ..KnownPaths::default()
    });
}

/// Poll until the worker's read of the target mod has landed.
fn landed(m: &mut AppModel) {
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while m.target().is_none() {
        m.poll();
        assert!(
            std::time::Instant::now() < end,
            "the target mod never landed"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn project_file(m: &AppModel) -> PathBuf {
    m.root.clone().unwrap().join("sdc-project.toml")
}

fn nif_fixture() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Skinned_SE.nif"
    ))
    .unwrap()
}

/// A target mod folder with a plugin, a mesh, three texture files of one base and a note.
fn target_folder(dir: &Path) -> PathBuf {
    let t = dir.join("target");
    for (rel, bytes) in [
        ("Plug.esp", Vec::new()),
        ("meshes/a/b.nif", nif_fixture()),
        ("Textures/FS6/FS6_Boots_IR.dds", b"d".to_vec()),
        ("Textures/FS6/FS6_Boots_IR_n.dds", b"n".to_vec()),
        ("Textures/FS6/FS6_Boots_IR_m.dds", b"m".to_vec()),
        ("notes.txt", b"x".to_vec()),
    ] {
        let p = t.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    t
}

fn plain(dir: &Path) -> AppModel {
    std::fs::create_dir_all(dir.join("textures")).unwrap();
    opened_as_the_app(dir.join("textures"), dir.join("export"))
}

#[test]
fn the_target_mod_is_stored_in_the_project_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path());
    let t = target_folder(d.path());
    assert_eq!(m.set_target_mod(Some(t.clone())), Ok(()));
    let text = std::fs::read_to_string(project_file(&m)).unwrap();
    assert!(text.contains("target_mod = "), "{text}");
    let root = m.root.clone().unwrap();
    m.open_folder(root);
    idle(&mut m);
    landed(&mut m);
    assert_eq!(m.target().unwrap().root, t);
}

#[test]
fn the_export_folder_cannot_be_the_target_mod() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path());
    let before = std::fs::read_to_string(project_file(&m)).unwrap();
    let export = d.path().join("export");
    for bad in [export.clone(), export.join("sub"), d.path().to_path_buf()] {
        assert_eq!(m.set_target_mod(Some(bad)), Err(TARGET_IS_EXPORT));
        assert_eq!(std::fs::read_to_string(project_file(&m)).unwrap(), before);
    }
}

#[test]
fn a_target_mod_lists_its_plugins_meshes_and_files() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path());
    let t = target_folder(d.path());
    m.set_target_mod(Some(t)).unwrap();
    landed(&mut m);
    let got = m.target().unwrap().clone();
    assert!(got.problems.is_empty(), "{:?}", got.problems);
    assert_eq!(
        got.plugins.iter().collect::<Vec<_>>(),
        vec!["plug.esp"],
        "only the plugin; notes.txt is not one"
    );
    let b = "textures/fs6/fs6_boots_ir";
    assert_eq!(
        got.files,
        vec![FileBase {
            base: b.into(),
            slots: [
                (1, format!("{b}.dds")),
                (2, format!("{b}_n.dds")),
                (6, format!("{b}_m.dds")),
            ]
            .into(),
            more: vec![],
        }]
    );
    let scan = nif::scan::scan(&nif_fixture()).unwrap();
    let want: std::collections::BTreeSet<String> = scan
        .shapes
        .iter()
        .filter_map(|s| match &s.shader {
            nif::scan::Shader::Lighting(_, slots) => slots.first().map(|p| p.norm.clone()),
            _ => None,
        })
        .filter(|p| !p.is_empty())
        .map(|p| p.trim_end_matches(".dds").to_string())
        .collect();
    assert!(!want.is_empty(), "the fixture names a slot-1 path");
    let have: std::collections::BTreeSet<String> =
        got.meshes.iter().map(|x| x.base.clone()).collect();
    assert_eq!(have, want);
    assert!(got.meshes.iter().all(|x| x.meshes == 1));
}

fn edids(m: &AppModel) -> Vec<String> {
    m.target_records().iter().map(|r| r.edid.clone()).collect()
}

#[test]
fn target_records_are_the_scans_records_of_its_plugins() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path());
    let recs = vec![
        trec("A", "Plug.esp", "0x1", &[]),
        trec("B", "Other.esp", "0x2", &[]),
    ];
    scan(&mut m, recs);
    assert_eq!(edids(&m), ["A", "B"]);
    m.set_target_mod(Some(target_folder(d.path()))).unwrap();
    assert!(edids(&m).is_empty(), "set but not read yet: no records");
    landed(&mut m);
    assert_eq!(edids(&m), ["A"]);
}

#[test]
fn a_target_mod_outside_the_scan_has_no_records() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path());
    scan(&mut m, vec![trec("A", "Plug.esp", "0x1", &[])]);
    let t = d.path().join("mine");
    std::fs::create_dir_all(t.join("textures/x")).unwrap();
    std::fs::write(t.join("Mine.esp"), b"").unwrap();
    std::fs::write(t.join("textures/x/w.dds"), b"d").unwrap();
    m.set_target_mod(Some(t)).unwrap();
    landed(&mut m);
    assert!(m.target_records().is_empty());
    assert!(!m.target().unwrap().files.is_empty());
    let rows = problems(&m);
    assert!(rows.iter().all(|p| p.level > Level::Warning), "{rows:?}");
}

#[test]
fn used_by_counts_meshes_and_records() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path());
    m.set_target_mod(Some(target_folder(d.path()))).unwrap();
    landed(&mut m);
    let slot1 = format!("{}.dds", m.target().unwrap().meshes[0].base);
    scan(
        &mut m,
        vec![
            trec("A", "Plug.esp", "0x1", &[(1, &slot1)]),
            trec("B", "Other.esp", "0x2", &[(1, &slot1)]),
        ],
    );
    // One target mesh and one target record (the other record's plugin is not the target's).
    assert_eq!(m.used_by(&slot1), 2);
    assert_eq!(m.used_by(&slot1.to_uppercase()), 2, "ASCII case ignored");
    assert_eq!(m.used_by("textures/none.dds"), 0);
}

/// Windows finds the file despite a case difference outside ASCII. Count both the mesh and the
/// record, list the replacement and write it to the same path.
#[test]
fn a_letter_outside_ascii_is_compared_in_any_case() {
    const FILE: &str = "textures/\u{c4}rmor/iron.dds";
    for named in [FILE, "textures/\u{e4}rmor/iron.dds"] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, id) = rock_at(d.path(), "", &[("", Subtype::Diffuse)]);
        scan(&mut m, vec![trec("A", "Plug.esp", "0x1", &[(1, named)])]);
        let bytes = nif_fixture();
        let mut doc = nif::write::NifDoc::open(&bytes).unwrap();
        for block in 0..doc.len() {
            if doc.kind(block) == b"BSShaderTextureSet" {
                doc.set_block(
                    block,
                    nif::props::encode_texture_set(&[nif::text::win1252(FILE).unwrap()]),
                );
            }
        }
        let meshes = d.path().join("target/meshes");
        std::fs::create_dir_all(&meshes).unwrap();
        std::fs::write(meshes.join("armor.nif"), doc.bytes()).unwrap();
        choose_target(&mut m, d.path(), &["Plug.esp", FILE]);
        let file = m.target().unwrap().files[0].slots[&1].clone();
        for path in [&file, named, FILE] {
            assert_eq!(m.used_by(path), 2, "{named} by {path}");
        }
        let record = m.target_records()[0].clone();
        m.map_target(&id, TargetPick::Record(record)).unwrap();
        idle(&mut m);
        assert_eq!(replaced(&m, &id), [file], "{named}");
        export_through(&mut m);
        idle(&mut m);
        assert!(m.export_root().join(FILE).is_file(), "{named}");
    }
}

/// Note NW10: a slot-1 path that five nifs share is used by five, not by the one `MeshPath` that stands for them.
/// Catches counting `MeshPath`s (1).
#[test]
fn used_by_counts_every_nif_sharing_a_path() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path());
    let t = target_folder(d.path());
    for n in 1..5 {
        std::fs::write(t.join(format!("meshes/a/b{n}.nif")), nif_fixture()).unwrap();
    }
    m.set_target_mod(Some(t)).unwrap();
    landed(&mut m);
    let mesh = &m.target().unwrap().meshes[0];
    assert_eq!(mesh.meshes, 5, "the fixture's five nifs share the path");
    let slot1 = format!("{}.dds", mesh.base);
    assert_eq!(m.used_by(&slot1), 5);
}

/// Note NW10: five copies of a nif use each of its paths five times (one use per nif, whatever its shape count).
#[test]
fn used_by_counts_each_nif_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path());
    let t = target_folder(d.path());
    for n in 1..5 {
        std::fs::write(t.join(format!("meshes/a/b{n}.nif")), nif_fixture()).unwrap();
    }
    m.set_target_mod(Some(t)).unwrap();
    landed(&mut m);
    let scan = nif::scan::scan(&nif_fixture()).unwrap();
    let paths = sdc_gui::model::target_mod::named_paths(&scan);
    assert!(!paths.is_empty());
    for p in paths {
        assert_eq!(m.used_by(&p), 5, "{p}");
    }
}

/// Note NW10: a path named by two shapes (in different slots, so in two `MeshPath` groups) or twice in one shape is
/// one name for the nif. Pin of the dedup: the fixture has no such nif, so the shape is added to its scan; the
/// mutation that collects the names in a list fails the length check.
#[test]
fn named_paths_lists_a_path_once_across_shapes_and_slots() {
    use sdc_gui::model::target_mod::named_paths;
    let mut scan = nif::scan::scan(&nif_fixture()).unwrap();
    let once = named_paths(&scan);
    let mut again = scan.shapes.iter().find_map(|s| match &s.shader {
        nif::scan::Shader::Lighting(l, slots) => Some((s.clone(), l.clone(), slots.to_vec())),
        _ => None,
    });
    let (mut shape, light, mut slots) = again.take().expect("the fixture has a lighting shape");
    slots.rotate_left(1);
    shape.shader = nif::scan::Shader::Lighting(light, slots.into());
    scan.shapes.push(shape);
    assert_eq!(named_paths(&scan), once);
    assert!(once.len() > 1, "the shapes name more than one path");
}
fn blocked_row(m: &AppModel) -> bool {
    problems(m)
        .iter()
        .any(|p| p.level == Level::Blocks && p.text == TARGET_IS_EXPORT)
}

fn no_files(dir: &Path) -> bool {
    let mut all = vec![];
    if dir.is_dir() {
        files_under(dir, &mut all);
    }
    all.is_empty()
}

#[test]
fn exporting_into_the_target_mod_is_blocked() {
    // The export folder picked after the target mod.
    let d = tempfile::tempdir().unwrap();
    let mut m = skyrim_shaped(d.path());
    let t = target_folder(d.path());
    m.set_target_mod(Some(t.clone())).unwrap();
    assert!(!blocked_row(&m));
    m.set_export_folder(t.join("out"));
    idle(&mut m);
    assert!(blocked_row(&m));
    export_through(&mut m);
    idle(&mut m);
    assert!(no_files(&t.join("out")), "nothing was exported");

    // A hand-edited `target_mod` that holds the export folder.
    let d = tempfile::tempdir().unwrap();
    let mut m = skyrim_shaped(d.path());
    let file = project_file(&m);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("[project]"), "{text}");
    let edited = text.replacen(
        "[project]",
        &format!("[project]\ntarget_mod = '{}'", d.path().display()),
        1,
    );
    std::fs::write(&file, edited).unwrap();
    let root = m.root.clone().unwrap();
    m.open_folder(root);
    idle(&mut m);
    assert!(blocked_row(&m));
    export_through(&mut m);
    idle(&mut m);
    assert!(no_files(&d.path().join("export")), "nothing was exported");
}

fn snapshot(root: &Path) -> Vec<(PathBuf, u64, Option<std::time::SystemTime>)> {
    let mut all = vec![];
    files_under(root, &mut all);
    all.sort();
    all.into_iter()
        .map(|p| {
            let md = std::fs::metadata(&p).unwrap();
            (p, md.len(), md.modified().ok())
        })
        .collect()
}

#[test]
fn the_reader_never_writes_into_the_target_mod() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skyrim_shaped(d.path());
    let t = target_folder(d.path());
    let before = snapshot(&t);
    m.set_target_mod(Some(t.clone())).unwrap();
    landed(&mut m);
    // Planning again (a scan finishing does the same) reads the target once more.
    m.scan_finished(true, false);
    idle(&mut m);
    export_through(&mut m);
    idle(&mut m);
    assert_eq!(m.target().unwrap().root, t);
    assert_eq!(snapshot(&t), before);
}

// ---- base mappings (Note HL3) ----

use sdc_gui::model::target_mod::MeshPath;
use sdc_gui::model::txst_map::TargetPick;

const BOOTS_BASE: &str = "textures/fs6/fs6_boots_ir";

/// A DAZ-shaped vanilla set `Runner Boots_01` (`_pbr_d` read as the diffuse, `_n`, `_s`) and its set id.
fn boots(dir: &Path) -> (AppModel, String) {
    let r = dir.join("textures/textures/boots");
    std::fs::create_dir_all(&r).unwrap();
    png(&r, "Runner Boots_01_pbr_d.png", [90, 60, 40]);
    png(&r, "Runner Boots_01_n.png", [128, 128, 255]);
    png(&r, "Runner Boots_01_s.png", [40, 40, 40]);
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    m.set_target(engine::config::Target::Vanilla);
    // DAZ shape: the exporter's `_pbr_d` is read as the diffuse.
    m.edit_docs("alias", None, true, |p, _| {
        p.set_read_as(
            "textures/boots/Runner Boots_01_pbr_d.png",
            Some("textures/boots/Runner Boots_01.png"),
        )
    });
    idle(&mut m);
    m.decide(
        "textures/boots/Runner Boots_01_pbr_d.png",
        Answer::Subtype(Subtype::Diffuse),
    );
    m.decide(
        "textures/boots/Runner Boots_01_n.png",
        Answer::Subtype(Subtype::Normal),
    );
    m.decide(
        "textures/boots/Runner Boots_01_n.png",
        Answer::Green(GreenConvention::Directx),
    );
    m.decide(
        "textures/boots/Runner Boots_01_s.png",
        Answer::Subtype(Subtype::BacklightTint),
    );
    idle(&mut m);
    let id = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.key.to_lowercase().ends_with("runner boots_01"))
        .expect("the boots set")
        .id
        .clone();
    (m, id)
}

fn files(base: &str, slots: &[u8]) -> FileBase {
    let suffix = |n: u8| match n {
        1 => "",
        2 => "_n",
        6 => "_m",
        _ => unreachable!(),
    };
    FileBase {
        base: base.into(),
        slots: slots
            .iter()
            .map(|&n| (n, format!("{base}{}.dds", suffix(n))))
            .collect(),
        more: vec![],
    }
}

fn exported(m: &mut AppModel) -> Vec<String> {
    export_through(m);
    idle(m);
    let root = m.export_root();
    let mut all = vec![];
    if root.is_dir() {
        files_under(&root, &mut all);
    }
    let mut got: Vec<String> = all
        .iter()
        .map(|p| {
            p.strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    got.sort();
    got
}

fn project_text(m: &AppModel) -> String {
    m.sets_doc.as_ref().unwrap().text()
}

#[test]
fn a_vanilla_set_mapped_to_a_file_base_writes_the_targets_names() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
        .unwrap();
    idle(&mut m);
    let got = exported(&mut m);
    for want in [
        "textures/fs6/fs6_boots_ir.dds",
        "textures/fs6/fs6_boots_ir_n.dds",
    ] {
        assert!(got.iter().any(|g| g == want), "{want} in {got:?}");
    }
    assert!(got.iter().all(|g| !g.ends_with(".json")), "{got:?}");
    let text = project_text(&m);
    assert!(text.contains(&format!("base = \"{BOOTS_BASE}\"")), "{text}");
    assert!(!text.contains("plugin"), "{text}");
}

#[test]
fn a_slot_the_base_lacks_goes_to_base_plus_suffix() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
        .unwrap();
    idle(&mut m);
    assert_no_blocks(&m);
    let got = exported(&mut m);
    assert!(
        got.iter().any(|g| g == "textures/fs6/fs6_boots_ir_s.dds"),
        "{got:?}"
    );
}

fn assert_no_blocks(m: &AppModel) {
    let all = problems(m);
    let rows: Vec<_> = all.iter().filter(|p| p.level == Level::Blocks).collect();
    assert!(rows.is_empty(), "{rows:?}");
}

/// The `_s` (slot 8, record-only) member under a RECORD mapping: it is not a collision with itself either.
#[test]
fn a_slot_8_member_under_a_record_mapping_does_not_collide_with_itself() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    let rec = trec(
        "Boots",
        "Plug.esp",
        "0x1",
        &[
            (1, "textures/fs6/x.dds"),
            (2, "textures/fs6/x_n.dds"),
            (8, "textures/fs6/x_s.dds"),
        ],
    );
    m.map_target(&id, TargetPick::Record(rec)).unwrap();
    idle(&mut m);
    assert_no_blocks(&m);
    let got = exported(&mut m);
    assert!(got.iter().any(|g| g == "textures/fs6/x_s.dds"), "{got:?}");
}

#[test]
fn a_mesh_path_mapping_uses_the_meshes_slot_paths() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    let mesh = MeshPath {
        base: "textures/a/body".into(),
        slots: [
            (1, "textures/a/body.dds".to_string()),
            (2, "textures/a/body_msn.dds".to_string()),
        ]
        .into(),
        meshes: 1,
    };
    m.map_target(&id, TargetPick::Mesh(mesh)).unwrap();
    idle(&mut m);
    let got = exported(&mut m);
    assert!(
        got.iter().any(|g| g == "textures/a/body_msn.dds"),
        "{got:?}"
    );
    assert!(got.iter().any(|g| g == "textures/a/body.dds"), "{got:?}");
}

#[test]
fn a_base_mapping_has_no_record_rows() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    scan(&mut m, vec![trec("A", "Plug.esp", "0x1", &[])]);
    m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
        .unwrap();
    idle(&mut m);
    assert!(project_text(&m).contains("base = "), "mapped");
    let rows = problems(&m);
    assert!(
        rows.iter().all(|p| !p.text.starts_with("Record ")),
        "{rows:?}"
    );
}

#[test]
fn picking_another_source_replaces_the_mapping() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    let rec = trec("Boots", "Plug.esp", "0x1", &[(1, "textures/x/y.dds")]);
    m.map_target(&id, TargetPick::Record(rec)).unwrap();
    idle(&mut m);
    assert!(project_text(&m).contains("plugin"));
    m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
        .unwrap();
    idle(&mut m);
    let text = project_text(&m);
    assert_eq!(text.matches("txst").count(), 1, "{text}");
    assert!(text.contains("base = "), "{text}");
    assert!(!text.contains("plugin"), "{text}");
}

#[test]
fn the_same_base_in_another_case_is_not_a_new_mapping() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
        .unwrap();
    idle(&mut m);
    let before = project_text(&m);
    assert!(before.contains("base = "), "mapped");
    m.map_target(
        &id,
        TargetPick::Files(files("TEXTURES/FS6/FS6_Boots_IR", &[1, 2, 6])),
    )
    .unwrap();
    idle(&mut m);
    assert_eq!(project_text(&m), before);
}

#[test]
fn target_replaces_lists_the_files_the_target_already_ships() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    m.set_target_mod(Some(target_folder(d.path()))).unwrap();
    landed(&mut m);
    let view = |m: &AppModel| {
        let all = sdc_gui::model::sets::views(m);
        all.iter().find(|v| v.id == id).cloned().unwrap()
    };
    assert!(
        m.target_replaces(&[view(&m)])[0].is_empty(),
        "default names"
    );
    m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
        .unwrap();
    idle(&mut m);
    assert_eq!(
        m.target_replaces(&[view(&m)])[0],
        [
            "textures/fs6/fs6_boots_ir.dds",
            "textures/fs6/fs6_boots_ir_n.dds"
        ]
    );
}

/// A vanilla set `rock` of `tails` in `textures/arch`, opened at `textures/<below>`: its id.
fn rock_at(dir: &Path, below: &str, tails: &[(&str, Subtype)]) -> (AppModel, String) {
    rock_for(Target::Vanilla, dir, below, tails)
}

fn rock_for(
    target: Target,
    dir: &Path,
    below: &str,
    tails: &[(&str, Subtype)],
) -> (AppModel, String) {
    let r = dir.join("textures/arch");
    std::fs::create_dir_all(&r).unwrap();
    for (tail, _) in tails {
        png(&r, &format!("rock{tail}.png"), [128, 128, 255]);
    }
    let mut m = opened_as_the_app(dir.join("textures").join(below), dir.join("export"));
    m.set_target(target);
    let at = if below.is_empty() { "arch/" } else { "" };
    for (tail, st) in tails {
        let key = format!("{at}rock{tail}.png");
        m.decide(&key, Answer::Subtype(*st));
        if matches!(st, Subtype::Normal | Subtype::CoatNormal) {
            m.decide(&key, Answer::Green(GreenConvention::Directx));
        }
    }
    idle(&mut m);
    (m, format!("{at}rock"))
}

/// A target mod in `dir` with the texture files `names`, chosen for `m` and read.
fn choose_target(m: &mut AppModel, dir: &Path, names: &[&str]) {
    let t = dir.join("target");
    for n in names {
        let p = t.join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"theirs").unwrap();
    }
    m.set_target_mod(Some(t)).unwrap();
    landed(m);
}

fn replaced(m: &AppModel, id: &str) -> Vec<String> {
    m.target_replaces(&[view_of(m, id)]).pop().unwrap()
}

/// The files go below `textures` however deep the project is opened, and there the target mod has its own.
#[test]
fn a_project_inside_textures_says_what_it_replaces() {
    const TAILS: &[(&str, Subtype)] = &[("", Subtype::Diffuse), ("_n", Subtype::Normal)];
    for below in ["", "arch"] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, id) = rock_at(d.path(), below, TAILS);
        let theirs = ["textures/arch/rock_n.dds", "textures/arch/stone.dds"];
        choose_target(&mut m, d.path(), &theirs);
        assert_eq!(replaced(&m, &id), [theirs[0]], "{below:?}: own names");
        let mut files = m.target().unwrap().files.iter();
        let stone = files.find(|f| f.base.ends_with("stone")).cloned();
        m.map_target(&id, TargetPick::Files(stone.unwrap()))
            .unwrap();
        idle(&mut m);
        assert_eq!(replaced(&m, &id), [theirs[1]], "{below:?}: mapped");
        assert!(exported(&mut m).contains(&theirs[1].to_string()));
    }
}

/// Two files of the target for one slot: each map of the set goes to the file with its own ending. One whose ending the
/// target doesn't have goes to the plain one.
#[test]
fn a_map_goes_to_the_targets_file_with_its_own_ending() {
    const SHIPPED: &[&str] = &[
        "textures/x/body.dds",
        "textures/x/body_d.dds",
        "textures/x/body_n.dds",
        "textures/x/body_msn.dds",
        "textures/x/body_em.dds",
        "textures/x/body_m.dds",
    ];
    for (tail, st, mask, to) in [
        ("_msn", Subtype::Msn, "_em", ["_msn", "_em"]),
        ("_n", Subtype::Normal, "_m", ["_n", "_m"]),
    ] {
        let d = tempfile::tempdir().unwrap();
        let tails = [("", Subtype::Diffuse), (tail, st), (mask, Subtype::Envmask)];
        let (mut m, id) = rock_at(d.path(), "", &tails);
        choose_target(&mut m, d.path(), SHIPPED);
        let files = &m.target().unwrap().files;
        assert_eq!(files.len(), 1, "{files:?}");
        let pick = TargetPick::Files(files[0].clone());
        m.map_target(&id, pick).unwrap();
        idle(&mut m);
        let mut want = ["", to[0], to[1]].map(|t| format!("textures/x/body{t}.dds"));
        want.sort();
        let dds = |all: Vec<String>| -> Vec<String> {
            all.into_iter().filter(|f| f.ends_with(".dds")).collect()
        };
        assert_eq!(dds(exported(&mut m)), want, "{tail}");
        assert_eq!(replaced(&m, &id), want, "{tail}: what the target ships");
    }
}

/// `_cnr` and `_crn` name one kind of map, the coat normal. A set's own goes to the target's file with that very ending,
/// else to the one with the other.
#[test]
fn a_coat_normal_goes_to_the_targets_coat_normal() {
    const CNR: &str = "textures/x/body_cnr.dds";
    const CRN: &str = "textures/x/body_crn.dds";
    for (tail, coats, to) in [
        ("_cnr", &[CNR, CRN][..], CNR),
        ("_crn", &[CNR, CRN], CRN),
        ("_cnr", &[CRN], CRN),
        ("_crn", &[CNR], CNR),
    ] {
        let d = tempfile::tempdir().unwrap();
        let tails = [("", Subtype::Diffuse), (tail, Subtype::CoatNormal)];
        let (mut m, id) = rock_for(Target::Cs, d.path(), "", &tails);
        // Of slot 7 too, and with a shorter name.
        let others = ["textures/x/body.dds", "textures/x/body_f.dds"];
        choose_target(&mut m, d.path(), &[&others, coats].concat());
        let files = m.target().unwrap().files.clone();
        assert_eq!(files.len(), 1, "{files:?}");
        m.map_target(&id, TargetPick::Files(files[0].clone()))
            .unwrap();
        idle(&mut m);
        let want = [others[0], to];
        assert_eq!(replaced(&m, &id), want, "{tail} on {coats:?}");
        let mut dds = exported(&mut m);
        dds.retain(|f| f.ends_with(".dds"));
        assert_eq!(dds, want, "{tail} on {coats:?}");
    }
}

/// A flow map and a projected noise have no texture slot, and the target's files of their names are replaced all the same.
#[test]
fn a_replaced_file_without_a_slot_is_listed() {
    let d = tempfile::tempdir().unwrap();
    let tails = [
        ("", Subtype::Diffuse),
        ("_flow", Subtype::Flow),
        ("_noise", Subtype::ProjectedNoise),
    ];
    let (mut m, id) = rock_for(Target::Cs, d.path(), "", &tails);
    let theirs = [
        "textures/arch/rock_flow.dds",
        "textures/arch/rock_noise.dds",
    ];
    choose_target(&mut m, d.path(), &theirs);
    assert_eq!(replaced(&m, &id), theirs);
    let written = exported(&mut m);
    assert!(theirs.iter().all(|f| written.iter().any(|w| w == f)));
}

/// The views follow the document revision, not TxstMap fields: two bases with equal slots are two mappings.
#[test]
fn two_bases_with_equal_slots_are_not_one_cached_mapping() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    let base_of = |m: &AppModel| {
        let all = sdc_gui::model::sets::views(m);
        let v = all.iter().find(|v| v.id == id).unwrap();
        v.txst.as_ref().and_then(|t| t.base.clone())
    };
    let slots = |b: &str| FileBase {
        base: b.into(),
        slots: [(1, format!("{b}.dds"))].into(),
        more: vec![],
    };
    m.map_target(&id, TargetPick::Files(slots("textures/a/one")))
        .unwrap();
    idle(&mut m);
    assert_eq!(base_of(&m).as_deref(), Some("textures/a/one"));
    let mut other = slots("textures/a/two");
    other.slots = slots("textures/a/one").slots;
    m.map_target(&id, TargetPick::Files(other)).unwrap();
    idle(&mut m);
    assert_eq!(base_of(&m).as_deref(), Some("textures/a/two"));
}

// ---- the Map to target… dialog (Note HL4) ----

use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::target_mod::{overlaps, RECORDS_NOT_IN_SCAN, RECORDS_NO_PLUGIN};

fn harness(m: AppModel, w: f32) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(w, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

const TARGET_ROW: &str = "Target mod (read only; Export writes to the export folder)";

/// The boots project with the target folder read and a scan holding `records`.
fn with_target(dir: &Path, records: Vec<TxstRecord>) -> (AppModel, String) {
    let (mut m, id) = boots(dir);
    assert_eq!(m.set_target_mod(Some(target_folder(dir))), Ok(()));
    landed(&mut m);
    scan(&mut m, records);
    idle(&mut m);
    (m, id)
}

fn open_dialog(m: AppModel, id: &str, w: f32) -> Harness<'static, AppModel> {
    let mut h = harness(m, w);
    h.run();
    let tail = id.rsplit('/').next().unwrap().to_string();
    let pill = h
        .query_all_by_label(id)
        .next()
        .or_else(|| h.query_all_by_label_contains(&tail).next());
    pill.expect("the set pill").click_secondary();
    h.run();
    h.get_by_label("Map to target…").click();
    h.run();
    h
}

const KINDS: [&str; 3] = ["Record ", "Mesh ", "File "];

fn is_row(l: &str) -> bool {
    KINDS.iter().any(|k| l.starts_with(k))
}

/// The AccessKit names of the list rows, in order.
fn row_names(h: &Harness<'static, AppModel>) -> Vec<String> {
    h.query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| is_row(l))
        .collect()
}

fn one_of_each() -> Vec<TxstRecord> {
    vec![trec(
        "FS6Rec",
        "Plug.esp",
        "0x800",
        &[(1, "textures/fs6/rec_d.dds")],
    )]
}

#[test]
fn the_set_menu_offers_map_to_target() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    scan(&mut m, one_of_each());
    let mut h = harness(m, 1280.0);
    h.run();
    let tail = id.rsplit('/').next().unwrap().to_string();
    h.query_all_by_label_contains(&tail)
        .next()
        .expect("the set pill")
        .click_secondary();
    h.run();
    h.get_by_label("Map to target…");
    assert!(h.query_by_label("Map to texture set record…").is_none());
}

#[test]
fn the_dialog_names_the_target_mod_read_only() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    scan(&mut m, one_of_each());
    let h = open_dialog(m, &id, 1280.0);
    h.get_by_label(TARGET_ROW);
    h.get_by_role_and_label(Role::Button, "Choose…");
    assert!(h.query_by_role_and_label(Role::Button, "Clear").is_none());
    let rows = row_names(&h);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("Record FS6Rec"), "{rows:?}");
}

#[test]
fn the_list_has_records_meshes_and_files_with_counts() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = with_target(d.path(), one_of_each());
    let meshes: Vec<String> = m
        .target()
        .unwrap()
        .meshes
        .iter()
        .map(|x| x.base.clone())
        .collect();
    let mut h = open_dialog(m, &id, 1280.0);
    h.get_by_role_and_label(Role::Button, "Clear");
    let rows = row_names(&h);
    // The record, one row per distinct mesh path of the fixture NIF, the file base.
    assert_eq!(rows.len(), meshes.len() + 2, "{rows:?}");
    assert!(rows[0].starts_with("Record "), "{rows:?}");
    for (row, base) in rows[1..].iter().zip(&meshes) {
        assert!(
            row.starts_with("Mesh ") && row.contains(base.as_str()),
            "{row}"
        );
    }
    assert!(rows.last().unwrap().starts_with("File "), "{rows:?}");
    for row in &rows {
        assert!(row.contains("used by ("), "{row}");
    }
    assert!(rows[0].ends_with("used by (1)"), "{rows:?}");
    assert!(rows.last().unwrap().ends_with("used by (0)"), "{rows:?}");
    h.get_by_label("Search targets").type_text("boots");
    h.run();
    let rows = row_names(&h);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("File ") && rows[0].contains("fs6_boots_ir"));
}

#[test]
fn the_picker_says_records_come_from_the_scan() {
    let d = tempfile::tempdir().unwrap();
    let other = trec("Other", "Elsewhere.esp", "0x1", &[(1, "textures/o.dds")]);
    let (m, id) = with_target(d.path(), vec![other]);
    let mut h = open_dialog(m, &id, 1280.0);
    h.get_by_label(RECORDS_NOT_IN_SCAN);
    let rows = row_names(&h);
    assert!(rows.iter().all(|r| !r.starts_with("Record ")), "{rows:?}");
    let file = h
        .query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("File "))
        })
        .expect("the file row");
    file.click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Map").click();
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    let all = sdc_gui::model::sets::views(h.state());
    let v = all.iter().find(|v| v.id == id).unwrap();
    assert_eq!(
        v.txst.as_ref().and_then(|t| t.base.as_deref()),
        Some(BOOTS_BASE)
    );
}

#[test]
fn a_folder_with_no_plugin_says_so_instead_of_a_bare_list() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    let t = d.path().join("plain");
    std::fs::create_dir_all(t.join("textures/x")).unwrap();
    std::fs::write(t.join("textures/x/w.dds"), b"d").unwrap();
    assert_eq!(m.set_target_mod(Some(t)), Ok(()));
    landed(&mut m);
    scan(&mut m, one_of_each());
    let h = open_dialog(m, &id, 1280.0);
    h.get_by_label(RECORDS_NO_PLUGIN);
    assert!(h.query_by_label(RECORDS_NOT_IN_SCAN).is_none());
    let rows = row_names(&h);
    assert!(rows.iter().all(|r| !r.starts_with("Record ")), "{rows:?}");
}

#[test]
fn a_chosen_target_lists_no_scan_record_before_its_read_lands() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    scan(&mut m, one_of_each());
    let target = target_folder(d.path());
    let mut h = open_dialog(m, &id, 1280.0);
    assert_eq!(row_names(&h).len(), 1, "no target: every record");
    // The harness never polls, so the read cannot land.
    h.state_mut().target_picked(target);
    h.run();
    assert!(h.state().target().is_none());
    let rows = row_names(&h);
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn a_relative_path_that_does_not_exist_overlaps_itself_not_a_doubled_one() {
    let cwd = std::env::current_dir().unwrap();
    let rel = Path::new("fs_hl_no_such_dir/inner");
    assert!(overlaps(rel, &cwd.join(rel).join("deeper")));
    assert!(overlaps(&cwd.join(rel), rel));
    assert!(!overlaps(rel, &cwd.join("fs_hl_no_such_dir/other")));
}

#[test]
fn record_rows_are_disabled_on_an_albedo_pbr_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    let t = tempfile::tempdir().unwrap();
    assert_eq!(m.set_target_mod(Some(target_folder(t.path()))), Ok(()));
    landed(&mut m);
    scan(&mut m, one_of_each());
    assert!(sdc_gui::model::sets::views(&m)
        .iter()
        .any(|v| v.id == "landscape/rock01" && v.pbr));
    let mut h = open_dialog(m, "landscape/rock01", 1280.0);
    let mut seen = [false; 3];
    for n in h.query_all_by_role(Role::Button) {
        let Some(l) = n.accesskit_node().label() else {
            continue;
        };
        let Some(i) = KINDS.iter().position(|k| l.starts_with(k)) else {
            continue;
        };
        assert_eq!(n.accesskit_node().is_disabled(), i == 0, "{l}");
        seen[i] = true;
    }
    assert_eq!(seen, [true; 3]);
    let rec = h
        .query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Record "))
        })
        .unwrap();
    rec.hover();
    h.run();
    h.get_by_label("PGPatcher PBR sets name their outputs in the JSON; use Rename outputs");
}

#[test]
fn a_refused_target_is_said_in_the_dialog() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    scan(&mut m, one_of_each());
    let mut h = open_dialog(m, &id, 1280.0);
    h.state_mut().target_picked(d.path().join("export"));
    h.run();
    assert!(h.state().target().is_none());
    h.get_by_label(TARGET_IS_EXPORT);
}

/// A long EDID next to the short ones: every cell of a row (kind, EDID or path, `used by (N)`) stays inside the
/// row and the dialog, in its own column, on one line.
#[test]
fn the_dialog_fits_at_1100_px() {
    let d = tempfile::tempdir().unwrap();
    let long = trec(
        "A_Very_Long_Editor_Id_That_Goes_On_And_On_For_A_While_Before_It_Ends_Somewhere_Far_Right",
        "Plug.esp",
        "0xABCDEF",
        &[(1, "textures/fs6/rec_d.dds")],
    );
    let mut records = one_of_each();
    records.push(long);
    let (m, id) = with_target(d.path(), records);
    let h = open_dialog(m, &id, 1100.0);
    let edge = h.get_by_role_and_label(Role::Button, "Map").rect().max.x;
    let rows: Vec<egui::Rect> = h
        .query_all_by_role(Role::Button)
        .filter(|n| n.accesskit_node().label().is_some_and(|l| is_row(&l)))
        .map(|n| n.rect())
        .collect();
    assert!(rows.len() >= 4, "{rows:?}");
    let labels: Vec<egui::Rect> = h.query_all_by_role(Role::Label).map(|n| n.rect()).collect();
    let mut long_seen = false;
    for row in &rows {
        let mut cells: Vec<egui::Rect> = labels
            .iter()
            .copied()
            .filter(|c| row.contains(c.center()))
            .collect();
        cells.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        assert_eq!(cells.len(), 3, "{row:?}: {cells:?}");
        for c in &cells {
            assert!(c.max.x <= row.max.x + 0.5, "cell {c:?} past row {row:?}");
            assert!(c.max.x <= edge + 0.5, "cell {c:?} past dialog edge {edge}");
            assert!(
                c.height() <= row.height() + 1.0,
                "cell {c:?} wrapped in {row:?}"
            );
        }
        for w in cells.windows(2) {
            assert!(
                w[0].max.x <= w[1].min.x + 0.5,
                "{:?} runs into {:?}",
                w[0],
                w[1]
            );
        }
        long_seen |= cells[1].width() > 300.0;
    }
    assert!(long_seen, "the long EDID row never filled its cell");
}

/// Enter maps the chosen row only while no widget has focus: with Clear focused it presses Clear and maps nothing.
#[test]
fn enter_on_a_focused_button_maps_nothing() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = with_target(d.path(), one_of_each());
    let mut h = open_dialog(m, &id, 1280.0);
    h.get_by_label("Search targets").type_text("boots");
    h.run();
    let file = h
        .query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("File "))
        })
        .expect("the file row");
    file.click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Clear").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    let all = sdc_gui::model::sets::views(h.state());
    let v = all.iter().find(|v| v.id == id).unwrap();
    assert!(v.txst.is_none(), "Enter on Clear also mapped the row");
}

#[test]
fn clear_removes_the_target_and_the_list_goes_back_to_the_scan() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = with_target(d.path(), one_of_each());
    let n = m.target().unwrap().meshes.len() + 2;
    let mut h = open_dialog(m, &id, 1280.0);
    assert_eq!(row_names(&h).len(), n, "{:?}", row_names(&h));
    h.get_by_role_and_label(Role::Button, "Clear").click();
    h.run();
    assert!(h.state().target().is_none());
    assert!(project_text(h.state()).find("target_mod").is_none());
    let rows = row_names(&h);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("Record "), "{rows:?}");
    assert!(h.query_by_role_and_label(Role::Button, "Clear").is_none());
}

/// Screenshots of the dialog at 1100, 1280 and 1600 px into `SDC_SHOT_DIR` (skipped without it). Run alone, like
/// the other `render_` tests.
#[test]
fn render_map_to_target_dialog() {
    let Some(out) = std::env::var_os("SDC_SHOT_DIR") else {
        eprintln!("skipped: set SDC_SHOT_DIR");
        return;
    };
    let long = trec(
        "A_Very_Long_Editor_Id_That_Goes_On_And_On_For_A_While_Before_It_Ends",
        "Plug.esp",
        "0xABCDEF",
        &[(1, "textures/fs6/rec_d.dds")],
    );
    for w in [1100.0, 1280.0, 1600.0] {
        let d = tempfile::tempdir().unwrap();
        let mut records = one_of_each();
        records.push(long.clone());
        for n in 0..12 {
            records.push(trec(&format!("Filler{n:02}"), "Plug.esp", "0x900", &[]));
        }
        let (m, id) = with_target(d.path(), records);
        let mut h = open_dialog(m, &id, w);
        let row = h
            .query_all_by_role(Role::Button)
            .find(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.starts_with("Record Filler"))
            })
            .unwrap();
        row.click();
        h.run();
        let img = h.render().expect("render");
        img.save(Path::new(&out).join(format!("map-target-{w}.png")))
            .expect("save png");
    }
}

// ---- PGPatcher JSON for every PBR set (Note HL5) ----

use sdc_gui::model::sets::MatchFrom;

/// A CS project whose PBR-picked set `armor/lonely` has `_n` (+ `_rmaos` when `rmaos`) and no albedo.
fn lonely(dir: &Path, rmaos: bool) -> (AppModel, String) {
    lonely_rooted(dir, rmaos, false)
}

/// `lonely`, with the project rooted at the mod folder (`mod`, holding `textures/`) when `mod_root`, else at its
/// `textures` folder.
fn lonely_rooted(dir: &Path, rmaos: bool, mod_root: bool) -> (AppModel, String) {
    let (root, rel) = match mod_root {
        true => (dir.join("mod"), "textures/armor"),
        false => (dir.join("textures"), "armor"),
    };
    let r = root.join(rel);
    std::fs::create_dir_all(&r).unwrap();
    png(&r, "lonely_n.png", [128, 128, 255]);
    if rmaos {
        png(&r, "lonely_rmaos.png", [200, 20, 255]);
    }
    let mut m = opened_as_the_app(root, dir.join("export"));
    let n = format!("{rel}/lonely_n.png");
    m.decide(&n, Answer::Subtype(Subtype::PbrNormal));
    m.decide(&n, Answer::Green(GreenConvention::Directx));
    idle(&mut m);
    let id = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.key.ends_with("lonely"))
        .expect("the lonely set")
        .id
        .clone();
    m.set_shader(&id, Some(engine::shader::Shader::Pbr.into()));
    idle(&mut m);
    (m, id)
}

fn view_of(m: &AppModel, id: &str) -> sdc_gui::model::sets::SetView {
    // (clone: `views` is cached)
    sdc_gui::model::sets::views(m)
        .to_vec()
        .into_iter()
        .find(|v| v.id == id)
        .unwrap()
}

/// The written PGPatcher entry whose `match1` is `match1`.
fn entry_of(m: &mut AppModel, match1: &str) -> Value {
    export_through(m);
    idle(m);
    let json: Value = serde_json::from_slice(&std::fs::read(pgp_json_path(m)).unwrap()).unwrap();
    json["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["match1"] == match1)
        .unwrap_or_else(|| panic!("no entry {match1} in {json}"))
        .clone()
}

#[test]
fn a_no_albedo_set_without_a_mapping_keys_on_its_base_path() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = lonely(d.path(), true);
    let v = view_of(&m, &id);
    assert!(v.json && !v.pbr, "{v:?}");
    assert_eq!(v.match_from, Some(MatchFrom::BasePath));
    assert_eq!(v.derived_match.as_deref(), Some(r"armor\lonely"));
    let e = entry_of(&mut m, r"armor\lonely.dds");
    assert_eq!(e["slot1"], r"textures\armor\lonely.dds");
    assert_eq!(e["slot2"], r"textures\pbr\armor\lonely_n.dds");
    assert_eq!(e["slot6"], r"textures\pbr\armor\lonely_rmaos.dds");
}

#[test]
fn a_mapped_no_albedo_set_keys_on_the_mapping() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = lonely(d.path(), true);
    m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
        .unwrap();
    idle(&mut m);
    let v = view_of(&m, &id);
    assert_eq!(v.match_from, Some(MatchFrom::Mapping));
    let e = entry_of(&mut m, r"fs6\fs6_boots_ir.dds");
    assert_eq!(e["slot1"], r"textures\fs6\fs6_boots_ir.dds");
    assert_eq!(e["slot2"], r"textures\fs6\fs6_boots_ir_n.dds");
}

#[test]
fn a_base_mapping_beats_the_albedo_for_the_key() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skyrim_shaped(d.path());
    let id = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.key.ends_with("wall"))
        .unwrap()
        .id
        .clone();
    m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
        .unwrap();
    idle(&mut m);
    let v = view_of(&m, &id);
    assert!(v.pbr);
    assert_eq!(v.match_from, Some(MatchFrom::Mapping));
    let got = exported(&mut m);
    for want in [
        "textures/pbr/fs6/fs6_boots_ir.dds",
        "textures/pbr/fs6/fs6_boots_ir_n.dds",
    ] {
        assert!(got.iter().any(|g| g == want), "{want} in {got:?}");
    }
}

#[test]
fn a_no_albedo_set_without_a_normal_locks_the_normal() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/armor");
    std::fs::create_dir_all(&r).unwrap();
    png(&r, "lonely_rmaos.png", [200, 20, 255]);
    let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    idle(&mut m);
    let id = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.key.ends_with("lonely"))
        .expect("the lonely set")
        .id
        .clone();
    m.set_shader(&id, Some(engine::shader::Shader::Pbr.into()));
    idle(&mut m);
    let e = entry_of(&mut m, r"armor\lonely.dds");
    assert_eq!(e["lock_normal"], true, "{e}");
    assert!(e.get("slot2").is_none(), "{e}");
}

// ---- Missing links are info, conflicts stay warnings (Note HL6) ----

use sdc_gui::model::cs_pbr::{non_lod_nifs, set_key, Kind, SetFacts, StaticsStatus};

const ROCK: &str = "landscape/rock01";

fn at_warning_or_above(p: &sdc_gui::model::bottom::Problem) -> bool {
    matches!(p.level, Level::Blocks | Level::Decide | Level::Warning)
}

/// The fixture's rock set with a texture-set block and `statics` / `txst_edids` as the scan's answer for it.
fn rock_with_scan(dir: &Path, statics: &[&str], txst_edids: &[&str]) -> AppModel {
    let mut m = support::pbr_opened_plain(dir);
    m.add_cs_block(ROCK, Kind::Txst);
    m.apply_cs_template(ROCK, Kind::Txst, "LandscapeMountainSlab")
        .unwrap();
    m.set_cs_edids(ROCK, Kind::Txst, &["LandscapeRock01".into()]);
    let v = view_of(&m, ROCK);
    m.cs_pbr.facts.borrow_mut().insert(
        set_key(&v).unwrap(),
        Ok(SetFacts {
            plugins_unread: false,
            txst_edids: txst_edids.iter().map(|s| s.to_string()).collect(),
            statics: statics.iter().map(|s| s.to_string()).collect(),
        }),
    );
    idle(&mut m);
    m
}

#[test]
fn a_diffuse_no_mesh_uses_still_writes_the_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_with_scan(d.path(), &[], &[]);
    let v = view_of(&m, ROCK);
    assert_eq!(m.statics_status(&v), Some(StaticsStatus::Unused));
    assert!(m.pgp_entry_wanted(&v));
    let text = sdc_gui::model::cs_pbr::statics_text(&StaticsStatus::Unused);
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| p.text == text)
        .unwrap_or_else(|| panic!("no statics row in {rows:?}"));
    assert_eq!(row.level, Level::Info);
    export_through(&mut m);
    idle(&mut m);
    let json: Value = serde_json::from_slice(&std::fs::read(pgp_json_path(&m)).unwrap()).unwrap();
    assert_eq!(json["entries"].as_array().unwrap().len(), 1, "{json}");
    // BM6: no scan on a non-landscape set still drops the entry; the LOD exclusion is unchanged.
    let d2 = tempfile::tempdir().unwrap();
    let mut n = support::pbr_opened_plain(d2.path());
    n.add_cs_block(ROCK, Kind::Txst);
    assert!(!n.pgp_entry_wanted(&view_of(&n, ROCK)));
    let lod = modscan::store::MatchRow {
        copy_id: 1,
        nif_path: "meshes/lod/rocks/rock01_lod_0.nif".into(),
        origin: "A".into(),
        shape_block: 3,
        shape_name: None,
        le_mesh: false,
        skinned: false,
        derived: false,
        load_copy_id: 1,
    };
    assert!(non_lod_nifs(&[lod]).is_empty());
}

/// Colours of the text sections of every painted galley that starts with `start`.
fn text_colours(h: &Harness<'static, AppModel>, start: &str) -> Vec<egui::Color32> {
    colours_of(h, &|t| t.starts_with(start))
}

/// Colours of the text sections of every painted galley whose text is `wanted`.
fn colours_of(h: &Harness<'static, AppModel>, wanted: &dyn Fn(&str) -> bool) -> Vec<egui::Color32> {
    fn walk(s: &egui::Shape, wanted: &dyn Fn(&str) -> bool, out: &mut Vec<egui::Color32>) {
        match s {
            egui::Shape::Text(t) if wanted(&t.galley.job.text) => {
                out.extend(t.galley.job.sections.iter().map(|s| s.format.color));
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, wanted, out)),
            _ => {}
        }
    }
    let mut out = vec![];
    for s in &h.output().shapes {
        walk(&s.shape, wanted, &mut out);
    }
    out
}

fn tall(m: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 2400.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

#[test]
fn no_texture_set_uses_this_is_info() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_with_scan(d.path(), &["meshes/a.nif"], &[]);
    let rows = problems(&m);
    let mine: Vec<_> = rows
        .iter()
        .filter(|p| p.text == sdc_gui::model::cs_pbr::NO_TXST_USES)
        .collect();
    assert!(!mine.is_empty(), "{rows:?}");
    assert!(mine.iter().all(|p| p.level == Level::Info));
    let key = view_of(&m, ROCK).key;
    m.select_set(&key);
    let mut h = tall(m);
    h.run();
    h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
    h.run();
    let c = text_colours(&h, sdc_gui::model::cs_pbr::NO_TXST_USES);
    assert!(!c.is_empty(), "the line is drawn");
    assert!(c.iter().all(|c| *c != sdc_gui::ui::status::AMBER), "{c:?}");
}

/// A scan running, cancelled or failed leaves every origin disabled, so no mesh is listed; one that failed late has
/// emptied the record winners too. An empty answer then says nothing about what uses a diffuse.
#[test]
fn an_unsettled_scan_does_not_say_nothing_uses_the_diffuse() {
    use sdc_gui::model::cs_pbr::{statics_text, NO_TXST_USES};
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_with_scan(d.path(), &[], &[]);
    let unused = statics_text(&StaticsStatus::Unused);
    m.scan_started();
    m.scan_finished(false, false);
    idle(&mut m);
    let v = view_of(&m, ROCK);
    let st = m.statics_status(&v).expect("a texture-set block");
    assert_ne!(statics_text(&st), unused);
    assert!(m.pgp_entry_wanted(&v), "the entry is still written");
    let rows = problems(&m);
    assert!(
        rows.iter()
            .all(|p| p.text != unused && p.text != NO_TXST_USES),
        "{rows:?}"
    );
    m.select_set(&v.key);
    let mut h = tall(m);
    h.run();
    h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
    h.run();
    h.get_by_label(&statics_text(&st));
    assert!(h.query_by_label(NO_TXST_USES).is_none());
}

#[test]
fn a_typed_match_that_matches_nothing_stays_amber() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "match1", Some(json!("")));
    idle(&mut m);
    let v = view_of(&m, ROCK);
    let w = sdc_gui::pgp::prefix::pitfalls(&v.settings, v.derived_match.as_deref().unwrap_or(""));
    assert!(
        w.iter()
            .any(|x| x.starts_with(sdc_gui::pgp::prefix::NO_MATCH) && x.contains("left out")),
        "{w:?}"
    );
    assert!(sdc_gui::model::pbr_export::json_entries(&m)
        .iter()
        .all(|(v, _)| v.id != ROCK));
    m.select_target(sdc_gui::model::SetTarget::view(&v));
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    // By the whole text: the status line's button starts with the same words.
    let c = colours_of(&h, &|t| t == sdc_gui::pgp::prefix::NO_MATCH);
    assert!(!c.is_empty(), "the Match row says so");
    assert!(c.iter().all(|c| *c == sdc_gui::ui::status::AMBER), "{c:?}");
}

#[test]
fn a_no_albedo_set_gets_the_info_row() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = lonely(d.path(), true);
    let want = "No albedo in this set; the mesh keeps textures\\armor\\lonely.dds. A vanilla diffuse isn't sRGB, so it can look washed out";
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| p.text == want)
        .unwrap_or_else(|| panic!("no row for {id} in {rows:?}"));
    assert_eq!(row.level, Level::Info);
    assert!(!sdc_gui::model::bottom::counts_as_ready_problem(row));
}

#[test]
fn a_mapping_onto_a_shipped_file_says_it_replaces_it() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = boots(d.path());
    m.set_target_mod(Some(target_folder(d.path()))).unwrap();
    landed(&mut m);
    m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
        .unwrap();
    idle(&mut m);
    let want = "Replaces textures/fs6/fs6_boots_ir_n.dds of the target mod in the load order";
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| p.text == want)
        .unwrap_or_else(|| panic!("no replaces row in {rows:?}"));
    assert_eq!(row.level, Level::Info);
}

/// Anti-goal: a conflict is not a missing link. Two sets mapped onto one file base still collide: the output-path row
/// stays at Blocks (pins existing behaviour; a mutation downgrading that row to Info fails it).
#[test]
fn collisions_stay_amber() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skyrim_shaped(d.path());
    let ids: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .filter(|v| v.key.ends_with("rock") || v.key.ends_with("leaf"))
        .map(|v| v.id.clone())
        .collect();
    assert_eq!(ids.len(), 2);
    for id in &ids {
        m.map_target(id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
            .unwrap();
        idle(&mut m);
    }
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| {
            p.text
                .contains("both write textures/fs6/fs6_boots_ir_n.dds")
        })
        .unwrap_or_else(|| panic!("no collision row in {rows:?}"));
    assert!(at_warning_or_above(row), "{row:?}");
}

#[test]
fn the_no_albedo_row_names_the_mappings_slot_1() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = lonely(d.path(), true);
    let id = view_of_key(&m, "lonely");
    m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
        .unwrap();
    idle(&mut m);
    let want = "No albedo in this set; the mesh keeps textures\\fs6\\fs6_boots_ir.dds. A vanilla diffuse isn't sRGB, so it can look washed out";
    let rows = problems(&m);
    assert!(rows.iter().any(|p| p.text == want), "{rows:?}");
}

fn view_of_key(m: &AppModel, tail: &str) -> String {
    sdc_gui::model::sets::views(m)
        .iter()
        .find(|v| v.key.ends_with(tail))
        .unwrap()
        .id
        .clone()
}

#[test]
fn the_json_info_rows_follow_whether_the_entry_is_written() {
    // A no-albedo PBR set on a target with no JSON gets no "mesh keeps" row.
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = lonely(d.path(), true);
    assert!(problems(&m)
        .iter()
        .any(|p| p.text.starts_with("No albedo in this set")));
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    assert!(problems(&m)
        .iter()
        .all(|p| !p.text.starts_with("No albedo in this set")));
    // A set that writes no entry gets no statics row.
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_with_scan(d.path(), &[], &[]);
    let text = sdc_gui::model::cs_pbr::statics_text(&StaticsStatus::Unused);
    assert!(problems(&m).iter().any(|p| p.text == text));
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    assert!(problems(&m).iter().all(|p| p.text != text));
}

#[test]
fn the_unused_statics_line_is_not_amber() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_with_scan(d.path(), &[], &["LandscapeRock01"]);
    let key = view_of(&m, ROCK).key;
    m.select_set(&key);
    let mut h = tall(m);
    h.run();
    h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
    h.run();
    let text = sdc_gui::model::cs_pbr::statics_text(&StaticsStatus::Unused);
    let c = text_colours(&h, &text);
    assert!(!c.is_empty(), "the line is drawn");
    assert!(c.iter().all(|c| *c != sdc_gui::ui::status::AMBER), "{c:?}");
}

/// Note HL5: a no-albedo set's JSON slot paths are where the export wrote its files: the game path the entry names
/// is the file's place under the export folder (a project rooted at a `textures` folder keeps that folder, Note HQ1).
#[test]
fn the_json_slots_name_where_the_files_were_written() {
    for (mod_root, mapped) in [(false, false), (true, false), (false, true), (true, true)] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, id) = lonely_rooted(d.path(), true, mod_root);
        let (match1, dir, n, rm) = if mapped {
            (
                r"fs6\fs6_boots_ir.dds",
                "fs6",
                "fs6_boots_ir_n.dds",
                "fs6_boots_ir_m.dds",
            )
        } else {
            (
                r"armor\lonely.dds",
                r"pbr\armor",
                "lonely_n.dds",
                "lonely_rmaos.dds",
            )
        };
        if mapped {
            m.map_target(&id, TargetPick::Files(files(BOOTS_BASE, &[1, 2, 6])))
                .unwrap();
            idle(&mut m);
        }
        let e = entry_of(&mut m, match1);
        let case = format!("mod root {mod_root}, mapped {mapped}");
        for (slot, file) in [("slot2", n), ("slot6", rm)] {
            let named = e[slot].as_str().unwrap_or_else(|| panic!("no {slot}: {e}"));
            assert_eq!(named, format!(r"textures\{dir}\{file}"), "{case}");
            let written = m.export_root().join(named.replace('\\', "/"));
            assert!(written.is_file(), "{case}: {named} is not at {written:?}");
        }
    }
}

/// Note HL5: PGPatcher run on the entry the export wrote for a no-albedo set keeps the mesh's own diffuse; without
/// `slot1` it would point the shape at the missing `textures\pbr\` copy and skip it.
#[test]
fn pgpsim_patches_the_written_no_albedo_entry() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = lonely(d.path(), true);
    let e = entry_of(&mut m, r"armor\lonely.dds");
    let json: Value = serde_json::from_slice(&std::fs::read(pgp_json_path(&m)).unwrap()).unwrap();
    let default = json["default"].clone();
    let mut source = pgpsim::MaterialState::builtin_default();
    source.set_slot_raw(0, r"textures\armor\lonely.dds");
    source.set_slot_raw(1, r"textures\armor\lonely_n.dds");
    let exists = |p: &str| p != r"textures\pbr\armor\lonely.dds";
    let run = |v: &Value| {
        pgpsim::simulate(&pgpsim::SimInput {
            entry: v,
            default: &default,
            nif_path: r"meshes\armor\lonely.nif",
            source: &source,
            exists: &exists,
        })
    };
    match run(&e) {
        pgpsim::SimResult::Patched { material, .. } => {
            assert_eq!(material.slots[0].raw, r"textures\armor\lonely.dds")
        }
        other => panic!("{other:?}"),
    }
    let mut without = e.clone();
    without.as_object_mut().unwrap().remove("slot1");
    assert!(matches!(run(&without), pgpsim::SimResult::Skip(_)));
}

/// An empty typed `match1` drops the set's entry, so the "mesh keeps" row has nothing to say.
#[test]
fn a_set_with_no_entry_gets_no_no_albedo_row() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = lonely(d.path(), true);
    let row = |m: &AppModel| {
        problems(m)
            .iter()
            .any(|p| p.text.starts_with("No albedo in this set"))
    };
    assert!(row(&m));
    m.set_json_value(&id, "match1", Some(json!("")));
    idle(&mut m);
    assert!(sdc_gui::model::pbr_export::json_entries(&m)
        .iter()
        .all(|(v, _)| v.id != id));
    assert!(!row(&m));
}

// ---- the Also export's folders and the target mod (Note PX) ----

use engine::presets::AlsoTarget;

/// `plain` with the Also folders (`textures PBR`, `textures Vanilla`, `textures CM`) under `dir/mods`, saved.
fn with_also(dir: &Path, ticks: &[AlsoTarget]) -> AppModel {
    let mut m = plain(dir);
    m.set_also_location(&dir.join("mods"));
    for t in ticks {
        m.set_also_tick(*t, true);
    }
    assert_eq!(m.also_on(), !ticks.is_empty(), "guard: the cs mode");
    idle(&mut m);
    m.save().unwrap();
    m
}

/// Catches a check of the PBR folder alone, one of all three folders whatever the ticks, and one that takes a CM tick
/// for the CM folder only (its export writes the Vanilla folder too).
#[test]
fn an_also_folder_that_is_the_target_mod_blocks() {
    use AlsoTarget::{Cm, Vanilla};
    let d = tempfile::tempdir().unwrap();
    let mut m = with_also(d.path(), &[]);
    let mods = d.path().join("mods");
    let folder = |n: &str| mods.join(format!("textures {n}"));
    let mut cases = vec![(mods.clone(), true, true)];
    for (name, vanilla, cm) in [
        ("PBR", true, true),
        ("Vanilla", true, true),
        ("CM", false, true),
    ] {
        cases.push((folder(name), vanilla, cm));
        cases.push((folder(name).join("sub"), vanilla, cm));
    }
    for (target, vanilla, cm) in cases {
        assert_eq!(m.set_target_mod(Some(target.clone())), Ok(()));
        assert!(!blocked_row(&m), "no tick: {target:?}");
        for (tick, blocked) in [(Vanilla, vanilla), (Cm, cm)] {
            m.set_also_tick(tick, true);
            assert_eq!(blocked_row(&m), blocked, "{tick:?}: {target:?}");
            m.set_also_tick(tick, false);
        }
        idle(&mut m);
        m.save().unwrap();
    }
}

/// MO2's `mods` folder as the location holds the target mod beside the Also folders. Catches a check of the location.
#[test]
fn a_mods_folder_as_location_is_fine() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_also(d.path(), &[AlsoTarget::Vanilla, AlsoTarget::Cm]);
    let target = d.path().join("mods/My Mod");
    assert_eq!(m.set_target_mod(Some(target)), Ok(()));
    assert!(!blocked_row(&m));
}

/// Neither rename moves the PBR folder. Read before the plan the edit starts lands: that plan would rebuild the blocks
/// whatever their key holds. Catches a key without the Vanilla folder's name.
#[test]
fn renaming_the_vanilla_folder_refreshes_the_block() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_also(d.path(), &[AlsoTarget::Vanilla]);
    m.set_target_mod(Some(d.path().join("mods/My Mod")))
        .unwrap();
    assert!(!blocked_row(&m));
    m.set_also_settings(|c| c.names.vanilla = Some("My Mod".into()));
    assert!(blocked_row(&m), "renamed onto the target");
    m.set_also_settings(|c| c.names.vanilla = None);
    assert!(!blocked_row(&m), "renamed back");
}

#[test]
fn a_target_mod_picked_onto_an_also_folder_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_also(d.path(), &[AlsoTarget::Vanilla]);
    let before = std::fs::read_to_string(project_file(&m)).unwrap();
    let mods = d.path().join("mods");
    for bad in [
        mods.join("textures PBR"),
        mods.join("textures Vanilla"),
        mods.join("textures Vanilla/sub"),
        mods.clone(),
    ] {
        assert_eq!(
            m.set_target_mod(Some(bad.clone())),
            Err(TARGET_IS_EXPORT),
            "{bad:?}"
        );
        assert_eq!(std::fs::read_to_string(project_file(&m)).unwrap(), before);
    }
    assert_eq!(m.set_target_mod(Some(mods.join("textures CM"))), Ok(()));
}

/// Note HF10: the ticks do not run in a scoped export, so a Vanilla folder it never writes does not gate it.
#[test]
fn an_export_of_one_set_is_not_blocked_by_the_vanilla_folder() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skyrim_shaped(d.path());
    m.set_also_location(&d.path().join("mods"));
    m.set_target_mod(Some(d.path().join("mods/textures Vanilla")))
        .unwrap();
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle(&mut m);
    assert!(blocked_row(&m), "the whole project");
    let key = sdc_gui::model::sets::views(&m)[0].key.clone();
    m.export_sets([key].into(), "Export set".into());
    assert!(m.export_scope().is_some(), "guard: Review of one set");
    assert!(!blocked_row(&m));
    m.close_review();
    assert!(blocked_row(&m), "the whole project again");
}

/// With no export folder chosen nothing is written, and the Also folders fall back to names under the opened folder.
/// Catches a check of that fallback, which refuses a mod opened as its own target.
#[test]
fn a_tick_without_an_export_folder_refuses_no_target() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(&root).unwrap();
    let mut m = AppModel::new(Default::default(), None, session());
    m.open_folder(root.clone());
    idle(&mut m);
    m.set_also_tick(AlsoTarget::Vanilla, true);
    assert!(m.also_on() && m.export_folder_chosen().is_none(), "guard");
    assert_eq!(m.set_target_mod(Some(root)), Ok(()));
    assert!(!blocked_row(&m));
}

/// b13: a File row's preview names the file Map writes, the one with the set's own ending.
#[test]
fn a_file_rows_preview_names_the_file_map_writes() {
    let d = tempfile::tempdir().unwrap();
    let tails = [("", Subtype::Diffuse), ("_msn", Subtype::Msn)];
    let (mut m, id) = rock_at(d.path(), "", &tails);
    let shipped = [
        "textures/x/body.dds",
        "textures/x/body_n.dds",
        "textures/x/body_msn.dds",
    ];
    choose_target(&mut m, d.path(), &shipped);
    scan(&mut m, vec![]);
    idle(&mut m);
    let mut h = open_dialog(m, &id, 1280.0);
    h.query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("File "))
        })
        .expect("the file row")
        .click();
    h.run();
    h.get_by_label("slot2: textures/x/body_msn.dds");
}

/// Makes `dir/<at>` a link to `behind`, a folder that is there.
fn link_at(dir: &Path, at: &str, behind: &Path) {
    let link = dir.join(at);
    if link.exists() {
        std::fs::remove_dir_all(&link).unwrap();
    }
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::fs::create_dir_all(behind).unwrap();
    crate::command_check::dir_link(&link, behind);
}

/// The Skyrim-shaped project with `dir/mods/target` as its target mod, which holds one file.
fn with_a_target(dir: &Path) -> (AppModel, PathBuf) {
    let mut m = skyrim_shaped(dir);
    let target = dir.join("mods/target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("theirs.txt"), b"theirs").unwrap();
    m.set_target_mod(Some(target.clone())).unwrap();
    idle(&mut m);
    (m, target)
}

/// What the window says of the export that just ran.
fn said(m: &AppModel) -> String {
    format!("{:?} {:?}", m.export.error, m.export.notes)
}

/// Note SJ: a link below the export folder, or in place of the project's `_sdc`, that leads into the target mod stops
/// the export before anything is written. The same link to a folder beside the target mod changes nothing.
#[test]
fn a_link_into_the_target_mod_below_a_written_folder_refuses_the_export() {
    for at in [
        "export",
        "export/textures",
        "export/PBRNIFPatcher",
        "textures/_sdc",
    ] {
        // An export folder that leads into the target mod is Blocks already (`exporting_into_the_target_mod_is_blocked`).
        for into_target in [true, false].into_iter().skip(usize::from(at == "export")) {
            let d = tempfile::tempdir().unwrap();
            let (mut m, target) = with_a_target(d.path());
            let behind = match into_target {
                true => target.join("inside"),
                false => d.path().join("mods/sibling"),
            };
            link_at(d.path(), at, &behind);
            let before = crate::command_check::disk(&target);
            export_through(&mut m);
            idle(&mut m);
            if into_target {
                assert_eq!(
                    crate::command_check::disk(&target),
                    before,
                    "{at}: {}",
                    said(&m)
                );
                let why = said(&m);
                let folder = at.rsplit('/').next().unwrap();
                assert!(
                    why.contains("The export stops: ") && why.contains("target mod"),
                    "{at}: {why}"
                );
                assert!(why.contains(folder) && !why.contains("-o"), "{at}: {why}");
                assert!(
                    no_files(&d.path().join("export/textures/arch")),
                    "{at}: {why}"
                );
            } else {
                assert!(m.export.error.is_none(), "{at}: {}", said(&m));
                assert!(!no_files(&behind), "{at}: {}", said(&m));
                assert!(pgp_json_path(&m).is_file(), "{at}: {}", said(&m));
            }
        }
    }
}

/// A pin: the engine takes no manifest folder that is a link, wherever it leads, so the guard doesn't ask about it.
#[test]
fn a_linked_records_folder_of_the_export_is_refused_by_the_engine() {
    for into_target in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, target) = with_a_target(d.path());
        let behind = match into_target {
            true => target.join("inside"),
            false => d.path().join("mods/sibling"),
        };
        link_at(d.path(), "export/textures/_sdc", &behind);
        let before = crate::command_check::disk(&target);
        export_through(&mut m);
        idle(&mut m);
        assert_eq!(crate::command_check::disk(&target), before, "{}", said(&m));
        let why = said(&m);
        assert!(why.contains("_sdc must be a regular directory"), "{why}");
    }
}

/// Note SJ3: the project's own records lie in the target mod without any link, so they are written.
#[test]
fn a_project_in_its_own_target_mod_still_exports_and_records() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skyrim_shaped(d.path());
    let root = m.root.clone().unwrap();
    m.set_target_mod(Some(root.clone())).unwrap();
    idle(&mut m);
    export_through(&mut m);
    idle(&mut m);
    assert!(m.export.error.is_none(), "{}", said(&m));
    assert!(pgp_json_path(&m).is_file(), "{}", said(&m));
    assert!(root.join("_sdc/generated.json").is_file(), "{}", said(&m));
    assert!(!said(&m).contains("hash not recorded"), "{}", said(&m));
}

/// A pin: a target mod whose folder was deleted is a path that resolves, with nothing to write into.
#[test]
fn a_deleted_target_mod_folder_does_not_stop_the_export() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, target) = with_a_target(d.path());
    std::fs::remove_dir_all(&target).unwrap();
    export_through(&mut m);
    idle(&mut m);
    assert!(m.export.error.is_none(), "{}", said(&m));
    assert!(
        pgp_json_path(&m).is_file() && !target.exists(),
        "{}",
        said(&m)
    );
}

/// Note SJ: a link made while the textures were encoded is seen by the writers that come after them.
#[test]
fn a_link_made_during_the_run_gets_nothing_into_the_target_mod() {
    for (at, said_of_it) in [
        (
            "export/PBRNIFPatcher",
            "PGPatcher JSON not written: The export stops",
        ),
        (
            "textures/_sdc",
            "_sdc/generated.json not written: The export stops",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, target) = with_a_target(d.path());
        let (dir, behind) = (d.path().to_path_buf(), target.join("inside"));
        std::fs::create_dir_all(&behind).unwrap();
        let before = crate::command_check::disk(&target);
        m.before_finishers = Some(Box::new(move |_| link_at(&dir, at, &behind)));
        export_through(&mut m);
        idle(&mut m);
        assert_eq!(crate::command_check::disk(&target), before, "{}", said(&m));
        assert!(said(&m).contains(said_of_it), "{}", said(&m));
    }
}

/// Note SJ: what a target mod that can't be resolved holds is unknown, so nothing is written.
#[test]
fn a_target_mod_that_cannot_be_resolved_refuses_the_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = skyrim_shaped(d.path());
    let real = d.path().join("mods/real");
    link_at(d.path(), "mods/alias", &real);
    m.set_target_mod(Some(d.path().join("mods/alias"))).unwrap();
    idle(&mut m);
    std::fs::remove_dir(&real).unwrap();
    export_through(&mut m);
    idle(&mut m);
    let why = said(&m);
    assert!(
        why.contains("alias") && why.contains("can't be resolved"),
        "{why}"
    );
    assert!(no_files(&d.path().join("export")), "{why}");
}

/// Note SJ: the folders of an Also export's copies are asked too.
#[test]
fn a_link_in_an_also_folder_into_the_target_mod_writes_nothing_there() {
    for into_target in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, target) = with_a_target(d.path());
        m.set_also_location(&d.path().join("out"));
        m.set_also_tick(AlsoTarget::Vanilla, true);
        idle(&mut m);
        assert!(m.also_on(), "guard");
        let behind = match into_target {
            true => target.join("inside"),
            false => d.path().join("mods/sibling"),
        };
        link_at(d.path(), "out/textures Vanilla/textures", &behind);
        let before = crate::command_check::disk(&target);
        export_through(&mut m);
        idle_long(&mut m);
        if into_target {
            assert_eq!(crate::command_check::disk(&target), before, "{}", said(&m));
            assert!(said(&m).contains("target mod"), "{}", said(&m));
        } else {
            assert!(!no_files(&behind), "{}", said(&m));
        }
    }
}

/// Note SJ: the manifest lies in the output root, which a junction can lead into the target mod while every DDS folder
/// below it leads out again.
#[test]
fn an_output_root_in_the_target_mod_refuses_though_its_dds_folders_lead_out() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, target) = with_a_target(d.path());
    link_at(d.path(), "export/textures", &target.join("textures"));
    for (at, out) in [("textures/arch", "one"), ("textures/pbr", "two")] {
        link_at(&target, at, &d.path().join("mods").join(out));
    }
    let before = crate::command_check::disk(&target);
    export_through(&mut m);
    idle(&mut m);
    assert_eq!(crate::command_check::disk(&target), before, "{}", said(&m));
    assert!(said(&m).contains("target mod"), "{}", said(&m));
}

/// Note SJ: the drafts of NIF edits are no business of a texture export.
#[test]
fn a_dead_draft_folder_does_not_stop_a_texture_export() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = with_a_target(d.path());
    let old = d.path().join("old");
    link_at(d.path(), "textures/_sdc/nif-edits", &old);
    std::fs::remove_dir(&old).unwrap();
    export_through(&mut m);
    idle(&mut m);
    assert!(m.export.error.is_none(), "{}", said(&m));
    assert!(pgp_json_path(&m).is_file(), "{}", said(&m));
}

#[test]
fn a_reload_from_a_save_dialog_during_export_says_to_save_again() {
    use sdc_gui::model::DocKind;
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = with_a_target(d.path());
    m.export.running = Some(Default::default());
    for which in [Some(DocKind::Project), Some(DocKind::SdcToml), None] {
        if let Some(doc) = which {
            m.resolve_external_change(doc, false);
        } else {
            m.resolve_rename_conflict(false);
        }
        assert_eq!(m.status_line, "Wait for the export to end, then save again");
        assert_eq!(
            m.messages.entries().next_back().unwrap().text,
            m.status_line
        );
    }
}

#[test]
fn clearing_a_read_only_flag_updates_problems_even_when_reload_waits() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = with_a_target(d.path());
    m.save().unwrap();
    let file = m.project.as_ref().unwrap().path().to_owned();
    let mut permissions = std::fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&file, permissions).unwrap();
    m.refresh_banner();
    assert!(!m.unsaved() && m.read_only_flags.contains(&file));
    m.export.running = Some(Default::default());
    m.clear_read_only_flag(&file).unwrap();
    assert!(!std::fs::metadata(&file).unwrap().permissions().readonly());
    assert!(!m.read_only_flags.contains(&file));
}

#[test]
fn a_reload_during_export_keeps_the_export_folder() {
    reload_during_export(Some(sdc_gui::model::DocKind::Project));
}

#[test]
fn a_reload_during_export_keeps_the_settings() {
    reload_during_export(Some(sdc_gui::model::DocKind::SdcToml));
}

#[test]
fn a_reload_during_export_on_focus_keeps_the_settings() {
    reload_during_export(None);
}

fn reload_during_export(how: Option<sdc_gui::model::DocKind>) {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = with_a_target(d.path());
    export_through(&mut m);
    assert!(m.export.running.is_some(), "{}", said(&m));
    let path = pgp_json_path(&m);
    let folder = m.export_folder_chosen().unwrap();
    let config = m.project.as_ref().unwrap().text();
    let settings = m.project.as_ref().unwrap().path().to_path_buf();
    let project = project_file(&m);
    let from_disk = std::fs::read_to_string(&project).unwrap();
    let changed = from_disk
        .replace("export'", "elsewhere'")
        .replace("export\"", "elsewhere\"");
    assert_ne!(from_disk, changed, "{from_disk}");
    std::fs::write(&project, &changed).unwrap();
    std::fs::write(&settings, "target = \"vanilla\"\n# saved elsewhere\n").unwrap();
    if let Some(which) = how {
        m.resolve_external_change(which, false);
    } else {
        m.check_sources();
    }
    assert_eq!(m.export_folder_chosen(), Some(folder));
    assert_eq!(m.project.as_ref().unwrap().text(), config);
    idle(&mut m);
    if how.is_none() {
        assert!(m
            .project
            .as_ref()
            .unwrap()
            .text()
            .contains("saved elsewhere"));
    }
    assert!(path.is_file(), "{}", said(&m));
    assert_eq!(std::fs::read_to_string(&project).unwrap(), changed);
    assert!(!d.path().join("elsewhere").exists());
}

#[test]
fn a_reload_cannot_restore_a_new_target_during_export() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, target) = with_a_target(d.path());
    export_through(&mut m);
    assert!(m.export.running.is_some(), "{}", said(&m));
    let file = project_file(&m);
    let text = std::fs::read_to_string(&file).unwrap();
    let edit = text.replace("mods/target", "mods/other");
    assert_ne!(edit, text);
    let (rec, _) = sdc_gui::crash_log::write_recovery_one(&file, &edit).unwrap();
    // Even a hash record written by the finisher must be older for the retry to offer this edit.
    std::fs::File::options()
        .write(true)
        .open(&rec)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        .unwrap();
    m.reload_documents();
    assert_eq!(m.sets_doc.as_ref().unwrap().target_mod(), Some(target));
    assert_eq!(m.status_line, "Reload after the export ends");
    assert_eq!(
        m.messages.entries().next_back().unwrap().text,
        m.status_line
    );
    idle(&mut m);
    assert!(pgp_json_path(&m).is_file(), "{}", said(&m));
    assert_eq!(std::fs::read_to_string(rec).unwrap(), edit);
    m.reload_documents();
    idle(&mut m);
    assert_eq!(
        m.sets_doc.as_ref().unwrap().target_mod(),
        Some(d.path().join("mods/other"))
    );
}

/// Note SJ: the export's guard holds the target of its start, so nothing changes the target while it runs.
#[test]
fn the_target_mod_cannot_change_while_an_export_runs() {
    const NO: &str = "The target mod can't change while an export runs";
    let d = tempfile::tempdir().unwrap();
    let (mut m, target) = with_a_target(d.path());
    let other = d.path().join("mods/other");
    std::fs::create_dir_all(&other).unwrap();
    export_through(&mut m);
    assert!(m.export.running.is_some(), "guard: {}", said(&m));
    let file = project_file(&m);
    let now = |m: &AppModel| m.sets_doc.as_ref().unwrap().target_mod();

    assert_eq!(m.set_target_mod(Some(other.clone())), Err(NO));
    assert_eq!(m.status_line, NO);
    assert_eq!(m.set_target_mod(None), Err(NO));
    // A Map to target picker that was still open.
    m.target_picked(other.clone());
    assert_eq!(m.target_pick_error, Some(NO));
    m.undo();
    assert_eq!(now(&m), Some(target.clone()), "after Undo");

    let text = std::fs::read_to_string(&file).unwrap();
    let edited = text.replace("mods/target", "mods/other");
    assert_ne!(edited, text, "guard: {text}");
    std::fs::write(&file, edited).unwrap();
    m.status_line.clear();
    m.reload_documents();
    assert_eq!(
        (now(&m), m.status_line.as_str()),
        (Some(target.clone()), "Reload after the export ends")
    );
    m.resolve_external_change(sdc_gui::model::DocKind::Project, false);
    assert_eq!(now(&m), Some(target), "after the changed-on-disk dialog");
    idle(&mut m);
}

/// Note SJ: a record the guard bars is kept as pending where `sdc-project.toml` can't take it either.
#[test]
fn a_barred_record_stays_pending_beside_a_read_only_project_file() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, target) = with_a_target(d.path());
    m.save().unwrap();
    let file = project_file(&m);
    let read_only = |on: bool| {
        let mut p = std::fs::metadata(&file).unwrap().permissions();
        p.set_readonly(on);
        std::fs::set_permissions(&file, p).unwrap();
    };
    read_only(true);
    m.reload_documents();
    idle(&mut m);
    let (dir, behind) = (d.path().to_path_buf(), target.join("inside"));
    std::fs::create_dir_all(&behind).unwrap();
    m.before_finishers = Some(Box::new(move |_| link_at(&dir, "textures/_sdc", &behind)));
    export_through(&mut m);
    idle(&mut m);
    read_only(false);
    let pending = m
        .export
        .not_written
        .iter()
        .any(|r| matches!(r.kind, sdc_gui::model::export::RowKind::Sidecar { .. }));
    assert!(pending, "{:?} {}", m.export.not_written, said(&m));
}

/// Note SG (review C3): a PBR set mapped to a shared vanilla path writes its `_n` outside `textures\pbr\`, where any
/// mesh may read it, so it keeps BC7, scan finished or not.
#[test]
fn a_pbr_normal_mapped_outside_textures_pbr_keeps_bc7() {
    use engine::config::Format;
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = lonely(d.path(), true);
    let format = |m: &AppModel| {
        let item = m.item("armor/lonely_n.png").unwrap();
        item.job.as_ref().unwrap().profile.format
    };
    assert_eq!(format(&m), Format::Bc5);
    m.map_target(
        &id,
        TargetPick::Files(files("textures/armor/common", &[2, 6])),
    )
    .unwrap();
    idle(&mut m);
    assert_eq!(format(&m), Format::Bc7);
    m.scan_started();
    m.replan();
    idle(&mut m);
    assert_eq!(format(&m), Format::Bc7, "a scan is running");
}

/// An MO2 instance with an empty Skyrim.esm, so that a finished plugin pass has a plugin.
pub(crate) fn esm_instance() -> tempfile::TempDir {
    let inst = scan_fixture::instance_fixture("+A\n");
    scan_fixture::put(
        inst.path(),
        "Game/Data/Skyrim.esm",
        &b::plugin(esp::FLAG_ESM, &[], &[]),
    );
    scan_fixture::put(inst.path(), "profiles/Default/plugins.txt", b"");
    inst
}

/// Scans the MO2 instance at `root` into `root/scan.db`, cancelled once the plugin pass begins: the NIF lists are
/// whole, the record winners empty.
pub(crate) fn cancelled_plugin_scan(root: &Path) -> PathBuf {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let r = run_scan(root, &cancel, &|p| {
        if p.phase == "plugins" {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    assert!(
        r.notes
            .iter()
            .any(|n| n == modscan::scan::PLUGINS_CANCELLED),
        "premise: {:?}",
        r.notes
    );
    root.join("scan.db")
}

pub(crate) fn run_scan(
    root: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &dyn Fn(modscan::scan::Progress),
) -> modscan::scan::Report {
    let mut st = modscan::store::Store::open(&root.join("scan.db")).unwrap();
    let inst = modscan::mo2::Instance::load(root, None).unwrap();
    let src = modscan::scan::Source::Mo2(inst);
    modscan::scan::run(&src, &mut st, cancel, progress, &|| vec![]).unwrap()
}

/// The rock set with a texture-set block, its scan facts read from the store at `db` as a window opened now reads them.
fn rock_on(dir: &Path, db: &Path) -> AppModel {
    let mut m = support::pbr_opened_plain(dir);
    m.scan_db = Some(db.to_path_buf());
    m.poll();
    m.add_cs_block(ROCK, Kind::Txst);
    m.apply_cs_template(ROCK, Kind::Txst, "LandscapeMountainSlab")
        .unwrap();
    m.set_cs_edids(ROCK, Kind::Txst, &["LandscapeRock01".into()]);
    idle(&mut m);
    m
}

/// Whether Problems and the set's card say no texture set uses the diffuse; the two must agree.
fn says_no_texture_set(mut m: AppModel, case: &str) -> bool {
    use sdc_gui::model::cs_pbr::NO_TXST_USES;
    let listed = problems(&m).iter().any(|p| p.text == NO_TXST_USES);
    let key = view_of(&m, ROCK).key;
    m.select_set(&key);
    let mut h = tall(m);
    h.run();
    // The section stays open from one window to the next.
    if h.query_by_label("EDIDs (the file names, exact case):")
        .is_none()
    {
        h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
        h.run();
    }
    let card = h.query_by_label(NO_TXST_USES).is_some();
    assert_eq!(card, listed, "card and Problems: {case}");
    listed
}

fn check_restarted_statics(db: &Path, expected: StaticsStatus) {
    use sdc_gui::model::cs_pbr::statics_text;

    let d = tempfile::tempdir().unwrap();
    let mut m = rock_on(d.path(), db);
    let v = view_of(&m, ROCK);
    let unused = statics_text(&StaticsStatus::Unused);
    let rows = problems(&m);
    let info = rows.iter().find(|p| p.text == unused).map(|p| p.level);
    assert_eq!(
        (m.statics_status(&v), info),
        (
            Some(expected.clone()),
            (expected == StaticsStatus::Unused).then_some(Level::Info)
        )
    );
    assert!(m.pgp_entry_wanted(&v));
    export_through(&mut m);
    idle(&mut m);
    let json: Value = serde_json::from_slice(&std::fs::read(pgp_json_path(&m)).unwrap()).unwrap();
    assert_eq!(json["entries"].as_array().unwrap().len(), 1, "{json}");
    m.select_set(&v.key);
    let mut h = tall(m);
    h.run();
    if h.query_by_label("EDIDs (the file names, exact case):")
        .is_none()
    {
        h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
        h.run();
    }
    h.get_by_label(&statics_text(&expected));
}

#[test]
fn restarted_statics_with_disabled_origins_do_not_claim_the_diffuse_is_unused() {
    let inst = esm_instance();
    run_scan(
        inst.path(),
        &std::sync::atomic::AtomicBool::new(false),
        &|_| {},
    );
    let db = inst.path().join("scan.db");
    let mut store = modscan::store::Store::open(&db).unwrap();
    assert!(!store.mods().unwrap().is_empty());
    store.begin_scan().unwrap();
    assert!(store.mods().unwrap().is_empty());
    drop(store);
    check_restarted_statics(&db, StaticsStatus::Unsettled);
}

#[test]
fn restarted_statics_after_plugin_cancel_still_report_an_unused_diffuse() {
    let inst = esm_instance();
    let db = cancelled_plugin_scan(inst.path());
    check_restarted_statics(&db, StaticsStatus::Unused);
}

#[test]
fn a_scan_cancelled_while_it_reads_the_plugins_claims_no_missing_record() {
    let inst = esm_instance();
    let db = cancelled_plugin_scan(inst.path());

    let d = tempfile::tempdir().unwrap();
    assert!(!says_no_texture_set(rock_on(d.path(), &db), "cancelled"));
    // A second scan cancelled earlier, and a window opened after it.
    let early = modscan::scan::run(
        &modscan::scan::Source::Mo2(modscan::mo2::Instance::load(inst.path(), None).unwrap()),
        &mut modscan::store::Store::open(&db).unwrap(),
        &std::sync::atomic::AtomicBool::new(true),
        &|_| {},
        &|| vec![],
    );
    assert!(early.is_err(), "premise: cancelled before the plugins");
    let d = tempfile::tempdir().unwrap();
    assert!(!says_no_texture_set(
        rock_on(d.path(), &db),
        "cancelled twice"
    ));

    // A finished plugin pass and a Folder scan, which has no load order, say what they said.
    let off = std::sync::atomic::AtomicBool::new(false);
    run_scan(inst.path(), &off, &|_| {});
    let d = tempfile::tempdir().unwrap();
    assert!(says_no_texture_set(rock_on(d.path(), &db), "finished"));
    modscan::scan::run(
        &modscan::scan::Source::Folder(inst.path().join("mods/A")),
        &mut modscan::store::Store::open(&db).unwrap(),
        &off,
        &|_| {},
        &|| vec![],
    )
    .unwrap();
    let d = tempfile::tempdir().unwrap();
    assert!(says_no_texture_set(rock_on(d.path(), &db), "folder"));
}

/// The Problems rows that say the latest mod scan has no complete results.
fn unread_rows(m: &AppModel) -> Vec<sdc_gui::model::bottom::Problem> {
    problems(m)
        .iter()
        .filter(|p| {
            p.text
                .starts_with("The latest mod scan has no complete results")
        })
        .cloned()
        .collect()
}

/// A window on two sets, one of them PBR with an albedo a grass record may name, reading the scan at `db`.
fn window_on(dir: &Path, db: &Path) -> AppModel {
    let r = dir.join("textures/plants");
    std::fs::create_dir_all(&r).unwrap();
    for (n, c) in [
        ("g.png", [64, 128, 38]),
        ("g_n.png", [128, 128, 255]),
        ("g_rmaos.png", [128, 0, 255]),
        ("h.png", [90, 90, 90]),
    ] {
        png(&r, n, c);
    }
    let mut m = support::opened(dir);
    m.scan_db = Some(db.to_path_buf());
    m.poll();
    idle(&mut m);
    m
}

/// NB-11: one project Warning while the latest mod scan has no complete results.
#[test]
fn problems_warns_while_the_latest_scan_did_not_read_the_plugins() {
    use sdc_gui::model::bottom::{flagged, At, Level};
    let inst = esm_instance();
    let off = std::sync::atomic::AtomicBool::new(false);
    let db = inst.path().join("scan.db");

    let d = tempfile::tempdir().unwrap();
    let mut first = window_on(d.path(), &db);
    assert!(sdc_gui::model::sets::views(&first).len() > 1, "premise");
    assert!(unread_rows(&first).is_empty(), "no scan at all");
    run_scan(inst.path(), &off, &|_| {});
    idle(&mut first);
    assert!(unread_rows(&first).is_empty(), "full scan");

    let d2 = tempfile::tempdir().unwrap();
    let mut second = window_on(d2.path(), &db);
    let ready_before = flagged(&second).ready_rows;

    first.scan_started();
    cancelled_plugin_scan(inst.path());
    first.poll();
    assert!(unread_rows(&first).is_empty(), "while a scan runs");
    first.scan_finished(true, false);
    first.poll();
    second.poll();
    for (m, case) in [(&first, "this window"), (&second, "second window")] {
        let rows = unread_rows(m);
        assert_eq!(rows.len(), 1, "{case}: once, {rows:?}");
        assert_eq!(
            (rows[0].level, &rows[0].at),
            (Level::Warning, &At::Project),
            "{case}"
        );
        // One mark would silence every later such scan.
        assert!(rows[0].mark.is_none(), "{case}: not markable");
        assert!(
            sdc_gui::model::bottom::bulk_markable(&rows).is_empty(),
            "{case}"
        );
    }
    assert_eq!(flagged(&second).ready_rows, ready_before + 1);
    assert!(
        sdc_gui::model::pbr_export::export_blocks(&second).is_empty(),
        "export stays possible"
    );
    let d3 = tempfile::tempdir().unwrap();
    assert_eq!(
        unread_rows(&window_on(d3.path(), &db)).len(),
        1,
        "after a restart"
    );

    // A good scan, then one stopped before it enables its origins, then a restart (bug-179).
    run_scan(inst.path(), &off, &|_| {});
    let early = modscan::scan::run(
        &modscan::scan::Source::Mo2(modscan::mo2::Instance::load(inst.path(), None).unwrap()),
        &mut modscan::store::Store::open(&db).unwrap(),
        &std::sync::atomic::AtomicBool::new(true),
        &|_| {},
        &|| vec![],
    );
    assert!(early.is_err(), "premise: cancelled before the plugins");
    let d4 = tempfile::tempdir().unwrap();
    assert_eq!(
        unread_rows(&window_on(d4.path(), &db)).len(),
        1,
        "stopped early after a good scan"
    );

    // This window's next scan is stopped: its picks come from the same evidence, so the row stays.
    for case in ["stopped", "stopped again, already unsettled"] {
        second.scan_started();
        assert!(unread_rows(&second).is_empty(), "{case}: while it runs");
        second.scan_finished(false, false);
        assert_eq!(unread_rows(&second).len(), 1, "{case}");
    }

    run_scan(inst.path(), &off, &|_| {});
    idle(&mut first);
    assert!(unread_rows(&first).is_empty(), "gone after a full scan");
    modscan::scan::run(
        &modscan::scan::Source::Folder(inst.path().join("mods/A")),
        &mut modscan::store::Store::open(&db).unwrap(),
        &off,
        &|_| {},
        &|| vec![],
    )
    .unwrap();
    idle(&mut first);
    assert!(unread_rows(&first).is_empty(), "a Folder scan");
}

/// A scan stopped early makes no checkpoint, so the stamp of another window stays: a read of the evidence asks again.
#[test]
fn a_read_of_the_evidence_asks_again_whether_the_scan_is_complete() {
    let inst = esm_instance();
    let off = std::sync::atomic::AtomicBool::new(false);
    run_scan(inst.path(), &off, &|_| {});
    let db = inst.path().join("scan.db");
    // Another reader, so that closing the scan's connection checkpoints nothing.
    let _reader = modscan::store::Store::open_read_only(&db).unwrap();
    let d = tempfile::tempdir().unwrap();
    let mut m = window_on(d.path(), &db);
    assert!(unread_rows(&m).is_empty(), "premise: full scan");
    let early = modscan::scan::run(
        &modscan::scan::Source::Mo2(modscan::mo2::Instance::load(inst.path(), None).unwrap()),
        &mut modscan::store::Store::open(&db).unwrap(),
        &std::sync::atomic::AtomicBool::new(true),
        &|_| {},
        &|| vec![],
    );
    assert!(early.is_err(), "premise: cancelled before the plugins");
    m.poll();
    assert!(
        unread_rows(&m).is_empty(),
        "premise: the stamp did not move"
    );
    m.refresh_mesh_votes(false);
    idle(&mut m);
    m.poll();
    assert_eq!(unread_rows(&m).len(), 1);
}

#[test]
fn the_mapping_dialog_of_a_cancelled_plugin_pass_does_not_say_the_mod_is_absent() {
    let inst = scan_fixture::instance_fixture("+A\n");
    let db = cancelled_plugin_scan(inst.path());

    // The mapping dialog's line about the target mod.
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = with_target(d.path(), vec![]);
    m.set_known(sdc_gui::model::known_paths::read(&db).unwrap());
    let h = open_dialog(m, &id, 1280.0);
    h.get_by_label(sdc_gui::model::known_paths::PLUGINS_UNREAD);
    assert!(h.query_by_label(RECORDS_NOT_IN_SCAN).is_none());
}

#[test]
fn a_stopped_window_recovers_after_another_windows_scan() {
    let inst = esm_instance();
    let db = cancelled_plugin_scan(inst.path());
    let d = tempfile::tempdir().unwrap();
    let mut m = window_on(d.path(), &db);
    m.scan_started();
    m.scan_finished(false, false);
    m.poll();
    assert!(m.scan_store_unsettled);
    run_scan(
        inst.path(),
        &std::sync::atomic::AtomicBool::new(false),
        &|_| {},
    );
    m.poll();
    assert!(!m.scan_store_unsettled);
    idle(&mut m);
    assert!(unread_rows(&m).is_empty());
}

#[test]
fn a_failed_scan_look_keeps_the_warning_and_retries_at_the_next_checkpoint() {
    let inst = esm_instance();
    let db = cancelled_plugin_scan(inst.path());
    let d = tempfile::tempdir().unwrap();
    let mut m = window_on(d.path(), &db);
    assert_eq!(unread_rows(&m).len(), 1);
    let original = inst.path().join("saved.db");
    std::fs::rename(&db, &original).unwrap();
    std::fs::write(&db, b"not a database").unwrap();
    m.poll();
    assert_eq!(unread_rows(&m).len(), 1);
    std::fs::remove_file(&db).unwrap();
    std::fs::rename(original, &db).unwrap();
    run_scan(
        inst.path(),
        &std::sync::atomic::AtomicBool::new(false),
        &|_| {},
    );
    m.poll();
    idle(&mut m);
    assert!(unread_rows(&m).is_empty());
}

#[test]
fn a_plugin_unload_in_the_wal_cannot_prove_no_texture_set_uses_a_diffuse() {
    let inst = esm_instance();
    run_scan(
        inst.path(),
        &std::sync::atomic::AtomicBool::new(false),
        &|_| {},
    );
    let db = inst.path().join("scan.db");
    let mut writer = modscan::store::Store::open(&db).unwrap();
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_on(d.path(), &db);
    assert!(unread_rows(&m).is_empty());
    m.cs_pbr.facts.borrow_mut().clear();
    let stamp = || std::fs::metadata(&db).unwrap().modified().unwrap();
    let before = stamp();
    writer.unload_plugins().unwrap();
    assert!(writer.plugins_unread().unwrap());
    assert_eq!(stamp(), before);
    m.evidence_rev += 1;
    assert!(!says_no_texture_set(m, "unloaded in the WAL"));
}

#[test]
fn replacements_share_default_names_across_mapped_sets() {
    use sdc_gui::model::bottom::At;
    use sdc_gui::model::{hot_calls, sets::views, Hot};
    let counts = [10, 20].map(|n| {
        let d = tempfile::tempdir().unwrap();
        let r = d.path().join("textures/textures/boots");
        std::fs::create_dir_all(&r).unwrap();
        png(&r, "plain.png", [60, 70, 80]);
        for i in 1..n {
            png(&r, &format!("clog{i}.png"), [90, 60, 40]);
            png(&r, &format!("clog{i}_n.png"), [128, 128, 255]);
        }
        let (mut m, boots_id) = boots(d.path());
        m.decide(
            "textures/boots/plain.png",
            Answer::Subtype(Subtype::Diffuse),
        );
        for i in 1..n {
            m.decide(
                &format!("textures/boots/clog{i}.png"),
                Answer::Subtype(Subtype::Diffuse),
            );
            let normal = format!("textures/boots/clog{i}_n.png");
            m.decide(&normal, Answer::Subtype(Subtype::Normal));
            m.decide(&normal, Answer::Green(GreenConvention::Directx));
        }
        idle(&mut m);
        let target = target_folder(d.path());
        std::fs::create_dir_all(target.join("Textures/boots")).unwrap();
        std::fs::write(target.join("Textures/boots/plain.dds"), b"x").unwrap();
        m.set_target_mod(Some(target)).unwrap();
        landed(&mut m);
        let plain = view_of_key(&m, "plain");
        let all = views(&m);
        assert_eq!(all.len(), n + 1);
        m.edit_docs("Map to target", None, true, |_, doc| {
            for v in all.iter().filter(|v| v.id != plain) {
                let slots = if v.id == boots_id {
                    &[1, 2, 6][..]
                } else {
                    &[1][..]
                };
                doc.set_txst(
                    &v.id,
                    Some(&sdc_gui::sets_doc::TxstMap {
                        slots: files(BOOTS_BASE, slots).slots,
                        base: Some(BOOTS_BASE.into()),
                        ..Default::default()
                    }),
                );
            }
        });
        idle(&mut m);
        m.invalidate_views();
        let all = views(&m);
        let before = hot_calls(Hot::DefaultBuilds);
        let rows = problems(&m);
        let builds = hot_calls(Hot::DefaultBuilds) - before;
        eprintln!("{n} base mappings: {builds} default builds");
        let got: Vec<_> = rows
            .iter()
            .filter(|p| p.text.starts_with("Replaces "))
            .map(|p| {
                let At::Set { id, .. } = &p.at else {
                    panic!("wrong location")
                };
                (id.clone(), p.text.clone())
            })
            .collect();
        let mut want = vec![];
        for v in all.iter() {
            let paths = if v.id == plain {
                &["textures/boots/plain.dds"][..]
            } else {
                &[
                    "textures/fs6/fs6_boots_ir.dds",
                    "textures/fs6/fs6_boots_ir_n.dds",
                ][..]
            };
            for path in paths {
                want.push((
                    v.id.clone(),
                    format!("Replaces {path} of the target mod in the load order"),
                ));
            }
        }
        assert_eq!(got, want);
        builds
    });
    // Two other passes in Problems resolve output names independently.
    assert_eq!(counts, [3, 3]);
}
