//! The NIF commands as functions (Note KB).
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;

use builder::scenes;
use engine::api::CancelToken;
use nif::edit::assign;
use sdc_gui::nif_cmd::rows::*;
use sdc_gui::nif_cmd::{check, diff, info};
use std::path::{Path, PathBuf};

/// `b` with `text` set on its first shape.
fn with(b: &[u8], text: &str) -> Vec<u8> {
    let h = nif::header::Header::parse(b).unwrap();
    let m = nif::model::read_model(b).unwrap();
    let shape = m.shapes[0].block;
    let ops = assign::ops(&h, b, &m, shape, &assign::parse(text).unwrap()).unwrap();
    assert!(!ops.is_empty(), "{text}");
    nif::edit::apply(b, &ops).unwrap().bytes
}

fn put(dir: &Path, rel: &str, b: &[u8]) -> PathBuf {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b).unwrap();
    p
}

type Command = fn(&[PathBuf], bool, &CancelToken, &mut dyn FnMut(Row)) -> Result<Done, Usage>;

fn run(f: Command, inputs: &[&Path], recursive: bool) -> (Done, Vec<Row>) {
    let inputs: Vec<PathBuf> = inputs.iter().map(|p| p.to_path_buf()).collect();
    let mut rows = vec![];
    let done = f(&inputs, recursive, &CancelToken::default(), &mut |r| {
        rows.push(r)
    })
    .unwrap();
    (done, rows)
}

fn paths(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|r| match r {
            Row::Info(i) => i.path.clone(),
            Row::Check { path, .. } | Row::Failed { path, .. } => path.clone(),
            Row::Diff { new, .. } => new.clone(),
        })
        .collect()
}

fn shown(p: &Path) -> String {
    p.display().to_string()
}

#[test]
fn a_folder_is_walked_in_order_with_and_without_recursive() {
    let d = tempfile::tempdir().unwrap();
    let b = scenes::lsp_shape(0, &[]);
    let two = put(d.path(), "b.NIF", &b);
    let one = put(d.path(), "a.nif", &b);
    let deep = put(d.path(), "Sub\\deep\\c.nif", &b);
    put(d.path(), "a.dds", b"x");
    let (done, rows) = run(info, &[d.path()], false);
    assert_eq!(paths(&rows), [shown(&one), shown(&two)]);
    assert_eq!((done.exit_code, done.files), (0, 2));
    let (done, rows) = run(info, &[d.path()], true);
    assert_eq!(paths(&rows), [shown(&one), shown(&two), shown(&deep)]);
    assert_eq!(done.files, 3);
    // A file and a folder in one command.
    let (_, rows) = run(info, &[&deep, d.path()], false);
    assert_eq!(rows.len(), 3);
}

#[test]
fn a_linked_folder_is_not_entered() {
    let d = tempfile::tempdir().unwrap();
    let b = scenes::lsp_shape(0, &[]);
    let one = put(d.path(), "a.nif", &b);
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(d.path().join("loop"))
        .arg(d.path())
        .output()
        .is_ok_and(|o| o.status.success());
    if !made {
        eprintln!("skipped: no junction could be made here");
        return;
    }
    let (_, rows) = run(info, &[d.path()], true);
    assert_eq!(paths(&rows), [shown(&one)]);
    // Named itself, it is an input like any folder.
    let (_, rows) = run(info, &[&d.path().join("loop")], false);
    assert_eq!(rows.len(), 1);
}

#[test]
fn a_broken_file_is_listed_and_the_rest_go_on() {
    let d = tempfile::tempdir().unwrap();
    let b = scenes::lsp_shape(0, &[]);
    put(d.path(), "a.nif", &b);
    let bad = put(d.path(), "b.nif", &b[..b.len() - 9]);
    put(d.path(), "c.nif", &b);
    for f in [info as Command, check] {
        let (done, rows) = run(f, &[d.path()], false);
        assert_eq!((done.exit_code, done.files, done.failed), (1, 3, 1));
        assert_eq!(rows.len(), 3);
        let Row::Failed { path, why } = &rows[1] else {
            panic!("{:?}", rows[1]);
        };
        assert_eq!(*path, shown(&bad));
        assert!(!why.is_empty());
        assert!(!matches!(rows[2], Row::Failed { .. }));
    }
}

