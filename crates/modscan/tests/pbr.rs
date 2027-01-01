//! NB-28 part B: the PBR JSON reader.
mod common;
use common::{instance_fixture, put};
use modscan::mo2::Instance;
use modscan::pbr::{
    material_object_files, patcher_files, patcher_files_past_links, texture_set_files, Named,
    PbrJson, PbrRead,
};
use serde_json::{json, Value};

fn fixture() -> tempfile::TempDir {
    let d = instance_fixture("+Out\n+B\n+A\n");
    let r = d.path();
    std::fs::create_dir_all(r.join("mods/Out")).unwrap();
    put(r, "mods/A/PBRNifPatcher/shared.json", b"[]");
    put(
        r,
        "mods/B/PBRNifPatcher/Shared.json",
        b"\xEF\xBB\xBF{\"entries\":[{\"texture\":\"b\",\"my_key\":1},{\"texture\":\"a\"}],\"default\":{\"rename\":\"r\"}}",
    );
    put(
        r,
        "mods/Out/PBRNifPatcher/Shared.json",
        br#"[{"texture":"out"}]"#,
    );
    put(r, "mods/A/PBRNifPatcher/sub/deep.JSON", b"[]");
    put(r, "mods/A/PBRNifPatcher/broken.json", b"[{");
    put(
        r,
        "mods/A/PBRNifPatcher/nodefault.json",
        br#"{"entries":[]}"#,
    );
    put(r, "mods/A/PBRNifPatcher/number.json", b"5");
    put(
        r,
        "mods/A/PBRTextureSets/Rock.json",
        br#"{"roughnessScale":0.5,"unknown":{"x":1}}"#,
    );
    put(
        r,
        "mods/B/PBRTextureSets/rock.json",
        br#"{"roughnessScale":2.0}"#,
    );
    put(
        r,
        "mods/Out/PBRTextureSets/rock.json",
        br#"{"roughnessScale":3.0}"#,
    );
    // Community Shaders reads neither of these two.
    put(r, "mods/A/PBRTextureSets/Upper.JSON", b"{}");
    put(r, "mods/A/PBRTextureSets/sub/Deep.json", b"{}");
    put(r, "mods/A/PBRTextureSets/list.json", b"[]");
    put(
        r,
        "mods/A/PBRMaterialObjects/Snow.json",
        br#"{"roughness":1.0}"#,
    );
    d
}

fn instance(d: &tempfile::TempDir, leave_out: bool) -> Instance {
    let mut i = Instance::load(d.path(), None).unwrap();
    i.leave_out = leave_out.then(|| d.path().join("mods/Out"));
    i
}

fn files(r: &PbrRead) -> Vec<(&str, &str)> {
    r.files.iter().map(|f| (&*f.file, &*f.origin)).collect()
}

fn problems(r: &PbrRead) -> Vec<String> {
    let mut v: Vec<_> = r
        .problems
        .iter()
        .map(|p| {
            let name = p.path.file_name().unwrap().to_string_lossy();
            format!("{name}: {}", p.reason.split(':').next().unwrap())
        })
        .collect();
    v.sort();
    v
}

#[test]
fn patcher_files_are_the_winners_as_they_stand() {
    let d = fixture();
    let r = patcher_files(&instance(&d, true)).unwrap();
    assert_eq!(
        files(&r),
        [
            (r"PBRNifPatcher\Shared.json", "B"),
            (r"PBRNifPatcher\sub\deep.JSON", "A"),
        ]
    );
    let shared = &r.files[0];
    assert!(shared.text.starts_with('{'), "the BOM is gone");
    let (entries, default) = shared.entries();
    assert_eq!(
        entries,
        [
            json!({"texture": "b", "my_key": 1}),
            json!({"texture": "a"})
        ]
    );
    assert_eq!(default, &json!({"rename": "r"}));
    let stem = |s: &str| Named::Stem {
        slot: 0,
        stem: s.into(),
    };
    assert_eq!(shared.named(), [(0, stem("b")), (1, stem("a"))]);
    assert_eq!(
        problems(&r),
        [
            "broken.json: not JSON",
            "nodefault.json: no `default` beside `entries`",
            "number.json: neither a list of entries nor an object with `default` and `entries`",
        ]
    );
    let all = patcher_files(&instance(&d, false)).unwrap();
    assert_eq!(files(&all)[0], (r"PBRNifPatcher\Shared.json", "Out"));
    assert_eq!(all.files[0].entries().1, &Value::Null);
}

#[test]
fn community_shaders_files_are_read_as_the_runtime_finds_them() {
    let d = fixture();
    let r = texture_set_files(&instance(&d, true)).unwrap();
    assert_eq!(files(&r), [(r"PBRTextureSets\rock.json", "B")]);
    assert_eq!(r.files[0].edid(), "rock");
    assert_eq!(r.files[0].content, json!({"roughnessScale": 2.0}));
    assert!(r.files[0].named().is_empty());
    assert_eq!(problems(&r), ["list.json: not a JSON object"]);
    let all = texture_set_files(&instance(&d, false)).unwrap();
    assert_eq!(files(&all), [(r"PBRTextureSets\rock.json", "Out")]);
    let m = material_object_files(&instance(&d, true)).unwrap();
    assert_eq!((m.files[0].edid(), m.problems.len()), ("Snow", 0));
}

