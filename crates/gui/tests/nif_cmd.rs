//! The NIF commands as functions (Note KB).
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;

use builder::{scenes, Nif, W};
use engine::api::CancelToken;
use nif::edit::assign;
use sdc_gui::nif_cmd::rows::*;
use sdc_gui::nif_cmd::{self, set, Lookup, MoveRequest, SetRequest, WriteTo};
use std::path::{Path, PathBuf};

// The commands without a load order.
fn info(
    inputs: &[PathBuf],
    recursive: bool,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    nif_cmd::info(inputs, recursive, &Lookup::default(), cancel, row)
}

fn check(
    inputs: &[PathBuf],
    recursive: bool,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    nif_cmd::check(inputs, recursive, &Lookup::default(), cancel, row)
}

fn diff(old: &Path, new: &Path, row: &mut dyn FnMut(Row)) -> Result<Done, Usage> {
    nif_cmd::diff(old, new, &Lookup::default(), row)
}

fn dump(
    file: &Path,
    block: Option<u32>,
    full: bool,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    nif_cmd::dump(file, block, full, &Lookup::default(), cancel, row)
}

fn remove(file: &Path, block: u32, to: &WriteTo, row: &mut dyn FnMut(Row)) -> Result<Done, Usage> {
    nif_cmd::remove(file, block, &Lookup::default(), to, row)
}

fn copy(
    from: &Path,
    block: u32,
    into: &Path,
    under: &str,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    nif_cmd::copy(from, block, into, under, &Lookup::default(), to, row)
}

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

type Run<'a> = dyn Fn(&mut dyn FnMut(Row)) -> Result<Done, Usage> + 'a;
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
            Row::Picture(p) => p.paths[0].clone(),
            Row::Export { path, .. } | Row::Clips { path, .. } | Row::Convert { path, .. } => {
                path.clone()
            }
            Row::Set { path, .. } | Row::Block { path, .. } | Row::Blocks { path, .. } => {
                path.clone()
            }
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

/// A skinned SE shape counts 0 in its own block; its vertices and triangles are in the skin partition.
#[test]
fn info_counts_a_skinned_shape_from_its_partition() {
    let d = tempfile::tempdir().unwrap();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../nif/tests/fixtures/");
    let good = std::fs::read(format!("{dir}TestNifFile_Skinned_SE.nif")).unwrap();
    let counts = |b: &[u8]| {
        let p = put(d.path(), "a.nif", b);
        let (_, rows) = run(info, &[&p], false);
        let [Row::Info(i)] = rows.as_slice() else {
            panic!("{rows:?}");
        };
        let s = i.shapes.iter().find(|s| s.block == 3).unwrap();
        (s.skinned, s.vertices, s.triangles, i.problems.clone())
    };
    let (skinned, vertices, triangles, problems) = counts(&good);
    assert_eq!(
        (skinned, vertices, triangles),
        (true, Some(136), Some(68)),
        "{problems:?}"
    );
    let h = nif::header::Header::parse(&good).unwrap();
    let part = (0..h.sizes.len())
        .find(|i| h.kind(*i) == b"NiSkinPartition")
        .unwrap();
    // The partition's data size: not a whole number of vertices, then none at all.
    let at = h.offsets()[part] + 4;
    let size = u32::from_le_bytes(good[at..at + 4].try_into().unwrap());
    let mut bad = good.clone();
    bad[at..at + 4].copy_from_slice(&(size + 1).to_le_bytes());
    let (_, vertices, triangles, problems) = counts(&bad);
    assert_eq!((vertices, triangles), (None, None));
    assert!(
        problems.iter().any(|p| p.contains("multiple")),
        "{problems:?}"
    );
    let mut doc = nif::write::NifDoc::open(&good).unwrap();
    let mut body = doc.block(part as u32).to_vec();
    body.drain(20..20 + size as usize);
    body[4..8].copy_from_slice(&0u32.to_le_bytes());
    doc.set_block(part as u32, body);
    let (_, vertices, triangles, _) = counts(&doc.bytes());
    assert_eq!((vertices, triangles), (None, None));
}

/// Whatever byte of a partition's head is wrong, or wherever its block is cut: the right counts or none.
#[test]
fn info_never_counts_a_damaged_partition_wrong() {
    let d = tempfile::tempdir().unwrap();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../nif/tests/fixtures/");
    let mut wrong = std::collections::BTreeMap::new();
    for name in [
        "TestNifFile_Skinned_SE.nif",
        "TestNifFile_Skinned_Dynamic_SE.nif",
    ] {
        let good = std::fs::read(format!("{dir}{name}")).unwrap();
        let counts = |b: &[u8]| {
            let p = put(d.path(), "a.nif", b);
            let (_, rows) = run(info, &[&p], false);
            match rows.as_slice() {
                [Row::Info(i)] => i
                    .shapes
                    .iter()
                    .find(|s| s.block == 3)
                    .map(|s| (s.vertices, s.triangles)),
                _ => None,
            }
        };
        let right = counts(&good).unwrap();
        assert_eq!(right, (Some(136), Some(68)), "{name}");
        let h = nif::header::Header::parse(&good).unwrap();
        let part = (0..h.sizes.len())
            .find(|i| h.kind(*i) == b"NiSkinPartition")
            .unwrap();
        let (at, n) = (h.offsets()[part], h.sizes[part] as usize);
        let data = u32::from_le_bytes(good[at + 4..at + 8].try_into().unwrap()) as usize;
        let mut check = |what: String, b: &[u8]| {
            if let Some(got) = counts(b) {
                if got != right && got != (None, None) {
                    wrong.entry((name, got)).or_insert(what);
                }
            }
        };
        for o in (0..20).chain(20 + data..(20 + data + 60).min(n)) {
            for v in [0u8, 1, 0x7f, 0xff] {
                let mut b = good.clone();
                b[at + o] = v;
                check(format!("byte {o} = {v}"), &b);
            }
        }
        for len in (0..n).step_by((n / 60).max(1)) {
            let mut doc = nif::write::NifDoc::open(&good).unwrap();
            doc.set_block(part as u32, good[at..at + len].to_vec());
            check(format!("cut to {len}"), &doc.bytes());
        }
        // The last triangle points past the vertices: one triangle fewer would be a wrong count.
        let mut b = good.clone();
        b[at + n - 2..at + n].copy_from_slice(&[0xFF, 0xFF]);
        check("a triangle past the vertices".into(), &b);
    }
    assert!(wrong.is_empty(), "{wrong:?}");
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
    let names: Vec<&str> = i.nodes.iter().map(|n| &*n.kind).collect();
    assert_eq!(names, Vec::<&str>::new());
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

/// Note KZ: the project file that moves a thing. No field to set: `set` and the editor don't know it.
#[test]
fn info_shows_the_behaviour_file() {
    let d = tempfile::tempdir().unwrap();
    let with = |path: Option<&str>, size: usize| {
        let mut n = Nif::new(100);
        let (root, name) = (n.string("Lever"), n.string("BGED"));
        let path = path.map_or(-1, |p| n.string(p));
        n.block("NiNode", scenes::node(root, &[1], &[]));
        let mut w = W::default().i32(name).i32(path).u8(0).0;
        w.truncate(size);
        n.block("BSBehaviorGraphExtraData", w);
        n.roots = vec![0];
        let file = put(d.path(), "lever.nif", &n.bytes());
        match run(info, &[&file], false).1.remove(0) {
            Row::Info(i) => i.extra[0].value.clone(),
            r => panic!("{r:?}"),
        }
    };
    let path = "GenericBehaviors\\Lever.hkx";
    assert_eq!(with(Some(path), 9).as_deref(), Some(path));
    assert_eq!(with(None, 9), None);
    // What follows the block is not its path.
    assert_eq!(with(Some(path), 4), None);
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
    // An alpha ref to a shader.
    let mut n = builder::Nif::new(100);
    n.block("BSTriShape", scenes::bstri(1, 1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    let p = put(d.path(), "b.nif", &n.bytes());
    let (done, rows) = run(check, &[&p], false);
    assert_eq!(done.exit_code, 4);
    assert!(
        matches!(&rows[0], Row::Check { findings, .. } if findings.iter().any(|f| f.text.contains("alpha")))
    );
}

fn le_shape() -> Vec<u8> {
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
    n.bytes()
}

#[test]
fn an_le_mesh_is_read_and_named_as_one() {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "a.nif", &le_shape());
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
    let plain = scenes::lsp_shape(0, &[]);
    let odd = [
        with(&plain, "flag.FaceGen_RGB_Tint=on"),
        scenes::one_shape_set(&["Data\\textures\\a.dds", "textures\\a_n.dds"]),
    ];
    for (i, b) in odd.iter().enumerate() {
        let p = put(d.path(), &format!("in\\{i}.nif"), b);
        let Row::Check { findings, .. } = run(check, &[&p], false).1.remove(0) else {
            panic!();
        };
        let f = findings.iter().find(|f| f.fix.is_some()).expect("no fix");
        let parts: Vec<&str> = f.fix.as_deref().unwrap().split("; ").collect();
        let out = d.path().join("fixed");
        assert_eq!(
            run_set(&asked(&p, &out, &parts)).0.exit_code,
            0,
            "{parts:?}"
        );
        let fixed = out.join(format!("{i}.nif"));
        let Row::Check { findings, .. } = run(check, &[&fixed], false).1.remove(0) else {
            panic!();
        };
        assert!(
            findings.iter().all(|now| now.text != f.text),
            "{findings:?}"
        );
    }
    // `set` has no slot 10.
    let mut slots = ["textures\\a.dds"; 10];
    slots[9] = "Data\\textures\\a.dds";
    let p = put(d.path(), "ten.nif", &scenes::one_shape_set(&slots));
    let Row::Check { findings, .. } = run(check, &[&p], false).1.remove(0) else {
        panic!();
    };
    let fixes: Vec<_> = findings.iter().filter_map(|f| f.fix.as_deref()).collect();
    assert_eq!(fixes.len(), 1, "{findings:?}");
    assert!(!fixes[0].starts_with("slot10="), "{fixes:?}");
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
    // Without the block, the fix says what it adds.
    let b = with(
        &scenes::emit_scene("BSX", 0x83, false),
        "flag.External_Emittance=on",
    );
    let p = put(d.path(), "b.nif", &b);
    let Row::Check { findings, .. } = run(check, &[&p], false).1.remove(0) else {
        panic!();
    };
    let fixes: Vec<_> = findings.iter().filter_map(|f| f.fix.as_deref()).collect();
    assert!(
        fixes.contains(&"add BSXFlags 512 (ExternalEmit)"),
        "{findings:?}"
    );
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
    rows.extend(run_dump(&b, None, false).1);
    let two = put(d.path(), "two/a.nif", &scenes::two(100));
    let to = into(&d.path().join("out"));
    remove(&two, 1, &to, &mut |r| rows.push(r)).unwrap();
    let two = std::fs::read(&two).unwrap();
    let both = |r: &mut SetRequest| r.shapes = vec!["A".into(), "B".into()];
    let named = set_one(&two, &["name=C"], both).1;
    assert_eq!(notes(&named).len(), 1);
    rows.push(named);
    let (none, cancel) = (Lookup::default(), CancelToken::default());
    let file = [d.path().join("two/a.nif")];
    nif_cmd::export(&file, false, &none, &to, &cancel, &mut |r| rows.push(r)).unwrap();
    assert!(matches!(
        rows.last(),
        Some(Row::Export { .. } | Row::Failed { .. })
    ));
    assert!(rows.len() > 60);
    for r in rows {
        let text = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<Row>(&text).unwrap(), r, "{text}");
    }
}

/// Every file and folder below `d`, with the bytes.
fn tree(d: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    walkdir::WalkDir::new(d)
        .into_iter()
        .map(|e| e.unwrap())
        .map(|e| {
            let b = match e.file_type().is_file() {
                true => std::fs::read(e.path()).unwrap(),
                false => vec![],
            };
            (shown(e.path()), b)
        })
        .collect()
}

fn asked(input: &Path, out: &Path, assignments: &[&str]) -> SetRequest {
    SetRequest {
        inputs: vec![input.to_path_buf()],
        recursive: true,
        out: out.to_path_buf(),
        assignments: assignments.iter().map(|s| s.to_string()).collect(),
        ..SetRequest::default()
    }
}

fn run_set(req: &SetRequest) -> (Done, Vec<Row>) {
    let mut rows = vec![];
    let done = set(req, &CancelToken::default(), &mut |r| rows.push(r)).unwrap();
    (done, rows)
}

fn state(r: &Row) -> &SetState {
    match r {
        Row::Set { state, .. } => state,
        r => panic!("{r:?}"),
    }
}

/// `(name, value)` of shape `block`.
fn fields(b: &[u8], block: u32) -> Vec<(String, String)> {
    let h = nif::header::Header::parse(b).unwrap();
    let m = nif::model::read_model(b).unwrap();
    assign::object_fields(&h, b, &m, block)
}

fn value(b: &[u8], block: u32, name: &str) -> Option<String> {
    fields(b, block)
        .into_iter()
        .find(|f| f.0 == name)
        .map(|f| f.1)
}

fn junction(link: &Path, target: &Path) -> bool {
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn one_value_goes_into_every_file_of_a_folder() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("in"), d.path().join("out"));
    let b = scenes::lsp_shape(0, &[]);
    put(&src, "a.nif", &b);
    put(&src, "sub\\B.nif", &b);
    let before = tree(&src);
    let (done, rows) = run_set(&asked(&src, &out, &["glossiness=5", "flag.Own_Emit=on"]));
    assert_eq!((done.exit_code, done.files), (0, 2));
    assert!(rows.iter().all(|r| *state(r) == SetState::Written));
    assert_eq!(tree(&src), before);
    let want = with(&with(&b, "glossiness=5"), "flag.Own_Emit=on");
    for rel in ["a.nif", "sub\\B.nif"] {
        assert_eq!(std::fs::read(out.join(rel)).unwrap(), want, "{rel}");
    }
    let Row::Set {
        changes, out: at, ..
    } = &rows[1]
    else {
        panic!();
    };
    assert_eq!(*at, shown(&out.join("sub\\B.nif")));
    let BlockChange::Fields(f) = &changes[0].change else {
        panic!("{changes:?}");
    };
    let names: Vec<&str> = f.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["glossiness", "flag.Own_Emit"]);
}