#[test]
fn what_cannot_start_is_a_usage_error() {
    let d = tempfile::tempdir().unwrap();
    let say = |inputs: &[PathBuf]| {
        let mut n = 0;
        let e = info(inputs, false, &CancelToken::default(), &mut |_| n += 1).unwrap_err();
        assert_eq!(n, 0, "a row before the refusal");
        e.text
    };
    let missing = d.path().join("gone.nif");
    assert!(say(std::slice::from_ref(&missing)).contains(&shown(&missing)));
    assert!(say(&[d.path().to_path_buf()]).contains("no .nif"));
    put(d.path(), "sub/a.nif", &scenes::lsp_shape(0, &[]));
    assert!(say(&[d.path().to_path_buf()]).contains("--recursive"));
    let dds = put(d.path(), "a.dds", b"x");
    assert!(say(&[dds]).contains("a.dds"));
    assert!(!say(&[]).is_empty());
    let mut rows = vec![];
    assert!(diff(&missing, &missing, &mut |r| rows.push(r)).is_err());
    assert_eq!(rows, []);
}

#[test]
fn info_shows_what_set_takes() {
    let d = tempfile::tempdir().unwrap();
    let b = with(&scenes::lsp_shape(1, &[0.75]), "flag.Own_Emit=on");
    let p = put(d.path(), "a.nif", &b);
    let (_, rows) = run(info, &[&p], false);
    let [Row::Info(i)] = rows.as_slice() else {
        panic!("{rows:?}");
    };
    assert_eq!((i.le, i.blocks, i.shapes.len()), (false, 2, 1));
    let s = &i.shapes[0];
    assert_eq!(s.name.as_deref(), Some("S"));
    assert_eq!(s.kind, "BSTriShape");
    assert_eq!(s.shader.as_deref(), Some("BSLightingShaderProperty"));
    let has = |n: &str, v: &str| s.fields.iter().any(|f| f.name == n && f.value == v);
    assert!(has("env_map_scale", "0.75") && has("flag.Own_Emit", "on"));
    assert!(has("shader_type", "Environment Map"));
    let h = nif::header::Header::parse(&b).unwrap();
    let m = nif::model::read_model(&b).unwrap();
    for f in &s.fields {
        let a = assign::parse(&format!("{}={}", f.name, f.value)).unwrap();
        assert_eq!(assign::ops(&h, &b, &m, 0, &a), Ok(vec![]));
    }
}

#[test]
fn info_shows_extra_data_animations_and_clips() {
    let d = tempfile::tempdir().unwrap();
    let extras = put(d.path(), "extras.nif", &scenes::root_extras());
    let clip = put(d.path(), "clip.nif", &scenes::managed_clip());
    let free = put(d.path(), "free.nif", &scenes::shader_ctrl(false));
    let of = |p: &Path| match run(info, &[p], false).1.remove(0) {
        Row::Info(i) => *i,
        r => panic!("{r:?}"),
    };
    let i = of(&extras);
    let all: Vec<&ExtraInfo> = i
        .extra
        .iter()
        .chain(i.shapes.iter().flat_map(|s| &s.extra))
        .collect();
    let value = |kind: &str| {
        let hit = all.iter().find(|e| e.kind == kind);
        hit.unwrap_or_else(|| panic!("no {kind}: {all:?}"))
            .value
            .clone()
    };
    assert_eq!(value("NiIntegerExtraData").as_deref(), Some("7"));
    assert_eq!(value("NiBooleanExtraData").as_deref(), Some("true"));
    assert_eq!(value("NiFloatExtraData").as_deref(), Some("-0"));
    assert_eq!(value("NiStringExtraData").as_deref(), Some("a\r\nb"));
    let bsx = value("BSXFlags").unwrap();
    assert!(
        bsx.starts_with("131 (") && bsx.contains("Animated"),
        "{bsx}"
    );
    assert_eq!(value("NiStringsExtraData"), None);
    assert!(!of(&clip).clips.is_empty());
    let shaders = of(&free).shapes;
    assert!(shaders.iter().any(|s| !s.controllers.is_empty()));
}

