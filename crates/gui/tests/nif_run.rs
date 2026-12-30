//! Note OA: `nif_cmd::run` gives each request to its own command, with everything that was asked.
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;

use builder::scenes;
use engine::api::CancelToken;
use sdc_gui::nif_cmd::rows::*;
use sdc_gui::nif_cmd::{self as cmd, Lookup, SetRequest, WriteTo};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type Ran = (Result<Done, Usage>, Vec<Row>);
type Direct = Box<dyn Fn(&Lookup, &WriteTo, &mut dyn FnMut(Row)) -> Result<Done, Usage>>;

fn ran(f: impl FnOnce(&mut dyn FnMut(Row)) -> Result<Done, Usage>) -> Ran {
    let mut rows = vec![];
    let done = f(&mut |r| rows.push(r));
    (done, rows)
}

/// The files below `d`. What an array file holds besides its arrays, its time for one, may differ.
fn files(d: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let all = walkdir::WalkDir::new(d).into_iter().flatten();
    all.filter(|e| e.file_type().is_file())
        .map(|e| {
            let rel = e.path().strip_prefix(d).unwrap().to_path_buf();
            (rel, std::fs::read(e.path()).unwrap())
        })
        .collect()
}

fn many(paths: &[&str]) -> Inputs {
    Inputs {
        paths: paths.iter().map(PathBuf::from).collect(),
        recursive: true,
    }
}

const A: &str = "meshes/x/a.nif";
const B: &str = "meshes/x/b.nif";
const LE: &str = "meshes/x/le.nif";

/// A mesh with a list that is cut without `--full`.
const LONG: &str = "meshes/x/long.nif";

/// Each command beside the function that does it. The meshes are found in the load order alone; those that take many have
/// `more` too, a folder with a mesh in the folder below it.
fn commands(text: &Path, more: &Path) -> Vec<(NifCommand, Direct)> {
    use NifCommand as C;
    let go = CancelToken::default;
    let set = SetRequest {
        inputs: vec![A.into(), more.into()],
        recursive: true,
        assignments: vec!["glossiness=5".into()],
        shapes: vec!["Leaf".into()],
        ..SetRequest::default()
    };
    let node = NodeRequest {
        kind: "NiNode".into(),
        name: "Hinge".into(),
        under: "Door".into(),
        at: [1.0, 2.0, 3.0],
        holds: vec!["Leaf".into()],
    };
    let collision = CollisionRequest {
        for_use: "static".into(),
        shapes: vec![("box".into(), "Post".into())],
        materials: vec!["WOOD".into()],
        ..CollisionRequest::default()
    };
    let mut out: Vec<(NifCommand, Direct)> = vec![];
    let mut add = |c, f: Direct| out.push((c, f));
    let all = many(&[A, more.to_str().unwrap()]);
    let a = all.paths.clone();
    add(
        C::Info(all.clone()),
        Box::new(move |at, _, row| cmd::info(&a, true, at, &go(), row)),
    );
    let a = all.paths.clone();
    add(
        C::Check {
            inputs: all.clone(),
            textures: false,
        },
        Box::new(move |at, _, row| cmd::check(&a, true, at, &go(), row)),
    );
    let (old, new) = (A.into(), B.into());
    add(
        C::Diff { old, new },
        Box::new(|at, _, row| cmd::diff(A.as_ref(), B.as_ref(), at, row)),
    );
    for (block, full) in [(Some(3), false), (None, true)] {
        let name = if full { LONG } else { A };
        let file = name.into();
        add(
            C::Dump { file, block, full },
            Box::new(move |at, _, row| cmd::dump(name.as_ref(), block, full, at, &go(), row)),
        );
    }
    add(
        C::Set(set.clone()),
        Box::new(move |at, to, row| {
            let req = SetRequest {
                lookup: at.clone(),
                out: to.out.clone(),
                dry_run: to.dry_run,
                overwrite: to.overwrite,
                ..set.clone()
            };
            cmd::set(&req, &go(), row)
        }),
    );
    let (file, from, given) = (A.into(), text.to_path_buf(), text.to_path_buf());
    add(
        C::SetClips { file, from },
        Box::new(move |at, to, row| cmd::set_clips(A.as_ref(), &given, at, to, row)),
    );
    let a = all.paths.clone();
    add(
        C::Clips(all.clone()),
        Box::new(move |at, to, row| cmd::clips(&a, true, at, to, &go(), row)),
    );
    let a = all.paths.clone();
    add(
        C::Export(all),
        Box::new(move |at, to, row| cmd::export(&a, true, at, to, &go(), row)),
    );
    let head_part = Some(true);
    let inputs = many(&[LE, more.to_str().unwrap()]);
    let le = inputs.paths.clone();
    add(
        C::Convert { inputs, head_part },
        Box::new(move |at, to, row| cmd::convert(&le, true, at, head_part, to, &go(), row)),
    );
    let (file, block) = (A.into(), 2);
    add(
        C::Remove { file, block },
        Box::new(move |at, to, row| cmd::remove(A.as_ref(), block, at, to, row)),
    );
    let (from, into, under) = (A.into(), B.into(), "Root".into());
    add(
        C::Copy {
            from,
            block,
            into,
            under,
        },
        Box::new(move |at, to, row| cmd::copy(A.as_ref(), block, B.as_ref(), "Root", at, to, row)),
    );
    let (file, kind, name) = ("new.nif".into(), "NiNode".into(), "Top".into());
    add(
        C::New { file, kind, name },
        Box::new(|_, to, row| cmd::new("new.nif".as_ref(), "NiNode", "Top", to, row)),
    );
    let (file, req) = (A.into(), node.clone());
    add(
        C::Node { file, node },
        Box::new(move |at, to, row| cmd::node(A.as_ref(), &req, at, to, row)),
    );
    let (file, node, children) = (A.into(), "Root".into(), vec!["Post".to_string()]);
    let first = children.clone();
    add(
        C::Order {
            file,
            node,
            children,
        },
        Box::new(move |at, to, row| cmd::order(A.as_ref(), "Root", &first, at, to, row)),
    );
    let (file, req) = (A.into(), collision.clone());
    add(
        C::Collision { file, collision },
        Box::new(move |at, to, row| cmd::collision(A.as_ref(), &req, at, to, row)),
    );
    out
}