#[test]
fn both_shapes_of_one_name_change_and_no_other() {
    let d = tempfile::tempdir().unwrap();
    let mut n = builder::Nif::new(100);
    let (a, b) = (n.string("A"), n.string("B"));
    for (name, shader) in [(a, 3), (b, 4), (a, 5)] {
        n.block("BSTriShape", scenes::bstri_named(name, shader, -1));
    }
    for _ in 0..3 {
        n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    }
    let p = put(d.path(), "in\\a.nif", &n.bytes());
    let out = d.path().join("out");
    let mut req = asked(&p, &out, &["glossiness=5"]);
    req.shapes = vec!["A".into()];
    assert_eq!(run_set(&req).0.exit_code, 0);
    let b = std::fs::read(out.join("a.nif")).unwrap();
    let gloss = [0, 1, 2].map(|s| value(&b, s, "glossiness").unwrap());
    assert_eq!(gloss, ["5", "80", "5"]);
    // A number means one of them, and what has no name.
    req.overwrite = true;
    req.shapes = vec!["#2".into()];
    assert_eq!(run_set(&req).0.exit_code, 0);
    let b = std::fs::read(out.join("a.nif")).unwrap();
    let gloss = [0, 1, 2].map(|s| value(&b, s, "glossiness").unwrap());
    assert_eq!(gloss, ["80", "80", "5"]);
    // Block 3 is a shader.
    for none in ["#3", "#", "2", ""] {
        req.shapes = vec![none.into()];
        assert_eq!(run_set(&req).0.exit_code, 1, "{none}");
    }
    // The numbers of another file mean other shapes.
    put(d.path(), "in\\b.nif", &n.bytes());
    for (shapes, nodes) in [(vec!["#2".into()], vec![]), (vec![], vec!["#0".into()])] {
        let two = SetRequest {
            inputs: vec![d.path().join("in")],
            shapes,
            nodes,
            ..req.clone()
        };
        let why = set(&two, &CancelToken::default(), &mut |r| panic!("{r:?}")).unwrap_err();
        assert!(why.text.contains("is for one file"), "{}", why.text);
    }
    // The name is exact.
    req.shapes = vec!["a".into()];
    let (done, rows) = run_set(&req);
    assert_eq!((done.exit_code, done.failed), (1, 1));
    assert!(matches!(&rows[0], Row::Failed { why, .. } if why.contains("a")));
}

#[test]
fn a_node_without_a_name_has_a_number() {
    let d = tempfile::tempdir().unwrap();
    let mut n = builder::Nif::new(100);
    n.block("NiNode", scenes::node(-1, &[], &[1]));
    n.block("NiNode", scenes::node(-1, &[], &[]));
    let p = put(d.path(), "in\\a.nif", &n.bytes());
    let out = d.path().join("out");
    let mut req = asked(&p, &out, &["scale=2"]);
    req.nodes = vec!["#1".into()];
    assert_eq!(run_set(&req).0.exit_code, 0);
    let b = std::fs::read(out.join("a.nif")).unwrap();
    let scale = [0, 1].map(|s| value(&b, s, "scale").unwrap());
    assert_eq!(scale, ["1", "2"]);
}

#[test]
fn a_shared_shader_is_refused_for_one_shape_and_changed_once_for_all() {
    let d = tempfile::tempdir().unwrap();
    let b = scenes::two_shapes_one_shader();
    let p = put(d.path(), "in\\a.nif", &b);
    let out = d.path().join("out");
    let mut req = asked(&p, &out, &["glossiness=5"]);
    req.shapes = vec!["A".into()];
    let (_, rows) = run_set(&req);
    assert!(
        matches!(&rows[0], Row::Failed { why, .. } if why.contains("B")),
        "{rows:?}"
    );
    assert!(!out.exists());
    req.shapes = vec![];
    assert_eq!(run_set(&req).0.exit_code, 0);
    let now = std::fs::read(out.join("a.nif")).unwrap();
    assert_eq!(value(&now, 0, "glossiness").as_deref(), Some("5"));
    // The editor's own refusal: a texture path on a shared shader.
    let (_, rows) = run_set(&asked(&p, &d.path().join("o2"), &["slot1=textures\\b.dds"]));
    assert!(
        matches!(&rows[0], Row::Failed { why, .. } if why.contains("shared")),
        "{rows:?}"
    );
    let p = put(d.path(), "in\\b.nif", &scenes::shared_alpha_and_set());
    let (_, rows) = run_set(&asked(&p, &d.path().join("o3"), &["alpha.threshold=9"]));
    assert!(
        matches!(&rows[0], Row::Failed { why, .. } if why.contains("shared")),
        "{rows:?}"
    );
}

#[test]
fn a_shape_that_lacks_it_is_skipped_or_fails_the_file() {
    let d = tempfile::tempdir().unwrap();
    let mut n = builder::Nif::new(100);
    let (a, b) = (n.string("A"), n.string("B"));
    n.block("BSTriShape", scenes::bstri_named(a, 2, -1));
    n.block("BSTriShape", scenes::bstri_named(b, 3, -1));
    n.block(
        "BSLightingShaderProperty",
        scenes::lsp_body(1, &[], -1, &[1.0]),
    );
    n.block(
        "BSLightingShaderProperty",
        scenes::lsp_body(0, &[], -1, &[]),
    );
    let p = put(d.path(), "in\\a.nif", &n.bytes());
    let out = d.path().join("out");
    let mut req = asked(&p, &out, &["env_map_scale=0.5"]);
    let (done, rows) = run_set(&req);
    assert_eq!(done.exit_code, 0);
    let Row::Set { skipped, .. } = &rows[0] else {
        panic!("{rows:?}");
    };
    assert_eq!(skipped.len(), 1);
    assert!(skipped[0].contains("B") && skipped[0].contains("env_map_scale"));
    // Asked for by name, or on no shape at all: the file fails, and what went before it isn't written either.
    req.out = d.path().join("o2");
    for (shapes, set) in [
        (vec!["B".to_string()], "env_map_scale=0.5"),
        (vec![], "alpha.threshold=5"),
    ] {
        req.shapes = shapes;
        req.assignments = vec!["glossiness=5".into(), set.into()];
        let (done, rows) = run_set(&req);
        assert_eq!((done.exit_code, done.failed), (1, 1));
        assert!(matches!(&rows[0], Row::Failed { .. }), "{rows:?}");
        assert!(!req.out.exists());
    }
}