#[test]
fn check_exits_4_on_an_error_and_0_on_a_warning() {
    let d = tempfile::tempdir().unwrap();
    let plain = scenes::lsp_shape(0, &[]);
    let crash = with(&plain, "flag.FaceGen_RGB_Tint=on");
    let odd = with(&plain, "glossiness=2000");
    let found = |b: &[u8]| {
        let p = put(d.path(), "a.nif", b);
        let (done, mut rows) = run(check, &[&p], false);
        match rows.remove(0) {
            Row::Check { findings, .. } => (done.exit_code, findings),
            r => panic!("{r:?}"),
        }
    };
    let (code, f) = found(&crash);
    assert_eq!(code, 4);
    let f = f.iter().find(|f| f.error).unwrap();
    assert_eq!(f.shape.as_deref(), Some("S"));
    assert_eq!(f.text, nif::edit::validate::SKIN_TINT_TYPE);
    let (code, f) = found(&odd);
    assert_eq!(code, 0);
    assert!(
        f.iter().any(|f| !f.error && f.text.contains("2000")),
        "{f:?}"
    );
    // A file that fails outranks a finding.
    put(d.path(), "a.nif", &crash);
    put(d.path(), "b.nif", b"no nif");
    assert_eq!(run(check, &[d.path()], false).0.exit_code, 1);
}

/// A lighting shader one byte short: the model reads without it.
fn cut_shader() -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", scenes::bstri_named(s, 1, -1));
    let mut body = scenes::lsp_body(0, &[], -1, &[]);
    body.pop();
    n.block("BSLightingShaderProperty", body);
    n.bytes()
}

#[test]
fn a_part_that_does_not_read_is_an_error() {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "a.nif", &cut_shader());
    let (done, rows) = run(check, &[&p], false);
    assert_eq!(done.exit_code, 4);
    let [Row::Check { findings, .. }] = rows.as_slice() else {
        panic!("{rows:?}");
    };
    assert!(findings.iter().any(|f| f.error && f.block.is_none()));
    let (_, rows) = run(info, &[&p], false);
    assert!(matches!(&rows[0], Row::Info(i) if !i.problems.is_empty()));
}

#[test]
fn an_le_mesh_is_read_and_named_as_one() {
    let d = tempfile::tempdir().unwrap();
    let mut n = builder::Nif::new(83);
    let s = n.string("S");
    let head = scenes::avobj(scenes::net(s));
    // data, skin, no materials, no active material, no update, shader, alpha
    let body = head.i32(-1).i32(-1).u32(0).i32(-1).u8(0).i32(1).i32(-1).0;
    n.block("NiTriShape", body);
    n.block(
        "BSLightingShaderProperty",
        scenes::lsp_body(0, &[], -1, &[]),
    );
    let p = put(d.path(), "a.nif", &n.bytes());
    let (_, rows) = run(info, &[&p], false);
    let [Row::Info(i)] = rows.as_slice() else {
        panic!("{rows:?}");
    };
    assert!(i.le);
    assert_eq!(i.problems, Vec::<String>::new());
    assert_eq!(i.shapes[0].kind, "NiTriShape");
    assert!(i.shapes[0].fields.iter().any(|f| f.name == "glossiness"));
}

