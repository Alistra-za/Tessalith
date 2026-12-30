//! Note OA: the messages of `sdc nif`, written as a line and read back.
use engine::command_wire::*;
use engine::nif_wire::*;
use serde::{de::DeserializeOwned, Serialize};

fn line(message: &impl Serialize) -> String {
    let mut out = vec![];
    write_frame(&mut out, message).unwrap();
    String::from_utf8(out).unwrap()
}

fn back<T: Serialize + DeserializeOwned>(message: &T) -> T {
    read_frame(&mut line(message).as_bytes(), None)
        .unwrap()
        .unwrap()
}

fn files() -> Inputs {
    Inputs {
        paths: vec![r"C:\a b\é.nif".into(), "meshes/a.nif".into()],
        recursive: true,
    }
}

/// One of each, with something in every field.
fn commands() -> Vec<NifCommand> {
    let lookup = Lookup::default;
    let set = SetRequest {
        inputs: files().paths,
        recursive: true,
        lookup: lookup(),
        out: "o".into(),
        shapes: vec!["S".into()],
        nodes: vec!["N".into()],
        block: Some(3),
        assignments: vec!["slot1=\"a\"".into()],
        npz: Some("a.npz".into()),
        dry_run: true,
        overwrite: true,
        allow_errors: true,
    };
    let render = RenderRequest {
        views: vec!["front".into()],
        look_at: Some("S".into()),
        hide: vec!["T".into()],
        clip: Some("Open".into()),
        pose: Some("a.hkx".into()),
        skeleton: Some("s.hkx".into()),
        at: vec![0.1, 1.0 / 3.0],
        together: true,
        lookup: lookup(),
        hdri: Some("h.hdr".into()),
        turn: -0.7,
        background: Some("ffffff".into()),
        show: Some("normal".into()),
        size: Some("9x8".into()),
        no_effects: true,
        collision: Some("over".into()),
        allow_missing: true,
        cache: Default::default(),
    };
    let node = NodeRequest {
        kind: "NiNode".into(),
        name: "N".into(),
        under: "U".into(),
        at: [0.1, f32::MIN_POSITIVE, f32::MAX],
        holds: vec!["p".into()],
    };
    let collision = CollisionRequest {
        node: "N".into(),
        for_use: "clutter".into(),
        shapes: vec![("box".into(), "all".into())],
        corners: Some(9),
        materials: vec!["WOOD".into()],
        mass: Some(0.1),
        from: Some("a.npz".into()),
        replace: true,
    };
    vec![
        NifCommand::Info(files()),
        NifCommand::Check {
            inputs: files(),
            textures: true,
        },
        NifCommand::Diff {
            old: "a".into(),
            new: "b".into(),
        },
        NifCommand::Dump {
            file: "a".into(),
            block: Some(1),
            full: true,
        },
        NifCommand::Set(set),
        NifCommand::SetClips {
            file: "a".into(),
            from: "c".into(),
        },
        NifCommand::Clips(files()),
        NifCommand::Export(files()),
        NifCommand::Render(files(), Box::new(render)),
        NifCommand::Convert {
            inputs: files(),
            head_part: Some(false),
        },
        NifCommand::Remove {
            file: "a".into(),
            block: 1,
        },
        NifCommand::Copy {
            from: "a".into(),
            block: 1,
            into: "b".into(),
            under: "U".into(),
        },
        NifCommand::New {
            file: "a".into(),
            kind: "NiNode".into(),
            name: "N".into(),
        },
        NifCommand::Node {
            file: "a".into(),
            node,
        },
        NifCommand::Order {
            file: "a".into(),
            node: "N".into(),
            children: vec!["p".into()],
        },
        NifCommand::Shape {
            file: "a.nif".into(),
            shape: ShapeRequest {
                from: "a.npz".into(),
                name: Some("n".into()),
                replace: Some("A".into()),
                like: None,
                under: String::new(),
            },
        },
        NifCommand::Collision {
            file: "a".into(),
            collision,
        },
    ]
}

#[test]
fn every_command_makes_the_round_trip() {
    for command in commands() {
        let request = NifRequest {
            cwd: r"C:\here".into(),
            command,
            lookup: Lookup {
                data: vec!["d".into()],
                mo2: Some("m".into()),
                profile: Some("p".into()),
            },
            to: WriteTo {
                out: "o".into(),
                dry_run: true,
                overwrite: true,
                allow_errors: true,
            },
        };
        let m = ToProgram::Request {
            protocol: PROTOCOL,
            command: Command::Nif(Box::new(request)),
        };
        assert_eq!(back(&m), m);
    }
}

fn finding() -> Finding {
    Finding {
        error: true,
        block: Some(1),
        shape: Some("S".into()),
        text: "bad".into(),
        fix: Some("slot1=".into()),
    }
}

fn changes() -> Vec<BlockRow> {
    let row = |change| BlockRow {
        block: 1,
        kind: "NiNode".into(),
        change,
    };
    let field = FieldRow {
        name: "Scale".into(),
        was: None,
        now: Some("1".into()),
    };
    vec![
        row(BlockChange::Added),
        row(BlockChange::Removed),
        row(BlockChange::Kind { was: "x".into() }),
        row(BlockChange::Fields(vec![field])),
        row(BlockChange::Bytes { was: 1, now: 2 }),
    ]
}