#[test]
fn one_bad_file_leaves_the_others_done() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("in"), d.path().join("out"));
    let b = scenes::lsp_shape(0, &[]);
    put(&src, "a.nif", &b);
    put(&src, "b.nif", b"no nif");
    put(&src, "c.nif", &b);
    let (done, rows) = run_set(&asked(&src, &out, &["glossiness=5"]));
    assert_eq!((done.exit_code, done.files, done.failed), (1, 3, 1));
    assert!(matches!(rows[1], Row::Failed { .. }));
    assert!(out.join("a.nif").exists() && !out.join("b.nif").exists());
    assert!(out.join("c.nif").exists());
}

#[test]
fn a_new_error_stops_the_file_and_an_old_one_does_not() {
    let d = tempfile::tempdir().unwrap();
    let plain = scenes::lsp_shape(0, &[]);
    let p = put(d.path(), "in\\a.nif", &plain);
    let out = d.path().join("out");
    let mut req = asked(&p, &out, &["flag.FaceGen_RGB_Tint=on"]);
    let (done, rows) = run_set(&req);
    assert_eq!((done.exit_code, done.failed), (1, 1));
    let Row::Set {
        state, findings, ..
    } = &rows[0]
    else {
        panic!("{rows:?}");
    };
    assert!(matches!(state, SetState::Refused(_)));
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].text, nif::edit::validate::SKIN_TINT_TYPE);
    assert!(!out.exists());
    req.allow_errors = true;
    let (done, rows) = run_set(&req);
    assert_eq!(done.exit_code, 0);
    assert!(
        matches!(&rows[0], Row::Set { state: SetState::Written, findings, .. } if findings.len() == 1)
    );
    // The same error, there before: the change didn't make it.
    let p = put(
        d.path(),
        "in\\b.nif",
        &with(&plain, "flag.FaceGen_RGB_Tint=on"),
    );
    let (done, rows) = run_set(&asked(&p, &out, &["glossiness=5"]));
    assert_eq!(done.exit_code, 0, "{rows:?}");
}

#[test]
fn a_type_and_its_own_value_in_one_go() {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "in\\a.nif", &scenes::lsp_shape(0, &[]));
    let out = d.path().join("out");
    let r = run_set(&asked(
        &p,
        &out,
        &["shader_type=Environment Map", "env_map_scale=0.5"],
    ));
    assert_eq!(r.0.exit_code, 0, "{:?}", r.1);
    let b = std::fs::read(out.join("a.nif")).unwrap();
    assert_eq!(value(&b, 0, "env_map_scale").as_deref(), Some("0.5"));
}

#[test]
fn a_file_that_has_the_value_is_not_written() {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "in\\a.nif", &scenes::lsp_shape(0, &[]));
    let out = d.path().join("out");
    let (done, rows) = run_set(&asked(&p, &out, &["glossiness=5", "glossiness=80"]));
    assert_eq!((done.exit_code, state(&rows[0])), (0, &SetState::Unchanged));
    assert!(!out.exists());
}

#[test]
fn an_le_mesh_is_changed_too() {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "in\\a.nif", &le_shape());
    let out = d.path().join("out");
    assert_eq!(run_set(&asked(&p, &out, &["glossiness=5"])).0.exit_code, 0);
    let b = std::fs::read(out.join("a.nif")).unwrap();
    assert_eq!(value(&b, 0, "glossiness").as_deref(), Some("5"));
}

#[test]
fn what_cannot_work_is_refused_before_anything_is_written() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    let b = scenes::lsp_shape(0, &[]);
    let p = put(&src, "a.nif", &b);
    put(d.path(), "in2\\A.NIF", &b);
    let file = put(d.path(), "file", b"x");
    let linked = junction(&d.path().join("link"), &src);
    let before = tree(d.path());
    let refused = |req: &SetRequest| {
        let e = set(req, &CancelToken::default(), &mut |r| panic!("{r:?}")).unwrap_err();
        assert_eq!(tree(d.path()), before, "{}", e.text);
        e
    };
    let good = asked(&src, &d.path().join("out"), &["glossiness=5"]);
    for out in ["in", "IN", "in\\deeper", "in2\\..\\in", "in\\new\\..\\."] {
        let mut req = good.clone();
        req.out = d.path().join(out);
        assert!(refused(&req).text.contains("input"), "{out}");
    }
    if linked {
        for out in ["link", "link\\new"] {
            let mut req = good.clone();
            req.out = d.path().join(out);
            refused(&req);
        }
    } else {
        eprintln!("skipped: no junction could be made here");
    }
    // A file named itself: its own folder.
    refused(&asked(&p, &src, &["glossiness=5"]));
    let mut req = good.clone();
    req.out = file;
    refused(&req);
    // Two files for one name, whatever the case.
    let mut req = good.clone();
    req.inputs.push(d.path().join("in2"));
    assert!(refused(&req).text.contains("a.nif"));
    let mut req = good.clone();
    req.assignments.clear();
    refused(&req);
    let mut req = good.clone();
    req.assignments.push("glosiness=1".into());
    let e = refused(&req);
    assert_eq!(e.word, "glosiness");
    assert!(e.known.contains(&"glossiness".to_string()));
}

#[test]
fn a_relative_output_folder_is_the_same_folder() {
    // The current folder of the tests is the crate's; nothing below may be written there.
    let rel = Path::new("tests");
    let e = set(
        &asked(&std::path::absolute(rel).unwrap(), rel, &["glossiness=5"]),
        &CancelToken::default(),
        &mut |r| panic!("{r:?}"),
    );
    assert!(e.unwrap_err().text.contains("input folder"));
}

#[test]
fn what_is_at_the_output_stays() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    let b = scenes::lsp_shape(0, &[]);
    put(&src, "a.nif", &b);
    let out = d.path().join("out");
    let new = with(&b, "glossiness=5");
    // Even with the same bytes.
    for there in [b"mine".as_slice(), &new] {
        let at = put(&out, "a.nif", there);
        let (done, rows) = run_set(&asked(&src, &out, &["glossiness=5"]));
        assert_eq!((done.exit_code, done.kept, done.failed), (1, 1, 0));
        assert!(matches!(state(&rows[0]), SetState::Kept(_)));
        assert_eq!(std::fs::read(at).unwrap(), there);
    }
    put(&out, "a.nif", b"mine");
    let mut req = asked(&src, &out, &["glossiness=5"]);
    req.overwrite = true;
    let (done, _) = run_set(&req);
    assert_eq!(done.exit_code, 0);
    assert_eq!(std::fs::read(out.join("a.nif")).unwrap(), new);
    // A folder with the file's name.
    std::fs::remove_file(out.join("a.nif")).unwrap();
    put(&out, "a.nif\\x", b"x");
    let (done, rows) = run_set(&req);
    assert_eq!(done.exit_code, 1, "{rows:?}");
    assert!(out.join("a.nif\\x").exists());
}

#[test]
fn a_nif_tessalith_exported_is_always_kept() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    let b = scenes::lsp_shape(0, &[]);
    put(&src, "a.nif", &b);
    let export = d.path().join("mod");
    let at = put(&export, "meshes\\armor\\a.nif", b"exported");
    put(
        &export,
        ".sdc\\nif-edits\\meshes\\armor\\a.nif.sdc-nifedit.toml",
        b"record",
    );
    let real = export.join("meshes\\armor");
    let mut outs = vec![real.clone(), export.join("x\\..\\meshes\\armor")];
    let link = d.path().join("elsewhere");
    match junction(&link, &real) {
        true => outs.push(link),
        false => eprintln!("skipped: no junction could be made here"),
    }
    for out in outs {
        let mut req = asked(&src, &out, &["glossiness=5"]);
        req.overwrite = true;
        let (done, rows) = run_set(&req);
        assert_eq!((done.exit_code, done.kept), (1, 1), "{rows:?}");
        assert_eq!(std::fs::read(&at).unwrap(), b"exported");
    }
}

#[test]
fn nothing_is_written_through_a_linked_folder() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    put(&src, "sub\\a.nif", &scenes::lsp_shape(0, &[]));
    let (out, other) = (d.path().join("out"), d.path().join("other"));
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    if !junction(&out.join("sub"), &other) {
        eprintln!("skipped: no junction could be made here");
        return;
    }
    let mut req = asked(&src, &out, &["glossiness=5"]);
    req.overwrite = true;
    let (done, rows) = run_set(&req);
    assert_eq!((done.exit_code, done.kept), (1, 1), "{rows:?}");
    let plain = |why: &str| why.contains(r"out\sub") && !why.contains(r"\\?\");
    assert!(
        matches!(state(&rows[0]), SetState::Kept(why) if plain(why)),
        "{rows:?}"
    );
    assert_eq!(std::fs::read_dir(&other).unwrap().count(), 0);
}

#[test]
fn a_dry_run_says_the_same_and_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("in"), d.path().join("out"));
    let b = scenes::lsp_shape(0, &[]);
    put(&src, "a.nif", &b);
    put(&src, "bad.nif", b"no nif");
    put(&src, "kept.nif", &b);
    put(&src, "same.nif", &with(&b, "glossiness=5"));
    put(&out, "kept.nif", b"mine");
    let mut req = asked(&src, &out, &["glossiness=5"]);
    req.dry_run = true;
    let before = tree(d.path());
    let (dry, mut rows) = run_set(&req);
    assert_eq!(tree(d.path()), before);
    assert_eq!((rows.len(), dry.failed, dry.kept), (4, 1, 1));
    assert_eq!(*state(&rows[0]), SetState::WouldWrite);
    for r in &mut rows {
        if let Row::Set { state, .. } = r {
            if *state == SetState::WouldWrite {
                *state = SetState::Written;
            }
        }
    }
    req.dry_run = false;
    assert_eq!(run_set(&req), (dry, rows));
}

#[test]
fn a_cancelled_set_leaves_whole_files() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("in"), d.path().join("out"));
    let b = scenes::lsp_shape(0, &[]);
    for n in ["a", "b", "c"] {
        put(&src, &format!("{n}.nif"), &b);
    }
    let cancel = CancelToken::default();
    let done = set(&asked(&src, &out, &["glossiness=5"]), &cancel, &mut |_| {
        cancel.cancel()
    })
    .unwrap();
    assert_eq!((done.exit_code, done.files, done.cancelled), (1, 1, true));
    let files = tree(&out);
    assert_eq!(
        files.len(),
        2,
        "the folder and one file: {:?}",
        files.keys()
    );
    assert_eq!(files[&shown(&out.join("a.nif"))], with(&b, "glossiness=5"));
}