#[test]
fn a_fix_is_given_as_set_takes_it() {
    let d = tempfile::tempdir().unwrap();
    let mut seen = 0;
    let odd = [
        with(&scenes::lsp_shape(0, &[]), "flag.FaceGen_RGB_Tint=on"),
        with(&scenes::lsp_shape(0, &[]), "specular_strength=0"),
        with(&scenes::lsp_shape(0, &[]), "emissive_multiple=0"),
        scenes::one_shape_set(&["Data\\textures\\a.dds", "textures\\a_n.dds"]),
    ];
    for b in odd {
        let p = put(d.path(), "a.nif", &b);
        let Row::Check { findings, .. } = run(check, &[&p], false).1.remove(0) else {
            panic!();
        };
        for fix in findings.iter().filter_map(|f| f.fix.as_deref()) {
            for part in fix.split("; ").filter(|s| s.contains('=')) {
                assert!(assign::parse(part).is_ok(), "{part}");
                seen += 1;
            }
        }
    }
    assert!(seen > 0, "no finding here has a fix with a name");
    // The root's BSXFlags have no name in `set`.
    let b = with(
        &scenes::emit_scene("BSX", 0x83, true),
        "flag.External_Emittance=on",
    );
    let p = put(d.path(), "a.nif", &b);
    let Row::Check { findings, .. } = run(check, &[&p], false).1.remove(0) else {
        panic!();
    };
    let fixes: Vec<_> = findings.iter().filter_map(|f| f.fix.as_deref()).collect();
    let bsx = |f: &&str| f.starts_with("set BSXFlags to 643 (") && f.contains("ExternalEmit");
    assert!(fixes.iter().any(bsx), "{findings:?}");
}

#[test]
fn diff_lists_fields_and_exits_0() {
    let d = tempfile::tempdir().unwrap();
    let b = scenes::lsp_shape(0, &[]);
    let old = put(d.path(), "old.nif", &b);
    let new = put(d.path(), "new.nif", &with(&b, "glossiness=5"));
    let mut rows = vec![];
    let done = diff(&old, &new, &mut |r| rows.push(r)).unwrap();
    assert_eq!((done.exit_code, done.failed), (0, 0));
    let [Row::Diff { blocks, .. }] = rows.as_slice() else {
        panic!("{rows:?}");
    };
    let BlockChange::Fields(f) = &blocks[0].change else {
        panic!("{blocks:?}");
    };
    assert_eq!(
        (f.len(), f[0].name.as_str(), f[0].now.as_deref()),
        (1, "glossiness", Some("5"))
    );
    let bad = put(d.path(), "bad.nif", b"no nif");
    let mut rows = vec![];
    let done = diff(&old, &bad, &mut |r| rows.push(r)).unwrap();
    assert_eq!((done.exit_code, done.failed), (1, 1));
    assert_eq!(paths(&rows), [shown(&bad)]);
}

#[test]
fn a_cancel_stops_before_the_next_file() {
    let d = tempfile::tempdir().unwrap();
    for n in ["a", "b", "c"] {
        put(d.path(), &format!("{n}.nif"), &scenes::lsp_shape(0, &[]));
    }
    let cancel = CancelToken::default();
    let mut rows = 0;
    let done = info(&[d.path().to_path_buf()], false, &cancel, &mut |_| {
        rows += 1;
        cancel.cancel();
    })
    .unwrap();
    assert_eq!(rows, 1);
    assert_eq!((done.exit_code, done.files, done.cancelled), (1, 1, true));
}

#[test]
fn every_row_makes_the_json_round_trip() {
    let d = tempfile::tempdir().unwrap();
    for (i, b) in scenes::all().iter().enumerate() {
        put(d.path(), &format!("{i:02}.nif"), b);
    }
    put(d.path(), "bad.nif", b"no nif");
    let mut rows = run(info, &[d.path()], false).1;
    rows.extend(run(check, &[d.path()], false).1);
    let (a, b) = (d.path().join("00.nif"), d.path().join("04.nif"));
    diff(&a, &b, &mut |r| rows.push(r)).unwrap();
    assert!(rows.len() > 60);
    for r in rows {
        let text = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<Row>(&text).unwrap(), r, "{text}");
    }
}
