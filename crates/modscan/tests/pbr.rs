//! NB-28 part B: the PBR JSON reader.
mod common;
use common::{instance_fixture, put};
use modscan::mo2::Instance;
use modscan::pbr::{material_object_files, patcher_files, texture_set_files, Named, PbrRead};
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