#[test]
fn diff_takes_two_files_and_no_folder() {
    let d = tempfile::tempdir().unwrap();
    let b = scenes::lsp_shape(0, &[]);
    let p = put(d.path(), "two\\a.nif", &b);
    put(d.path(), "two\\b.nif", &b);
    put(d.path(), "one\\a.nif", &b);
    std::fs::create_dir(d.path().join("none")).unwrap();
    let (two, one, none) = (
        d.path().join("two"),
        d.path().join("one"),
        d.path().join("none"),
    );
    for (x, y) in [(&two, &none), (&one, &p), (&p, &one), (&one, &one)] {
        assert!(diff(x, y, &mut |r| panic!("{r:?}")).is_err(), "{x:?} {y:?}");
    }
}

#[test]
fn an_output_folder_whose_link_leads_nowhere_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "in\\a.nif", &scenes::lsp_shape(0, &[]));
    let (gone, link) = (d.path().join("gone"), d.path().join("link"));
    std::fs::create_dir(&gone).unwrap();
    if !junction(&link, &gone) {
        eprintln!("skipped: no junction could be made here");
        return;
    }
    std::fs::remove_dir(&gone).unwrap();
    for out in [link.clone(), link.join("sub")] {
        let mut req = asked(&p, &out, &["glossiness=5"]);
        req.dry_run = true;
        let e = set(&req, &CancelToken::default(), &mut |r| panic!("{r:?}")).unwrap_err();
        assert!(e.text.contains("link"), "{}", e.text);
    }
}

#[test]
fn a_linked_file_is_kept_and_a_linked_input_is_no_output() {
    let d = tempfile::tempdir().unwrap();
    let b = scenes::lsp_shape(0, &[]);
    let p = put(d.path(), "in\\a.nif", &b);
    let other = put(d.path(), "in\\b.nif", &b);
    let real = put(d.path(), "real\\x.nif", &b);
    let out = d.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let link = out.join("a.nif");
    if std::os::windows::fs::symlink_file(&real, &link).is_err() {
        eprintln!("skipped: no file link could be made here");
        return;
    }
    let mut req = asked(&p, &out, &["glossiness=5"]);
    req.overwrite = true;
    for dry_run in [true, false] {
        req.dry_run = dry_run;
        let (done, rows) = run_set(&req);
        assert_eq!((done.exit_code, done.kept), (1, 1), "{rows:?}");
    }
    assert_eq!(std::fs::read(&real).unwrap(), b);
    // The link is an input now, and so would be its own output.
    req.inputs = vec![link, other];
    assert!(set(&req, &CancelToken::default(), &mut |r| panic!("{r:?}")).is_err());
    assert!(!out.join("b.nif").exists());
}

#[test]
fn a_folder_link_named_like_a_mesh_is_no_mesh() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "in\\a.nif", &scenes::lsp_shape(0, &[]));
    let other = d.path().join("other");
    std::fs::create_dir(&other).unwrap();
    if !junction(&d.path().join("in\\b.nif"), &other) {
        eprintln!("skipped: no junction could be made here");
        return;
    }
    let (done, rows) = run(info, &[&d.path().join("in")], true);
    assert_eq!((done.exit_code, rows.len()), (0, 1), "{rows:?}");
}

fn run_dump(file: &Path, block: Option<u32>, full: bool) -> (Done, Vec<Row>) {
    let mut rows = vec![];
    let done = dump(file, block, full, &CancelToken::default(), &mut |r| {
        rows.push(r)
    })
    .unwrap();
    (done, rows)
}

/// `(number, type, reason, fields)` of a dumped block.
fn dumped(r: &Row) -> (u32, &str, Option<&str>, &[DumpField]) {
    match r {
        Row::Block {
            block,
            kind,
            raw,
            fields,
            ..
        } => (*block, kind, raw.as_deref(), fields),
        r => panic!("{r:?}"),
    }
}

/// The field `path` (`Name`, or `Name.Name`) of a dumped block.
fn field<'a>(v: &'a [DumpField], path: &str) -> &'a DumpField {
    let (first, rest) = path
        .split_once('.')
        .map_or((path, None), |(a, b)| (a, Some(b)));
    let f = v
        .iter()
        .find(|f| f.name == first)
        .unwrap_or_else(|| panic!("no {path} in {v:?}"));
    rest.map_or(f, |r| field(&f.fields, r))
}

#[test]
fn dump_gives_every_block_and_field() {
    let d = tempfile::tempdir().unwrap();
    for b in scenes::all() {
        let p = put(d.path(), "a.nif", &b);
        let h = nif::header::Header::parse(&b).unwrap();
        let (done, rows) = run_dump(&p, None, true);
        assert_eq!(
            (done.exit_code, done.files, rows.len()),
            (0, 1, h.sizes.len())
        );
        for (i, r) in rows.iter().enumerate() {
            let (block, kind, raw, fields) = dumped(r);
            assert_eq!((block as usize, kind.as_bytes(), raw), (i, h.kind(i), None));
            let read = nif::schema::read(&h, &b, i, usize::MAX).unwrap();
            let names: Vec<_> = read.iter().map(|n| (n.name, n.ty, n.at as u32)).collect();
            let got: Vec<_> = fields.iter().map(|f| (&*f.name, &*f.kind, f.at)).collect();
            assert_eq!(got, names);
        }
    }
}

#[test]
fn a_dumped_value_says_what_it_means() {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "a.nif", &scenes::two(100));
    let (_, rows) = run_dump(&p, None, false);
    let value = |b: usize, f: &str| field(dumped(&rows[b]).3, f).value.clone();
    let some = |s: &str| Some(s.to_string());
    assert_eq!(value(1, "Name"), some("A"));
    assert_eq!(
        value(1, "Shader Property"),
        some("3 (BSLightingShaderProperty)")
    );
    assert_eq!(value(1, "Controller"), None);
    assert_eq!(value(1, "Scale"), some("1"));
    assert_eq!(value(1, "Translation"), None);
    assert_eq!(value(1, "Translation.x"), some("0"));
    // An enum by its name, flags by what is set, a bit field by its parts.
    assert_eq!(value(3, "Shader Type"), some("0 (Default)"));
    let flags = Some("33 (ZBuffer_Write, Vertex_Colors)".to_string());
    assert_eq!(value(3, "Shader Flags 2"), flags);
    let bits = field(dumped(&rows[7]).3, "Flags");
    assert_eq!(bits.value, some("237"));
    let on = field(&bits.fields, "Alpha Blend");
    assert_eq!((on.value.as_deref(), &*on.kind), (Some("1"), ""));
    let kids = field(dumped(&rows[0]).3, "Children");
    assert_eq!(
        (kids.len, kids.fields.len(), &kids.value),
        (Some(2), 2, &None)
    );
    assert_eq!(kids.fields[1].value, some("2 (BSTriShape)"));
    let set = field(dumped(&rows[5]).3, "Textures");
    assert_eq!(field(&set.fields[0].fields, "Value").value, some("a.dds"));
}

#[test]
fn a_long_list_is_cut_unless_full_is_asked_for() {
    let d = tempfile::tempdir().unwrap();
    let mut n = Nif::new(100);
    n.block("NiNode", scenes::node(-1, &[], &[-1; 40]));
    let p = put(d.path(), "a.nif", &n.bytes());
    for (full, shown) in [(false, 32), (true, 40)] {
        let (_, rows) = run_dump(&p, None, full);
        let kids = field(dumped(&rows[0]).3, "Children");
        assert_eq!((kids.len, kids.fields.len()), (Some(40), shown));
    }
}

#[test]
fn dump_says_why_a_block_is_raw_and_takes_one_block() {
    let d = tempfile::tempdir().unwrap();
    let mut n = Nif::new(100);
    n.block("NiNode", scenes::node(-1, &[], &[]));
    n.block("SomethingElse", vec![1, 2]);
    let p = put(d.path(), "a.nif", &n.bytes());
    let (done, rows) = run_dump(&p, None, false);
    assert_eq!((done.exit_code, rows.len()), (0, 2));
    let (_, kind, raw, fields) = dumped(&rows[1]);
    assert!(kind == "SomethingElse" && raw.is_some() && fields.is_empty());
    let (_, rows) = run_dump(&p, Some(1), false);
    assert_eq!((rows.len(), dumped(&rows[0]).0), (1, 1));

    let refused = |file: &Path, block| {
        let c = CancelToken::default();
        dump(file, block, false, &c, &mut |r| panic!("{r:?}"))
            .unwrap_err()
            .text
    };
    assert!(refused(&p, Some(2)).contains("no block 2"));
    refused(d.path(), None);
    refused(&d.path().join("gone.nif"), None);

    let bad = put(d.path(), "bad.nif", b"no nif");
    let (done, rows) = run_dump(&bad, Some(9), false);
    assert_eq!((done.exit_code, done.failed), (1, 1));
    assert!(matches!(&rows[..], [Row::Failed { .. }]));

    let c = CancelToken::default();
    let mut rows = 0;
    let done = dump(&p, None, false, &c, &mut |_| {
        rows += 1;
        c.cancel();
    });
    assert_eq!(
        (rows, done.unwrap()),
        (
            1,
            Done {
                exit_code: 1,
                files: 1,
                failed: 0,
                kept: 0,
                cancelled: true
            }
        )
    );
}

/// `sdc` reads the rows with serde_json, which stops at 128 levels.
#[test]
fn the_deepest_block_makes_the_json_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let mut deepest = 0;
    for n in 0..80 {
        // target, modes, use; unions of one, then a sphere
        let mut w = W::default().i32(-1).u32(0).u32(0).u8(1);
        for _ in 0..n {
            w = w.u32(4).u32(1);
        }
        let mut f = Nif::new(100);
        f.block("NiCollisionData", w.u32(0).fs(&[0.0; 4]).0);
        let p = put(d.path(), "a.nif", &f.bytes());
        let (_, rows) = run_dump(&p, None, true);
        if dumped(&rows[0]).2.is_none() {
            deepest = n;
        }
        // In an answer in a message, as it is sent.
        let sent = serde_json::json!({"message": {"answer": {"rows": rows}}}).to_string();
        let mut got: serde_json::Value = serde_json::from_str(&sent).unwrap();
        let got = got["message"]["answer"]["rows"].take();
        assert_eq!(serde_json::from_value::<Vec<Row>>(got).unwrap(), rows);
    }
    assert!(deepest >= 5, "{deepest}");
}