#[test]
fn each_request_runs_its_command() {
    let d = tempfile::tempdir().unwrap();
    let data = d.path().join("Data");
    let put = |rel: &str, b: &[u8]| {
        let p = data.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b).unwrap();
    };
    let door = scenes::door(&["Open", "Close"], false);
    put(A, &door);
    put(B, &nif::nodes::file("NiNode", b"Root").unwrap());
    let le = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/optimize_input_LE.nif"
    );
    put(LE, &std::fs::read(le).unwrap());
    let mut long = builder::Nif::new(100);
    long.block("NiNode", scenes::node(-1, &[], &[-1; 50]));
    put(LONG, &long.bytes());
    let more = d.path().join("more");
    std::fs::create_dir_all(more.join("below")).unwrap();
    std::fs::write(more.join("below/c.nif"), &door).unwrap();
    let text = d.path().join("clips.json");
    let gone = r#"{"format": "tessalith-clips-1", "clips": [{"name": "Open", "remove": true}]}"#;
    std::fs::write(&text, gone).unwrap();
    let at = Lookup {
        data: vec![data],
        ..Lookup::default()
    };
    for (i, (command, direct)) in commands(&text, &more).into_iter().enumerate() {
        use NifCommand as C;
        let reads = matches!(
            command,
            C::Info(_) | C::Check { .. } | C::Diff { .. } | C::Dump { .. }
        );
        // The files are there from the third time on.
        for (time, dry_run, overwrite) in [
            (1, true, false),
            (2, false, false),
            (3, false, false),
            (4, false, true),
        ] {
            let to = |who: &str| WriteTo {
                out: d.path().join(format!("{who}-{i}")),
                dry_run,
                overwrite,
                ..WriteTo::default()
            };
            let (want_to, got_to) = (to("own"), to("run"));
            let (done, want) = ran(|row| direct(&at, &want_to, row));
            let req = NifRequest {
                cwd: d.path().into(),
                command: command.clone(),
                lookup: at.clone(),
                to: got_to.clone(),
            };
            let go = CancelToken::default();
            let got = ran(|row| cmd::run(req, d.path().join("cache"), &go, row));
            let done = done.unwrap();
            assert_eq!(done.failed, 0, "{command:?}: {want:?}");
            let kept = done.kept > 0;
            assert_eq!(kept, time == 3 && !reads, "{command:?}: {want:?}");
            assert_eq!(got.0.unwrap(), done, "{command:?}");
            let plain = |rows: &[Row], to: &WriteTo| {
                let text = serde_json::to_string(rows).unwrap();
                let out = serde_json::to_string(&to.out).unwrap();
                text.replace(out.trim_matches('"'), "OUT")
            };
            assert_eq!(
                plain(&got.1, &got_to),
                plain(&want, &want_to),
                "{command:?}"
            );
            let made = files(&got_to.out);
            assert_eq!(made, files(&want_to.out), "{command:?}");
            assert_eq!(made.is_empty(), reads || dry_run, "{command:?}");
        }
    }
}