#[cfg(windows)]
#[test]
fn a_file_that_cannot_be_read_is_a_problem_not_a_gap() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = fixture();
    let locked = d.path().join("mods/A/PBRMaterialObjects/Snow.json");
    let _held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();
    let r = material_object_files(&instance(&d, true)).unwrap();
    assert!(r.files.is_empty());
    assert_eq!(r.problems.len(), 1);
    assert_eq!(
        (&r.problems[0].path, &*r.problems[0].origin),
        (&locked, "A")
    );
}

/// A bare instance: priority, highest first, B then A.
fn two() -> tempfile::TempDir {
    instance_fixture("+B\n+A\n")
}

/// NB-28 review I10.
#[test]
fn unusable_entries_and_defaults_are_said_and_the_file_stays() {
    let d = two();
    let r = d.path();
    put(
        r,
        "mods/A/PBRNifPatcher/a.json",
        br#"[{"texture":"x"},7,null]"#,
    );
    put(
        r,
        "mods/A/PBRNifPatcher/b.json",
        br#"{"default":42,"entries":[{}]}"#,
    );
    put(
        r,
        "mods/A/PBRNifPatcher/c.json",
        br#"{"default":null,"entries":[{}]}"#,
    );
    put(r, "mods/A/PBRNifPatcher/d.json", b"[{}]");
    let got = patcher_files(&instance(&d, false)).unwrap();
    assert_eq!(files(&got).len(), 4);
    let reasons: Vec<_> = got.problems.iter().map(|p| &*p.reason).collect();
    assert_eq!(
        reasons,
        [
            "entries 1, 2 are not objects",
            "`default` is not an object",
            "`default` is not an object",
        ]
    );
}

/// NB-28 review I10: `entries` and `default` in a Community Shaders file are unknown keys, not PGPatcher's.
#[test]
fn a_community_shaders_file_has_no_entries() {
    let d = two();
    let text = br#"{"entries":[{"texture":"x"}],"default":{}}"#;
    put(d.path(), "mods/A/PBRTextureSets/Rock.json", text);
    let got = texture_set_files(&instance(&d, false)).unwrap();
    let f = &got.files[0];
    assert_eq!(f.named(), []);
    assert!(f.entries().0.is_empty());
}

/// NB-28 review I12: MO2 takes the two spellings as one file; the extension rule is asked of the winner's.
#[test]
fn the_winner_is_found_before_the_extension_rule() {
    let d = two();
    put(d.path(), "mods/A/PBRTextureSets/rock.json", b"{}");
    put(d.path(), "mods/B/PBRTextureSets/rock.JSON", b"{}");
    let got = texture_set_files(&instance(&d, false)).unwrap();
    assert_eq!(files(&got), []);
}

#[test]
fn files_of_one_mod_come_by_path() {
    let d = two();
    for n in ["c", "a", "B"] {
        put(d.path(), &format!("mods/A/PBRNifPatcher/{n}.json"), b"[]");
    }
    let got = patcher_files(&instance(&d, false)).unwrap();
    let names: Vec<_> = got.files.iter().map(PbrJson::edid).collect();
    assert_eq!(names, ["a", "B", "c"]);
}

/// NB-28 review I11: what a link holds is not followed, and no lower copy is given out in its place.
#[cfg(windows)]
#[test]
fn a_linked_folder_hides_the_lower_copies_and_is_a_problem() {
    let d = two();
    let r = d.path();
    put(r, "mods/A/PBRNifPatcher/sub/x.json", b"[]");
    put(r, "mods/A/PBRNifPatcher/y.json", b"[]");
    put(r, "elsewhere/x.json", b"[]");
    std::fs::create_dir_all(r.join("mods/B/PBRNifPatcher")).unwrap();
    // `mklink` takes `/` for a switch.
    let link = r.join("mods").join("B").join("PBRNifPatcher").join("sub");
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(r.join("elsewhere"))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let got = patcher_files(&instance(&d, false)).unwrap();
    assert_eq!(files(&got), [(r"PBRNifPatcher\y.json", "A")]);
    assert_eq!(got.problems.len(), 1, "{:?}", got.problems);
    assert_eq!(
        (&got.problems[0].path, &*got.problems[0].origin),
        (&link, "B")
    );
    // The window keeps what it showed: the copy below the link.
    let window = patcher_files_past_links(&instance(&d, false)).unwrap();
    assert_eq!(
        files(&window),
        [
            (r"PBRNifPatcher\sub\x.json", "A"),
            (r"PBRNifPatcher\y.json", "A")
        ]
    );
}

#[cfg(windows)]
#[test]
fn a_linked_file_hides_the_lower_copy_and_is_a_problem() {
    let d = two();
    let r = d.path();
    put(r, "mods/A/PBRNifPatcher/x.json", b"[]");
    put(r, "elsewhere.json", b"[]");
    std::fs::create_dir_all(r.join("mods/B/PBRNifPatcher")).unwrap();
    let link = r.join("mods/B/PBRNifPatcher/x.json");
    if !common::symlink(&r.join("elsewhere.json"), &link, false) {
        return;
    }
    let got = patcher_files(&instance(&d, false)).unwrap();
    assert_eq!(files(&got), []);
    assert_eq!(got.problems.len(), 1, "{:?}", got.problems);
}

/// NB-28 review I13: a folder that can't be looked up is not the same as one that isn't there.
#[cfg(windows)]
#[test]
fn a_left_out_folder_that_cannot_be_looked_up_is_an_error() {
    let d = two();
    let mut i = instance(&d, false);
    i.leave_out = Some(d.path().join("mods/not there"));
    assert!(patcher_files(&i).is_ok());
    i.leave_out = Some(d.path().join("mods/a<b"));
    assert!(patcher_files(&i).is_err());
}