fn into(out: &Path) -> WriteTo {
    WriteTo {
        out: out.to_path_buf(),
        ..WriteTo::default()
    }
}

struct Changed {
    done: Done,
    state: SetState,
    row: Row,
}

fn blocks_row(f: impl FnOnce(&mut dyn FnMut(Row)) -> Result<Done, Usage>) -> Changed {
    let mut rows = vec![];
    let done = f(&mut |r| rows.push(r)).unwrap();
    assert_eq!((rows.len(), done.files), (1, 1));
    let row = rows.remove(0);
    let Row::Blocks { state, .. } = &row else {
        panic!("{row:?}");
    };
    Changed {
        done,
        state: state.clone(),
        row,
    }
}

#[test]
fn a_block_is_removed_into_another_folder() {
    let d = tempfile::tempdir().unwrap();
    let b = scenes::two(100);
    let p = put(d.path(), "in/a.nif", &b);
    let out = d.path().join("out");
    let c = blocks_row(|r| remove(&p, 1, &into(&out), r));
    assert_eq!((c.done.exit_code, &c.state), (0, &SetState::Written));
    let Row::Blocks {
        path,
        out: at,
        removed,
        added,
        notes,
        findings,
        ..
    } = c.row
    else {
        unreachable!()
    };
    assert_eq!((path, at), (shown(&p), shown(&out.join("a.nif"))));
    let gone = [
        (1, "BSTriShape"),
        (3, "BSLightingShaderProperty"),
        (5, "BSShaderTextureSet"),
    ];
    assert_eq!(removed, gone.map(|(n, k)| (n, k.to_string())));
    assert!(added.is_empty() && findings.is_empty());
    assert!(notes.len() == 1 && notes[0].starts_with("B: "), "{notes:?}");
    let want = nif::blocks::remove(&b, 1).unwrap().bytes;
    assert_eq!(std::fs::read(out.join("a.nif")).unwrap(), want);
    assert_eq!(std::fs::read(&p).unwrap(), b);
}

#[test]
fn a_block_is_copied_into_the_other_file_s_name() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (scenes::two(100), scenes::managed_clip());
    let from = put(d.path(), "from/x.nif", &a);
    let to = put(d.path(), "to/y.nif", &b);
    let out = d.path().join("out");
    let c = blocks_row(|r| copy(&from, 1, &to, "Root", &into(&out), r));
    assert_eq!((c.done.exit_code, &c.state), (0, &SetState::Written));
    let Row::Blocks { path, added, .. } = c.row else {
        unreachable!()
    };
    assert_eq!((path, added.len()), (shown(&to), 4));
    let want = nif::blocks::copy(&a, 1, &b, b"Root").unwrap().bytes;
    assert_eq!(std::fs::read(out.join("y.nif")).unwrap(), want);
    assert!(!out.join("x.nif").exists());
    assert_eq!(
        (std::fs::read(&from).unwrap(), std::fs::read(&to).unwrap()),
        (a, b)
    );
    // Into the file itself is fine, one name twice or not.
    let c = blocks_row(|r| copy(&from, 1, &from, "Root", &into(&out), r));
    assert_eq!(c.state, SetState::Written);
}

/// A name is written in the file as Windows-1252.
#[test]
fn a_node_with_an_accent_is_found() {
    let d = tempfile::tempdir().unwrap();
    let mut n = Nif::new(100);
    n.string("1p2e");
    n.block("NiNode", scenes::node(0, &[], &[]));
    let mut b = n.bytes();
    let at = b.windows(4).position(|w| w == b"1p2e").unwrap();
    b[at..at + 4].copy_from_slice(b"\xc9p\xe9e");
    let to = put(d.path(), "to.nif", &b);
    let from = put(d.path(), "from.nif", &scenes::two(100));
    let c = blocks_row(|r| {
        copy(
            &from,
            1,
            &to,
            "\u{c9}p\u{e9}e",
            &into(&d.path().join("out")),
            r,
        )
    });
    assert_eq!(c.state, SetState::Written);
}

fn refused(c: &Changed) -> &str {
    match &c.state {
        SetState::Refused(why) if c.done.exit_code == 1 && c.done.failed == 1 => why,
        s => panic!("{s:?} {:?}", c.done),
    }
}

#[test]
fn a_change_that_would_break_the_mesh_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "a.nif", &scenes::managed_clip());
    let out = into(&d.path().join("out"));
    let c = blocks_row(|r| remove(&p, 5, &out, r));
    assert!(
        refused(&c).contains("NiDefaultAVObjectPalette"),
        "{}",
        refused(&c)
    );
    let le = put(d.path(), "le.nif", &scenes::two(83));
    let c = blocks_row(|r| copy(&le, 1, &p, "Root", &out, r));
    assert!(refused(&c).contains("LE"));
    let c = blocks_row(|r| copy(&p, 6, &p, "Root", &out, r));
    refused(&c);
    let c = blocks_row(|r| copy(&p, 5, &p, "Nowhere", &out, r));
    assert!(refused(&c).contains("Nowhere"));
    // The file with the unknown block is named.
    let mut n = Nif::new(100);
    n.block("NiNode", scenes::node(-1, &[], &[]));
    n.block("SomethingElse", vec![1]);
    let raw = put(d.path(), "raw.nif", &n.bytes());
    let c = blocks_row(|r| copy(&p, 5, &raw, "#0", &out, r));
    assert!(refused(&c).contains("raw.nif"), "{}", refused(&c));
    let c = blocks_row(|r| copy(&raw, 0, &p, "Root", &out, r));
    assert!(refused(&c).contains("raw.nif"));
    assert!(!out.out.exists());
}

#[test]
fn a_file_that_does_not_read_is_named() {
    let d = tempfile::tempdir().unwrap();
    let good = put(d.path(), "a.nif", &scenes::two(100));
    let bad = put(d.path(), "bad.nif", b"no nif");
    let out = into(&d.path().join("out"));
    let named = |f: &Run| {
        let mut rows = vec![];
        let done = f(&mut |r| rows.push(r)).unwrap();
        assert_eq!((done.exit_code, done.files, done.failed), (1, 1, 1));
        assert!(
            matches!(&rows[..], [Row::Failed { path, .. }] if *path == shown(&bad)),
            "{rows:?}"
        );
    };
    named(&|r| remove(&bad, 1, &out, r));
    named(&|r| copy(&bad, 1, &good, "Root", &out, r));
    named(&|r| copy(&good, 1, &bad, "Root", &out, r));
}

#[test]
fn an_error_that_comes_with_the_copy_stops_it() {
    let d = tempfile::tempdir().unwrap();
    // "A" has a skin tint flag that its type has no use for.
    let bad = with(&scenes::two(100), "flag.FaceGen_RGB_Tint=on");
    let from = put(d.path(), "from.nif", &bad);
    assert_eq!(run(check, &[&from], false).0.exit_code, 4);
    let clean = put(d.path(), "clean.nif", &scenes::two(100));
    let mut out = into(&d.path().join("out"));
    // The second case has the error once already.
    for to in [&clean, &from] {
        let c = blocks_row(|r| copy(&from, 1, to, "Root", &out, r));
        refused(&c);
        assert!(matches!(&c.row, Row::Blocks { findings, .. } if !findings.is_empty()));
        assert!(!out.out.exists());
    }
    // An error that was there before stops nothing, though its block has another number now.
    let c = blocks_row(|r| remove(&from, 2, &out, r));
    assert_eq!(c.state, SetState::Written);
    let c = blocks_row(|r| copy(&clean, 2, &from, "Root", &out, r));
    assert!(matches!(c.state, SetState::Kept(_)));
    out.allow_errors = true;
    let c = blocks_row(|r| copy(&from, 1, &clean, "Root", &out, r));
    assert_eq!(c.state, SetState::Written);
}

#[test]
fn an_old_error_that_names_a_block_stops_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut n = Nif::new(100);
    n.block("NiNode", scenes::node(-1, &[], &[1, 2]));
    n.block("BSTriShape", scenes::bstri(-1, -1));
    // Its alpha is a shader.
    n.block("BSTriShape", scenes::bstri(3, 3));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    let p = put(d.path(), "a.nif", &n.bytes());
    let texts = |p: &Path| match run(check, &[p], false).1.remove(0) {
        Row::Check { findings, .. } => findings
            .into_iter()
            .filter(|f| f.error)
            .map(|f| f.text)
            .collect(),
        r => panic!("{r:?}"),
    };
    let was: Vec<String> = texts(&p);
    let c = blocks_row(|r| remove(&p, 1, &into(&d.path().join("out")), r));
    assert_eq!(c.state, SetState::Written, "{:?}", c.row);
    let now = texts(&d.path().join("out\\a.nif"));
    assert!(!was.is_empty() && was != now, "{was:?}");
}

