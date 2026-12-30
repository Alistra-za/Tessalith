//! Clips as text, and back, as commands (Note KV).
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
use builder::scenes;
use engine::api::CancelToken;
use sdc_gui::nif_cmd::rows::{ClipRow, Done, Row, SetState, Usage};
use sdc_gui::nif_cmd::{check, clips, set_clips, Lookup, WriteTo};
use std::path::{Path, PathBuf};

fn to(out: &Path) -> WriteTo {
    WriteTo {
        out: out.to_path_buf(),
        ..WriteTo::default()
    }
}

fn put(dir: &Path, name: &str, b: &[u8]) -> PathBuf {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b).unwrap();
    p
}

fn exported(inputs: &[PathBuf], to: &WriteTo) -> (Result<Done, Usage>, Vec<Row>) {
    let mut rows = vec![];
    let cancel = CancelToken::default();
    let done = clips(inputs, true, &Lookup::default(), to, &cancel, &mut |r| {
        rows.push(r)
    });
    (done, rows)
}

fn given(nif: &Path, json: &Path, to: &WriteTo) -> (Result<Done, Usage>, Vec<Row>) {
    let mut rows = vec![];
    let done = set_clips(nif, json, &Lookup::default(), to, &mut |r| rows.push(r));
    (done, rows)
}

const OPEN: &str = r#"{"format":"tessalith-clips-1","clips":[
  {"name":"Open","start":0.0,"stop":1.0,"cycle":"clamp","text_keys":[],"tracks":[
    {"node":"Door","rotation":{"x":{"type":"linear","keys":[
      {"t":0.0,"v":0.0}]},"y":{"type":"linear","keys":[
      {"t":0.0,"v":0.0}]},"z":{"type":"linear","keys":[
      {"t":0.0,"v":0.0},
      {"t":1.0,"v":90.00000250447816}]}},"translation":null,"scale":null}],"other_tracks":0},
  {"name":"Vanish","start":0.0,"stop":1.0,"cycle":"clamp","text_keys":[],"tracks":[],"other_tracks":1}]}
"#;

#[test]
fn clips_are_written_beside_each_other() {
    let (d, o) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let door = scenes::door(&["Open", "Vanish"], false);
    let nif = put(d.path(), "sub/door.nif", &door);
    put(d.path(), "plain.nif", &scenes::door(&[], false));
    put(d.path(), "broken.nif", b"no mesh");
    let inputs = [d.path().to_path_buf()];
    let (done, rows) = exported(&inputs, &to(o.path()));
    let done = done.unwrap();
    assert_eq!((done.files, done.failed, done.exit_code), (3, 1, 1));
    let json = o.path().join("sub/door.clips.json");
    assert_eq!(std::fs::read_to_string(&json).unwrap(), OPEN);
    assert!(!o.path().join("plain.clips.json").exists());
    let of = |name: &str| {
        let find = |r: &&Row| matches!(r, Row::Clips { path, .. } if path.ends_with(name));
        rows.iter().find(find).unwrap()
    };
    let Row::Clips { state, clips, .. } = of("door.nif") else {
        unreachable!()
    };
    let row = |name: &str, tracks, other_tracks| ClipRow {
        name: name.into(),
        tracks,
        other_tracks,
    };
    assert_eq!(*state, SetState::Written);
    assert_eq!(*clips, [row("Open", 1, 0), row("Vanish", 0, 1)]);
    let Row::Clips { state, clips, .. } = of("plain.nif") else {
        unreachable!()
    };
    assert_eq!((state, clips.len()), (&SetState::Unchanged, 0));

    // A second run keeps the file, whatever is in it; and a dry run writes none.
    std::fs::write(&json, "mine").unwrap();
    let one = [nif];
    let (done, _) = exported(
        &one,
        &WriteTo {
            out: json.parent().unwrap().into(),
            ..to(o.path())
        },
    );
    let done = done.unwrap();
    assert_eq!((done.kept, done.exit_code), (1, 1));
    assert_eq!(std::fs::read_to_string(&json).unwrap(), "mine");
    let dry = WriteTo {
        dry_run: true,
        ..to(o.path())
    };
    let (_, rows) = exported(&one, &dry);
    let is = matches!(
        &rows[0],
        Row::Clips {
            state: SetState::WouldWrite,
            ..
        }
    );
    assert!(is && !o.path().join("door.clips.json").exists(), "{rows:?}");
}

#[test]
fn text_goes_back_into_the_mesh() {
    let (d, o) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let door = scenes::door(&["Open", "Vanish"], false);
    let nif = put(d.path(), "door.nif", &door);
    let run = |text: &str| {
        let json = put(d.path(), "door.clips.json", text.as_bytes());
        let (done, rows) = given(&nif, &json, &to(o.path()));
        let [Row::Blocks { state, .. }] = &rows[..] else {
            panic!("{done:?} {rows:?}")
        };
        (done.unwrap().exit_code, state.clone())
    };
    assert_eq!(run(OPEN), (0, SetState::Unchanged));
    let (code, state) = run(&OPEN.replace("\"v\":0.0}", "\"v\":1e20}"));
    let SetState::Refused(why) = state else {
        panic!("{state:?}")
    };
    assert!(
        code == 1 && why.contains("no number that a node can have"),
        "{why}"
    );
    assert!(!o.path().join("door.nif").exists());
    // As Notepad saves it.
    let slow = format!("\u{feff}{}", OPEN.replace("90.00000250447816", "45"));
    assert_eq!(run(&slow), (0, SetState::Written));
    let new = o.path().join("door.nif");
    let back = tempfile::tempdir().unwrap();
    exported(&[new], &to(back.path())).0.unwrap();
    let text = std::fs::read_to_string(back.path().join("door.clips.json")).unwrap();
    // The nearest number of a NIF.
    let v = text.split("\"t\":1.0,\"v\":").nth(1).unwrap();
    let v: f64 = v.split('}').next().unwrap().parse().unwrap();
    assert!((v - 45.0).abs() < 1e-5, "{text}");
    assert_eq!(run(&slow).0, 1, "what is there is kept");
}