/// One of each, with something in every field.
fn rows() -> Vec<Row> {
    let named = || Named {
        name: "slot1".into(),
        value: "a.dds".into(),
    };
    let extra = || ExtraInfo {
        block: 7,
        kind: "BSXFlags".into(),
        name: "BSX".into(),
        value: Some("2".into()),
    };
    let (path, out): (String, String) = ("a.nif".into(), "o/a.nif".into());
    let info = InfoRow {
        path: path.clone(),
        le: true,
        root: "NiNode".into(),
        blocks: 3,
        shapes: vec![ShapeInfo {
            block: 1,
            index3d: Some(0),
            name: Some("S".into()),
            kind: "BSTriShape".into(),
            skinned: true,
            vertices: Some(3),
            triangles: Some(1),
            shader: Some("BSEffectShaderProperty".into()),
            fields: vec![named()],
            extra: vec![extra()],
            controllers: vec!["c".into()],
        }],
        nodes: vec![NodeInfo {
            block: 0,
            name: None,
            kind: "NiNode".into(),
            parent: Some(0),
            collision: Some("bhkCollisionObject".into()),
            fields: vec![named()],
        }],
        collision: vec![0],
        extra: vec![extra()],
        clips: vec!["Open".into()],
        problems: vec!["p".into()],
    };
    let picture = PictureRow {
        paths: vec![path.clone()],
        view: "front".into(),
        camera: Some(PictureCamera {
            position: [0.1, 1.0 / 3.0, -2.5],
            direction: [0.0, -1.0, 0.0],
            fov_y: 50.0,
        }),
        at: Some(0.1),
        out: "a.png".into(),
        state: SetState::Written,
        light: "studio".into(),
        adapter: Some("GPU".into()),
        missing_textures: vec!["a.dds".into()],
        problems: vec!["p".into()],
        notes: vec!["n".into()],
    };
    let still = PictureRow {
        camera: None,
        at: None,
        ..picture.clone()
    };
    let inner = DumpField {
        name: String::new(),
        kind: "uint".into(),
        at: 4,
        value: Some("1".into()),
        len: None,
        fields: vec![],
    };
    let states = [
        SetState::Written,
        SetState::WouldWrite,
        SetState::Unchanged,
        SetState::Kept("k".into()),
        SetState::Refused("r".into()),
    ];
    let mut all = vec![
        Row::Info(Box::new(info)),
        Row::Check {
            path: path.clone(),
            findings: vec![finding()],
            notes: vec!["n".into()],
            unfound: true,
        },
        Row::Diff {
            old: path.clone(),
            new: out.clone(),
            blocks: changes(),
            strings_added: vec!["x".into()],
            strings_removed: vec!["y".into()],
            notes: vec!["z".into()],
        },
        Row::Block {
            path: path.clone(),
            block: 1,
            kind: "NiNode".into(),
            raw: Some("why".into()),
            fields: vec![DumpField {
                name: "Children".into(),
                len: Some(1),
                fields: vec![inner.clone()],
                ..inner
            }],
        },
        Row::Blocks {
            path: path.clone(),
            out: out.clone(),
            state: SetState::Written,
            removed: vec![(1, "NiNode".into())],
            added: vec![(2, "NiNode".into())],
            notes: vec!["n".into()],
            findings: vec![finding()],
        },
        Row::Export {
            path: path.clone(),
            out: out.clone(),
            state: SetState::Written,
            shapes: vec![ExportShape {
                name: "S".into(),
                block: 1,
                vertices: 3,
                triangles: 1,
            }],
            skipped: vec!["x".into()],
            notes: vec!["y".into()],
        },
        Row::Clips {
            path: path.clone(),
            out: out.clone(),
            state: SetState::Unchanged,
            clips: vec![ClipRow {
                name: "Open".into(),
                tracks: 1,
                other_tracks: 2,
            }],
            notes: vec!["n".into()],
        },
        Row::Convert {
            path: path.clone(),
            out: out.clone(),
            state: SetState::Written,
            head_part: Some(true),
            notes: vec!["n".into()],
            findings: vec![finding()],
        },
        Row::Picture(Box::new(picture)),
        Row::Picture(Box::new(still)),
        Row::Failed {
            path: path.clone(),
            why: "two\nlines".into(),
        },
    ];
    all.extend(states.map(|state| Row::Set {
        path: path.clone(),
        out: out.clone(),
        state,
        changes: changes(),
        skipped: vec!["s".into()],
        notes: vec!["n".into()],
        findings: vec![finding()],
    }));
    all
}

#[test]
fn every_row_makes_the_round_trip() {
    for row in rows() {
        let m = FromProgram::Nif(Box::new(row));
        assert_eq!(line(&m).lines().count(), 1);
        assert_eq!(back(&m), m);
    }
}

/// The exit code and the text are what `sdc` checks the end of the program against.
#[test]
fn a_result_says_how_it_ended() {
    let done = Done {
        exit_code: 4,
        files: 1,
        failed: 2,
        kept: 3,
        cancelled: true,
    };
    let ran = NifResult {
        exit_code: 4,
        done: Some(done),
        error: None,
    };
    let not = NifResult {
        exit_code: 2,
        done: None,
        error: Some(Usage {
            text: "no such view".into(),
            word: "frnt".into(),
            known: vec!["front".into()],
        }),
    };
    for (r, code, message) in [(ran, 4, None), (not, 2, Some("no such view"))] {
        let m = CommandResult::Nif(Box::new(r));
        assert_eq!((m.exit_code(), m.message()), (code, message));
        let m = FromProgram::Result(Box::new(m));
        assert_eq!(back(&m), m);
    }
}