#[test]
fn a_changed_file_keeps_to_the_rules_for_outputs() {
    let d = tempfile::tempdir().unwrap();
    let b = scenes::two(100);
    let p = put(d.path(), "in/a.nif", &b);
    let other = put(d.path(), "other/b.nif", &b);
    let mut to = into(&d.path().join("out"));
    to.dry_run = true;
    let before = tree(d.path());
    let c = blocks_row(|r| remove(&p, 1, &to, r));
    assert_eq!((c.done.exit_code, c.state), (0, SetState::WouldWrite));
    let usage = |r: Result<Done, Usage>| r.unwrap_err().text;
    let no_row = |r: Row| panic!("{r:?}");
    to.dry_run = false;
    // Over an input: the file changed, and the one copied from.
    let own = into(&d.path().join("in"));
    assert!(usage(remove(&p, 1, &own, &mut { no_row })).contains("input"));
    let same = put(d.path(), "same/a.nif", &b);
    let e = usage(copy(&p, 1, &same, "Root", &own, &mut { no_row }));
    assert!(e.contains("input"), "{e}");
    std::fs::remove_dir_all(same.parent().unwrap()).unwrap();
    assert!(usage(remove(&p, 8, &to, &mut { no_row })).contains("no block 8"));
    // Also when something else is wrong: a folder at the output, or a second file that doesn't read.
    let folder = put(&d.path().join("taken"), "a.nif\\x", b"x");
    let taken = into(folder.parent().unwrap().parent().unwrap());
    assert!(usage(remove(&p, 8, &taken, &mut { no_row })).contains("no block 8"));
    std::fs::remove_dir_all(&taken.out).unwrap();
    let bad = put(d.path(), "bad.nif", b"no nif");
    let e = usage(copy(&p, 8, &bad, "Root", &to, &mut { no_row }));
    assert!(e.contains("no block 8"), "{e}");
    std::fs::remove_file(bad).unwrap();
    assert!(usage(copy(&p, 8, &other, "Root", &to, &mut { no_row })).contains("no block 8"));
    usage(remove(p.parent().unwrap(), 1, &to, &mut { no_row }));
    usage(copy(&p, 1, other.parent().unwrap(), "Root", &to, &mut {
        no_row
    }));
    usage(remove(&p, 1, &WriteTo::default(), &mut { no_row }));
    assert_eq!(tree(d.path()), before);

    let at = put(&to.out, "a.nif", b"mine");
    let c = blocks_row(|r| remove(&p, 1, &to, r));
    assert_eq!((c.done.exit_code, c.done.kept), (1, 1));
    assert_eq!(std::fs::read(&at).unwrap(), b"mine");
    to.overwrite = true;
    let c = blocks_row(|r| remove(&p, 1, &to, r));
    assert_eq!(c.state, SetState::Written);
    assert_ne!(std::fs::read(&at).unwrap(), b"mine");
}

/// `info` of every file given back to `set`, shape by shape and node by node: nothing to write.
#[test]
fn what_info_prints_changes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    let mut files = scenes::all();
    files.extend([83, 100].map(|v| scenes::turned(&scenes::effects(v), 1, scenes::TILTED)));
    files.push(scenes::turned(&scenes::two(100), 0, scenes::TILTED));
    let (mut shapes, mut nodes) = (0, 0);
    for b in files {
        let p = put(d.path(), "a.nif", &b);
        let Row::Info(i) = run(info, &[&p], false).1.remove(0) else {
            panic!();
        };
        let of = |v: &[Named]| -> Vec<String> {
            v.iter()
                .map(|f| format!("{}={}", f.name, f.value))
                .collect()
        };
        let one_name = |n: &str| {
            i.shapes
                .iter()
                .filter(|s| s.name.as_deref() == Some(n))
                .count()
                == 1
        };
        for s in &i.shapes {
            // A name twice sets both, a shape without one can't be named.
            let Some(name) = s.name.clone().filter(|n| one_name(n)) else {
                continue;
            };
            let mut req = asked(&p, &out, &[]);
            req.assignments = of(&s.fields);
            req.shapes = vec![name];
            let (_, rows) = run_set(&req);
            assert_eq!(*state(&rows[0]), SetState::Unchanged, "{rows:?}");
            shapes += 1;
        }
        for n in &i.nodes {
            let Some(name) = n.name.clone() else { continue };
            let mut req = asked(&p, &out, &[]);
            req.assignments = of(&n.fields);
            req.nodes = vec![name];
            assert_eq!(*state(&run_set(&req).1[0]), SetState::Unchanged);
            nodes += 1;
        }
    }
    assert!(shapes > 15 && nodes > 10, "{shapes} {nodes}");
}

/// One file set with `f` on the request: the row and the new file, when there is one.
fn set_one(
    b: &[u8],
    assignments: &[&str],
    f: impl Fn(&mut SetRequest),
) -> (Done, Row, Option<Vec<u8>>) {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "in/a.nif", b);
    let mut req = asked(&p, &d.path().join("out"), assignments);
    f(&mut req);
    let (done, mut rows) = run_set(&req);
    assert_eq!(rows.len(), 1);
    assert_eq!(std::fs::read(&p).unwrap(), b);
    (
        done,
        rows.remove(0),
        std::fs::read(d.path().join("out/a.nif")).ok(),
    )
}

fn notes(r: &Row) -> &[String] {
    match r {
        Row::Set { notes, .. } => notes,
        r => panic!("{r:?}"),
    }
}

fn why(r: &Row) -> &str {
    match r {
        Row::Failed { why, .. } => why,
        r => panic!("{r:?}"),
    }
}

/// `block type: field was > now` of every change.
fn changes(r: &Row) -> Vec<String> {
    let Row::Set { changes, .. } = r else {
        panic!("{r:?}");
    };
    let field = |f: &FieldRow| {
        let text = |v: &Option<String>| v.clone().unwrap_or("-".into());
        format!("{} {} > {}", f.name, text(&f.was), text(&f.now))
    };
    let row = |b: &BlockRow| match &b.change {
        BlockChange::Fields(f) => f
            .iter()
            .map(|f| format!("{}: {}", b.block, field(f)))
            .collect(),
        c => vec![format!("{}: {c:?}", b.block)],
    };
    changes.iter().flat_map(row).collect()
}

#[test]
fn one_flag_reaches_both_kinds_of_shader() {
    let (done, row, out) = set_one(&scenes::effects(100), &["flag.Double_Sided=on"], |_| {});
    assert_eq!(done.exit_code, 0, "{row:?}");
    let on = "flag.Double_Sided - > on";
    assert_eq!(changes(&row), [format!("3: {on}"), format!("5: {on}")]);
    assert!(out.is_some());
    // What only one of them has skips the others.
    let (_, row, _) = set_one(&scenes::effects(100), &["base_color_scale=2"], |_| {});
    assert_eq!(changes(&row), ["3: base_color_scale 1 > 2"]);
    let Row::Set { skipped, .. } = &row else {
        panic!()
    };
    assert_eq!(*skipped, ["C: has no base_color_scale"]);
}

#[test]
fn a_shared_effect_shader_is_not_changed_for_one_shape() {
    let b = scenes::effects(100);
    let a = |r: &mut SetRequest| r.shapes = vec!["A".into()];
    let (done, row, out) = set_one(&b, &["base_color_scale=2"], a);
    assert_eq!((done.exit_code, out), (1, None));
    assert!(why(&row).contains("B uses the same block"), "{}", why(&row));
    let both = |r: &mut SetRequest| r.shapes = vec!["A".into(), "B".into()];
    assert_eq!(set_one(&b, &["base_color_scale=2"], both).0.exit_code, 0);
    // The shape itself is its own, whatever shader it shares; so with a lighting shader.
    for b in [b, scenes::two_shapes_one_shader()] {
        let name = nif::model::read_model(&b).unwrap().shapes[0]
            .name
            .clone()
            .unwrap();
        let one = |r: &mut SetRequest| r.shapes = vec![name.to_string()];
        for set in ["translation=1,2,3", "name=New"] {
            assert_eq!(set_one(&b, &[set], one).0.exit_code, 0, "{set}");
        }
    }
}

#[test]
fn nodes_move_and_only_when_named() {
    let b = scenes::two(100);
    let (_, row, _) = set_one(&b, &["translation=1,2,3"], |_| {});
    let moved = |b: u32| format!("{b}: translation 0,0,0 > 1,2,3");
    assert_eq!(changes(&row), [moved(1), moved(2)]);
    let root = |r: &mut SetRequest| r.nodes = vec!["Root".into()];
    let (_, row, _) = set_one(&b, &["translation=1,2,3", "rotation=0,0,90"], root);
    assert_eq!(
        changes(&row),
        [moved(0), "0: rotation 0,0,0 > 0,0,90".into()]
    );
    let and = |r: &mut SetRequest| (r.nodes, r.shapes) = (vec!["Root".into()], vec!["B".into()]);
    assert_eq!(
        changes(&set_one(&b, &["scale=2"], and).1),
        ["0: scale 1 > 2", "2: scale 1 > 2"]
    );
    // A shape is no node, a node has no shader.
    let e = |set: &str, node: &str| {
        let (_, row, out) = set_one(&b, &[set], |r| r.nodes = vec![node.into()]);
        assert_eq!(out, None);
        why(&row).to_string()
    };
    assert!(e("scale=2", "A").contains("no node is named A"));
    assert!(e("glossiness=2", "Root").contains("Root: has no glossiness"));
    // A file without a shape.
    let mut n = Nif::new(100);
    let r = n.string("Root");
    n.block("NiNode", scenes::node(r, &[], &[]));
    assert_eq!(set_one(&n.bytes(), &["scale=2"], root).0.exit_code, 0);
    assert!(why(&set_one(&n.bytes(), &["scale=2"], |_| {}).1).contains("no shapes"));
}

#[test]
fn a_skinned_shape_says_that_it_stays() {
    let mut n = Nif::new(100);
    let (r, s) = (n.string("Root"), n.string("S"));
    n.block("NiNode", scenes::node(r, &[], &[1]));
    let mut shape = scenes::bstri_named(s, -1, -1);
    let at = scenes::avobj(scenes::net(s)).0.len() + 16;
    shape[at..at + 4].copy_from_slice(&2i32.to_le_bytes());
    n.block("BSTriShape", shape);
    n.block(
        "NiSkinInstance",
        W::default().i32(-1).i32(-1).i32(0).u32(0).0,
    );
    let (done, row, _) = set_one(&n.bytes(), &["translation=1,2,3", "scale=2"], |_| {});
    assert_eq!(done.exit_code, 0);
    assert!(
        notes(&row).len() == 1 && notes(&row)[0].starts_with("S: "),
        "{:?}",
        notes(&row)
    );
    assert_eq!(
        notes(&set_one(&scenes::two(100), &["scale=2"], |_| {}).1),
        Vec::<String>::new()
    );
}