#[test]
fn a_text_that_cannot_be_read_starts_nothing() {
    let (d, o) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let nif = put(d.path(), "door.nif", &scenes::door(&["Open"], false));
    let say = |json: &Path| {
        let (done, rows) = given(&nif, json, &to(o.path()));
        assert_eq!(rows, []);
        done.unwrap_err().text
    };
    let gone = d.path().join("gone.json");
    assert!(say(&gone).starts_with(&gone.display().to_string()));
    let bad = put(
        d.path(),
        "a.json",
        OPEN.replace("clamp", "clmap").as_bytes(),
    );
    let e = say(&bad);
    assert!(
        e.contains("one of loop, reverse, clamp") && e.contains("line 2"),
        "{e}"
    );
    let folder = [d.path().to_path_buf()];
    let mut rows = vec![];
    let e = set_clips(
        &folder[0],
        &bad,
        &Lookup::default(),
        &to(o.path()),
        &mut |r| rows.push(r),
    );
    assert!(e.is_err() && rows.is_empty());
}

/// Text keys that don't read are told by `info`, `check` and `clips`; the clip is still written.
#[test]
fn text_keys_that_dont_read_are_told() {
    let (d, o) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let door = scenes::door(&["Open", "Vanish"], false);
    // "Vanish" gets text keys.
    let start = r#""text_keys":[[0.0,"start"],[1.0,"end"]],"tracks":[]"#;
    let keyed = OPEN.replacen(r#""text_keys":[],"tracks":[]"#, start, 1);
    let keyed = serde_json::from_str(&keyed).unwrap();
    let mut b = nif::edit::clips::apply(&door, &keyed).unwrap().bytes;
    let h = nif::header::Header::parse(&b).unwrap();
    let keys = (0..h.sizes.len()).find(|&i| h.kind(i) == b"NiTextKeyExtraData");
    // One key more than the block has room for.
    let count = h.offsets()[keys.expect("premise: the clip has text keys")] + 4;
    b[count] += 1;
    let p = [put(d.path(), "a.nif", &b)];
    let told = "its text keys can't be read";

    let (cancel, lookup) = (CancelToken::default(), Lookup::default());
    let mut rows = vec![];
    let mut row = |r| rows.push(r);
    sdc_gui::nif_cmd::info(&p, false, &lookup, &cancel, &mut row).unwrap();
    let done = check(&p, false, &lookup, &cancel, &mut row).unwrap();
    assert_eq!(done.exit_code, 4);
    let [Row::Info(i), Row::Check { findings, .. }] = rows.as_slice() else {
        panic!("{rows:?}");
    };
    assert!(i.problems.iter().any(|p| p.contains(told)), "{i:?}");
    assert!(findings.iter().any(|f| f.error && f.text.contains(told)));
    // Its keys may well be there.
    let none = |f: &&_| {
        let f: &sdc_gui::nif_cmd::rows::Finding = f;
        f.text.contains("Vanish has no text key")
    };
    assert!(!findings.iter().any(|f| none(&f)), "{findings:?}");

    let (done, rows) = exported(&p, &to(o.path()));
    assert_eq!(done.unwrap().exit_code, 0);
    let [Row::Clips {
        state,
        clips,
        notes,
        ..
    }] = rows.as_slice()
    else {
        panic!("{rows:?}");
    };
    assert_eq!((state, clips.len()), (&SetState::Written, 2));
    let [note] = notes.as_slice() else {
        panic!("{notes:?}");
    };
    assert!(note.contains(told) && note.contains("\"Vanish\""), "{note}");
}

#[test]
fn check_knows_broken_clips() {
    let d = tempfile::tempdir().unwrap();
    let say = |b: &[u8]| {
        let p = put(d.path(), "a.nif", b);
        let mut rows = vec![];
        let cancel = CancelToken::default();
        let done = check(&[p], false, &Lookup::default(), &cancel, &mut |r| {
            rows.push(r)
        });
        assert_eq!(done.unwrap().exit_code, 0, "warnings alone");
        let Row::Check { findings, .. } = rows.remove(0) else {
            panic!()
        };
        findings.into_iter().map(|f| f.text).collect::<Vec<_>>()
    };
    let alone = scenes::ALONE;
    let broken = scenes::moving(&[("Open", vec![("Door", alone, None), ("Gone", alone, None)])]);
    let want = [
        "The clip Open has no text key \"start\"",
        "The clip Open has no text key \"end\"",
        "Door moves in Open and isn't in the target list of the clips",
        "Door moves in Open and isn't in the name palette of the clips",
        "The clip Open moves Gone, which isn't in the file",
        "The mesh has clips and its BSXFlags lack Animated",
    ];
    assert_eq!(say(&broken), want);
    // One made by the command has none of these.
    let json = OPEN.replace(r#""other_tracks":0},"#, r#""other_tracks":0}]}"#);
    let json = json
        .split_once("]}\n  {\"name\":\"Vanish")
        .unwrap()
        .0
        .to_string()
        + "]}";
    let file = serde_json::from_str(&json).unwrap();
    let made = nif::edit::clips::apply(&scenes::moving(&[]), &file).unwrap();
    assert_eq!(say(&made.bytes), Vec::<String>::new());
}