#[test]
fn a_new_name_goes_everywhere_and_other_values_with_it() {
    // Its animations name the shape, which has no name of its own.
    let clip = scenes::managed_clip();
    let mut doc = nif::write::NifDoc::open(&clip).unwrap();
    nif::schema::set(&mut doc, 5, "Name", "shape").unwrap();
    let clip = doc.bytes();
    let shape = |r: &mut SetRequest| r.shapes = vec!["shape".into()];
    for sets in [["name=New", "glossiness=5"], ["glossiness=5", "name=New"]] {
        let (done, row, out) = set_one(&clip, &sets, shape);
        assert_eq!(done.exit_code, 0, "{row:?}");
        let c = changes(&row);
        assert!(c.contains(&"5: name shape > New".to_string()), "{c:?}");
        assert!(c.iter().any(|c| c.starts_with("6: glossiness")), "{c:?}");
        assert!(
            c.contains(&"4: Objs[0].Name shape > New".to_string()),
            "{c:?}"
        );
        assert!(
            c.contains(&"3: Controlled Blocks[0].Node Name shape > New".to_string()),
            "{c:?}"
        );
        let m = nif::model::read_model(&out.unwrap()).unwrap();
        assert_eq!(m.shapes[0].name.as_deref(), Some("New"));
        assert_eq!(m.problems, Vec::<String>::new());
    }
    // Two of one name, and a shape and a node, are renamed together.
    let both =
        |r: &mut SetRequest| (r.shapes, r.nodes) = (vec!["shape".into()], vec!["Root".into()]);
    let (done, row, _) = set_one(&clip, &["name=New"], both);
    assert_eq!(done.exit_code, 0, "{row:?}");
    assert!(
        notes(&row).iter().any(|n| n.starts_with("New: ")),
        "{:?}",
        notes(&row)
    );
}

/// A value of a block by its path.
#[test]
fn any_value_of_a_block_is_set() {
    let b = scenes::effects(100);
    let at = |n: u32| move |r: &mut SetRequest| r.block = Some(n);
    let sets = [
        "Source Texture=a much longer path = with a sign.dds",
        "falloff_start_angle=0.5",
        "Shader Flags 1=0x1",
    ];
    let (done, row, out) = set_one(&b, &sets, at(3));
    assert_eq!(done.exit_code, 0, "{row:?}");
    let e = |b: &[u8]| {
        nif::props::decode_effect(&nif::header::Header::parse(b).unwrap(), b, 3).unwrap()
    };
    let e = e(&out.unwrap());
    assert_eq!((e.slsf1, e.params.falloff[0]), (1, 0.5));
    assert!(changes(&row).contains(&"3: falloff_start_angle 1 > 0.5".to_string()));
    let (_, row, _) = set_one(&b, &["Falloff Start Angle=1"], at(3));
    assert_eq!(*state(&row), SetState::Unchanged);
    // A value without a friendly name is listed by its path.
    let (_, row, _) = set_one(&b, &["Env Map Min LOD=3", "Unused Byte=9"], at(3));
    assert_eq!(changes(&row), ["3: env_map_min_lod 0 > 3"]);
    let (_, row, _) = set_one(&b, &["Unused Byte=9"], at(3));
    assert_eq!(changes(&row), ["3: Unused Byte 0 > 9"]);
    for (set, says) in [
        ("Base Colour=1", "it has"),
        ("Base Colour=1", "Base Color"),
        ("Base Color Scale=x", "a number"),
        ("Source Texture.Length=2", "layout"),
        ("Controller=1", "links to another block"),
    ] {
        let (done, row, out) = set_one(&b, &["Lighting Influence=9", set], at(3));
        assert_eq!((done.exit_code, out), (1, None), "{set}");
        assert!(why(&row).contains(says), "{set}: {}", why(&row));
    }
}

#[test]
fn a_command_that_can_not_be_meant_does_not_start() {
    let d = tempfile::tempdir().unwrap();
    let b = scenes::effects(100);
    let p = put(d.path(), "in/a.nif", &b);
    let q = put(d.path(), "in/b.nif", &b);
    let before = tree(d.path());
    let usage = |set: &str, f: &dyn Fn(&mut SetRequest)| {
        let mut req = asked(&p, &d.path().join("out"), &[set]);
        f(&mut req);
        let e = set_err(&req);
        assert_eq!(tree(d.path()), before, "{e}");
        e
    };
    assert!(usage("name=New", &|_| {}).contains("name"));
    usage("name=", &|r| r.shapes = vec!["A".into()]);
    let block = |r: &mut SetRequest| r.block = Some(3);
    usage("Base Color Scale", &block);
    assert!(usage("Base Color Scale=1", &|r| r.block = Some(6)).contains("no block 6"));
    usage("Base Color Scale=1", &|r| {
        (r.block, r.shapes) = (Some(3), vec!["A".into()])
    });
    usage("Base Color Scale=1", &|r| {
        (r.block, r.nodes) = (Some(3), vec!["Root".into()])
    });
    usage("Base Color Scale=1", &|r| {
        (r.block, r.inputs) = (Some(3), vec![p.clone(), q.clone()])
    });
    usage("Base Color Scale=1", &|r| {
        (r.block, r.inputs) = (Some(3), vec![d.path().join("in")])
    });
}

fn set_err(req: &SetRequest) -> String {
    set(req, &CancelToken::default(), &mut |r| panic!("{r:?}"))
        .unwrap_err()
        .text
}

/// A block nothing here reads was there before, so it stops nothing.
#[test]
fn an_unknown_block_stops_no_value_but_a_new_name() {
    let mut n = Nif::new(100);
    let (r, s) = (n.string("Root"), n.string("S"));
    n.block("NiNode", scenes::node(r, &[], &[1]));
    n.block("BSTriShape", scenes::bstri_named(s, 2, -1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.block("SomethingElse", vec![1]);
    let b = n.bytes();
    for set in ["glossiness=5", "scale=2"] {
        assert_eq!(set_one(&b, &[set], |_| {}).0.exit_code, 0, "{set}");
    }
    let (_, row, _) = set_one(&b, &["name=New"], |r| r.shapes = vec!["S".into()]);
    assert!(why(&row).contains("SomethingElse"), "{}", why(&row));
}

/// The block of a shared alpha or texture set, too, is refused with the name of the other shape.
#[test]
fn the_other_shape_is_named_whatever_is_shared() {
    let shaders = scenes::two_shapes_one_shader();
    for (b, set) in [
        (scenes::two(100), "alpha.threshold=9"),
        (shaders.clone(), "slot1=textures\\new.dds"),
        (shaders, "glossiness=5"),
    ] {
        let m = nif::model::read_model(&b).unwrap();
        let first = m.shapes[0].name.as_deref().unwrap().to_string();
        let (_, row, out) = set_one(&b, &[set], |r| r.shapes = vec![first.clone()]);
        assert_eq!(out, None);
        let other = m.shapes[1].name.as_deref().unwrap();
        assert!(
            why(&row).contains(&format!("{other} uses the same block")),
            "{set}: {}",
            why(&row)
        );
    }
}

/// An empty name, as from a variable that isn't set, means nothing.
#[test]
fn an_empty_name_is_not_every_unnamed_shape() {
    let mut n = Nif::new(100);
    n.block("NiNode", scenes::node(-1, &[], &[1]));
    n.block("BSTriShape", scenes::bstri(-1, -1));
    let empty = n.string("");
    n.block("BSTriShape", scenes::bstri_named(empty, -1, -1));
    n.block("NiNode", scenes::node(empty, &[], &[]));
    let b = n.bytes();
    let shape = |r: &mut SetRequest| r.shapes = vec!["".into()];
    let node = |r: &mut SetRequest| r.nodes = vec!["".into()];
    for (_, row, out) in [
        set_one(&b, &["scale=2"], shape),
        set_one(&b, &["scale=2"], node),
    ] {
        assert_eq!(out, None);
        assert!(why(&row).contains("is named"), "{}", why(&row));
    }
}

/// The time must not grow with the square of the shapes.
#[test]
fn many_shapes_move_in_one_go() {
    const N: i32 = 20_000;
    let mut n = Nif::new(100);
    n.block("NiNode", scenes::node(-1, &[], &[]));
    for _ in 0..N {
        n.block("BSTriShape", scenes::bstri(-1, -1));
    }
    let b = n.bytes();
    let start = std::time::Instant::now();
    let (done, row, _) = set_one(&b, &["scale=2", "translation=1,2,3"], |_| {});
    assert!(start.elapsed().as_secs() < 40, "{:?}", start.elapsed());
    assert_eq!(done.exit_code, 0);
    assert_eq!(changes(&row).len(), 2 * N as usize);
}

/// Note KQ: every shape gets the colour, a shape without the channel gets that too, and what can't have eye data is
/// named and left alone.
#[test]
fn a_whole_shape_gets_vertex_colours() {
    let b = include_bytes!("../../nif/tests/fixtures/TestNifFile_Skinned_SE.nif");
    let colours = |b: &[u8], i: usize| {
        let h = nif::header::Header::parse(b).unwrap();
        nif::geom::read_shape(&h, b, i).unwrap().colors
    };
    let all = ["vertex_color=1,2,3", "vertex_alpha=4"];
    let (done, row, out) = set_one(b, &all, |_| {});
    assert_eq!(done.exit_code, 0, "{row:?}");
    let out = out.unwrap();
    for shape in [3, 9] {
        let c = colours(&out, shape);
        assert!(!c.is_empty() && c.iter().all(|c| *c == [1, 2, 3, 4]));
    }
    let added = "cylinder_1: had no vertex_color channel and has one now";
    assert_eq!(notes(&row).len(), 2);
    assert!(
        notes(&row).contains(&added.to_string()),
        "{:?}",
        notes(&row)
    );
    // One of the two.
    let one = |r: &mut SetRequest| r.shapes = vec!["cylinder_2".into()];
    let (_, _, out) = set_one(b, &["vertex_color=1,2,3"], one);
    let out = out.unwrap();
    assert!(colours(&out, 3).is_empty() && !colours(&out, 9).is_empty());
    // The same again is no change.
    let (_, row, same) = set_one(&out, &["vertex_color=1,2,3"], one);
    assert_eq!((state(&row), same), (&SetState::Unchanged, None));
    let (done, row, out) = set_one(b, &["eye_data=sides"], one);
    assert_eq!(why(&row), "cylinder_2: has no eye shader (type 16)");
    assert!(done.exit_code != 0 && out.is_none());
}

/// A shape that can't be changed safely stops its file; both shapes on one set of vertices are named.
#[test]
fn a_shape_with_a_broken_layout_stops_the_file() {
    let b = include_bytes!("../../nif/tests/fixtures/TestNifFile_Skinned_SE.nif");
    let shader_at = |i: usize| {
        let h = nif::header::Header::parse(b).unwrap();
        let kind = nif::scan::scan(b).unwrap().shapes[0].head.kind;
        let at = nif::shape_head::decode_head_at(&h, b, i, kind).unwrap().1;
        at.shader
    };
    let mut bad = b.to_vec();
    bad[shader_at(9) + 9] = 0x55;
    let (done, row, out) = set_one(&bad, &["vertex_color=1,2,3"], |_| {});
    assert!(why(&row).starts_with("cylinder_2: "), "{row:?}");
    assert!(done.exit_code != 0 && out.is_none());
    let (first, second) = (shader_at(3) - 4, shader_at(9) - 4);
    let mut shared = b.to_vec();
    shared.copy_within(first..first + 4, second);
    let (_, row, _) = set_one(&shared, &["vertex_color=1,2,3"], |_| {});
    let told = |n: &str| notes(&row).iter().any(|t| t.starts_with(n));
    assert!(told("cylinder_1: had no") && told("cylinder_2: had no"));
}

fn asked_node(name: &str, holds: &[&str]) -> nif_cmd::NodeRequest {
    nif_cmd::NodeRequest {
        kind: "NiNode".into(),
        name: name.into(),
        at: [1.0, 2.0, 3.0],
        holds: holds.iter().map(|h| h.to_string()).collect(),
        ..Default::default()
    }
}

/// Note KT: the three commands write what the functions of `nif` make, beside the input.
#[test]
fn a_new_file_gets_a_shape_a_node_and_an_order() {
    let d = tempfile::tempdir().unwrap();
    let none = Lookup::default();
    let out = d.path().join("out");
    let made = |r: &mut dyn FnMut(Row)| {
        nif_cmd::new(
            Path::new("x/crate.nif"),
            "BSFadeNode",
            "Crate",
            &into(&out),
            r,
        )
    };
    let c = blocks_row(made);
    assert_eq!((c.done.exit_code, &c.state), (0, &SetState::Written));
    let Row::Blocks { added, out: at, .. } = &c.row else {
        unreachable!()
    };
    assert_eq!(added, &[(0, "BSFadeNode".to_string())]);
    let crate_ = out.join("x/crate.nif");
    assert_eq!(*at, shown(&out.join("x\\crate.nif")));
    let b = std::fs::read(&crate_).unwrap();
    assert_eq!(b, nif::nodes::file("BSFadeNode", b"Crate").unwrap());
    let c = blocks_row(|r| nif_cmd::new(Path::new("a.nif"), "NiNode", "A", &into(&out), r));
    assert!(c.state == SetState::Written && out.join("a.nif").is_file());
    // A file that is there stays.
    let c = blocks_row(made);
    assert!(matches!(c.state, SetState::Kept(_)) && c.done.exit_code == 1);

    let two = put(d.path(), "two.nif", &scenes::two(100));
    let c = blocks_row(|r| nif_cmd::node(&two, &asked_node("N", &["B"]), &none, &into(&out), r));
    assert_eq!((c.done.exit_code, &c.state), (0, &SetState::Written));
    let Row::Blocks { added, notes, .. } = &c.row else {
        unreachable!()
    };
    assert_eq!((added, notes.len()), (&vec![(8, "NiNode".to_string())], 0));
    let mut dry = into(&d.path().join("dry"));
    dry.dry_run = true;
    let first = ["N".to_string()];
    let node = out.join("two.nif");
    let c = blocks_row(|r| nif_cmd::order(&node, "", &first, &none, &dry, r));
    assert_eq!((c.state, dry.out.exists()), (SetState::WouldWrite, false));
    let b = std::fs::read(&node).unwrap();
    assert!(b != nif::nodes::order(&b, b"", &[b"N"]).unwrap().bytes);
    // The order it has.
    let first = ["A".to_string()];
    let again = into(&d.path().join("again"));
    let c = blocks_row(|r| nif_cmd::order(&node, "#0", &first, &none, &again, r));
    assert_eq!((c.state, c.done.exit_code), (SetState::Unchanged, 0));
    assert!(!again.out.join("two.nif").exists());
    let c = blocks_row(|r| nif_cmd::node(&two, &asked_node("N", &["C"]), &none, &again, r));
    assert!(
        refused(&c).contains("C is no child of Root"),
        "{:?}",
        c.state
    );
}

#[test]
fn what_a_node_command_can_not_start_with_is_a_usage_error() {
    let d = tempfile::tempdir().unwrap();
    let none = Lookup::default();
    let to = into(&d.path().join("out"));
    let no_row = |r: Row| panic!("{r:?}");
    let new = |file: &str, kind: &str, name: &str| {
        let r = nif_cmd::new(Path::new(file), kind, name, &to, &mut { no_row });
        r.unwrap_err().text
    };
    for file in ["crate", "crate.dds"] {
        let e = new(file, "NiNode", "A");
        assert!(e.contains("end in .nif"), "{file}: {e}");
    }
    for file in [
        "",
        "..\\crate.nif",
        "C:\\crate.nif",
        "x\\con.nif",
        "\\a.nif",
        "x \\a.nif",
        "*.nif",
    ] {
        assert!(!new(file, "NiNode", "A").contains("end in .nif"), "{file}");
    }
    assert!(new("a.nif", "NiSwitchNode", "A").contains("BSFadeNode, NiNode"));
    assert!(new("a.nif", "NiNode", "").contains("name"));
    assert!(new("a.nif", "NiNode", "\u{4e00}").contains("1252"));
    let two = put(d.path(), "two.nif", &scenes::two(100));
    let node = |f: &dyn Fn(&mut nif_cmd::NodeRequest), to: &WriteTo| {
        let mut req = asked_node("N", &[]);
        f(&mut req);
        nif_cmd::node(&two, &req, &none, to, &mut { no_row })
            .unwrap_err()
            .text
    };
    assert!(node(&|r| r.at[1] = f32::NAN, &to).contains("three numbers"));
    assert!(node(&|r| r.at[2] = f32::INFINITY, &to).contains("three numbers"));
    assert!(node(&|r| r.kind = "BSFadeNode".into(), &to).contains("NiBillboardNode"));
    assert!(node(&|r| r.name = String::new(), &to).contains("name"));
    assert!(node(&|_| (), &into(d.path())).contains("input"));
    let r = nif_cmd::order(&two, "", &[], &none, &to, &mut { no_row });
    assert!(r.unwrap_err().text.contains("children"));
    assert!(!to.out.exists());
}

#[test]
fn a_shape_is_moved_under_another_node() {
    let d = tempfile::tempdir().unwrap();
    let mut n = builder::Nif::new(100);
    let [root, a, b] = ["Root", "A", "B"].map(|s| n.string(s));
    n.block("NiNode", scenes::node(root, &[], &[1, 2]));
    n.block("NiNode", scenes::node(a, &[], &[]));
    n.block("NiNode", scenes::node(b, &[], &[]));
    let p = put(d.path(), "in\\a.nif", &n.bytes());
    let out = d.path().join("out");
    let ask = |blocks: &[&str], under: &str, as_skeleton| MoveRequest {
        blocks: blocks.iter().map(|s| s.to_string()).collect(),
        under: under.into(),
        keep_local: false,
        as_skeleton,
    };
    let to = into(&out);
    let done = blocks_row(|row| {
        nif_cmd::move_blocks(&p, &ask(&["B"], "A", false), &Lookup::default(), &to, row)
    });
    assert_eq!(done.state, SetState::Written);
    let now = std::fs::read(out.join("a.nif")).unwrap();
    let h = nif::header::Header::parse(&now).unwrap();
    let g = nif::graph::read_graph(&h, &now);
    assert_eq!(g.parent.get(&2), Some(&1));
    // Nothing of the request may be passed over.
    for bad in [
        ask(&["B"], "A", true),
        ask(&[], "A", false),
        ask(&["B"], "", false),
    ] {
        let got = nif_cmd::move_blocks(&p, &bad, &Lookup::default(), &to, &mut |r| panic!("{r:?}"));
        assert!(got.is_err(), "{bad:?}");
    }
    // A mesh without a behaviour graph has no skeleton to go by.
    let done = blocks_row(|row| {
        nif_cmd::move_blocks(
            &p,
            &ask(&[], "", true),
            &Lookup::default(),
            &into(&d.path().join("o2")),
            row,
        )
    });
    assert!(
        refused(&done).contains("behaviour graph"),
        "{}",
        refused(&done)
    );
}

#[test]
fn transparency_is_made_on_a_named_shape_without_it_and_said() {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "in\\a.nif", &scenes::lsp_shape(0, &[]));
    let out = d.path().join("out");
    let mut req = asked(&p, &out, &["alpha.threshold=100"]);
    // Without --shape nothing is made: a folder would get transparency on every mesh.
    let (done, rows) = run_set(&req);
    assert_eq!((done.exit_code, done.failed), (1, 1), "{rows:?}");
    assert!(!out.exists());
    req.shapes = vec!["S".into()];
    let (done, rows) = run_set(&req);
    assert_eq!(done.exit_code, 0, "{rows:?}");
    let b = std::fs::read(out.join("a.nif")).unwrap();
    assert_eq!(value(&b, 0, "alpha.flags").as_deref(), Some("4844"));
    assert_eq!(value(&b, 0, "alpha.threshold").as_deref(), Some("100"));
    let said = notes(&rows[0]).iter().any(|n| n.contains("had no alpha"));
    assert!(said, "{rows:?}");
    // Both at once make one property.
    req.out = d.path().join("o2");
    req.assignments = vec!["alpha.flags=4333".into(), "alpha.threshold=7".into()];
    let (_, rows) = run_set(&req);
    let b = std::fs::read(req.out.join("a.nif")).unwrap();
    let h = nif::header::Header::parse(&b).unwrap();
    assert_eq!((h.sizes.len(), notes(&rows[0]).len()), (3, 1), "{rows:?}");
    assert_eq!(value(&b, 0, "alpha.flags").as_deref(), Some("4333"));
}

/// Another shape has the shader: keys for one would play on both.
#[test]
fn a_shared_shader_is_not_animated_for_one_shape() {
    let d = tempfile::tempdir().unwrap();
    let p = put(d.path(), "in\\a.nif", &scenes::two_shapes_one_shader());
    let mut req = asked(&p, &d.path().join("out"), &["animate.glossiness=0:1,1:2"]);
    req.shapes = vec!["A".into()];
    let (_, rows) = run_set(&req);
    assert!(
        matches!(&rows[0], Row::Failed { why, .. } if why.contains("B uses the same block")),
        "{rows:?}"
    );
    assert!(!req.out.exists());
}
