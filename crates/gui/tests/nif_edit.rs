use nif::edit::{Anchor, Op, Role};
use nif::fields::{Field, Value};
use sdc_gui::model::meshes::edit_doc::*;
use std::path::Path;

fn sample_op() -> Op {
    Op::SetField {
        at: Anchor {
            block: 3,
            kind: "BSLightingShaderProperty".into(),
            shape: Some("Shape".into()),
            role: Role::Shader,
        },
        field: Field::ShaderType,
        value: Value::U32(1),
        base: Value::U32(0),
    }
}

fn doc() -> EditDoc {
    EditDoc::new(SourceId {
        origin: "A".into(),
        data_path: "meshes/x.nif".into(),
        archive: None,
        size: 3,
        sha256: "ab".into(),
    })
}

#[test]
fn edit_doc_round_trips_and_tracks_pending() {
    let mut d = doc();
    assert!(!d.pending());
    d.ops.push(DocOp {
        op: sample_op(),
        status: OpStatus::Applied,
    });
    assert!(d.pending());
    let t = d.to_text();
    assert_eq!(EditDoc::from_text(&t).unwrap(), d);
    d.export.ops_hash = Some(d.ops_hash());
    assert!(!d.pending());
    assert!(!d.has_conflicts());
    d.ops[0].status = OpStatus::Conflict;
    assert!(d.has_conflicts());
    assert_eq!(d.ops().len(), 1);
}

#[test]
fn negative_zero_survives_the_document() {
    let mut d = doc();
    let op = Op::SetField {
        at: Anchor {
            block: 3,
            kind: "BSLightingShaderProperty".into(),
            shape: None,
            role: Role::Shader,
        },
        field: Field::UvOffset(0),
        value: Value::F32((-0.0f32).to_bits()),
        base: Value::F32(0.0f32.to_bits()),
    };
    d.ops.push(DocOp {
        op,
        status: OpStatus::Applied,
    });
    let back = EditDoc::from_text(&d.to_text()).unwrap();
    match &back.ops[0].op {
        Op::SetField {
            value: Value::F32(b),
            ..
        } => assert_eq!(*b, 0x8000_0000),
        o => panic!("{o:?}"),
    }
}

use nif::keys::{Key, KeyData, KeyGroup};

fn fkey(time: f32, value: f32, tbc: Option<[f32; 3]>) -> Key<f32> {
    Key {
        time,
        value,
        forward: None,
        backward: None,
        tbc,
    }
}

#[test]
fn key_bits_survive_the_document() {
    let mut d = doc();
    let op = Op::SetKeys {
        at: sample_op_anchor(),
        clip: None,
        clip_name: None,
        keys: KeyData::Float(KeyGroup {
            key_type: Some(1),
            keys: vec![fkey(-0.0, f32::from_bits(0x7FC0_0001), None)],
        }),
        base: KeyData::Float(KeyGroup {
            key_type: None,
            keys: vec![],
        }),
    };
    d.ops.push(DocOp {
        op,
        status: OpStatus::Applied,
    });
    let back = EditDoc::from_text(&d.to_text()).unwrap();
    match &back.ops[0].op {
        Op::SetKeys {
            keys: KeyData::Float(g),
            ..
        } => {
            assert_eq!(g.keys[0].time.to_bits(), 0x8000_0000);
            assert_eq!(g.keys[0].value.to_bits(), 0x7FC0_0001);
        }
        o => panic!("{o:?}"),
    }
}

fn sample_op_anchor() -> Anchor {
    match sample_op() {
        Op::SetField { at, .. } => at,
        _ => unreachable!(),
    }
}

#[test]
fn doc_and_export_paths_follow_the_spec() {
    let m = Path::new(r"C:\I\mods\sdc NIF Edits");
    assert_eq!(
        doc_path(m, "meshes/clutter/foo.nif").unwrap(),
        Path::new(
            r"C:\I\mods\sdc NIF Edits\.sdc\nif-edits\meshes\clutter\foo.nif.sdc-nifedit.toml"
        )
    );
    assert_eq!(
        export_path(m, "meshes/clutter/foo.nif").unwrap(),
        Path::new(r"C:\I\mods\sdc NIF Edits\meshes\clutter\foo.nif")
    );
}

const ESCAPING: [&str; 5] = [
    r"..\x.nif",
    r"C:\x.nif",
    r"\x.nif",
    r"meshes\..\..\x.nif",
    "meshes/a:b.nif",
];

/// Final review I3: a data path from a crafted BSA must not lead a write out of the edit mod.
#[test]
fn a_data_path_that_leaves_the_edit_mod_is_refused() {
    let m = Path::new(r"C:\I\mods\sdc NIF Edits");
    for p in ESCAPING {
        let want = format!("This NIF's path cannot be used for an edit: {p}");
        assert_eq!(doc_path(m, p), Err(want.clone()), "{p}");
        assert_eq!(export_path(m, p), Err(want), "{p}");
    }
}

#[test]
fn an_edit_on_an_escaping_path_does_not_open() {
    let d = tempfile::tempdir().unwrap();
    let edit_mod = d.path().join("mods").join(EDIT_MOD);
    for p in ESCAPING {
        let r = NifEdit::open(
            fixture("TestNifFile_Skinned_SE.nif"),
            copy("A", 1, false),
            p,
            None,
            Some(&edit_mod),
            None,
        );
        assert_eq!(
            r.err(),
            Some(format!("This NIF's path cannot be used for an edit: {p}")),
            "{p}"
        );
    }
    assert!(!edit_mod.exists(), "nothing written");
}

#[test]
fn save_and_load_use_a_temp_dir() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("sub").join("a.toml");
    assert_eq!(load(&p).unwrap(), None);
    let mut d = doc();
    d.ops.push(DocOp {
        op: sample_op(),
        status: OpStatus::Applied,
    });
    save(&p, &d).unwrap();
    assert_eq!(load(&p).unwrap(), Some(d));
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn history_merges_drags_caps_at_200_and_redoes() {
    let mut h = NifHistory::default();
    assert!(!h.can_undo() && !h.can_redo());
    h.record(|| "a".into(), "Drag", Some("drag".into()));
    h.record(|| "b".into(), "Drag", Some("drag".into()));
    assert_eq!(
        h.undo_label(),
        Some("Drag"),
        "a merged drag is one named step"
    );
    assert_eq!(h.undo("now".into()), Some("a".into()));
    assert!(!h.can_undo() && h.can_redo());
    assert_eq!((h.undo_label(), h.redo_label()), (None, Some("Drag")));
    assert_eq!(h.redo("a".into()), Some("now".into()));

    let mut h = NifHistory::default();
    h.record(|| "a".into(), "Drag", Some("drag".into()));
    h.break_merge();
    h.record(|| "b".into(), "Drag", Some("drag".into()));
    assert_eq!(h.undo("c".into()), Some("b".into()));
    assert_eq!(h.undo("b".into()), Some("a".into()));
    assert_eq!(h.undo("a".into()), None);

    h.record(|| "x".into(), "X", None);
    assert!(!h.can_redo());

    let mut h = NifHistory::default();
    for i in 0..NifHistory::LIMIT + 5 {
        h.record(|| i.to_string(), "Step", None);
    }
    let mut n = 0;
    let mut last = String::new();
    while let Some(s) = h.undo("cur".into()) {
        n += 1;
        last = s;
    }
    assert_eq!(n, NifHistory::LIMIT);
    assert_eq!(last, "5");
}

/// B-P41 (final review minor 6): AddController's frequency, start and stop are stored as bits, like key floats.
#[test]
fn add_controller_times_round_trip_as_bits() {
    let op = Op::AddController {
        at: Anchor {
            block: 3,
            kind: "BSLightingShaderProperty".into(),
            shape: Some("S".into()),
            role: Role::Shader,
        },
        class: "BSLightingShaderPropertyFloatController".into(),
        var: Some(9),
        keys: KeyData::Float(KeyGroup {
            key_type: Some(1),
            keys: vec![],
        }),
        flags: 0x48,
        freq: f32::from_bits(0xFFC0_0001), // a NaN with a payload and the sign bit
        start: -0.0,
        stop: f32::INFINITY,
    };
    let mut d = doc();
    d.ops = vec![DocOp {
        op,
        status: OpStatus::Applied,
    }];
    let back = EditDoc::from_text(&d.to_text()).unwrap();
    let Op::AddController {
        freq, start, stop, ..
    } = &back.ops[0].op
    else {
        panic!("{:?}", back.ops)
    };
    assert_eq!(
        [freq, start, stop].map(|f| f.to_bits()),
        [0xFFC0_0001, 0x8000_0000, f32::INFINITY.to_bits()]
    );
    // Note KA2: a plain number (builds before 1.0.0) is not read.
    let t = d.to_text();
    assert!(t.contains("freq = 4290772993"), "{t}");
    assert!(EditDoc::from_text(&t.replace("freq = 4290772993", "freq = 1.5")).is_err());
}

#[test]
fn every_op_variant_round_trips() {
    use nif::edit::Owner;
    use nif::extra::ExtraValue as E;
    let shader = Anchor {
        block: 3,
        kind: "BSLightingShaderProperty".into(),
        shape: Some("S".into()),
        role: Role::Shader,
    };
    let ctrl = Anchor {
        block: 9,
        kind: "BSLightingShaderPropertyFloatController".into(),
        shape: Some("S".into()),
        role: Role::Ctrl {
            owner: Owner::Shader,
            class: "BSLightingShaderPropertyFloatController".into(),
            var: Some(2),
            nth: 1,
        },
    };
    let extra = Anchor {
        block: 4,
        kind: "NiStringExtraData".into(),
        shape: None,
        role: Role::Extra {
            on_root: true,
            name: "n".into(),
            kind: "NiStringExtraData".into(),
            nth: 0,
        },
    };
    let mut ops = vec![
        sample_op(),
        Op::SetBits {
            at: shader.clone(),
            field: Field::Slsf1,
            mask: 0xF0,
            value: 0x30,
            base: 0x10,
        },
        Op::SetTexturePath {
            at: shader.clone(),
            slot: 1,
            path: "a\\b.dds".into(),
            base: "".into(),
        },
        Op::SplitAlpha { at: shader.clone() },
        Op::AddAlpha {
            at: shader.clone(),
            flags: 4845,
            threshold: 128,
        },
        Op::RemoveAlpha { at: ctrl.clone() },
        Op::EditExtra {
            at: extra.clone(),
            value: E::Int(1),
            base: E::Int(2),
        },
        Op::RemoveExtra { at: extra.clone() },
        Op::SetKeys {
            at: ctrl.clone(),
            clip: Some(2),
            clip_name: Some("Open".into()),
            keys: KeyData::Float(KeyGroup {
                key_type: Some(1),
                keys: vec![fkey(-0.0, 1e38, None), fkey(1.0, -0.0, None)],
            }),
            base: KeyData::Pos(KeyGroup {
                key_type: Some(2),
                keys: vec![Key {
                    time: 0.5,
                    value: [1.0, -2.0, 3.0],
                    forward: Some([0.1, 0.2, 0.3]),
                    backward: Some([-0.1, -0.2, -0.3]),
                    tbc: None,
                }],
            }),
        },
        Op::SetKeys {
            at: ctrl.clone(),
            clip: None,
            clip_name: None,
            keys: KeyData::Float(KeyGroup {
                key_type: Some(3),
                keys: vec![fkey(0.0, 2.0, Some([0.5, -0.25, 1.0]))],
            }),
            base: KeyData::Bool(KeyGroup {
                key_type: None,
                keys: vec![],
            }),
        },
        Op::AddController {
            at: shader.clone(),
            class: "BSLightingShaderPropertyFloatController".into(),
            var: Some(9),
            keys: KeyData::Float(KeyGroup {
                key_type: Some(1),
                keys: vec![fkey(0.0, 1.0, None), fkey(2.0, -0.0, None)],
            }),
            flags: 0x48,
            freq: 1.0,
            start: 0.0,
            stop: 2.0,
        },
        Op::AddController {
            at: shader.clone(),
            class: "BSNiAlphaPropertyTestRefController".into(),
            var: None,
            keys: KeyData::Pos(KeyGroup {
                key_type: Some(1),
                keys: vec![Key {
                    time: 0.0,
                    value: [1.0, 0.5, 0.25],
                    forward: None,
                    backward: None,
                    tbc: None,
                }],
            }),
            flags: 0x48,
            freq: 1.0,
            start: 0.0,
            stop: 2.0,
        },
        Op::RemoveController { at: ctrl.clone() },
    ];
    for v in [
        E::Bsx(7),
        E::Str("a\r\nb".into()),
        E::Int(5),
        E::Bool(1),
        E::Float((-0.0f32).to_bits()),
        E::Inv {
            rot: [1, 2, 3],
            zoom: 9,
        },
    ] {
        ops.push(Op::AddExtra {
            at: extra.clone(),
            kind: "k".into(),
            name: "n".into(),
            value: v,
        });
    }
    let mut d = doc();
    d.ops = ops
        .into_iter()
        .map(|op| DocOp {
            op,
            status: OpStatus::Applied,
        })
        .collect();
    assert_eq!(EditDoc::from_text(&d.to_text()).unwrap(), d);
    assert_eq!(EditDoc::from_text(&doc().to_text()).unwrap(), doc());
}

// Documents written before clip editing was removed (Note GR2): the variants as the serializer wrote them.
const DOC_HEAD: &str = "version = 1\n\n[source]\norigin = \"A\"\ndata_path = \"meshes/x.nif\"\nsize = 3\nsha256 = \"ab\"\n\n";
const OP_SET_FIELD: &str = r#"[[ops]]
status = "Conflict"

[ops.op.SetField]
field = "ShaderType"

[ops.op.SetField.at]
block = 3
kind = "BSLightingShaderProperty"
shape = "Shape"
role = "Shader"

[ops.op.SetField.value]
U32 = 1

[ops.op.SetField.base]
U32 = 0

"#;
const OP_ADD_SEQUENCE: &str = r#"[[ops]]
status = "Applied"

[ops.op.AddSequence]
name = "Open"
cycle = 2
freq = 1065353216
start = 2147483648
stop = 4290772993
tracks = []

[ops.op.AddSequence.at]
block = 0
kind = "NiNode"
role = "Root"

"#;
const OP_RENAME_SEQUENCE: &str = r#"[[ops]]
status = "Applied"

[ops.op.RenameSequence]
name = "Open"
nth = 0
new_name = "Close"

[ops.op.RenameSequence.at]
block = 0
kind = "NiNode"
role = "Root"

"#;
const OP_SET_KEYS_CLIP: &str = r#"[[ops]]
status = "Applied"

[ops.op.SetKeys]
clip = 2
clip_name = "Open"

[ops.op.SetKeys.at]
block = 9
kind = "BSLightingShaderPropertyFloatController"
shape = "S"

[ops.op.SetKeys.at.role.Ctrl]
owner = "Shader"
class = "BSLightingShaderPropertyFloatController"
var = 2
nth = 1

[ops.op.SetKeys.keys.Float]
key_type = 1

[[ops.op.SetKeys.keys.Float.keys]]
time = 1056964608
value = 1065353216

[ops.op.SetKeys.base.Float]
key_type = 1
keys = []

"#;
const EXPORTED: &str = "[export]\nsha256 = \"ee\"\nops_hash = \"0123\"\n\n";
const CLIP_ONLY_LINE: &str =
    "meshes/x.nif: 2 clip edit(s) dropped: NIF Edit no longer edits clips.";

fn clip_only_text() -> String {
    [DOC_HEAD, EXPORTED, OP_ADD_SEQUENCE, OP_RENAME_SEQUENCE].concat()
}

/// A session on x.nif in the project `project` (its draft is under it), no export folder.
fn open_with(project: &Path, autosave: Option<&Path>) -> NifEdit {
    NifEdit::open(
        fixture("TestNifFile_Skinned_SE.nif"),
        copy("A", 1, false),
        "meshes/x.nif",
        Some(project),
        None,
        autosave,
    )
    .unwrap()
}

#[test]
fn a_document_of_only_clip_ops_opens_empty_and_says_so() {
    let d = tempfile::tempdir().unwrap();
    let p = draft_path(d.path(), "meshes/x.nif").unwrap();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, clip_only_text()).unwrap();
    let e = open_with(d.path(), None);
    assert_eq!(e.doc.ops.len(), 0);
    assert!(
        e.doc.pending(),
        "the export has the clip edits, this does not"
    );
    assert_eq!(e.open_lines, vec![CLIP_ONLY_LINE.to_string()]);
}

#[test]
fn a_mixed_document_keeps_its_other_ops_in_order() {
    let t = [
        DOC_HEAD,
        OP_SET_FIELD,
        OP_ADD_SEQUENCE,
        OP_SET_KEYS_CLIP,
        OP_RENAME_SEQUENCE,
    ]
    .concat();
    let doc = EditDoc::from_text(&t).unwrap();
    assert_eq!(doc.dropped_clip_ops, 2);
    assert_eq!(doc.ops.len(), 2);
    assert!(matches!(doc.ops[0].op, Op::SetField { .. }));
    assert_eq!(doc.ops[0].status, OpStatus::Conflict);
    assert!(matches!(
        &doc.ops[1].op,
        Op::SetKeys { clip: Some(2), clip_name: Some(n), .. } if n == "Open"
    ));
    assert_eq!(doc.ops[1].status, OpStatus::Applied);
    assert_eq!(
        EditDoc::from_text(&doc.to_text()).unwrap().dropped_clip_ops,
        0
    );
}

#[test]
fn an_autosave_with_clip_ops_recovers() {
    let d = tempfile::tempdir().unwrap();
    let auto = d.path().join("auto.toml");
    std::fs::write(&auto, clip_only_text()).unwrap();
    let e = open_with(&d.path().join("mod"), Some(&auto));
    assert!(e.open_lines.iter().all(|l| !l.contains("does not load")));
    assert_eq!(
        e.open_lines,
        vec![
            format!(
                "Recovered the edits of meshes/x.nif autosaved in {}.",
                auto.display()
            ),
            CLIP_ONLY_LINE.to_string(),
        ]
    );
    assert_eq!(e.doc.ops.len(), 0);
}

#[test]
fn the_badge_scan_reads_a_document_with_clip_ops() {
    let d = tempfile::tempdir().unwrap();
    let p = doc_path(d.path(), "meshes/x.nif").unwrap();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, clip_only_text()).unwrap();
    assert_eq!(
        scanned_badges(d.path()),
        vec![("meshes/x.nif".to_string(), DocBadge::Pending)]
    );
}

/// Final review I4: a typo in any of the five names would make a whole document fail to open.
#[test]
fn every_removed_clip_op_name_is_dropped() {
    for name in [
        "AddSequence",
        "RemoveSequence",
        "RenameSequence",
        "SetSequenceTiming",
        "ConvertChainToClips",
    ] {
        let t =
            format!("{DOC_HEAD}[[ops]]\nstatus = \"Applied\"\n\n[ops.op.{name}]\nname = \"x\"\n");
        let d = EditDoc::from_text(&t).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((d.ops.len(), d.dropped_clip_ops), (0, 1), "{name}");
    }
}

/// Final review I4: pending follows the hash of the ops that are left, not a constant.
#[test]
fn pending_follows_the_hash_of_the_ops_left_after_the_drop() {
    let mixed = |hash: &str| {
        let export = format!("[export]\nsha256 = \"ee\"\nops_hash = \"{hash}\"\n\n");
        [DOC_HEAD, &export, OP_SET_FIELD, OP_ADD_SEQUENCE].concat()
    };
    let real = EditDoc::from_text(&mixed("0")).unwrap().ops_hash();
    let d = EditDoc::from_text(&mixed(&real)).unwrap();
    assert_eq!(d.dropped_clip_ops, 1);
    assert!(!d.pending(), "the hash of the kept ops matches");
    assert!(EditDoc::from_text(&mixed("0123")).unwrap().pending());
    // a clip-only document exported before the drop: its exported hash was of ops that are gone
    let mut gone = EditDoc::from_text(&clip_only_text()).unwrap();
    assert!(gone.pending());
    gone.export.ops_hash = Some(EditDoc::new(gone.source.clone()).ops_hash());
    assert!(
        !gone.pending(),
        "an empty op list with its own hash is not pending"
    );
}

/// Final review Minor 5: a bad field reports its line, with or without clip ops in the document.
#[test]
fn a_bad_field_in_a_document_reports_its_line() {
    let bad = OP_SET_FIELD.replace("Conflict", "Bogus");
    let e = EditDoc::from_text(&[DOC_HEAD, &bad].concat()).unwrap_err();
    assert!(e.contains("line") && e.contains("Bogus"), "{e}");
    let e = EditDoc::from_text(&[DOC_HEAD, OP_ADD_SEQUENCE, &bad].concat()).unwrap_err();
    assert!(
        e.contains("line") && e.contains("Bogus"),
        "with clip ops: {e}"
    );
}

/// Final review I1: a clip key edit whose `AddSequence` (or Convert) was dropped names a clip that is no longer
/// there. It is never applied and never panics: the row is red (Conflict or Refused), the bytes are the source's, and
/// Revert clears it.
#[test]
fn a_clip_key_edit_that_depended_on_a_dropped_clip_op_does_not_apply() {
    let bytes = with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif"));
    let open = |project: Option<&Path>| {
        NifEdit::open(
            bytes.clone(),
            copy("A", 1, false),
            "meshes/x.nif",
            project,
            None,
            None,
        )
        .unwrap()
    };
    let probe = open(None);
    let (shape, _) = lit_shape(&probe);
    let role = Role::Ctrl {
        owner: nif::edit::Owner::Shader,
        class: "BSLightingShaderPropertyFloatController".into(),
        var: Some(20),
        nth: 0,
    };
    let at = nif::edit::anchor_role(&probe.model, Some(shape), role).unwrap();
    let key = |time: f32, value: f32| Key {
        time,
        value,
        forward: None,
        backward: None,
        tbc: None,
    };
    let group = |v: f32| {
        KeyData::Float(KeyGroup {
            key_type: Some(1),
            keys: vec![key(0.0, 0.0), key(1.0, v)],
        })
    };
    // a block past the end of the file (the appended sequence), and one inside it that is no sequence
    let blocks = nif::header::Header::parse(&bytes).unwrap().offsets().len() as u32;
    for clip in [blocks + 3, 1] {
        let mut d = EditDoc::new(probe.doc.source.clone());
        d.ops.push(DocOp {
            op: Op::SetKeys {
                at: at.clone(),
                clip: Some(clip),
                clip_name: Some("SpecialIdle".into()),
                keys: group(2.0),
                base: group(1.0),
            },
            status: OpStatus::Applied,
        });
        let text = d
            .to_text()
            .replacen("[[ops]]", &format!("{OP_ADD_SEQUENCE}[[ops]]"), 1);
        let dir = tempfile::tempdir().unwrap();
        let p = draft_path(dir.path(), "meshes/x.nif").unwrap();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        let mut e = open(Some(dir.path()));
        assert_eq!(e.open_lines.len(), 1, "{:?}", e.open_lines);
        assert_eq!(e.doc.ops.len(), 1);
        assert!(
            matches!(
                e.outcomes[0],
                nif::edit::Outcome::Conflict(_) | nif::edit::Outcome::Refused(_)
            ),
            "clip {clip}: {:?}",
            e.outcomes
        );
        assert_eq!(*e.patched, *e.source, "clip {clip}: nothing was applied");
        assert!(e.export_block().is_some(), "the red row blocks the export");
        e.revert(0);
        assert!(
            e.outcomes.is_empty() && !e.doc.has_conflicts(),
            "Revert clears it"
        );
    }
}

/// Final review I3 (Review E6: it is a project's draft now, not the export folder's document): opening a project
/// reaches Messages with the drop line when the project's draft opens in place of an untouched session. A touched
/// session keeps its own document (nothing is loaded into it), and the project's draft, clip ops and all, is kept
/// aside whole at the next save.
#[test]
fn opening_a_project_says_what_it_dropped_and_keeps_the_other_draft_whole() {
    let draft_in = |proj: &Path| {
        let p = draft(proj);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, clip_only_text()).unwrap();
        p
    };
    // untouched: the same NIF reopens from the project's draft
    let (d, mut m) = export_session();
    m.open_edit();
    let proj = project_folder(&d, "proj");
    draft_in(&proj);
    m.messages.clear();
    m.set_project_root(Some(&proj));
    assert_eq!(m.messages, vec![CLIP_ONLY_LINE.to_string()]);
    assert_eq!(m.edit.as_ref().unwrap().doc.ops.len(), 0);
    // touched: its edit moves; the destination's draft is not loaded, so nothing is dropped
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let proj = project_folder(&d, "proj");
    let p = draft_in(&proj);
    make_old(&p); // ruling E6-D: the live edit is the newer, so it is the one carried
    m.messages.clear();
    m.set_project_root(Some(&proj));
    assert!(
        m.messages.iter().all(|l| !l.contains("dropped")),
        "{:?}",
        m.messages
    );
    gloss(&mut m, 13.5);
    let aside: Vec<_> = std::fs::read_dir(p.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|f| f.path())
        .filter(|f| *f != p)
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    let kept = std::fs::read_to_string(&aside[0]).unwrap();
    assert!(kept.contains("AddSequence") && kept.contains("RenameSequence"));
}

/// Spec decision 4: a document of only clip ops, exported before the drop, opens pending; Review lists it, nothing
/// says "No edits to export.", and its export writes the unedited NIF over the old export.
#[test]
fn the_next_export_of_a_clip_only_document_writes_the_nif_without_them() {
    let (d, mut m) = export_session();
    let out = d.path().join("mods").join(EDIT_MOD);
    let old = b"exported with clip edits";
    let target = exported(&d);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, old).unwrap();
    let text = [
        DOC_HEAD,
        &format!(
            "[export]\nsha256 = \"{}\"\nops_hash = \"0123\"\n\n",
            sha256_hex(old)
        ),
        OP_ADD_SEQUENCE,
        OP_RENAME_SEQUENCE,
    ]
    .concat();
    let p = nif_doc(&out);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    m.open_edit();
    assert_eq!(m.error, None);
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.doc.ops.len(), 0);
    assert!(e.pending());
    assert_eq!(
        e.blocked, None,
        "the footer is Ready, not No edits to export"
    );
    let rows = m.nif_review_rows();
    assert_eq!(rows.len(), 1, "Review lists it: {rows:?}");
    assert_eq!(rows[0].blocked, None, "and Export is not off for it");
    assert_eq!(export(&mut m), Ok(1));
    let e = m.edit.as_ref().unwrap();
    assert_eq!(
        std::fs::read(&target).unwrap(),
        *e.source,
        "the unedited NIF"
    );
    assert!(!e.doc.pending());
}

#[test]
fn bad_documents_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("bad.toml");
    std::fs::write(&p, "not = [valid").unwrap();
    assert!(load(&p).is_err());

    let t = doc().to_text();
    let no_ops: String = t
        .lines()
        .filter(|l| !l.starts_with("ops"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(EditDoc::from_text(&no_ops).is_err());
    let v2 = t.replace("version = 1", "version = 2");
    assert!(EditDoc::from_text(&v2).unwrap_err().contains("newer sdc"));

    let mut a = doc();
    a.ops.push(DocOp {
        op: sample_op(),
        status: OpStatus::Applied,
    });
    let mut b = a.clone();
    if let Op::SetField { value, .. } = &mut b.ops[0].op {
        *value = Value::U32(2);
    }
    assert_ne!(a.ops_hash(), b.ops_hash());
}

// ---- v2 A16: the edit session, source resolution and the Parsed preview ----

mod support;
use modscan::store::PathCopy;
use sdc_gui::model::meshes::nif_edit::*;
use sdc_gui::model::meshes::MeshesModel;
use sdc_gui::model::viewport3d::{Content, V3Cmd};
use sdc_gui::settings::MeshesSettings;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

fn copy(origin: &str, prio: i32, derived: bool) -> PathCopy {
    PathCopy {
        copy_id: prio as i64,
        origin: origin.into(),
        kind: modscan::store::KIND_MOD,
        root: format!(r"C:\I\mods\{origin}"),
        priority: prio,
        derived,
    }
}

#[test]
fn pick_source_skips_the_edit_mod_and_pgpatcher_output() {
    let m = Path::new(r"C:\I\mods\sdc NIF Edits");
    let c = [
        copy("PG output", 9, true),
        copy(EDIT_MOD, 8, false),
        copy("A", 3, false),
    ];
    assert_eq!(
        pick_source(&c, m, NIF).map(|c| c.origin.as_str()),
        Some("A")
    );
    assert!(pick_source(&c[..2], m, NIF).is_none());
}

const NIF: &str = r"meshes\a.nif";

/// Writes `<root>\.sdc\nif-edits\<path>.sdc-nifedit.toml`, as every Tessalith export folder does.
fn write_doc(root: &Path, data_path: &str) {
    let p = sdc_gui::model::meshes::edit_doc::doc_path(root, data_path).unwrap();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, "").unwrap();
}

fn copy_at(root: &Path, origin: &str, prio: i32) -> PathCopy {
    PathCopy {
        root: root.to_string_lossy().into_owned(),
        ..copy(origin, prio, false)
    }
}

/// Note GQ3 (extends GD28): any folder holding our edit document for this NIF is Tessalith's own export, never the source.
#[test]
fn pick_source_skips_a_folder_holding_our_edit_document_for_this_nif() {
    let d = tempfile::tempdir().unwrap();
    let (old, edit, real) = (
        d.path().join("old"),
        d.path().join("edit"),
        d.path().join("A"),
    );
    write_doc(&old, NIF);
    let c = [
        copy_at(&old, "old export", 9),
        copy_at(&edit, "edit", 8),
        copy_at(&real, "A", 3),
    ];
    assert_eq!(
        pick_source(&c, &edit, NIF).map(|c| c.origin.as_str()),
        Some("A")
    );
    assert!(pick_source(&c[..1], &edit, NIF).is_none());
}

#[test]
fn a_folder_with_our_edit_document_for_another_nif_is_still_a_source() {
    let d = tempfile::tempdir().unwrap();
    let (old, edit) = (d.path().join("old"), d.path().join("edit"));
    write_doc(&old, r"meshes\other.nif");
    let c = [copy_at(&old, "old", 9)];
    assert_eq!(
        pick_source(&c, &edit, NIF).map(|c| c.origin.as_str()),
        Some("old")
    );
}

/// Note GD28: the 1.x default edit mod (`mods\sdc NIF Edits`, CI3) holds Tessalith's own earlier output: it is never
/// the edit source, with no folder chosen or another one.
#[test]
fn the_legacy_edit_mod_is_never_the_source() {
    let c = [copy("SDC NIF Edits", 8, false), copy("A", 3, false)];
    let src = |m: &str| pick_source(&c, Path::new(m), NIF).map(|c| c.origin.clone());
    assert_eq!(src(""), Some("A".into()), "no folder chosen");
    assert_eq!(src(r"C:\I\mods\MyOut"), Some("A".into()), "another folder");
    let mut slash = c[0].clone();
    slash.root = r"C:\I/mods\sdc NIF Edits\".into();
    assert!(pick_source(&[slash], Path::new(""), NIF).is_none());
}

/// Final review M2: Windows folder names ignore case, so `SDC NIF Edits` is still the edit mod.
#[test]
fn the_edit_mod_is_matched_ignoring_case() {
    let m = Path::new(r"C:\I\mods\sdc NIF Edits");
    let other = "SDC NIF Edits";
    let c = [copy(other, 8, false), copy("A", 3, false)];
    assert_eq!(
        pick_source(&c, m, NIF).map(|c| c.origin.as_str()),
        Some("A")
    );
    let mods = [
        mod_row("PGP", 9, true),
        mod_row(other, 5, false),
        mod_row("A", 3, false),
    ];
    let copies = [copy("PGP", 9, true), c[0].clone(), c[1].clone()];
    assert_eq!(placement(&copies, &mods, EDIT_MOD), Placement::Ok);
}

/// Trace 2: MO2 roots use `/` after the instance folder, the export folder picker uses `\`.
#[test]
fn the_edit_mod_is_matched_across_separator_spelling() {
    let m = Path::new(r"X:\Instance\mods\sdc NIF Edits");
    let mut edit = copy("sdc NIF Edits", 8, false);
    edit.root = r"X:\Instance/mods\sdc NIF Edits".into();
    let mut a = copy("A", 3, false);
    a.root = r"X:\Instance/mods\A".into();
    let c = [edit.clone(), a];
    assert_eq!(
        pick_source(&c, m, NIF).map(|c| c.origin.as_str()),
        Some("A")
    );
    edit.root = r"X:\Instance/mods\sdc NIF Edits\".into();
    assert!(pick_source(&[edit], m, NIF).is_none());
}

#[test]
fn generated_winner_warns() {
    assert_eq!(
        generated_warning("DynDOLOD Output").as_deref(),
        Some("DynDOLOD Output is generated by a tool: its next run will overwrite this edit.")
    );
    assert!(generated_warning("A").is_none());
}

#[test]
fn slot_labels_follow_shader_type_and_flags() {
    assert_eq!(edit_slot_label(5, 0, 0, 2), "Skin");
    assert_eq!(edit_slot_label(6, 0, 0, 2), "Hair");
    assert_eq!(edit_slot_label(0, 0, 1 << 6, 2), "Glow");
    assert_eq!(edit_slot_label(11, 0, 0, 6), "Inner layer");
    assert_eq!(edit_slot_label(1, 0, 0, 4), "Env cube");
    assert_eq!(edit_slot_label(0, 0, 1 << 23, 5), "RMAOS");
}

/// Trace 2026-10-28 #1 (fix round 1): 2000 112-byte BSTriShapes (a head, no geometry) that all name one 100 000-byte
/// string (0x80, which decodes to three bytes). The shape cards keep the one shared name, not a copy per card.
#[test]
fn shape_cards_share_one_name_across_many_shapes() {
    // a BSTriShape head naming string 30 (the large one), shader and alpha refs -1: 112 bytes
    const HEAD: [u8; 112] = {
        let mut h = [0u8; 112];
        h[0] = 30; // name
        h[8] = 0xFF; // controller -1
        h[9] = 0xFF;
        h[10] = 0xFF;
        h[11] = 0xFF;
        h[12] = 14; // flags
        h[68] = 0xFF; // collision -1 at 16 + 52 (translation 12, rotation 36 and scale 4 stay zero)
        h[69] = 0xFF;
        h[70] = 0xFF;
        h[71] = 0xFF;
        // bounding sphere 16 at 72..88; skin, shader, alpha refs -1 at 88..100
        let mut i = 88;
        while i < 100 {
            h[i] = 0xFF;
            i += 1;
        }
        h
    };
    let mut b = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
    b.extend(0x1402_0007u32.to_le_bytes());
    b.push(1);
    b.extend(12u32.to_le_bytes());
    b.extend(2000u32.to_le_bytes());
    b.extend(100u32.to_le_bytes());
    b.extend([1u8, 0, 1, 0, 1, 0]); // author, process and export script
    b.extend(1u16.to_le_bytes());
    b.extend(10u32.to_le_bytes());
    b.extend(b"BSTriShape");
    b.extend([0u8; 2 * 2000]); // type indices
    for _ in 0..2000 {
        b.extend((HEAD.len() as u32).to_le_bytes()); // sizes
    }
    b.extend(31u32.to_le_bytes());
    b.extend(100_000u32.to_le_bytes());
    for k in 0..30 {
        b.extend(1u32.to_le_bytes());
        b.push(b'a' + k as u8);
    }
    b.extend(100_000u32.to_le_bytes());
    b.extend(vec![0x80u8; 100_000]);
    b.extend(0u32.to_le_bytes()); // groups
    for _ in 0..2000 {
        b.extend(&HEAD);
    }
    b.extend(30u32.to_le_bytes()); // footer: 30 roots
    b.extend([0u8; 4 * 30]);
    let cards = modscan::store::shape_views(&nif::scan::scan(&b).unwrap());
    assert_eq!(cards.len(), 2000);
    let ptrs: std::collections::BTreeSet<_> = cards
        .iter()
        .map(|c| c.name.as_deref().map(str::as_ptr))
        .collect();
    assert_eq!(ptrs.len(), 1, "{} distinct name copies", ptrs.len());
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../nif/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn put(root: &Path, rel: &str, bytes: Option<&[u8]>) {
    let fixture = fixture("TestNifFile_Skinned_SE.nif");
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes.unwrap_or(&fixture)).unwrap();
}

/// An MO2 instance with profile-local INIs (no real Documents folder is read), as `modscan`'s tests build it.
fn instance(modlist: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    let game = r.join("Game");
    std::fs::create_dir_all(game.join("Data")).unwrap();
    std::fs::write(
        r.join("ModOrganizer.ini"),
        format!(
            "[General]\ngamePath=@ByteArray({})\nselected_profile=@ByteArray(Default)\n",
            game.display().to_string().replace('\\', "\\\\")
        ),
    )
    .unwrap();
    for m in ["A", "PGP"] {
        std::fs::create_dir_all(r.join("mods").join(m)).unwrap();
    }
    std::fs::create_dir_all(r.join("overwrite")).unwrap();
    std::fs::create_dir_all(r.join("profiles/Default")).unwrap();
    std::fs::write(r.join("profiles/Default/modlist.txt"), modlist).unwrap();
    std::fs::write(
        r.join("profiles/Default/settings.ini"),
        "[General]\nLocalSettings=true\n",
    )
    .unwrap();
    d
}

/// Mods A (x.nif, a loose texture no shape uses) and PGP (PGPatcher's patch of x.nif); an LE x.nif in A alone.
fn files(le: bool) -> tempfile::TempDir {
    files_with(le, "+PGP\n+A\n")
}

fn files_with(le: bool, modlist: &str) -> tempfile::TempDir {
    let d = instance(modlist);
    let le_bytes = fixture("TestNifFile_Animated_LE.nif");
    put(d.path(), "mods/A/meshes/x.nif", le.then_some(&le_bytes[..]));
    put(d.path(), "mods/A/textures/new.dds", Some(b"dds"));
    if !le {
        let a = std::fs::read(d.path().join("mods/A/meshes/x.nif")).unwrap();
        put(d.path(), "mods/PGP/meshes/x.nif", None);
        put(d.path(), "mods/PGP/PGPatcher.esp", Some(b"e"));
        let diff = format!(
            r#"{{"meshes\\x.nif":{{"crc32original":{},"crc32patched":1}}}}"#,
            crc32fast::hash(&a)
        );
        put(
            d.path(),
            "mods/PGP/ParallaxGen_Diff.json",
            Some(diff.as_bytes()),
        );
    }
    d
}

/// Scans `root` into `m`'s store and selects A's x.nif.
fn scan_and_select(m: &mut MeshesModel, root: &Path) {
    m.activate_with(None);
    m.use_instance(root.to_path_buf(), "Default".into());
    m.request_scan();
    assert!(m.take_request());
    m.start();
    let t = Instant::now();
    m.poll();
    while m.scanning() {
        assert!(t.elapsed() < Duration::from_secs(60), "scan did not end");
        std::thread::sleep(Duration::from_millis(10));
        m.poll();
    }
    assert_eq!(m.error, None);
    let a = m.mods.iter().find(|r| r.name == "A").unwrap().id;
    m.select_mod(a);
    let c = m.nifs[0].copy_id;
    m.select_nif(c);
    // Note GD5: NIF edits have no default mod; the tests choose `<mods>\sdc NIF Edits`, CI3's old default.
    m.set_nif_export_root(Some(root.join("mods").join(EDIT_MOD)));
}

fn session(le: bool) -> (tempfile::TempDir, MeshesModel) {
    let d = files(le);
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    (d, m)
}

/// Stands in for the render thread.
fn attach(m: &mut MeshesModel) -> Receiver<V3Cmd> {
    m.v3.attach_test_thread()
}

fn loads(cmds: &Receiver<V3Cmd>) -> Vec<V3Cmd> {
    cmds.try_iter()
        .filter(|c| {
            matches!(
                c,
                V3Cmd::Load { .. } | V3Cmd::LoadParsed { .. } | V3Cmd::LoadBuiltin { .. }
            )
        })
        .collect()
}

/// (shape block, its BSLightingShaderProperty block) of the first lit shape.
fn lit_shape(e: &NifEdit) -> (u32, u32) {
    e.model
        .shapes
        .iter()
        .find_map(|s| {
            s.shader
                .filter(|b| e.model.lighting.contains_key(b))
                .map(|b| (s.block, b))
        })
        .expect("a lit shape")
}

#[test]
fn open_edit_loads_the_source_and_previews_parsed() {
    let (_d, mut m) = session(false);
    m.open_edit();
    assert_eq!(m.error, None);
    let e = m.edit.as_ref().expect("an edit session");
    assert_eq!(e.source_copy.origin, "A");
    assert!(!e.model.shapes.is_empty());
    assert!(!e.le_mesh);
    assert_eq!(e.source_changed, None);
    assert!(matches!(m.v3.content(), Some(Content::Parsed { .. })));
    assert!(m.v3.nif_view);
    m.close_edit();
    assert!(m.edit.is_none());
    assert!(m.v3.is_mesh());
    assert!(!m.v3.nif_view);
}

#[test]
fn glossiness_edit_reaches_the_viewport_without_a_reload() {
    let (_d, mut m) = session(false);
    let cmds = attach(&mut m);
    m.open_edit();
    m.v3.request_frame(64, 64);
    assert_eq!(loads(&cmds).len(), 1, "the first LoadParsed");
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let cur = e.model.lighting[&shader].lighting.params.glossiness;
    assert_ne!(cur, 12.5);
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetField {
            at,
            field: Field::Glossiness,
            value: Value::F32(12.5f32.to_bits()),
            base: Value::F32(cur.to_bits()),
        }],
        None,
    );
    assert_eq!(m.error, None);
    let got: Vec<V3Cmd> = cmds.try_iter().collect();
    assert!(got.iter().any(|c| matches!(
        c,
        V3Cmd::SetMaterial { material, .. } if material.params.glossiness == 12.5
    )));
    assert!(!got.iter().any(|c| matches!(c, V3Cmd::LoadParsed { .. })));
    m.v3.request_frame(64, 64);
    assert!(loads(&cmds).is_empty(), "no reload");
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.doc.ops.len(), 1);
    assert_eq!(e.doc.ops[0].status, OpStatus::Applied);
    let saved = load(&e.draft_path).unwrap().expect("saved after the push");
    assert_eq!(saved.ops.len(), 1);
    assert!(m.undo_edit());
    assert!(m.edit.as_ref().unwrap().doc.ops.is_empty());
    assert!(m.redo_edit());
    assert_eq!(m.edit.as_ref().unwrap().doc.ops.len(), 1);
}

#[test]
fn new_texture_path_reloads_the_same_view() {
    let (_d, mut m) = session(false);
    let cmds = attach(&mut m);
    m.open_edit();
    m.v3.request_frame(64, 64);
    let first = loads(&cmds);
    let Some(V3Cmd::LoadParsed { textures, .. }) = first.first() else {
        panic!("LoadParsed first")
    };
    assert!(!textures.contains_key("textures/new.dds"));
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let set = e.model.lighting[&shader].texture_set.unwrap();
    let base = String::from_utf8_lossy(&e.model.texsets[&set].raw.slots[0]).into_owned();
    m.edit_push(
        vec![Op::SetTexturePath {
            at: nif::edit::anchor_shape(&e.model, shape),
            slot: 0,
            path: r"textures\new.dds".into(),
            base,
        }],
        None,
    );
    assert_eq!(m.error, None);
    assert_eq!(
        m.edit.as_ref().unwrap().doc.ops[0].status,
        OpStatus::Applied
    );
    m.v3.request_frame(64, 64);
    let again = loads(&cmds);
    let Some(V3Cmd::LoadParsed { textures, .. }) = again.first() else {
        panic!("a new LoadParsed")
    };
    assert!(textures.contains_key("textures/new.dds"));
}

/// Note GP9: a drag tick on a float field names no texture, so it queries no store.
#[test]
fn a_float_edit_makes_no_store_query() {
    let (_d, mut m) = session(false);
    let cmds = attach(&mut m);
    m.open_edit();
    m.v3.request_frame(64, 64);
    assert_eq!(loads(&cmds).len(), 1, "the first LoadParsed");
    let n = sdc_gui::model::meshes::texture_source_calls();
    gloss(&mut m, 12.5);
    assert_eq!(m.error, None);
    assert_eq!(sdc_gui::model::meshes::texture_source_calls() - n, 0);
    let got: Vec<V3Cmd> = cmds.try_iter().collect();
    assert!(got.iter().any(|c| matches!(
        c,
        V3Cmd::SetMaterial { material, .. } if material.params.glossiness == 12.5
    )));
    assert!(!got.iter().any(|c| matches!(c, V3Cmd::LoadParsed { .. })));
}

/// Trace-debug 2026-11-04 #8 (Note FO8): the Auto wetness guess (GN1) is in the texture map a skin shape loads with.
#[test]
fn the_auto_wet_guess_is_in_the_mesh_texture_map() {
    let d = files(false);
    // body_wet derives from slot 7 (`body_s`), head_wet from slot 1 (`head_msn`).
    put(d.path(), "mods/A/textures/a/body_wet.dds", Some(b"dds"));
    put(d.path(), "mods/A/textures/a/head_wet.dds", Some(b"dds"));
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let store = modscan::store::Store::open_read_only(&d.path().join("scan.db")).unwrap();
    let slots = || {
        let mut v = vec![String::new(); 8];
        v[0] = "textures/a/head.dds".into();
        v[1] = "textures/a/head_msn.dds".into();
        v[7] = "textures/a/body_s.dds".into();
        v
    };
    let map = sdc_gui::model::meshes::texture_sources_for_test(&store, &[(4, slots())]).unwrap();
    for wet in ["textures/a/body_wet.dds", "textures/a/head_wet.dds"] {
        assert!(
            matches!(
                map.get(wet),
                Some(sdc_gui::model::viewport3d::FileSource::Optional(_))
            ),
            "{wet}: the guess of the type-4 shape is an optional source"
        );
    }
    // Control: a plain shape (type 0) gets no guess.
    let map = sdc_gui::model::meshes::texture_sources_for_test(&store, &[(0, slots())]).unwrap();
    assert!(!map.contains_key("textures/a/body_wet.dds"));
}

/// Note OT: the texture map holds the installed Community Shaders' skin detail map, whatever the shape's type is now.
#[test]
fn the_installed_skin_detail_map_is_in_the_mesh_texture_map() {
    let d = files(false);
    put(
        d.path(),
        "mods/A/Shaders/Skin/skin_detail_n.dds",
        Some(b"dds"),
    );
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let store = modscan::store::Store::open_read_only(&d.path().join("scan.db")).unwrap();
    let map = sdc_gui::model::meshes::texture_sources_for_test(&store, &[(0, vec![])]).unwrap();
    assert!(matches!(
        map.get("shaders/skin/skin_detail_n.dds"),
        Some(sdc_gui::model::viewport3d::FileSource::Optional(_))
    ));
}

const SKIN_JSON: &str = "textures/white.csskin.json";
const OLD_SKIN: &[u8] =
    br#"{"format":"CommunityShaders.SkinMaterial","version":1,"parameters":{"Fuzz":0.1}}"#;

fn skin_mesh() -> (tempfile::TempDir, MeshesModel) {
    let d = instance("+A\n");
    let mut b = builder::Nif::new(100);
    let name = b.string("Head");
    b.block("BSTriShape", one_tri(name, 1));
    b.block("BSLightingShaderProperty", scenes::lsp(4, 2));
    b.block(
        "BSShaderTextureSet",
        scenes::texset(&["textures\\white.dds"]),
    );
    put(d.path(), "mods/A/meshes/x.nif", Some(&b.bytes()));
    put(
        d.path(),
        "mods/A/textures/white.csskin.json",
        Some(OLD_SKIN),
    );
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    assert!(m.v3.busy(), "{:?} {:?}", m.shapes, m.error);
    (d, m)
}

fn wait_for_skin(m: &mut MeshesModel) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while m.v3.busy() {
        assert!(Instant::now() < deadline);
        m.v3.poll();
        std::thread::yield_now();
    }
}

#[test]
fn csskin_a_paused_scan_resumes_the_selected_mesh() {
    let (_d, mut m) = skin_mesh();
    run_scan_with(&mut m, pgpatcher_runs, false);
    assert!(m.store_untouched && m.store_settled());
    wait_for_skin(&mut m);
    let cmds = attach(&mut m);
    m.v3.request_frame(64, 64);
    let V3Cmd::Load { spec, .. } = cmds.try_recv().unwrap() else {
        panic!()
    };
    assert!(spec.textures.contains_key(SKIN_JSON));
}

#[test]
fn csskin_a_cancelled_scan_keeps_profile_reads_off() {
    let (d, mut m) = skin_mesh();
    put(d.path(), "mods/A/meshes/z.nif", Some(&lit_shapes(1)));
    run_scan_with(&mut m, gated_procs, true);
    assert!(!m.store_settled() && !m.v3.busy());
    m.set_txst(0, None).unwrap();
    assert!(!m.v3.busy(), "the store is still unsettled");
}

#[test]
fn csskin_a_rescan_updates_the_open_unsaved_edit_in_place() {
    use sdc_gui::model::viewport3d::{read_file, SkinEntry};
    let (d, mut m) = skin_mesh();
    m.open_edit();
    std::fs::write(d.path().join("nif-edits"), b"block autosave").unwrap();
    gloss(&mut m, 12.5);
    let edits = ops(&m);
    assert_eq!(edits.len(), 1);
    m.v3.orbit.yaw = 0.73;
    let orbit = m.v3.orbit;
    let pick = SkinEntry {
        preview: nif::material::SkinPreview {
            wet: 0.37,
            ..Default::default()
        },
        sources: vec![],
    };
    m.v3.set_skin_preview(ShapeId(0), Some(pick.clone()));
    wait_for_skin(&mut m);
    let cmds = attach(&mut m);
    m.v3.request_frame(64, 64);
    let V3Cmd::LoadParsed { id, textures, .. } = cmds.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(read_file(&textures[SKIN_JSON]).unwrap(), OLD_SKIN);
    m.v3.handle(V3Reply::Loaded {
        id,
        report: Default::default(),
        bounds: None,
    });
    let changed =
        br#"{"format":"CommunityShaders.SkinMaterial","version":1,"parameters":{"Fuzz":0.4}}"#;
    let file = d.path().join("mods/A").join(SKIN_JSON);
    let stamp = file.metadata().unwrap().modified().unwrap();
    std::fs::write(&file, changed).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    run_scan_with(&mut m, sdc_gui::model::meshes::no_procs, false);
    assert!(m.scan_completed && m.edit.is_some());
    assert_eq!(ops(&m), edits);
    assert_eq!(m.v3.orbit, orbit);
    assert_eq!(m.v3.skin_preview(ShapeId(0)), Some(&pick));
    assert!(m.v3.busy(), "no new read for the retained edit");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline);
        m.v3.poll();
        if let Ok(V3Cmd::SkinFiles { content, files, .. }) = cmds.try_recv() {
            assert_eq!(content, id);
            assert_eq!(read_file(&files[SKIN_JSON]).unwrap(), changed);
            break;
        }
        std::thread::yield_now();
    }
}

/// Note ON: a skin shape's texture map holds its `.csskin.json` and the textures that file names.
#[test]
fn a_skin_material_file_and_its_textures_are_in_the_mesh_texture_map() {
    let d = files(false);
    let json = br#"{"format":"CommunityShaders.SkinMaterial","version":1,
        "textures":{"controls":"textures/b/body_rfaos.dds"}}"#;
    put(d.path(), "mods/A/textures/a/head.csskin.json", Some(json));
    put(d.path(), "mods/A/textures/b/body_rfaos.dds", Some(b"dds"));
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    m.open_edit();
    let cmds = attach(&mut m);
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let l = &e.model.lighting[&shader];
    let set = l.texture_set.unwrap();
    let base = String::from_utf8_lossy(&e.model.texsets[&set].raw.slots[0]).into_owned();
    let path = Op::SetTexturePath {
        at: nif::edit::anchor_shape(&e.model, shape),
        slot: 0,
        path: r"textures\a\head.dds".into(),
        base,
    };
    let ty = Op::SetField {
        at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
        field: Field::ShaderType,
        value: Value::U32(5),
        base: Value::U32(l.lighting.shader_type),
    };
    m.edit_push(vec![path], None);
    m.v3.request_frame(64, 64);
    let plain = loads(&cmds);
    let Some(V3Cmd::LoadParsed { textures, .. }) = plain.first() else {
        panic!()
    };
    assert!(!textures.contains_key("textures/a/head.csskin.json"));

    m.edit_push(vec![ty], None);
    assert_eq!(m.error, None);
    m.v3.request_frame(64, 64);
    let pending = loads(&cmds);
    let Some(V3Cmd::LoadParsed { id, textures, .. }) = pending.first() else {
        panic!()
    };
    assert!(!textures.contains_key("textures/a/head.csskin.json"));
    let deadline = Instant::now() + Duration::from_secs(30);
    let (content, map) = loop {
        assert!(Instant::now() < deadline);
        m.v3.poll();
        if let Some(answer) = cmds.try_iter().find_map(|cmd| match cmd {
            V3Cmd::SkinFiles { content, files, .. } => Some((content, files)),
            _ => None,
        }) {
            break answer;
        }
        std::thread::yield_now();
    };
    assert_eq!(*id, content);
    for p in ["textures/a/head.csskin.json", "textures/b/body_rfaos.dds"] {
        assert!(map.contains_key(p), "{p}: {:?}", map.keys());
    }
    assert!(!matches!(
        map["textures/a/head.csskin.json"],
        sdc_gui::model::viewport3d::FileSource::Optional(_)
    ));
    for _ in 0..3 {
        m.v3.poll();
    }
    assert!(cmds.try_recv().is_err(), "one update for the load");
}

/// Note GP9 (Review Focus 3): a slot path the store has and the loaded map lacks is still looked up and reloaded.
#[test]
fn a_new_slot_path_still_reloads_with_its_texture() {
    let (_d, mut m) = session(false);
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let set = e.model.lighting[&shader].texture_set.unwrap();
    let base = String::from_utf8_lossy(&e.model.texsets[&set].raw.slots[0]).into_owned();
    let op = Op::SetTexturePath {
        at: nif::edit::anchor_shape(&e.model, shape),
        slot: 0,
        path: r"textures\new.dds".into(),
        base,
    };
    let Some(Content::Parsed { textures, .. }) = m.v3.content() else {
        panic!("a Parsed content")
    };
    assert!(!textures.contains_key("textures/new.dds"));
    let n = sdc_gui::model::meshes::texture_source_calls();
    m.edit_push(vec![op], None);
    assert_eq!(m.error, None);
    assert_eq!(sdc_gui::model::meshes::texture_source_calls() - n, 1);
    let Some(Content::Parsed { textures, .. }) = m.v3.content() else {
        panic!("a Parsed content")
    };
    assert!(textures.contains_key("textures/new.dds"));
}

/// Note GP9: a store error in `edit_changed` is retried on the next change, though no slot path changed since.
#[test]
fn a_failed_texture_lookup_is_retried_on_the_next_change() {
    let (d, mut m) = session(false);
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let set = e.model.lighting[&shader].texture_set.unwrap();
    let base = String::from_utf8_lossy(&e.model.texsets[&set].raw.slots[0]).into_owned();
    let op = Op::SetTexturePath {
        at: nif::edit::anchor_shape(&e.model, shape),
        slot: 0,
        path: r"textures\new.dds".into(),
        base,
    };
    let db = rusqlite::Connection::open(d.path().join("scan.db")).unwrap();
    db.execute_batch("ALTER TABLE tex_winner RENAME TO tex_winner_off")
        .unwrap();
    m.edit_push(vec![op], None);
    assert!(m.error.is_some(), "the lookup failed");
    m.error = None;
    db.execute_batch("ALTER TABLE tex_winner_off RENAME TO tex_winner")
        .unwrap();
    let n = sdc_gui::model::meshes::texture_source_calls();
    gloss(&mut m, 12.5);
    assert_eq!(m.error, None);
    assert_eq!(sdc_gui::model::meshes::texture_source_calls() - n, 1);
    let Some(Content::Parsed { textures, .. }) = m.v3.content() else {
        panic!("a Parsed content")
    };
    assert!(textures.contains_key("textures/new.dds"));
}

#[test]
fn le_file_opens_without_preview() {
    let (_d, mut m) = session(true);
    let cmds = attach(&mut m);
    m.open_edit();
    m.v3.request_frame(64, 64);
    let e = m.edit.as_ref().expect("an LE NIF opens read-only");
    assert!(e.le_mesh);
    assert!(!e.model.shapes.is_empty());
    assert!(loads(&cmds).is_empty());
    assert!(!m.v3.nif_view);
}

/// Correction 2026-10-20: `SdcApp::new` replaces `meshes.v3`, so the flag must come from `open_edit`.
#[test]
fn an_edited_nif_keeps_its_failed_shader_message_in_the_app() {
    use eframe::egui;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use render3d::{ShapeInfo, ShapeStatus};
    use sdc_gui::app::SdcApp;
    app_data();
    let d = files(false);
    let model = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        support::session(),
    );
    let mut model = model;
    // Note GD5: the app hands the chosen export folder to the meshes each frame
    model.set_export_folder(d.path().join("mods").join(EDIT_MOD));
    let mut app = SdcApp::new(model);
    app.meshes.procs = sdc_gui::model::meshes::no_procs;
    app.meshes.store_path = Some(d.path().join("scan.db"));
    scan_and_select(&mut app.meshes, d.path());
    app.meshes.open_edit();
    assert_eq!(app.meshes.error, None);
    let (id, material) = app.meshes.edit.as_ref().unwrap().materials()[0].clone();
    app.meshes.v3.report = Some(render3d::LoadReport::default());
    app.meshes.v3.shapes = vec![ShapeInfo {
        id,
        name: "Edited".into(),
        material,
        status: ShapeStatus::Failed {
            error: "boom".into(),
            showing_previous: false,
        },
    }];
    let mut frame = eframe::Frame::_new_kittest();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            move |ui, app: &mut SdcApp| eframe::App::ui(app, ui, &mut frame),
            app,
        );
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(4);
    h.get_by_label("Edited: shader failed: boom");
}

// ---- A16 review: a slider drag is one op ----

/// One drag tick on the first lit shape's glossiness, based on the value the panel shows now.
fn tick(m: &mut MeshesModel, v: f32) {
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let cur = e.model.lighting[&shader].lighting.params.glossiness;
    let op = Op::SetField {
        at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
        field: Field::Glossiness,
        value: Value::F32(v.to_bits()),
        base: Value::F32(cur.to_bits()),
    };
    let key = nif::edit::merge_key(&op);
    m.edit_push(vec![op], Some(key));
}

fn op_values(m: &MeshesModel) -> Vec<(f32, f32)> {
    m.edit
        .as_ref()
        .unwrap()
        .doc
        .ops
        .iter()
        .map(|d| match &d.op {
            Op::SetField {
                value: Value::F32(v),
                base: Value::F32(b),
                ..
            } => (f32::from_bits(*b), f32::from_bits(*v)),
            o => panic!("{o:?}"),
        })
        .collect()
}

#[test]
fn a_slider_drag_is_one_op_with_the_original_base() {
    let (_d, mut m) = session(false);
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    let orig = e.model.lighting[&lit_shape(e).1].lighting.params.glossiness;
    for v in [orig + 1.0, orig + 2.0, 40.5] {
        tick(&mut m, v);
    }
    assert_eq!(op_values(&m), [(orig, 40.5)]);
    // Undo is one step back to before the drag.
    assert!(m.undo_edit());
    assert!(op_values(&m).is_empty());
    assert!(m.redo_edit());
    assert_eq!(op_values(&m), [(orig, 40.5)]);
    // After the drag ends, the next drag on the same field is a new op based on the committed value.
    m.edit.as_mut().unwrap().flush();
    for v in [50.5, 60.5] {
        tick(&mut m, v);
    }
    assert_eq!(op_values(&m), [(orig, 40.5), (40.5, 60.5)]);
    let e = m.edit.as_mut().unwrap();
    assert!(e.doc.ops.iter().all(|d| d.status == OpStatus::Applied));
    e.revert(1);
    assert_eq!(e.doc.ops[0].status, OpStatus::Applied);
    e.revert(0);
    assert_eq!(
        e.patched, e.source,
        "reverting the drag restores the source bytes"
    );
}

/// H01: a merged drag tick keeps only the first snapshot, so it serialises nothing (Note GD4).
#[test]
fn a_merged_drag_serialises_the_document_once() {
    let (_d, mut m) = session(false);
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    let orig = e.model.lighting[&lit_shape(e).1].lighting.params.glossiness;
    tick(&mut m, orig + 1.0);
    m.edit.as_mut().unwrap().flush();
    let n = snapshot_builds();
    for i in 0..60 {
        tick(&mut m, orig + 2.0 + i as f32);
    }
    assert_eq!(snapshot_builds() - n, 1, "one snapshot for the whole drag");
    assert_eq!(
        op_values(&m),
        [(orig, orig + 1.0), (orig + 1.0, orig + 61.0)]
    );
    assert!(m.undo_edit());
    assert_eq!(
        op_values(&m),
        [(orig, orig + 1.0)],
        "undo is the pre-drag value"
    );
}

#[test]
fn a_failed_reopen_returns_the_view_to_the_mesh() {
    let (_d, mut m) = session(false);
    m.open_edit();
    assert!(matches!(m.v3.content(), Some(Content::Parsed { .. })));
    let p = m.edit.as_ref().unwrap().draft_path.clone();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, "not = [a document").unwrap();
    m.open_edit();
    assert!(m.edit.is_none());
    assert!(m.error.is_some());
    assert!(m.v3.is_mesh());
}

/// One non-merged SetField on the first lit shape's shader.
fn set_lit(m: &mut MeshesModel, field: Field, v: f32) {
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let p = &e.model.lighting[&shader].lighting.params;
    let cur = match field {
        Field::Glossiness => p.glossiness,
        _ => p.specular_strength,
    };
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetField {
            at,
            field,
            value: Value::F32(v.to_bits()),
            base: Value::F32(cur.to_bits()),
        }],
        None,
    );
}

/// v2 B8 (supersedes P13's In game half): In game (simulated) keeps the session and shows every edit.
#[test]
fn in_game_and_back_keeps_the_session_and_shows_every_edit() {
    let (_d, mut m) = session(false);
    assert!(m.pair.is_some(), "x.nif has a PGPatcher copy");
    m.open_edit();
    assert!(m.view_source, "the edit preview is the Source side");
    set_lit(&mut m, Field::Glossiness, 12.5);
    m.set_view_source(false);
    assert!(!m.v3.is_mesh(), "In game is the simulated edit preview");
    assert!(m.v3.nif_view);
    assert!(m.edit.as_ref().unwrap().in_game.is_some());
    set_lit(&mut m, Field::SpecularStrength, 3.5);
    assert_eq!(m.edit.as_ref().unwrap().doc.ops.len(), 2);
    let Some(Content::Parsed { nif, .. }) = m.v3.content() else {
        panic!("In game shows the edit preview")
    };
    let p = &nif.shapes[0].material.params;
    assert_eq!(
        (p.glossiness, p.specular_strength),
        (12.5, 3.5),
        "no JSON: in game too"
    );
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    wait_pg(&mut m);
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label("In game");
    h.get_by_label(NO_MATCH);
    let m = h.state_mut();
    m.set_view_source(true);
    assert!(m.v3.nif_view);
    let Some(Content::Parsed { nif, .. }) = m.v3.content() else {
        panic!("Source shows the edit preview again")
    };
    let p = &nif.shapes[0].material.params;
    assert_eq!((p.glossiness, p.specular_strength), (12.5, 3.5));
    h.run_steps(4);
    assert!(!h.state().edit_preview_hidden());
    assert!(h.query_by_label(EDIT_HIDDEN).is_none());
}

// ---- v2 A17: the edit panel, selection, Shader and Alpha tabs ----

#[allow(
    clippy::allow_attributes_without_reason,
    reason = "the NIF team's test helper; its own allows are theirs, and their crates do not opt in to the workspace lints"
)]
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
#[path = "../../esp/tests/common/mod.rs"]
mod esps;
use builder::scenes;
use eframe::egui;
use egui::accesskit::Role as AkRole;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use nif::edit::validate::Target;
use nif::extra::ExtraValue;

/// The Meshes view alone, as `meshes_view.rs` draws it.
/// Waits for the Controllers read first: lines that land between the lookup of a card and the click's press move the
/// card away from the click.
fn view(mut m: MeshesModel) -> Harness<'static, MeshesModel> {
    let t = Instant::now();
    while m.poll_card_ctrls() {
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "the Controllers read did not end"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            m,
        );
    h
}

/// A read-only edit session on `bytes` without a scan (no store, no preview).
fn direct(bytes: Vec<u8>) -> MeshesModel {
    let mut m = MeshesModel::empty();
    m.edit =
        Some(NifEdit::open(bytes, copy("A", 1, false), "meshes/x.nif", None, None, None).unwrap());
    m
}

fn shape_named(e: &NifEdit, name: &str) -> u32 {
    e.model
        .shapes
        .iter()
        .find(|s| s.name.as_deref() == Some(name))
        .unwrap()
        .block
}

fn select(m: &mut MeshesModel, name: &str) -> u32 {
    let b = shape_named(m.edit.as_ref().unwrap(), name);
    m.select_edit(Selection::Shape(b));
    b
}

fn ops(m: &MeshesModel) -> Vec<Op> {
    m.edit.as_ref().unwrap().doc.ops().to_vec()
}

#[test]
fn edit_toggle_opens_the_panel_with_four_tabs() {
    let (_d, m) = session(false);
    let mut h = view(m);
    h.run_steps(4);
    assert!(h.query_by_label("Controllers tab").is_none());
    h.get_by_label("Edit").click();
    h.run_steps(4);
    assert!(h.state().edit.is_some(), "Edit opens a session");
    assert!(
        h.state().shapes_col,
        "Edit shows the shape cards to pick from"
    );
    for l in ["Shader", "Alpha", "Controllers", "Extra data"] {
        h.get_by_label(&format!("{l} tab"));
    }
    h.get_by_label("Source: A");
    h.get_by_label("Edit").click();
    h.run_steps(4);
    assert!(h.state().edit.is_none(), "Edit again closes it");
    assert!(h.query_by_label("Controllers tab").is_none());
}

#[test]
fn the_edit_button_has_a_frame_when_closed() {
    let (_d, m) = session(false);
    let mut h = view(m);
    h.run_steps(4);
    assert_eq!(
        h.get_by_label("Edit").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );
    let r = h.get_by_label("Edit").rect();
    // a fill the size of the button itself, not the header or panel background behind it
    let framed = h.output().shapes.iter().any(|c| {
        matches!(&c.shape,
        egui::epaint::Shape::Rect(s) if s.rect.expand(2.0).contains_rect(r)
            && r.expand(2.0).contains_rect(s.rect) && s.fill.a() > 0)
    });
    assert!(
        framed,
        "Edit must be drawn as a button while the panel is closed"
    );
    h.get_by_label("Edit").click();
    h.run_steps(4);
    assert_eq!(
        h.get_by_label("Edit").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
}

#[test]
fn clicking_a_card_selects_the_shape_and_root_card_is_first() {
    let (_d, mut m) = session(false);
    m.open_edit();
    m.shapes_col = true;
    let s = m.shapes[0].clone();
    let card = format!(
        "Select shape {} {}",
        s.index3d
            .map_or("#– (not in scene tree)".into(), |i| format!("#{i}")),
        s.name.as_deref().unwrap_or("(unnamed)"),
    );
    let mut h = view(m);
    h.run_steps(4);
    let root = h.get_by_label("Root").rect();
    let first = h.get_by_label(&card).rect();
    assert!(root.max.y <= first.min.y, "Root is the first card");
    h.get_by_label(&card).click();
    h.run_steps(4);
    assert_eq!(
        h.state().edit.as_ref().unwrap().selection,
        Selection::Shape(s.block)
    );
    h.get_by_label("Root").click();
    h.run_steps(4);
    assert_eq!(h.state().edit.as_ref().unwrap().selection, Selection::Root);
}

/// Meshes UI T2: a card picked outside edit mode is where Edit opens; the Shapes button is locked on while editing.
#[test]
fn edit_opens_on_the_card_picked_before_and_locks_the_shapes_column() {
    let (_d, mut m) = session(false);
    m.shapes_col = true;
    let s = m.shapes.last().unwrap().clone();
    let label = format!(
        "Select shape {} {}",
        s.index3d
            .map_or("#– (not in scene tree)".into(), |i| format!("#{i}")),
        s.name.as_deref().unwrap_or("(unnamed)"),
    );
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_role_and_label(AkRole::Button, &label).click();
    h.run_steps(4);
    assert!(
        h.state().edit.is_none(),
        "a pick outside edit mode opens nothing"
    );
    h.get_by_label("Edit").click();
    h.run_steps(4);
    assert_eq!(
        h.state().edit.as_ref().unwrap().selection,
        Selection::Shape(s.block)
    );
    // Note GH4: the toggle names the file while a NIF is selected.
    let shapes = h.get_by_role_and_label(AkRole::Button, "Shapes of x.nif");
    assert!(
        shapes.accesskit_node().is_disabled(),
        "locked while editing"
    );
    shapes.click();
    h.run_steps(4);
    assert!(h.state().shapes_col);
}

/// T2 review Minor 2: a card picked inside Edit is the card outlined after Edit closes and where the next Edit opens.
#[test]
fn a_pick_inside_edit_carries_to_the_next_edit() {
    let (_d, mut m) = session(false);
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    let last = e.model.shapes.last().unwrap();
    let (block, name) = (last.block, last.name.as_deref().map(str::to_string));
    let mut h = view(m);
    h.run_steps(4);
    let tail = format!(" {}", name.as_deref().unwrap());
    h.query_all_by_role(AkRole::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Select shape") && l.ends_with(&tail))
        })
        .expect("the last shape's header")
        .click();
    h.run_steps(4);
    assert_eq!(
        h.state().edit.as_ref().unwrap().selection,
        Selection::Shape(block)
    );
    assert_eq!(h.state().card_sel, Some((block, name.clone())));
    let m = h.state_mut();
    m.close_edit();
    m.open_edit();
    assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Shape(block));
}

/// T2 review Minor 1: Root stays selected across an export-folder switch (the reopen would pick a shape).
#[test]
fn root_stays_selected_across_an_export_folder_switch() {
    let (d, mut m) = export_session();
    m.card_sel = Some((
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_string),
    ));
    m.open_edit();
    assert!(matches!(
        m.edit.as_ref().unwrap().selection,
        Selection::Shape(_)
    ));
    m.select_edit(Selection::Root);
    m.set_nif_export_root(Some(d.path().join(r"mods\MyOut")));
    assert!(m.edit.is_some());
    assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Root);
}

/// T2 review Minor 6: a clip-driven controller reads "(clip)", a shape without controllers "none", and a shape whose
/// shader is not a lighting shader keeps its alpha controllers (Minor 3).
#[test]
fn controllers_lines_mark_clips_say_none_and_keep_alpha_on_other_shaders() {
    let mut h = view(direct(scenes::managed_clip()));
    h.run_steps(2);
    h.get_by_label_contains("(clip)");
    let mut h = view(direct(two_named(false)));
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("none").count(), 2);
    let mut n = Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", scenes::bstri_named(s, 1, 2));
    n.block(
        "BSWaterShaderProperty",
        W::default().raw(&nif::net::encode_net(-1, &[], -1)).0,
    );
    n.block(
        "NiAlphaProperty",
        W::default()
            .raw(&nif::net::encode_net(-1, &[], 3))
            .u16(0x00ED)
            .u8(128)
            .0,
    );
    n.block(
        "BSNiAlphaPropertyTestRefController",
        scenes::ctrl_body(-1, 0x48, 2, W::default().i32(4)),
    );
    n.block("NiFloatInterpolator", W::default().f(1.0).i32(5).0);
    n.block(
        "NiFloatData",
        W::default().u32(2).u32(1).fs(&[0.0, 0.0, 1.0, 1.0]).0,
    );
    let mut h = view(direct(n.bytes()));
    h.run_steps(2);
    h.get_by_label("1: Alpha test threshold");
}

/// Meshes UI T2: a NIF with one shape opens Edit on that shape, not on Root.
#[test]
fn a_one_shape_nif_opens_edit_on_its_shape() {
    let mut n = builder::Nif::new(100);
    let a = n.string("Only");
    n.block("BSTriShape", one_tri(a, 1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    let bytes = n.bytes();
    let d = files_pair(&bytes, &bytes);
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    m.open_edit();
    assert_eq!(m.error, None);
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.selection, Selection::Shape(shape_named(e, "Only")));
}

/// Meshes UI T2: in edit mode a card lists its controllers from the edited model.
#[test]
fn edit_cards_list_their_controllers() {
    let m = direct(ctrl_scene(0x82));
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_label("2: Emissive multiple, U offset");
}

/// A BSTriShape with one triangle (positions only), so the preview draws it.
fn one_tri(name: i32, shader: i32) -> Vec<u8> {
    scenes::avobj(scenes::net(name))
        .fs(&[0.0; 4])
        .i32(-1)
        .i32(shader)
        .i32(-1)
        .u64((1 << 44) | 4) // Vertex, 16-byte records
        .u16(1)
        .u16(3)
        .u32(3 * 16 + 6)
        .fs(&[0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0])
        .u16(0)
        .u16(1)
        .u16(2)
        .u32(0) // particle data
        .0
}

/// BSTriShapes "A" and "B" (0, 1), or "B" and "A" when `swap`, each with its own BSLSP (2, 3).
fn two_named(swap: bool) -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let (a, b) = (n.string("A"), n.string("B"));
    let (x, y) = if swap { (b, a) } else { (a, b) };
    n.block("BSTriShape", one_tri(x, 2));
    n.block("BSTriShape", one_tri(y, 3));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.bytes()
}

/// x.nif in mod A and a PGPatcher copy in PGP with different bytes (its blocks numbered differently).
fn files_pair(a: &[u8], pgp: &[u8]) -> tempfile::TempDir {
    let d = instance("+PGP\n+A\n");
    put(d.path(), "mods/A/meshes/x.nif", Some(a));
    put(d.path(), "mods/PGP/meshes/x.nif", Some(pgp));
    put(d.path(), "mods/PGP/PGPatcher.esp", Some(b"e"));
    let diff = format!(
        r#"{{"meshes\\x.nif":{{"crc32original":{},"crc32patched":1}}}}"#,
        crc32fast::hash(a)
    );
    put(
        d.path(),
        "mods/PGP/ParallaxGen_Diff.json",
        Some(diff.as_bytes()),
    );
    d
}

/// Final review I1: the cards, their selection and Solo follow the edited copy, not the PGPatcher copy on show.
#[test]
fn edit_cards_follow_the_session_not_the_shown_pgpatcher_copy() {
    let d = files_pair(&two_named(false), &two_named(true));
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    assert!(m.pair.is_some(), "x.nif has a PGPatcher copy");
    m.open_edit();
    assert_eq!(m.error, None);
    m.shapes_col = true;
    let a = shape_named(m.edit.as_ref().unwrap(), "A");
    let shown_a = m
        .shapes
        .iter()
        .find(|s| s.name.as_deref() == Some("A"))
        .unwrap()
        .block;
    assert_ne!(a, shown_a, "the copies number A differently");
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains("tree) A").click();
    h.run_steps(4);
    assert_eq!(
        h.state().edit.as_ref().unwrap().selection,
        Selection::Shape(a)
    );
    // T4 review Minor 5: the pick is kept in the shown copy's numbering, so the outline finds A after Edit closes.
    assert_eq!(h.state().card_sel, Some((shown_a, Some("A".into()))));
    h.get_by_label("Show only this shape").click();
    h.run_steps(4);
    let mats = h.state().edit.as_ref().unwrap().materials();
    assert_eq!(mats.len(), 2);
    for (id, mat) in mats {
        assert_eq!(mat.hidden, id.0 != a, "shape block {}", id.0);
    }
}

/// Meshes UI T1: the edit-mode cards are built from the edited bytes; untouched, they equal the scan's cards.
#[test]
fn edit_cards_equal_the_scan_before_any_edit() {
    let (d, mut m) = session(false);
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    let scanned = modscan::store::Store::open_read_only(&d.path().join("scan.db"))
        .unwrap()
        .shapes_of(e.source_copy.copy_id)
        .unwrap();
    assert!(!scanned.is_empty());
    assert_eq!(e.cards, scanned);
}

/// Review Minor 6 (bug 1, rename half): when the source on disk renames its shapes, the cards follow the new names
/// with their full content, not a title only.
#[test]
fn edit_cards_follow_a_source_that_renamed_its_shapes() {
    let mut m = direct(two_named(false));
    let e = m.edit.as_mut().unwrap();
    assert_eq!(e.cards[0].name.as_deref(), Some("A"));
    e.reload_source(two_named(true)).unwrap();
    let names: Vec<_> = e.cards.iter().map(|c| c.name.as_deref()).collect();
    assert_eq!(names, [Some("B"), Some("A")]);
    assert!(
        e.cards.iter().all(|c| c.shader_kind == 1),
        "full cards: {:?}",
        e.cards
    );
}

/// Meshes UI T1 (bug 1): a card shows the edited shader type, flags, alpha and texture path, not the scanned ones.
#[test]
fn edit_cards_show_the_edited_values() {
    use sdc_gui::model::meshes::{alpha_line, shader_type_name};
    let (_d, mut m) = session(false);
    m.open_edit();
    m.shapes_col = true;
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let l = &e.model.lighting[&shader].lighting;
    let ty = l.shader_type;
    let new_ty = if ty == 1 { 0 } else { 1 };
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    let set_block = e.model.lighting[&shader].texture_set.unwrap();
    let alpha = e.model.shape(shape).unwrap().alpha;
    let slot0 = String::from_utf8_lossy(&e.model.texsets[&set_block].raw.slots[0]).into_owned();
    let push = |m: &mut MeshesModel, op: Op| m.edit_push(vec![op], None);
    push(
        &mut m,
        Op::SetField {
            at: at.clone(),
            field: Field::ShaderType,
            value: Value::U32(new_ty),
            base: Value::U32(ty),
        },
    );
    // After the type change: it may have changed the flags too (Note CS).
    let f1 = m.edit.as_ref().unwrap().model.lighting[&shader]
        .lighting
        .slsf1;
    push(
        &mut m,
        Op::SetBits {
            at: at.clone(),
            field: Field::Slsf1,
            mask: 1 << 12,
            value: !f1 & (1 << 12),
            base: f1 & (1 << 12),
        },
    );
    let on_shape = nif::edit::anchor_shape(&m.edit.as_ref().unwrap().model, shape);
    push(
        &mut m,
        Op::SetTexturePath {
            at: on_shape,
            slot: 0,
            path: r"Textures\Edited\Card.dds".into(),
            base: slot0,
        },
    );
    let want_alpha = match alpha {
        Some(a) => {
            let e = m.edit.as_ref().unwrap();
            let p = &e.model.alphas[&a].alpha;
            let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Alpha).unwrap();
            let (flags, thr) = (p.flags, p.threshold);
            push(
                &mut m,
                Op::SetBits {
                    at,
                    field: Field::AlphaFlags,
                    mask: 1,
                    value: !flags as u32 & 1,
                    base: flags as u32 & 1,
                },
            );
            alpha_line(flags ^ 1, thr)
        }
        None => {
            let e = m.edit.as_ref().unwrap();
            let at = nif::edit::anchor_shape(&e.model, shape);
            push(
                &mut m,
                Op::AddAlpha {
                    at,
                    flags: 0x00ED,
                    threshold: 128,
                },
            );
            alpha_line(0x00ED, 128)
        }
    };
    let e = m.edit.as_ref().unwrap();
    assert!(
        e.doc.ops.iter().all(|d| d.status == OpStatus::Applied),
        "{:?}",
        e.outcomes
    );
    let f1_now = e.model.lighting[&shader].lighting.slsf1;
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label(&shader_type_name(new_ty));
    h.get_by_label("textures/edited/card.dds");
    h.get_by_label(&want_alpha);
    // The flags are no longer on the card; the edit panel's Shader tab shows the edited word.
    h.state_mut().select_edit(Selection::Shape(shape));
    h.run_steps(3);
    h.get_by_label(&format!("Shader flags 1 (0x{f1_now:08X})"));
}

#[test]
fn typing_glossiness_records_one_op_and_one_undo_step() {
    let (_d, mut m) = session(false);
    m.open_edit();
    let (shape, shader) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label("Glossiness").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_label("Glossiness").type_text("12.5");
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let m = h.state_mut();
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.model.lighting[&shader].lighting.params.glossiness, 12.5);
    assert_eq!(op_values(m).len(), 1, "typing is one op");
    // A drag: two ticks with the panel's merge key, then the drag ends.
    tick(m, 20.5);
    tick(m, 30.5);
    m.edit.as_mut().unwrap().flush();
    assert_eq!(op_values(m).len(), 2, "the drag is one more op");
    assert!(m.undo_edit());
    assert_eq!(op_values(m).len(), 1, "one undo step undoes the drag");
    assert!(m.undo_edit());
    assert!(op_values(m).is_empty());
    assert!(!m.edit.as_ref().unwrap().history.can_undo());
}

#[test]
fn shared_alpha_banner_and_split_on_edit() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_label("Alpha tab").click();
    h.run_steps(2);
    h.get_by_label("Shared by 2 shapes: editing will split.");
    h.get_by_label("Blend").click();
    h.run_steps(2);
    let m = h.state_mut();
    let got = ops(m);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(matches!(got[0], Op::SplitAlpha { .. }));
    assert!(matches!(
        got[1],
        Op::SetBits {
            field: Field::AlphaFlags,
            mask: 1,
            ..
        }
    ));
    let e = m.edit.as_ref().unwrap();
    assert!(
        e.doc.ops.iter().all(|d| d.status == OpStatus::Applied),
        "{:?}",
        e.outcomes
    );
    let b = shape_named(e, "B");
    let (aa, ab) = (
        e.model.shape(a).unwrap().alpha.unwrap(),
        e.model.shape(b).unwrap().alpha.unwrap(),
    );
    assert_ne!(aa, ab, "A has its own alpha now");
    assert_eq!(e.model.alphas[&aa].alpha.flags, 0x00EC);
    assert_eq!(e.model.alphas[&ab].alpha.flags, 0x00ED, "B is untouched");
    assert!(m.undo_edit());
    assert!(ops(m).is_empty(), "split and edit are one undo step");
}

/// Note FA10: the Alpha threshold slider's second tick sees an unshared alpha and pushes only the SetField; the
/// merged drag must keep the SplitAlpha that started it, or re-applying hits the still-shared alpha (Conflict).
#[test]
fn shared_alpha_threshold_drag_keeps_split() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let (a_name, on_shape, alpha_end, thr0) = {
        let e = m.edit.as_ref().unwrap();
        let alpha = e.model.shape(a).unwrap().alpha.unwrap();
        (
            e.model.shape(a).unwrap().name.as_deref().map(String::from),
            nif::edit::anchor_shape(&e.model, a),
            nif::header::Header::parse(&e.patched).unwrap().sizes.len() as u32,
            e.model.alphas[&alpha].alpha.threshold,
        )
    };
    let set = |at: Anchor, v: u8, base: u8| Op::SetField {
        at,
        field: Field::AlphaThreshold,
        value: Value::U8(v),
        base: Value::U8(base),
    };
    // Tick 1 as the slider builds it for a shared alpha: the SplitAlpha, and the field on the block the split appends.
    let appended = Anchor {
        block: alpha_end,
        kind: "NiAlphaProperty".into(),
        shape: a_name.clone(),
        role: Role::Alpha,
    };
    let key = nif::edit::merge_key(&set(appended.clone(), 0, 0));
    let tick1 = vec![
        Op::SplitAlpha {
            at: on_shape.clone(),
        },
        set(appended, 100, thr0),
    ];
    m.edit_push(tick1, Some(key.clone()));
    // Tick 2 and 3: the alpha is A's own now, so the slider pushes the SetField alone.
    let push_alone = |m: &mut MeshesModel, v: u8| {
        let e = m.edit.as_ref().unwrap();
        let at = nif::edit::anchor_role(&e.model, Some(a), Role::Alpha).unwrap();
        let cur = e.model.alphas[&at.block].alpha.threshold;
        assert_eq!(nif::edit::merge_key(&set(at.clone(), 0, 0)), key);
        m.edit_push(vec![set(at, v, cur)], Some(key.clone()));
    };
    for (i, v) in [150u8, 200].into_iter().enumerate() {
        push_alone(&mut m, v);
        let e = m.edit.as_ref().unwrap();
        let got = ops(&m);
        assert_eq!(got.len(), 2, "tick {}: {got:?}", i + 2);
        // the carried split is A's, and the drag slice is both ops (Split + Set), not just the tail op
        assert!(
            matches!(&got[0], Op::SplitAlpha { at } if at.shape == a_name && at.block == on_shape.block),
            "{got:?}"
        );
        assert!(
            matches!(&got[1], Op::SetField { value: Value::U8(x), base: Value::U8(b), .. } if *x == v && *b == thr0),
            "tick {} keeps the drag's base: {got:?}",
            i + 2
        );
        assert_eq!(e.drag_ops(&key).len(), 2);
        assert!(
            !e.doc.ops.iter().any(|d| d.status == OpStatus::Conflict),
            "tick {}: {:?}",
            i + 2,
            e.outcomes
        );
        assert!(e.doc.ops.iter().all(|d| d.status == OpStatus::Applied));
    }
    let e = m.edit.as_mut().unwrap();
    e.flush();
    let e = m.edit.as_ref().unwrap();
    let b = shape_named(e, "B");
    let (aa, ab) = (
        e.model.shape(a).unwrap().alpha.unwrap(),
        e.model.shape(b).unwrap().alpha.unwrap(),
    );
    assert_ne!(aa, ab, "A has its own alpha");
    assert_eq!(e.model.alphas[&aa].alpha.threshold, 200, "the last tick");
    assert_eq!(e.model.alphas[&ab].alpha.threshold, thr0, "B is untouched");
    assert!(m.undo_edit());
    assert!(ops(&m).is_empty(), "one undo step undoes the whole drag");
    assert!(!m.edit.as_ref().unwrap().history.can_undo());
}

#[test]
fn shared_set_banner_and_texture_edit_keeps_other_shape() {
    let mut m = direct(scenes::shared_alpha_and_set());
    select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_label("Shared by 2 shapes: editing makes a copy for this shape.");
    let path = r"textures\a.dds";
    let find = |h: &Harness<'static, MeshesModel>| {
        h.query_all_by_role(AkRole::TextInput)
            .find(|n| n.value().as_deref() == Some(path))
            .unwrap_or_else(|| panic!("no box shows {path}"))
            .focus()
    };
    find(&h);
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.query_all_by_role(AkRole::TextInput)
        .find(|n| n.value().as_deref() == Some(path))
        .unwrap()
        .type_text(r"textures\b.dds");
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    let e = h.state().edit.as_ref().unwrap();
    assert_eq!(e.doc.ops.len(), 1);
    assert_eq!(e.doc.ops[0].status, OpStatus::Applied, "{:?}", e.outcomes);
    let slot0 = |name: &str| {
        let s = e.model.shape(shape_named(e, name)).unwrap();
        let set = e.model.lighting[&s.shader.unwrap()].texture_set.unwrap();
        String::from_utf8_lossy(&e.model.texsets[&set].raw.slots[0]).into_owned()
    };
    assert_eq!(slot0("A"), r"textures\b.dds");
    assert_eq!(slot0("B"), r"textures\a.dds");
}

#[test]
fn shared_shader_notice_shows_on_the_shader_tab() {
    let mut m = direct(scenes::two_shapes_one_shader());
    select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_label("Shared by 2 shapes: shader edits change all of them.");
}

#[test]
fn skinned_and_pbr_bits_are_greyed() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    open_flags(&mut h); // Meshes UI T6: the flag lists start closed
    assert!(h.get_by_label("Skinned").accesskit_node().is_disabled());
    assert!(h
        .get_by_label("Unused01 (TruePBR)")
        .accesskit_node()
        .is_disabled());
    assert!(!h.get_by_label("Specular").accesskit_node().is_disabled());
    assert!(h.query_by_label("Specular level").is_none());
    h.get_by_label("Glossiness");
    // A PBR shape: Glossiness and Specular Strength read as CS uses them.
    let m = h.state_mut();
    let e = m.edit.as_ref().unwrap();
    let at = nif::edit::anchor_role(&e.model, Some(a), Role::Shader).unwrap();
    let shader = e.model.shape(a).unwrap().shader.unwrap();
    let base = e.model.lighting[&shader].lighting.slsf2;
    m.edit_push(
        vec![Op::SetBits {
            at,
            field: Field::Slsf2,
            mask: 1 << 23,
            value: 1 << 23,
            base,
        }],
        None,
    );
    h.run_steps(2);
    h.get_by_label("Specular level");
    h.get_by_label("Roughness scale");
    assert!(h.query_by_label("Glossiness").is_none());
}

#[test]
fn own_emit_badge_shows_for_emissive_without_own_emit() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    assert!(h
        .query_by_label("No effect in game: Own_Emit is off")
        .is_none());
    let m = h.state_mut();
    let e = m.edit.as_ref().unwrap();
    let at = nif::edit::anchor_role(&e.model, Some(a), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetField {
            at,
            field: Field::EmissiveColor(0),
            value: Value::F32(1.0f32.to_bits()),
            base: Value::F32(0.0f32.to_bits()),
        }],
        None,
    );
    let e = m.edit.as_ref().unwrap();
    assert!(e.warnings.iter().any(|w| matches!(
        w.target,
        Target::Field {
            field: Field::EmissiveColor(0),
            ..
        }
    )));
    h.run_steps(2);
    h.get_by_label("No effect in game: Own_Emit is off");
}

/// Ruling change C4-D7 (replaces `a_shared_alpha_that_cannot_split_is_not_edited`): a shared alpha with a clip
/// controller splits on edit like any shared alpha.
#[test]
fn a_shared_alpha_with_a_clip_controller_splits_on_edit() {
    let mut m = direct(scenes::shared_alpha_with_managed_ctrl());
    let a = select(&mut m, "A");
    let e = m.edit.as_ref().unwrap();
    let b = shape_named(e, "B");
    let (alpha_a, before) = {
        let ab = e.model.shape(b).unwrap().alpha.unwrap();
        (
            e.model.shape(a).unwrap().alpha.unwrap(),
            e.model.alphas[&ab].alpha.flags,
        )
    };
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_label("Alpha tab").click();
    h.run_steps(2);
    assert!(h
        .query_by_label("Shared alpha with a clip controller: splitting needs Phase C.")
        .is_none());
    h.get_by_label("Shared by 2 shapes: editing will split.");
    h.get_by_label("Blend").click();
    h.run_steps(2);
    let m = h.state();
    let got = ops(m);
    assert!(
        matches!(got.as_slice(), [Op::SplitAlpha { .. }, Op::SetBits { .. }]),
        "{got:?}"
    );
    let e = m.edit.as_ref().unwrap();
    assert!(
        e.outcomes.iter().all(|o| matches!(
            o,
            nif::edit::Outcome::Applied | nif::edit::Outcome::ReAnchored { .. }
        )),
        "{:?}",
        e.outcomes
    );
    let ab = e.model.shape(b).unwrap().alpha.unwrap();
    assert_eq!(e.model.alphas[&ab].alpha.flags, before, "B is untouched");
    let aa = e.model.shape(a).unwrap().alpha.unwrap();
    assert_ne!(aa, alpha_a, "A has its own alpha now");
    assert_ne!(e.model.alphas[&aa].alpha.flags, before);
}

/// C4-D7: the Controllers tab offers Split alpha on a clip-shared alpha, and Add stays enabled.
#[test]
fn controllers_tab_offers_split_on_a_clip_shared_alpha() {
    let mut m = direct(scenes::shared_alpha_with_managed_ctrl());
    let a = select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_label("Shared by 2 shapes: split the alpha to edit its controllers.");
    assert!(!h
        .get_by_label("Add controller to alpha property")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Split alpha").click();
    h.run_steps(3);
    let m = h.state();
    let got = ops(m);
    assert!(matches!(got.as_slice(), [Op::SplitAlpha { .. }]), "{got:?}");
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.outcomes, vec![nif::edit::Outcome::Applied]);
    let aa = e.model.shape(a).unwrap().alpha.unwrap();
    assert_eq!(e.model.alphas[&aa].prop.users.len(), 1);
}

/// `shared_alpha_and_set` with shape A's emissive [0.8, 0.6, −0.0] and specular [0.8, 0.6, 0.4]: colours the egui
/// picker's HSV round trip does not give back bit for bit.
fn odd_colours() -> Vec<u8> {
    let b = scenes::shared_alpha_and_set();
    let m = nif::model::read_model(&b).unwrap();
    let a = m
        .shapes
        .iter()
        .find(|s| s.name.as_deref() == Some("A"))
        .unwrap()
        .block;
    let at = nif::edit::anchor_role(&m, Some(a), Role::Shader).unwrap();
    let lp = &m.lighting[&m.shape(a).unwrap().shader.unwrap()]
        .lighting
        .params;
    let mut ops = vec![];
    for (field, now, new) in [
        (
            Field::EmissiveColor as fn(u8) -> Field,
            lp.emissive_color,
            [0.8f32, 0.6, -0.0],
        ),
        (Field::SpecularColor, lp.specular_color, [0.8, 0.6, 0.4]),
    ] {
        for i in 0..3 {
            ops.push(Op::SetField {
                at: at.clone(),
                field: field(i as u8),
                value: Value::F32(new[i].to_bits()),
                base: Value::F32(now[i].to_bits()),
            });
        }
    }
    let r = nif::edit::apply(&b, &ops).unwrap();
    assert!(r.outcomes.iter().all(|o| *o == nif::edit::Outcome::Applied));
    r.bytes
}

/// A17 review: drawing a colour row never records an edit; a real change keeps the other channels' bits.
#[test]
fn drawing_a_colour_records_nothing_and_a_change_keeps_the_other_channels() {
    let mut m = direct(odd_colours());
    let a = select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(8);
    assert!(ops(h.state()).is_empty(), "{:?}", ops(h.state()));
    assert!(!h.state().edit.as_ref().unwrap().history.can_undo());
    h.get_by_label("Specular colour B").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_label("Specular colour B").type_text("0.25");
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let e = h.state().edit.as_ref().unwrap();
    assert!(!e.doc.ops.is_empty());
    let l = &e.model.lighting[&e.model.shape(a).unwrap().shader.unwrap()]
        .lighting
        .params;
    let bits = |c: [f32; 3]| c.map(f32::to_bits);
    assert_eq!(bits(l.specular_color), bits([0.8, 0.6, 0.25]));
    assert_eq!(
        bits(l.emissive_color),
        bits([0.8, 0.6, -0.0]),
        "emissive untouched"
    );
}

/// A17 review: every control carries its name and its own role (the row names are painted).
#[test]
fn edit_controls_have_names_and_roles() {
    let mut m = direct(scenes::shared_alpha_and_set());
    select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::ComboBox, "Shader type");
    h.get_by_role_and_label(AkRole::ColorWell, "Specular colour");
    h.get_by_role_and_label(AkRole::TextInput, "Diffuse path (slot 1)");
    h.get_by_label("Alpha tab").click();
    h.run_steps(2);
    for l in ["Source", "Destination", "Function"] {
        h.get_by_role_and_label(AkRole::ComboBox, l);
    }
    h.get_by_role_and_label(AkRole::Slider, "Threshold");
}

/// Review jargon list: the clamp mode names follow nif.xml's TexClampMode (S is U, T is V).
#[test]
fn clamp_mode_labels_follow_the_nif_order() {
    assert_eq!(
        CLAMP_MODE_LABELS,
        [
            "Clamp both",
            "Clamp U, wrap V",
            "Wrap U, clamp V",
            "Wrap both"
        ]
    );
    assert_eq!(clamp_mode_label(3), "Wrap both");
    assert_eq!(clamp_mode_label(7), "Other (7)");
}

/// One BSTriShape "S" with a BSLightingShaderProperty whose clamp mode is `clamp`.
fn one_shape_clamp(clamp: u32) -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", one_tri(s, 1));
    let mut lsp = scenes::lsp(0, -1);
    lsp[60..64].copy_from_slice(&clamp.to_le_bytes()); // after the shader type, the net, 2 flag words, uv, texture set, emissive
    n.block("BSLightingShaderProperty", lsp);
    n.bytes()
}

/// Review jargon list: a clamp mode outside 0-3 is shown as "Other (7)", drawing never changes it, and a pick of one
/// of the four named values is the usual SetField op.
#[test]
fn an_unknown_clamp_mode_is_shown_and_never_changed() {
    let mut m = direct(one_shape_clamp(7));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(5);
    let combo = h.get_by_role_and_label(AkRole::ComboBox, "Texture wrap");
    assert_eq!(combo.accesskit_node().value().as_deref(), Some("Other (7)"));
    assert!(h.query_by_label("Clamp mode").is_none());
    {
        let e = h.state().edit.as_ref().unwrap();
        assert!(e.doc.ops().is_empty());
        assert!(!e.touched());
    }
    h.get_by_role_and_label(AkRole::ComboBox, "Texture wrap")
        .click();
    h.run_steps(4);
    let other = h.get_by_label("Other (7)");
    assert!(other.accesskit_node().is_disabled());
    h.get_by_label("Wrap both").click();
    h.run_steps(4);
    let o = ops(h.state());
    assert_eq!(o.len(), 1, "{o:?}");
    match &o[0] {
        Op::SetField {
            field, value, base, ..
        } => {
            assert_eq!(*field, Field::ClampMode);
            assert_eq!(*value, Value::U32(3));
            assert_eq!(*base, Value::U32(7));
        }
        other => panic!("{other:?}"),
    }
}

/// Review jargon list: a face-tint shape (type 4) and a block on the NIF panel read in plain words; the class names
/// are on hover only.
#[test]
fn the_nif_panel_uses_plain_labels_and_keeps_the_class_on_hover() {
    let mut n = builder::Nif::new(100);
    let (a, b) = (n.string("A"), n.string("B"));
    n.block("BSTriShape", one_tri(a, 2));
    n.block("BSTriShape", one_tri(b, 3));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.block("BSLightingShaderProperty", scenes::lsp(4, -1));
    let mut m = direct(n.bytes());
    select(&mut m, "B");
    let mut h = view(m);
    h.run_steps(5);
    h.get_by_label("Editing: B").hover();
    h.run_steps(30);
    h.get_by_label_contains("Block type: BSTriShape");
    assert_eq!(
        h.get_by_role_and_label(AkRole::ComboBox, "Shader type")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("Face Tint")
    );
    h.get_by_role_and_label(AkRole::ComboBox, "Texture wrap");
    assert!(h.query_by_label("Clamp mode").is_none());
    h.get_by_label_contains("Shader flags 1 (0x");
    h.get_by_label_contains("Shader flags 2 (0x");
    for bad in ["SLSF1", "SLSF2", "BSDynamicTriShape", "(4)"] {
        assert_eq!(h.query_all_by_label_contains(bad).count(), 0, "{bad}");
    }
}

/// The AccessKit description of the node `h` finds by `label`, read before any hover.
fn described(h: &Harness<'static, MeshesModel>, label: &str) -> Option<String> {
    h.get_by_label(label)
        .accesskit_node()
        .description()
        .map(|d| d.to_string())
}

/// Face-tint shape "B" selected, shown on the Shader tab.
fn face_tint_panel() -> Harness<'static, MeshesModel> {
    let mut n = builder::Nif::new(100);
    let (a, b) = (n.string("A"), n.string("B"));
    n.block("BSTriShape", one_tri(a, 2));
    n.block("BSTriShape", one_tri(b, 3));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.block("BSLightingShaderProperty", scenes::lsp(4, -1));
    let mut m = direct(n.bytes());
    select(&mut m, "B");
    let mut h = view(m);
    h.run_steps(5);
    h
}

/// Round 1: every hover sentence of the jargon list is also the description of its widget, read on the original
/// node before any hover (a screen-reader user gets the class names and the field notes too).
#[test]
fn the_editing_line_describes_its_block_class() {
    let h = face_tint_panel();
    assert_eq!(
        described(&h, "Editing: B").as_deref(),
        Some("Block type: BSTriShape.")
    );
}

#[test]
fn the_shader_type_combo_describes_its_number_and_trailer_change() {
    let h = face_tint_panel();
    assert_eq!(
        h.get_by_role_and_label(AkRole::ComboBox, "Shader type")
            .accesskit_node()
            .description()
            .as_deref(),
        Some("Shader type 4 in the NIF. Changing the type changes the trailer fields.")
    );
}

#[test]
fn the_texture_wrap_combo_describes_the_clamp_mode() {
    let h = face_tint_panel();
    let wrap = h.get_by_role_and_label(AkRole::ComboBox, "Texture wrap");
    assert_eq!(
        wrap.accesskit_node().description().as_deref(),
        Some(
            "Clamp mode 3 in the NIF. Wrap repeats the texture past its edge; clamp stretches the edge pixel."
        )
    );
}

#[test]
fn the_flag_headers_describe_their_nifskope_names() {
    let h = face_tint_panel();
    let f1 = h.get_by_label_contains("Shader flags 1 (0x");
    assert_eq!(
        f1.accesskit_node().description().as_deref(),
        Some("SLSF1 in NifSkope.")
    );
    let f2 = h.get_by_label_contains("Shader flags 2 (0x");
    assert_eq!(
        f2.accesskit_node().description().as_deref(),
        Some("SLSF2 in NifSkope.")
    );
}

#[test]
fn the_no_alpha_line_describes_the_missing_block() {
    let mut h = face_tint_panel();
    h.get_by_label("Alpha tab").click();
    h.run_steps(4);
    assert_eq!(
        described(&h, "This shape has no alpha settings.").as_deref(),
        Some("The NIF has no NiAlphaProperty block for this shape.")
    );
}
/// Round 1: the root's class reads as a description too (a class the panel knows by sentence, and one it does not).
#[test]
fn the_editing_line_describes_the_root_and_the_dynamic_shape() {
    let mut m = direct(ctrl_scene(0x82));
    m.select_edit(Selection::Root);
    let mut h = view(m);
    h.run_steps(3);
    assert_eq!(
        described(&h, "Editing: Root").as_deref(),
        Some("Block type: NiNode.")
    );
    let mut n = Nif::new(100);
    let s = n.string("D");
    n.block("BSDynamicTriShape", one_tri(s, -1));
    let mut m = direct(n.bytes());
    select(&mut m, "D");
    let mut h = view(m);
    h.run_steps(3);
    assert_eq!(
        described(&h, "Editing: D").as_deref(),
        Some("Block type: BSDynamicTriShape, a shape whose vertices the game can move while it plays, as on heads and faces.")
    );
}

/// Round 2: a cut editing line (a long name in a narrow panel) keeps its class: the description holds the whole line
/// and then the class sentence, set on the original node before any hover.
#[test]
fn a_cut_editing_line_still_describes_its_block_class() {
    let name = "A_very_long_shape_name_".repeat(12);
    let mut n = Nif::new(100);
    let s = n.string(&name);
    n.block("BSTriShape", one_tri(s, -1));
    let mut m = direct(n.bytes());
    select(&mut m, &name);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(700.0, 900.0))
        .build_ui_state(
            |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            m,
        );
    h.run_steps(5);
    let line = format!("Editing: {name}");
    let node = h.get_by_label(&line);
    assert!(
        node.accesskit_node()
            .bounding_box()
            .is_some_and(|b| b.width() < 500.0),
        "the line is cut by the narrow panel"
    );
    assert_eq!(
        node.accesskit_node().description().as_deref(),
        Some(format!("{line} Block type: BSTriShape.").as_str())
    );
}
/// Round 1: the Undo step names of the relabelled fields, as the shared Undo returns them after a real edit.
#[test]
fn the_undo_steps_of_the_relabelled_fields_read_in_plain_words() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let mut h = view(m);
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(3);
    let at = {
        let e = h.state().edit.as_ref().unwrap();
        nif::edit::anchor_role(&e.model, Some(a), Role::Shader).unwrap()
    };
    let bits = |field, base| Op::SetBits {
        at: at.clone(),
        field,
        mask: 1,
        value: 1,
        base,
    };
    let wrap = Op::SetField {
        at: at.clone(),
        field: Field::ClampMode,
        value: Value::U32(1),
        base: Value::U32(3),
    };
    let (f1, f2) = {
        let e = h.state().edit.as_ref().unwrap();
        let l = &e.model.lighting[&e.model.shape(a).unwrap().shader.unwrap()].lighting;
        (l.slsf1, l.slsf2)
    };
    for (op, want) in [
        (bits(Field::Slsf1, f1 & !1), "Set shader flags 1"),
        (bits(Field::Slsf2, f2 & !1), "Set shader flags 2"),
        (wrap, "Set texture wrap"),
    ] {
        h.state_mut().edit_push(vec![op], None);
        h.run_steps(4);
        let u = sdc_gui::ui::meshes::undo_target(&h.ctx).expect("the NIF history");
        assert_eq!(u.undo_label.as_deref(), Some(want));
    }
}
/// A colour change is three channel ops; a drag of the picker merges them as three ops with the first bases.
#[test]
fn a_colour_drag_is_three_ops_with_the_original_bases() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let e = m.edit.as_ref().unwrap();
    let at = nif::edit::anchor_role(&e.model, Some(a), Role::Shader).unwrap();
    let push = |m: &mut MeshesModel, v: f32, base: f32| {
        let ops = (0..3)
            .map(|i| Op::SetField {
                at: at.clone(),
                field: Field::SpecularColor(i),
                value: Value::F32(v.to_bits()),
                base: Value::F32(base.to_bits()),
            })
            .collect();
        m.edit_push(ops, Some("Color|x|Specular colour".into()));
    };
    push(&mut m, 0.5, 1.0);
    push(&mut m, 0.25, 0.5);
    let got = ops(&m);
    assert_eq!(got.len(), 3, "{got:?}");
    for op in &got {
        let Op::SetField { value, base, .. } = op else {
            panic!("{op:?}")
        };
        assert_eq!(*value, Value::F32(0.25f32.to_bits()));
        assert_eq!(*base, Value::F32(1.0f32.to_bits()), "the drag's first base");
    }
    assert!(m.undo_edit());
    assert!(ops(&m).is_empty(), "one undo step");
}

/// Layout v2: the edit panel sits beside the 3D view under the shared header, above the open bottom panel.
#[test]
fn the_edit_panel_fits_beside_the_3d_view_with_the_header_and_bottom_panel() {
    use sdc_gui::app::SdcApp;
    app_data();
    let d = files(false);
    let project = tempfile::tempdir().unwrap();
    let model = support::opened_as_the_app(
        project.path().to_owned(),
        d.path().join("mods").join(EDIT_MOD),
    );
    let mut app = SdcApp::new(model);
    app.meshes.procs = sdc_gui::model::meshes::no_procs;
    app.meshes.store_path = Some(d.path().join("scan.db"));
    scan_and_select(&mut app.meshes, d.path());
    app.meshes.open_edit();
    let (shape, _) = lit_shape(app.meshes.edit.as_ref().unwrap());
    app.meshes.select_edit(Selection::Shape(shape));
    app.model.show_tab(sdc_gui::model::bottom::BottomTab::Files);
    let mut frame = eframe::Frame::_new_kittest();
    let (w, hgt) = (1280.0, 800.0);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(w, hgt))
        .build_ui_state(
            move |ui, app: &mut SdcApp| eframe::App::ui(app, ui, &mut frame),
            app,
        );
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(6);
    // The shared header and the open bottom panel are still there.
    for l in ["Save", "Files"] {
        h.get_by_label(l);
    }
    support::header_export_label(&h);
    let panel = |id: &str| support::panel(&h.ctx, id);
    let (edit, tree, bottom) = (panel("meshes-edit"), panel("meshes-tree"), panel("bottom"));
    assert!(
        edit.max.x <= w + 0.5,
        "edit panel past the window: {edit:?}"
    );
    assert!(
        tree.max.x <= edit.min.x,
        "tree {tree:?} under edit {edit:?}"
    );
    assert!(
        edit.max.y <= bottom.min.y + 0.5,
        "edit {edit:?} over bottom {bottom:?}"
    );
    let frame3d = h
        .get_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
        .rect();
    assert!(
        frame3d.max.x <= edit.min.x,
        "3D {frame3d:?} under edit {edit:?}"
    );
    assert!(frame3d.min.x >= tree.max.x);
    assert!(
        frame3d.width() > 100.0 && frame3d.height() > 100.0,
        "{frame3d:?}"
    );
    let folder = h.get_by_label(sdc_gui::ui::viewport3d::VIEW_MENU).rect();
    assert!(
        folder.max.x <= edit.min.x,
        "3D toolbar pushed under the panel"
    );
    for l in [
        "Shader tab",
        "Alpha tab",
        "Controllers tab",
        "Extra data tab",
    ] {
        let r = h.get_by_label(l).rect();
        assert!(
            edit.contains(r.center()),
            "{l} {r:?} outside the panel {edit:?}"
        );
    }
    // Note GH2: the panel has no Undo / Redo of its own; the header names whose history it acts on (Note FC12).
    for l in ["Undo NIF edit", "Redo NIF edit"] {
        assert!(h.query_by_label(l).is_none(), "{l} is back in the panel");
    }
    for verb in ["Undo", "Redo"] {
        let l = support::header_undo(&h, verb)
            .accesskit_node()
            .label()
            .unwrap();
        // No NIF edit yet, so no step follows the history's name.
        assert_eq!(l, format!("{verb} (NIF edit history)"));
    }
    // Meshes UI T3: the footer sits under the tabs, inside the panel, with its blocked reason; Note GD2: its button
    // is Review…, not Export NIF.
    let footer = panel("meshes-edit-export");
    assert!(
        h.query(export_nif()).is_none(),
        "the footer has no Export NIF"
    );
    let export = h.get(review_button()).rect();
    let tabs = h.get_by_label("Extra data tab").rect();
    assert!(
        edit.contains(footer.min) && edit.contains(footer.max - egui::vec2(0.5, 0.5)),
        "footer {footer:?} outside {edit:?}"
    );
    assert!(
        footer.contains(export.center()),
        "{export:?} not in {footer:?}"
    );
    assert!(
        export.min.y > tabs.max.y,
        "Review… {export:?} above the tabs {tabs:?}"
    );
    // Minor 5: an untouched session is idle, not blocked: weak text, no red.
    h.get_by_label("No edits to export.");
    assert!(h.query_by_label("Blocked: No edits to export.").is_none());
    support::reveal_header_control(&mut h, "MO2…");
}

// ---- v2 A18: Controllers (scalars) and Extra data tabs ----

use builder::{Nif, W};

/// Rulings B-P28, B-P29: an authored TBC key, decreasing or non-finite key times block export (the `validate_ops`
/// wiring).
#[test]
fn authored_key_errors_block_export() {
    let b = scenes::keyed_pair(scenes::Share::No, [1, 2]);
    let base = nif::keys::read_data(&nif::header::Header::parse(&b).unwrap(), &b, 6).unwrap();
    for (key_type, times, want) in [
        (
            3,
            [0.0, 1.0],
            "Only linear and quadratic keys can be authored",
        ),
        (1, [1.0, 0.0], "Key times must not decrease"),
        (1, [0.0, f32::NAN], "Key values must be finite numbers"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let edit_mod = d.path().join("mods").join(EDIT_MOD);
        let mut e = NifEdit::open(
            b.clone(),
            copy("A", 1, false),
            "meshes/x.nif",
            None,
            Some(&edit_mod),
            None,
        )
        .unwrap();
        let role = Role::Ctrl {
            owner: nif::edit::Owner::Shader,
            class: "BSLightingShaderPropertyFloatController".into(),
            var: Some(11),
            nth: 0,
        };
        let tbc = (key_type == 3).then_some([0.5, -0.25, 1.0]);
        let op = Op::SetKeys {
            at: nif::edit::anchor_role(&e.model, Some(0), role).unwrap(),
            clip: None,
            clip_name: None,
            keys: KeyData::Float(KeyGroup {
                key_type: Some(key_type),
                keys: times.iter().map(|&t| fkey(t, 1.0, tbc)).collect(),
            }),
            base: base.clone(),
        };
        e.push(vec![op], None);
        assert_eq!(e.export_block().as_deref(), Some(want));
    }
}

/// Shape "S" (0) -> BSLSP (1) -> free float controllers var 11 (2, interp 4) and var 20 (3, interp 5); a root NiNode
/// (12) listing BSXFlags `bsx` (6), a BSInvMarker, a multi-line string, an int, a bool and a negative-zero float.
fn ctrl_scene(bsx: u32) -> Vec<u8> {
    ctrl_scene_vars(bsx, [11, 20])
}

fn ctrl_scene_vars(bsx: u32, vars: [u32; 2]) -> Vec<u8> {
    let mut n = Nif::new(100);
    let (s, r) = (n.string("S"), n.string("Root"));
    n.block("BSTriShape", scenes::bstri_named(s, 1, -1));
    n.block("BSLightingShaderProperty", scenes::lsp_body(0, &[], 2, &[]));
    for (next, var, interp) in [(3, vars[0], 4), (-1, vars[1], 5)] {
        let tail = W::default().i32(interp).u32(var);
        n.block(
            "BSLightingShaderPropertyFloatController",
            scenes::ctrl_body(next, 0x48, 1, tail),
        );
    }
    n.block("NiFloatInterpolator", W::default().f(0.5).i32(-1).0);
    n.block("NiFloatInterpolator", W::default().f(0.25).i32(-1).0);
    let names = ["BSX", "INV", "Tag", "Count", "PG_IGNORE", "Scale"].map(|x| n.string(x));
    let val = n.string("a\r\nb");
    n.block("BSXFlags", W::default().i32(names[0]).u32(bsx).0);
    n.block(
        "BSInvMarker",
        W::default()
            .i32(names[1])
            .u16(4712)
            .u16(6283)
            .u16(0)
            .f(1.0)
            .0,
    );
    n.block("NiStringExtraData", W::default().i32(names[2]).i32(val).0);
    n.block("NiIntegerExtraData", W::default().i32(names[3]).u32(7).0);
    n.block("NiBooleanExtraData", W::default().i32(names[4]).u8(1).0);
    n.block("NiFloatExtraData", W::default().i32(names[5]).f(-0.0).0);
    let mut w = W::default().i32(r).u32(6);
    for e in 6..12 {
        w = w.i32(e);
    }
    n.block("NiNode", scenes::avobj(w.i32(-1)).u32(0).u32(0).0);
    n.roots = vec![12];
    n.bytes()
}

fn tab(h: &mut Harness<'static, MeshesModel>, name: &str) {
    h.get_by_label(&format!("{name} tab")).click();
    h.run_steps(3);
}

fn edit_number(h: &mut Harness<'static, MeshesModel>, label: &str, text: &str) {
    h.get_by_label(label).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_label(label).type_text(text);
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// Focus and Enter with nothing typed: egui parses the box's own text again on blur, so that text is exact (PS4).
#[test]
fn focusing_a_number_and_leaving_it_changes_nothing() {
    let mut changed = vec![];
    for (tab_name, label) in [
        (None, "UV scale U"),
        (None, "Specular colour R"),
        (Some("Controllers"), "Emissive multiple stop"),
        (Some("Extra data"), "Scale value"),
        (Some("Extra data"), "Zoom"),
    ] {
        for typed in ["0.33333334", "0.6509804", "0.00004"] {
            let mut m = direct(ctrl_scene(0x82));
            select(&mut m, "S");
            let mut h = view(m);
            h.run_steps(2);
            if let Some(t) = tab_name {
                tab(&mut h, t);
            }
            edit_number(&mut h, label, typed); // seeds the exact value
            let before = format!("{:?}", ops(h.state()));
            assert_ne!(before, "[]", "{label}: the seed was stored");
            h.get_by_label(label).focus();
            h.run_steps(2);
            h.key_press(egui::Key::Enter);
            h.run_steps(3);
            if format!("{:?}", ops(h.state())) != before {
                changed.push((label, typed));
            }
        }
    }
    assert!(changed.is_empty(), "rewritten by a look: {changed:?}");
}

/// Note OE: a number box applies typed text when it is left, once, and takes neither `inf` nor `nan`.
#[test]
fn a_number_box_applies_typed_text_once_and_refuses_inf_and_nan() {
    let mut wrong = vec![];
    for (tab_name, label) in [
        (None, "UV scale U"),
        (None, "Specular colour R"),
        (Some("Controllers"), "Emissive multiple frequency"),
        (Some("Extra data"), "Count value"),
        (Some("Extra data"), "Scale value"),
        (Some("Extra data"), "Zoom"),
        (Some("Extra data"), "Rotation X"),
    ] {
        let mut m = direct(ctrl_scene(0x82));
        select(&mut m, "S");
        let mut h = view(m);
        h.run_steps(2);
        if let Some(t) = tab_name {
            tab(&mut h, t);
        }
        for text in ["inf", "-inf", "nan", "1e39"] {
            edit_number(&mut h, label, text);
            if !ops(h.state()).is_empty() {
                wrong.push(format!("{label}: {text} stored"));
                h.state_mut().undo_edit();
                h.run_steps(2);
            }
        }
        h.get_by_label(label).focus();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.get_by_label(label).type_text("2");
        h.run_steps(2);
        if !ops(h.state()).is_empty() {
            wrong.push(format!("{label}: applied while typed"));
        }
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        // A colour writes its three channels together.
        let want = if label.starts_with("Specular colour") {
            3
        } else {
            1
        };
        assert_eq!(ops(h.state()).len(), want, "{label}: {:?}", ops(h.state()));
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn controller_rows_show_variable_cycle_and_edit_frequency() {
    let mut m = direct(ctrl_scene(0x82));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_label("Emissive multiple");
    h.get_by_label("U offset");
    h.get_by_role_and_label(AkRole::ComboBox, "Emissive multiple cycle");
    h.get_by_role_and_label(AkRole::ComboBox, "Emissive multiple variable");
    h.get_by_role_and_label(AkRole::CheckBox, "Emissive multiple active");
    assert!(ops(h.state()).is_empty(), "drawing records nothing");
    edit_number(&mut h, "Emissive multiple frequency", "2");
    let got = ops(h.state());
    assert_eq!(got.len(), 1, "{got:?}");
    let Op::SetField {
        at,
        field,
        value,
        base,
    } = &got[0]
    else {
        panic!("{got:?}")
    };
    assert_eq!(*field, Field::Frequency);
    assert_eq!(*value, Value::F32(2.0f32.to_bits()));
    assert_eq!(*base, Value::F32(1.0f32.to_bits()));
    assert!(
        matches!(
            &at.role,
            Role::Ctrl {
                var: Some(11),
                nth: 0,
                ..
            }
        ),
        "{at:?}"
    );
    let e = h.state().edit.as_ref().unwrap();
    assert_eq!(e.model.ctrls[&2].frequency, 2.0);
    assert_eq!(e.model.ctrls[&3].frequency, 1.0, "the other row untouched");
    // The interpolator value goes through the controller's anchor.
    edit_number(&mut h, "U offset value", "0.75");
    let e = h.state().edit.as_ref().unwrap();
    assert_eq!(e.model.interps[&5].value, vec![0.75], "{:?}", e.outcomes);
}

/// The managed-clip scene in a direct session with its shape selected, on the Controllers tab.
fn clip_view() -> Harness<'static, MeshesModel> {
    let mut m = direct(scenes::managed_clip());
    let b = m.edit.as_ref().unwrap().model.shapes[0].block;
    m.select_edit(Selection::Shape(b));
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_label("Controllers tab").click();
    h.run_steps(3);
    h
}

/// Note GR1: the Clips section holds only the Preview picker; no clip editing control is offered, the picker lists
/// both clips, and a managed controller's "In clip" key table still edits that clip.
#[test]
fn the_clips_section_has_no_editing_controls() {
    let mut h = clip_view();
    // The section is open by default: its picker is on screen, so the absences below are not just a closed section.
    h.get_by_label("Clips (2 · showing free chains)");
    h.get_by_role_and_label(AkRole::ComboBox, "Preview animation");
    for l in [
        "Add clip",
        "Remove clip",
        "Convert to clips",
        "Convert shader controllers to clips",
        "Clip name",
        "New clip name",
        "Clip cycle",
        "Clip frequency",
        "Clip start",
        "Clip stop",
    ] {
        assert!(h.query_by_label(l).is_none(), "{l} is offered");
    }
    assert!(h.query_by_label_contains("Remove clip").is_none());
    assert!(h.query_by_label_contains("Add clip").is_none());
    h.get_by_role_and_label(AkRole::ComboBox, "Preview animation")
        .click();
    h.run_steps(3);
    h.get_by_role_and_label(AkRole::Button, "Free chains");
    let names = {
        let e = h.state().edit.as_ref().unwrap();
        e.model
            .sequences
            .iter()
            .map(|s| s.name.clone().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(names.len(), 2);
    for n in &names {
        h.get_by_role_and_label(AkRole::Button, n);
    }
    // Pick the first clip: its key table edits that clip.
    h.get_by_role_and_label(AkRole::Button, &names[0]).click();
    h.run_steps(3);
    let seq = h.state().edit.as_ref().unwrap().model.sequences[0].block;
    assert_eq!(h.state().edit.as_ref().unwrap().playing, Playing::Clip(seq));
    assert!(h.query_all_by_label_contains("In clip ").count() >= 1);
    let add = format!("Add key to Emissive multiple in {}", names[0]);
    reveal(&mut h, &add);
    h.get_by_label(&add).click();
    h.run_steps(3);
    let last = ops(h.state()).pop();
    assert!(
        matches!(last, Some(Op::SetKeys { clip: Some(s), .. }) if s == seq),
        "{last:?}"
    );
}

/// T4 review Minor 2: on a shape with no shader and no alpha the Clips section (the Preview picker) is still there.
#[test]
fn the_clips_section_shows_on_a_shape_without_properties() {
    let mut m = direct(scenes::managed_clip_and_bare_shape());
    m.select_edit(Selection::Shape(12));
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_label("Controllers tab").click();
    h.run_steps(3);
    h.get_by_label("This shape has no shader or alpha property.");
    h.get_by_label("Clips (2 · showing free chains)");
    h.get_by_role_and_label(AkRole::ComboBox, "Preview animation");
}

/// R8 lifted (v2 B7, E9: replaces `managed_variable_combo_is_disabled`): the Variable combo of a managed controller
/// is enabled; a pick rewrites the clip's ID.
#[test]
fn managed_variable_change_rewrites_clip_ids() {
    let mut m = MeshesModel::empty();
    m.edit = Some(
        NifEdit::open(
            scenes::managed_clip(),
            copy("A", 1, false),
            "meshes/x.nif",
            None,
            None,
            None,
        )
        .unwrap(),
    );
    let b = m.edit.as_ref().unwrap().model.shapes[0].block;
    m.select_edit(Selection::Shape(b));
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_label("Managed by a clip");
    let var = h.get_by_role_and_label(AkRole::ComboBox, "Emissive multiple variable");
    assert!(!var.accesskit_node().is_disabled());
    var.click();
    h.run_steps(3);
    h.get_by_role_and_label(AkRole::Button, "U offset (20)")
        .click();
    h.run_steps(3);
    let got = ops(h.state());
    assert!(
        matches!(
            &got[..],
            [Op::SetField {
                field: Field::Variable,
                value: Value::U32(20),
                base: Value::U32(11),
                ..
            }]
        ),
        "{got:?}"
    );
    let e = h.state().edit.as_ref().unwrap();
    assert_eq!(e.outcomes, vec![nif::edit::Outcome::Applied]);
    assert_eq!(
        e.model.sequences[0].blocks[0].ctrl_id.as_deref(),
        Some(&b"20"[..])
    );
    assert_eq!(e.model.sequences[0].blocks[1].ctrl_id, None);
}

#[test]
fn bsx_bits_toggle_and_inv_marker_round_trips() {
    let mut m = direct(ctrl_scene(0x83));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    // Animated is ticked and locked: a free controller animates this model (D9).
    let animated = h.get_by_role_and_label(AkRole::CheckBox, "Animated");
    assert!(animated.accesskit_node().is_disabled());
    assert_eq!(
        animated.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    h.get_by_role_and_label(AkRole::CheckBox, "Havok").click();
    h.run_steps(3);
    let got = ops(h.state());
    assert_eq!(got.len(), 1, "{got:?}");
    let Op::EditExtra { value, base, at } = &got[0] else {
        panic!("{got:?}")
    };
    assert_eq!(*value, ExtraValue::Bsx(0x83 & !2));
    assert_eq!(*base, ExtraValue::Bsx(0x83));
    assert!(
        matches!(&at.role, Role::Extra { on_root: true, .. }),
        "{at:?}"
    );
    edit_number(&mut h, "Rotation X", "90");
    let e = h.state().edit.as_ref().unwrap();
    let inv = e.model.extras.values().find(|x| &*x.kind == "BSInvMarker");
    let Some(ExtraValue::Inv { rot, zoom }) = inv.and_then(|x| x.value.clone()) else {
        panic!("{inv:?}")
    };
    assert_eq!(rot, [1571, 6283, 0]);
    assert_eq!(zoom, 1.0f32.to_bits());
}

/// A free controller needs the bit, so a file that lacks it shows it clear and lets the user set it; once set it locks.
#[test]
fn a_clear_animated_bit_can_be_ticked_while_a_controller_is_free() {
    let mut m = direct(ctrl_scene(0x82));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    let a = h.get_by_role_and_label(AkRole::CheckBox, "Animated");
    assert_eq!(
        a.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );
    assert!(!a.accesskit_node().is_disabled());
    a.click();
    h.run_steps(3);
    let got = ops(h.state());
    assert!(
        matches!(
            &got[..],
            [Op::EditExtra {
                value: ExtraValue::Bsx(0x83),
                base: ExtraValue::Bsx(0x82),
                ..
            }]
        ),
        "{got:?}"
    );
    let a = h.get_by_role_and_label(AkRole::CheckBox, "Animated");
    assert_eq!(
        a.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    assert!(a.accesskit_node().is_disabled(), "set and needed: locked");
}

/// Animated is not locked when no property has a free controller, and ticking it writes `old | 1`.
#[test]
fn animated_ticks_when_nothing_is_animated() {
    let mut m = direct(scenes::emit_scene("BSX", 0x82, true));
    m.select_edit(Selection::Root);
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    h.get_by_role_and_label(AkRole::CheckBox, "Animated")
        .click();
    h.run_steps(3);
    let got = ops(h.state());
    let Some(Op::EditExtra { value, .. }) = got.first() else {
        panic!("{got:?}")
    };
    assert_eq!(*value, ExtraValue::Bsx(0x83));
}

/// A character the NIF can't hold leaves the typed text in its box, with the reason, to be corrected.
#[test]
fn a_string_the_nif_cant_take_stays_in_its_box() {
    let mut m = direct(ctrl_scene(0x82));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    let label = "Tag value";
    h.get_by_label(label).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    let value = |h: &Harness<'static, MeshesModel>| h.get_by_label(label).accesskit_node().value();
    for (typed, shown) in [
        ("abc", "abc"),
        ("\u{142}", "abc\u{142}"),
        ("d", "abc\u{142}d"),
    ] {
        h.get_by_label(label).type_text(typed);
        h.run_steps(2);
        assert_eq!(value(&h).as_deref(), Some(shown));
    }
    h.get_by_label_contains("Not applied: ");
}

#[test]
fn add_and_remove_string_extra_on_a_shape() {
    let mut m = direct(ctrl_scene(0x82));
    let s = select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    h.get_by_role_and_label(AkRole::ComboBox, "Add type (shape)")
        .click();
    h.run_steps(3);
    h.get_by_role_and_label(AkRole::Button, "NiStringExtraData")
        .click();
    h.run_steps(3);
    h.get_by_role_and_label(AkRole::TextInput, "Name (shape)")
        .focus();
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::TextInput, "Name (shape)")
        .type_text("Note");
    h.run_steps(2);
    h.get_by_label("Add to shape").click();
    h.run_steps(4);
    let e = h.state().edit.as_ref().unwrap();
    let net = &e.model.shape(s).unwrap().net;
    let added = e.model.extras_of(net);
    assert_eq!(added.len(), 1, "{:?}", e.outcomes);
    assert_eq!(&*added[0].kind, "NiStringExtraData");
    assert_eq!(added[0].name.as_deref(), Some(&b"Note"[..]));
    assert!(matches!(ops(h.state())[0], Op::AddExtra { .. }));
    h.get_by_label("Remove Note (shape)").click();
    h.run_steps(4);
    let e = h.state().edit.as_ref().unwrap();
    assert!(e.model.extras_of(&e.model.shape(s).unwrap().net).is_empty());
    assert!(matches!(
        ops(h.state()).last(),
        Some(Op::RemoveExtra { .. })
    ));
    // The root's extras were never touched.
    assert_eq!(
        e.model.extras_of(e.model.root_net.as_ref().unwrap()).len(),
        6
    );
}

/// Opens the Known picker of the shape (`root` false) or root list and clicks `entry`.
fn pick_known(h: &mut Harness<'static, MeshesModel>, root: bool, entry: &str) {
    let combo = if root {
        "Known extra data"
    } else {
        "Known extra data (shape)"
    };
    h.get_by_role_and_label(AkRole::ComboBox, combo)
        .scroll_to_me();
    h.run_steps(12);
    h.get_by_role_and_label(AkRole::ComboBox, combo).click();
    h.run_steps(3);
    h.get_by_role_and_label(AkRole::Button, entry).click();
    h.run_steps(3);
}

fn known_entry_disabled(h: &mut Harness<'static, MeshesModel>, root: bool, entry: &str) -> bool {
    let combo = if root {
        "Known extra data"
    } else {
        "Known extra data (shape)"
    };
    h.get_by_role_and_label(AkRole::ComboBox, combo)
        .scroll_to_me();
    h.run_steps(12);
    h.get_by_role_and_label(AkRole::ComboBox, combo).click();
    h.run_steps(3);
    let off = h
        .get_by_role_and_label(AkRole::Button, entry)
        .accesskit_node()
        .is_disabled();
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    off
}

/// Meshes UI T5: the shape's Known picker adds AnisotropicAlphaMaterial as NiIntegerExtraData 3; root-only entries
/// are off there ("Goes on the root").
#[test]
fn known_picker_adds_anisotropic_alpha_on_a_shape() {
    let mut m = direct(ctrl_scene(0x82));
    let s = select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    assert!(
        known_entry_disabled(&mut h, false, "BSX"),
        "BSX goes on the root"
    );
    // Owner, 2026-10-22: BODYTRI is not offered (BodySlide / Outfit Studio writes it).
    h.get_by_role_and_label(AkRole::ComboBox, "Known extra data (shape)")
        .click();
    h.run_steps(3);
    assert!(h
        .query_by_role_and_label(AkRole::Button, "BODYTRI")
        .is_none());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    pick_known(&mut h, false, "AnisotropicAlphaMaterial");
    h.get_by_label("Add to shape").click();
    h.run_steps(4);
    let e = h.state().edit.as_ref().unwrap();
    let added = e.model.extras_of(&e.model.shape(s).unwrap().net);
    assert_eq!(added.len(), 1, "{:?}", e.outcomes);
    assert!(
        matches!(
            &ops(h.state())[0],
            Op::AddExtra { kind, name, value: ExtraValue::Int(3), .. }
                if kind == "NiIntegerExtraData" && name == "AnisotropicAlphaMaterial"
        ),
        "{:?}",
        ops(h.state())
    );
}

/// Meshes UI T5: on the root, BSX and INV are off when present ("Already on this root"); HDT SMP's Add waits for a
/// path; Prn is offered marked unconfirmed (owner decision 1).
#[test]
fn known_picker_on_the_root_offers_hdt_with_a_path_and_marks_prn() {
    let mut m = direct(ctrl_scene(0x82));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    assert!(
        known_entry_disabled(&mut h, true, "BSX"),
        "BSX is already there"
    );
    assert!(
        known_entry_disabled(&mut h, true, "AnisotropicAlphaMaterial"),
        "goes on a shape"
    );
    assert!(!known_entry_disabled(&mut h, true, "Prn (unconfirmed)"));
    pick_known(&mut h, true, "HDT Skinned Mesh Physics Object");
    assert!(
        h.get_by_label("Add to root").accesskit_node().is_disabled(),
        "needs a path"
    );
    h.get_by_role_and_label(AkRole::TextInput, "Value").focus();
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::TextInput, "Value")
        .type_text(r"SKSE\Plugins\hdtSkinnedMeshConfigs\x.xml");
    h.run_steps(2);
    h.get_by_label("Add to root").click();
    h.run_steps(4);
    let got = ops(h.state());
    assert!(
        matches!(
            &got[..],
            [Op::AddExtra { kind, name, value: ExtraValue::Str(p), .. }]
                if kind == "NiStringExtraData"
                    && name == "HDT Skinned Mesh Physics Object"
                    && &**p == r"SKSE\Plugins\hdtSkinnedMeshConfigs\x.xml"
        ),
        "{got:?}"
    );
}

/// Meshes UI T5 (bug 3): an extra-data row shows its own warnings, here "BSXFlags must be named BSX".
#[test]
fn an_extra_row_shows_its_warnings() {
    let mut m = direct(ctrl_scene(0x82));
    let at = nif::edit::anchor_role(&m.edit.as_ref().unwrap().model, None, Role::Root).unwrap();
    m.edit_push(
        vec![Op::AddExtra {
            at,
            kind: "BSXFlags".into(),
            name: "BSX2".into(),
            value: ExtraValue::Bsx(0),
        }],
        None,
    );
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    // T5 review Minor 6: under its own row (after BSX2, before the root's Add row), once.
    let w = h.get_by_label("BSXFlags must be named BSX").rect();
    let row = h.get_by_label("BSX2").rect();
    let add = h
        .get_by_role_and_label(AkRole::ComboBox, "Known extra data")
        .rect();
    assert!(
        row.max.y <= w.min.y && w.max.y <= add.min.y,
        "{row:?} {w:?} {add:?}"
    );
}

/// T5 review Minors 2-4: Prn needs a value, a typed value is trimmed, and a duplicate is found ignoring ASCII case
/// (the SMP reader compares the HDT name that way).
#[test]
fn known_values_are_required_trimmed_and_duplicates_ignore_case() {
    let mut m = direct(ctrl_scene(0x82));
    select(&mut m, "S");
    let at = nif::edit::anchor_role(&m.edit.as_ref().unwrap().model, None, Role::Root).unwrap();
    m.edit_push(
        vec![Op::AddExtra {
            at,
            kind: "NiStringExtraData".into(),
            name: "hdt skinned mesh physics object".into(),
            value: ExtraValue::Str("x.xml".into()),
        }],
        None,
    );
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    assert!(
        known_entry_disabled(&mut h, true, "HDT Skinned Mesh Physics Object"),
        "the same name in lower case is already there"
    );
    pick_known(&mut h, true, "Prn (unconfirmed)");
    assert!(
        h.get_by_label("Add to root").accesskit_node().is_disabled(),
        "Prn needs a node name"
    );
    h.get_by_role_and_label(AkRole::TextInput, "Value").focus();
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::TextInput, "Value")
        .type_text("  WeaponBack  ");
    h.run_steps(2);
    h.get_by_label("Add to root").click();
    h.run_steps(4);
    let got = ops(h.state());
    assert!(
        matches!(got.last(), Some(Op::AddExtra { name, value: ExtraValue::Str(v), .. }) if name == "Prn" && &**v == "WeaponBack"),
        "{got:?}"
    );
}

/// T5 review Minor 6: after a Known Add the picker is back on Custom… and the entry is off ("Already on this
/// shape"); an existing row of a Known entry shows its tooltip on the name.
#[test]
fn a_known_add_falls_back_to_custom_and_rows_show_the_tip() {
    let mut m = direct(ctrl_scene(0x82));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    pick_known(&mut h, false, "AnisotropicAlphaMaterial");
    h.get_by_label("Add to shape").click();
    h.run_steps(4);
    assert_eq!(
        h.get_by_role_and_label(AkRole::ComboBox, "Known extra data (shape)")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("Custom…")
    );
    assert!(known_entry_disabled(
        &mut h,
        false,
        "AnisotropicAlphaMaterial"
    ));
    h.get_by_label("AnisotropicAlphaMaterial").hover();
    h.run_steps(30);
    h.get_by_label_contains("Community Shaders see-through look");
}

/// Drawing both tabs records nothing, whatever the values' bits (negative zero, CRLF).
#[test]
fn drawing_the_controller_and_extra_tabs_records_nothing() {
    let mut m = direct(ctrl_scene(0x83));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    for t in ["Controllers", "Extra data", "Controllers", "Extra data"] {
        tab(&mut h, t);
        h.run_steps(6);
    }
    assert!(ops(h.state()).is_empty(), "{:?}", ops(h.state()));
    assert!(!h.state().edit.as_ref().unwrap().history.can_undo());
}

/// P9: the value of an interpolator that two controllers share is greyed, and no edit reaches it.
#[test]
fn a_shared_interpolator_value_is_greyed() {
    let mut m = direct(scenes::shader_ctrl(true));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    let v = h.get_by_label("Emissive multiple value");
    assert!(v.accesskit_node().is_disabled());
    assert!(ops(h.state()).is_empty());
    // The controller's own fields stay editable.
    let f = h.get_by_label("Emissive multiple frequency");
    assert!(!f.accesskit_node().is_disabled());
}

/// The name being typed in the Add row belongs to the shape it was typed for.
#[test]
fn the_add_row_name_does_not_follow_to_another_shape() {
    let mut m = direct(scenes::shared_alpha_and_set());
    select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    let name = |h: &Harness<'static, MeshesModel>| {
        h.get_by_role_and_label(AkRole::TextInput, "Name (shape)")
            .accesskit_node()
            .value()
            .map(|s| s.to_string())
    };
    h.get_by_role_and_label(AkRole::TextInput, "Name (shape)")
        .focus();
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::TextInput, "Name (shape)")
        .type_text("Foo");
    h.run_steps(2);
    assert_eq!(name(&h).as_deref(), Some("BSXFoo"));
    let b = shape_named(h.state().edit.as_ref().unwrap(), "B");
    h.state_mut().select_edit(Selection::Shape(b));
    h.run_steps(3);
    assert_eq!(name(&h).as_deref(), Some("BSX"));
}

// ---- v2 A19: export, placement check, guard and pending list ----

use sdc_gui::model::meshes::export::*;

fn mod_row(name: &str, prio: i32, derived: bool) -> modscan::store::ModRow {
    modscan::store::ModRow {
        id: prio as i64,
        name: name.into(),
        kind: modscan::store::KIND_MOD,
        priority: prio,
        derived,
        nifs: 1,
    }
}

#[test]
fn placement_rules() {
    let mods = [
        mod_row("PGP", 9, true),
        mod_row("B", 7, false),
        mod_row(EDIT_MOD, 5, false),
        mod_row("A", 3, false),
    ];
    let ok = [
        copy("PGP", 9, true),
        copy(EDIT_MOD, 5, false),
        copy("A", 3, false),
    ];
    assert_eq!(placement(&ok, &mods, EDIT_MOD), Placement::Ok);
    let below = [
        copy("PGP", 9, true),
        copy("B", 7, false),
        copy("A", 3, false),
    ];
    assert_eq!(
        placement(&below, &mods, EDIT_MOD),
        Placement::Below("B".into())
    );
    let low_pg = [mod_row("PGP", 4, true), mod_row(EDIT_MOD, 5, false)];
    let c = [copy("PGP", 4, true), copy("A", 3, false)];
    assert_eq!(
        placement(&c, &low_pg, EDIT_MOD),
        Placement::AbovePg("PGP".into())
    );
    assert_eq!(placement(&ok, &mods[..2], EDIT_MOD), Placement::NotEnabled);
    assert_eq!(Placement::Ok.text(EDIT_MOD), "Placement OK.");
    assert_eq!(
        Placement::NotEnabled.text(EDIT_MOD),
        "The edit mod is not enabled: enable 'sdc NIF Edits' in MO2."
    );
    assert_eq!(
        Placement::NotScanned.text(EDIT_MOD),
        "Rescan to check where 'sdc NIF Edits' sits."
    );
    assert_eq!(
        Placement::Below("B".into()).text(EDIT_MOD),
        "The edit mod loses to B. Drag 'sdc NIF Edits' below B in MO2."
    );
    assert_eq!(
        Placement::AbovePg("PGP".into()).text(EDIT_MOD),
        "The edit mod wins over PGP: PGPatcher output will not include your edit until you drag 'sdc NIF Edits' above PGP in MO2."
    );
}

/// A top copy in Overwrite cannot be beaten by any mod, so the line never asks for a drag below it.
#[test]
fn a_copy_in_overwrite_is_told_to_move_out() {
    let mods = [mod_row(EDIT_MOD, 5, false)];
    let top = PathCopy {
        kind: modscan::store::KIND_OVERWRITE,
        ..copy("overwrite", i32::MAX, false)
    };
    let text = placement(&[top, copy("A", 3, false)], &mods, EDIT_MOD).text(EDIT_MOD);
    assert_eq!(
        text,
        "The edit mod loses to Overwrite: in MO2, move this NIF out of Overwrite or delete it there."
    );
}

/// `files(false)` plus A's y.nif, with `sdc NIF Edits` (an empty folder) between PGP and A; scanned, x.nif selected.
fn export_session() -> (tempfile::TempDir, MeshesModel) {
    let d = files_with(false, "+PGP\n+sdc NIF Edits\n+A\n");
    std::fs::create_dir_all(d.path().join("mods").join(EDIT_MOD)).unwrap();
    put(d.path(), "mods/A/meshes/y.nif", None);
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let x = m.nifs.iter().find(|n| n.path.ends_with("x.nif")).unwrap();
    m.select_nif(x.copy_id);
    (d, m)
}

fn exported(d: &tempfile::TempDir) -> std::path::PathBuf {
    d.path()
        .join("mods")
        .join(EDIT_MOD)
        .join("meshes")
        .join("x.nif")
}

/// Review's Export of the NIF rows: the only export path (Note GP10).
fn export(m: &mut MeshesModel) -> Result<usize, String> {
    m.export_nif_edits()
}

/// The export skips, naming `why`.
fn export_fails(m: &mut MeshesModel, why: &str) {
    let e = export(m).unwrap_err();
    assert!(e.contains(why), "{e}");
}

/// Answers the one Review row's foreign file with `choice`, for the bytes on disk now.
fn answer(m: &mut MeshesModel, choice: GuardChoice) {
    let r = m.nif_review_rows().remove(0);
    m.set_nif_answer(&r.path, choice, r.foreign.unwrap());
}

/// Sets the first lit shape's glossiness to `v` (one op).
fn gloss(m: &mut MeshesModel, v: f32) {
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let cur = e.model.lighting[&shader].lighting.params.glossiness;
    let op = Op::SetField {
        at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
        field: Field::Glossiness,
        value: Value::F32(v.to_bits()),
        base: Value::F32(cur.to_bits()),
    };
    m.edit_push(vec![op], None);
}

#[test]
fn export_writes_the_patched_nif_and_records_its_hash() {
    let (d, mut m) = export_session();
    m.open_edit();
    assert_eq!(m.error, None);
    assert_eq!(
        m.edit.as_ref().unwrap().placement,
        Some(Placement::Ok),
        "the edit mod sits between A and PGP"
    );
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let e = m.edit.as_ref().unwrap();
    assert_eq!(
        e.export_note,
        Some((RERUN_PGPATCHER.into(), false)),
        "PGP is a derived copy"
    );
    let want = nif::edit::apply(&e.source, &e.doc.ops()).unwrap().bytes;
    assert_ne!(want, *e.source);
    assert_eq!(std::fs::read(exported(&d)).unwrap(), want);
    let saved = load(e.record_path.as_ref().unwrap()).unwrap().unwrap();
    assert_eq!(
        saved.export.sha256.as_deref(),
        Some(sha256_hex(&want).as_str())
    );
    assert!(saved.export.at.is_some());
    assert!(!saved.pending());
    assert!(!e.doc.pending());
}

/// Adds a float controller on the first lit shape's shader (`remove`: and removes it again, leaving three orphans).
fn add_then_remove_ctrl(m: &mut MeshesModel, remove: bool) {
    const LSCF: &str = "BSLightingShaderPropertyFloatController";
    let e = m.edit.as_ref().unwrap();
    let (shape, _) = lit_shape(e);
    let key = |time, value| Key {
        time,
        value,
        forward: None,
        backward: None,
        tbc: None,
    };
    let add = Op::AddController {
        at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
        class: LSCF.into(),
        var: Some(11),
        keys: KeyData::Float(KeyGroup {
            key_type: Some(1),
            keys: vec![key(0.0, 1.0), key(1.0, 2.0)],
        }),
        flags: 0x48,
        freq: 1.0,
        start: 0.0,
        stop: 1.0,
    };
    m.edit_push(vec![add], None);
    if remove {
        let e = m.edit.as_ref().unwrap();
        let (shape, shader) = lit_shape(e);
        let nth = e.model.lighting[&shader]
            .prop
            .ctrls
            .iter()
            .filter(|c| &*e.model.ctrls[c].class == LSCF && e.model.ctrls[c].var == Some(11))
            .count() as u32
            - 1;
        let role = Role::Ctrl {
            owner: nif::edit::Owner::Shader,
            class: LSCF.into(),
            var: Some(11),
            nth,
        };
        let at = nif::edit::anchor_role(&e.model, Some(shape), role).unwrap();
        m.edit_push(vec![Op::RemoveController { at }], None);
    }
}

#[test]
fn export_drops_orphan_blocks_and_records_the_written_hash() {
    let (d, mut m) = export_session();
    m.open_edit();
    add_then_remove_ctrl(&mut m, true);
    assert_eq!(m.edit.as_ref().unwrap().blocked, None);
    assert_eq!(export(&mut m), Ok(1));
    let e = m.edit.as_ref().unwrap();
    let n = nif::header::Header::parse(&e.source).unwrap().sizes.len();
    let blocks = |b: &[u8]| nif::header::Header::parse(b).unwrap().sizes.len();
    let written = std::fs::read(exported(&d)).unwrap();
    assert!(blocks(&e.patched) >= n + 3, "the session keeps the orphans");
    assert!(
        blocks(&written) <= n + 1,
        "at most the root's new BSXFlags stays"
    );
    assert_eq!(
        written,
        nif::edit::compact(&e.patched, n as u32).unwrap(),
        "the export is the compacted patch"
    );
    assert_eq!(
        load(e.record_path.as_ref().unwrap())
            .unwrap()
            .unwrap()
            .export
            .sha256
            .as_deref(),
        Some(sha256_hex(&written).as_str())
    );
    // the recorded hash is the file's: the next export replaces it without asking
    add_then_remove_ctrl(&mut m, false);
    assert_eq!(export(&mut m), Ok(1));
    let e = m.edit.as_ref().unwrap();
    let written = std::fs::read(exported(&d)).unwrap();
    assert_eq!(written, nif::edit::compact(&e.patched, n as u32).unwrap());
    assert!(blocks(&written) < blocks(&e.patched));
}

/// Note CQ5: when the cleanup cannot read the file, the export writes the patch as it is and says why.
#[test]
fn export_without_cleanup_writes_the_patch_and_says_why() {
    // scenes::animated(Some(1), 0) plus a source NiFloatData (4) nothing names, whose key count runs past it
    let mut b = builder::Nif::new(100);
    let (r, x, s) = (b.string("Root"), b.string("BSX"), b.string("S"));
    let net = builder::W::default().i32(r).u32(1).i32(1).i32(-1);
    b.block("NiNode", scenes::avobj(net).u32(1).i32(2).u32(0).0);
    b.block("BSXFlags", builder::W::default().i32(x).u32(1).0);
    b.block("BSTriShape", scenes::bstri_named(s, 3, -1));
    b.block(
        "BSLightingShaderProperty",
        scenes::lsp_body(0, &[], -1, &[]),
    );
    b.block("NiFloatData", builder::W::default().u32(u32::MAX).u32(1).0);
    let src = b.bytes();
    let d = files_with(false, "+PGP\n+sdc NIF Edits\n+A\n");
    std::fs::create_dir_all(d.path().join("mods").join(EDIT_MOD)).unwrap();
    put(d.path(), "mods/A/meshes/x.nif", Some(&src));
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    m.open_edit();
    assert_eq!(m.error, None);
    add_then_remove_ctrl(&mut m, true);
    // Note GD2: known before the export, an Info row in plain words; the Review row has no count
    use sdc_gui::model::meshes::{NifLevel, NifTab};
    let info: Vec<_> = m
        .nif_problems()
        .iter()
        .filter(|p| p.level == NifLevel::Info)
        .map(|p| (p.text.clone(), p.tab))
        .collect();
    assert_eq!(info, [(NO_CLEANUP.to_string(), NifTab::Controllers)]);
    assert_eq!(review_row(&m).compaction, None);
    assert_eq!(export(&mut m), Ok(1));
    let e = m.edit.as_ref().unwrap();
    let why = nif::edit::compact(&e.patched, 5).unwrap_err();
    assert_eq!(std::fs::read(exported(&d)).unwrap(), *e.patched);
    assert_eq!(
        load(e.record_path.as_ref().unwrap())
            .unwrap()
            .unwrap()
            .export
            .sha256
            .as_deref(),
        Some(sha256_hex(&e.patched).as_str())
    );
    let line = format!("Exported without cleanup: {why}.");
    // Note GD2: CQ5's under-button line is gone; the Info row above says it
    let mut h = view(m);
    h.run_steps(4);
    assert!(h.query_by_label(&line).is_none());
}

#[test]
fn hand_edited_export_asks_before_overwrite() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let p = exported(&d);
    std::fs::write(&p, b"junk").unwrap();
    // ruling E6-S (was "nothing pending: no row", Ok(0)): Export reads the installed NIF then; it is not the recorded
    // one (E6-N drift), so the row is pending and asks before anything is written
    export_fails(&mut m, NIF_UNANSWERED);
    assert_eq!(std::fs::read(&p).unwrap(), b"junk");
    gloss(&mut m, 13.5);
    // Unanswered, a hand-edited file is not written; its row has the block diff.
    export_fails(&mut m, NIF_UNANSWERED);
    let diff = m
        .nif_diff("meshes/x.nif")
        .expect("a foreign file has a diff");
    assert!(!diff.is_empty());
    assert_eq!(std::fs::read(&p).unwrap(), b"junk");
    answer(&mut m, GuardChoice::KeepTheirs);
    export_fails(&mut m, NIF_KEPT);
    assert_eq!(std::fs::read(&p).unwrap(), b"junk");
    export_fails(&mut m, NIF_UNANSWERED);
    answer(&mut m, GuardChoice::Overwrite);
    assert_eq!(export(&mut m), Ok(1));
    let e = m.edit.as_ref().unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), *e.patched);
}

/// Review Focus 1: an Overwrite answered for bytes that changed on disk since is not applied.
#[test]
fn an_overwrite_answer_for_older_bytes_does_not_write() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let p = exported(&d);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"junk").unwrap();
    answer(&mut m, GuardChoice::Overwrite);
    std::fs::write(&p, b"changed").unwrap();
    export_fails(&mut m, NIF_CHANGED_SINCE);
    assert_eq!(std::fs::read(&p).unwrap(), b"changed");
}

/// Note GP10, ruling E6-S2 (was: a file equal to the export when the rows were read is not foreign, and the write
/// found it foreign once a source change re-applied the ops): a present NIF the record does not name is foreign even
/// when its bytes equal the export's, so the row asks before anything is written, whatever the source does.
#[test]
fn a_file_that_turns_foreign_at_the_write_is_not_written() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let e = m.edit.as_ref().unwrap();
    let theirs = e.out.to_vec();
    let p = exported(&d);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, &theirs).unwrap();
    // the source's specular strength changes on disk: no conflict with the glossiness edit, but other bytes
    let (shape, shader) = lit_shape(e);
    let cur = e.model.lighting[&shader].lighting.params.specular_strength;
    let src = nif::edit::apply(
        &e.source,
        &[Op::SetField {
            at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
            field: Field::SpecularStrength,
            value: Value::F32((cur + 1.0).to_bits()),
            base: Value::F32(cur.to_bits()),
        }],
    )
    .unwrap()
    .bytes;
    std::fs::write(d.path().join("mods/A/meshes/x.nif"), &src).unwrap();
    assert_eq!(
        review_row(&m).foreign,
        Some(sha(&theirs)),
        "the row asks for the unrecorded file, equal bytes or not"
    );
    export_fails(&mut m, NIF_UNANSWERED);
    assert_eq!(std::fs::read(&p).unwrap(), theirs);
}

/// Note GD2: an answer counts only while the file has the hash it was given for: Keep for a file that is then
/// deleted no longer applies, and the export writes.
#[test]
fn a_keep_answer_for_a_deleted_file_no_longer_applies() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let p = exported(&d);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"junk").unwrap();
    answer(&mut m, GuardChoice::KeepTheirs);
    std::fs::remove_file(&p).unwrap();
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(std::fs::read(&p).unwrap(), *m.edit.as_ref().unwrap().out);
}

#[test]
fn conflicting_doc_blocks_export() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    // The source's own glossiness changes on disk to another value.
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let src = nif::model::read_model(&e.source).unwrap();
    let cur = src.lighting[&shader].lighting.params.glossiness;
    assert_ne!(cur, 7.0);
    let theirs = nif::edit::apply(
        &e.source,
        &[Op::SetField {
            at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
            field: Field::Glossiness,
            value: Value::F32(7.0f32.to_bits()),
            base: Value::F32(cur.to_bits()),
        }],
    )
    .unwrap()
    .bytes;
    assert_ne!(theirs, *e.source);
    std::fs::write(d.path().join("mods/A/meshes/x.nif"), &theirs).unwrap();
    export_fails(&mut m, "Resolve the conflicts first.");
    assert!(!exported(&d).exists());
    let e = m.edit.as_ref().unwrap();
    assert_eq!(*e.source, theirs);
    assert!(e.doc.has_conflicts());
}

#[test]
fn a_refused_edit_blocks_export() {
    let (d, mut m) = export_session();
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let set = e.model.lighting[&shader].texture_set.unwrap();
    let base = String::from_utf8_lossy(&e.model.texsets[&set].raw.slots[0]).into_owned();
    let op = Op::SetTexturePath {
        at: nif::edit::anchor_shape(&e.model, shape),
        slot: 0,
        path: "textures\\\u{4e2d}.dds".into(),
        base,
    };
    m.edit_push(vec![op.clone()], None);
    assert!(matches!(
        m.edit.as_ref().unwrap().outcomes[0],
        nif::edit::Outcome::Refused(_)
    ));
    export_fails(&mut m, "1 edit cannot be applied.");
    m.edit_push(vec![op], None);
    export_fails(&mut m, "2 edits cannot be applied.");
    assert!(!exported(&d).exists());
}

/// An edited session whose patched bytes do not scan. No edit makes such bytes (`apply` refuses a source that does
/// not add up, and the scan fails on nothing else), so the test seam sets them as `reapply` would (Note GP8).
fn unreadable_patch(m: &mut MeshesModel) {
    m.open_edit();
    gloss(m, 12.5);
    let e = m.edit.as_mut().unwrap();
    let mut bad = (*e.patched).clone();
    bad.truncate(bad.len() - 3);
    e.set_patched(bad);
}

#[test]
fn export_block_still_names_bytes_that_do_not_read_back() {
    let (_d, mut m) = export_session();
    unreadable_patch(&mut m);
    let why = m.edit.as_ref().unwrap().export_block().unwrap_or_default();
    assert!(
        why.starts_with("The written file would not read back: "),
        "{why}"
    );
}

#[test]
fn one_push_scans_the_patched_bytes_once() {
    let (_d, mut m) = export_session();
    m.open_edit();
    let n = scan_count();
    gloss(&mut m, 12.5);
    assert_eq!(scan_count() - n, 1);
}

#[test]
fn one_push_checks_the_export_block_once() {
    let (_d, mut m) = export_session();
    m.open_edit();
    assert!(!m.edit.as_ref().unwrap().check_exists);
    let n = block_check_count();
    gloss(&mut m, 12.5);
    assert_eq!(block_check_count() - n, 1);
}

/// Note GP8: turning "Check that files exist" off changes the warnings without a new `rev`: its rows still go.
#[test]
fn turning_the_file_check_off_drops_its_rows() {
    let (_d, mut m) = export_session();
    m.open_edit();
    let rows = |m: &MeshesModel| m.edit.as_ref().unwrap().problems.len();
    let n = rows(&m);
    m.set_edit_check_exists(true);
    assert!(rows(&m) > n, "a missing file is a row");
    m.set_edit_check_exists(false);
    assert_eq!(rows(&m), n);
}

#[test]
fn export_refuses_bytes_that_do_not_read_back() {
    let (d, mut m) = export_session();
    unreadable_patch(&mut m);
    export_fails(&mut m, ": The written file would not read back: ");
    assert!(!exported(&d).exists());
}

#[test]
fn an_unreadable_export_file_blocks_and_writes_nothing() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    std::fs::create_dir_all(exported(&d)).unwrap();
    export_fails(&mut m, ": Cannot read ");
    assert!(exported(&d).is_dir());
    let doc = load(&m.edit.as_ref().unwrap().draft_path).unwrap().unwrap();
    assert!(doc.export.sha256.is_none());
    assert!(
        !nif_doc(&export_root(&d)).exists(),
        "no record is written either"
    );
    assert_eq!(m.edit.as_ref().unwrap().doc.export.sha256, None);
}

/// The chip the export folder's records give a NIF (`pending_docs` walks `.sdc\nif-edits`), as a fresh start sees it.
fn badge_of(m: &MeshesModel, name: &str) -> Option<DocBadge> {
    m.pending_docs()
        .into_iter()
        .find(|(k, _)| k.ends_with(name))
        .map(|(_, b)| b)
}

fn scanned_badges(root: &Path) -> Vec<(String, DocBadge)> {
    pending_docs(root, ".sdc")
        .into_iter()
        .filter_map(|d| DocBadge::of(&d).map(|b| (d.source.data_path, b)))
        .collect()
}

/// The chip the session keeps current in memory (`doc_badges`): it follows the draft, which is not in the export folder.
fn chip_of(m: &MeshesModel, name: &str) -> Option<DocBadge> {
    m.doc_badges
        .iter()
        .find(|(k, _)| k.ends_with(name))
        .map(|(_, b)| *b)
}

#[test]
fn pending_list_and_chips() {
    let (d, mut m) = export_session();
    let y = m.nifs.iter().find(|n| n.path.ends_with("y.nif")).unwrap();
    m.select_nif(y.copy_id);
    m.open_edit();
    gloss(&mut m, 30.5);
    let x = m.nifs.iter().find(|n| n.path.ends_with("x.nif")).unwrap();
    m.select_nif(x.copy_id);
    m.open_edit();
    gloss(&mut m, 12.5);
    m.quick_export(); // the open one only
    assert_eq!(m.quick_export_result.take(), Some(Ok(1)));
    assert_eq!(badge_of(&m, "x.nif"), Some(DocBadge::Exported));
    assert_eq!(chip_of(&m, "y.nif"), Some(DocBadge::Pending));
    assert!(
        !tomls_under(&export_root(&d))
            .iter()
            .any(|p| p.ends_with("y.nif.sdc-nifedit.toml")),
        "Review E6: an edit not exported has no record in the export folder"
    );
    // A new session on the same store reads the chips from the records and the drafts, without a scan or an open edit.
    let mut fresh = MeshesModel::new(
        Some(d.path().join("scan.db")),
        MeshesSettings {
            instance: Some(d.path().to_path_buf()),
            profile: Some("Default".into()),
            folder: None,
        },
    );
    fresh.procs = sdc_gui::model::meshes::no_procs;
    fresh.activate_with(None);
    // the app sets the chosen export folder on its first frame (Note GD5)
    fresh.set_nif_export_root(Some(d.path().join("mods").join(EDIT_MOD)));
    let chips = |k: &str| {
        fresh
            .doc_badges
            .iter()
            .find(|(p, _)| p.ends_with(k))
            .map(|(_, b)| *b)
    };
    assert_eq!(chips("x.nif"), Some(DocBadge::Exported));
    assert_eq!(chips("y.nif"), Some(DocBadge::Pending));
    // Meshes UI T2: the column is locked on the shapes while Edit is open; the chips are in the NIF list.
    m.close_edit();
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label("Edited");
    h.get_by_label("Edit pending");
    assert!(h.query_by_label("Edit conflict").is_none());
}

#[test]
fn undo_after_export_makes_it_pending_again() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(badge_of(&m, "x.nif"), Some(DocBadge::Exported));
    assert!(m.undo_edit());
    let e = m.edit.as_ref().unwrap();
    assert!(e.doc.pending(), "the exported file still has the edit");
    assert!(
        e.doc.export.sha256.is_some(),
        "undo keeps the export record"
    );
    assert_eq!(chip_of(&m, "x.nif"), Some(DocBadge::Pending));
    let record = load(&nif_doc(&export_root(&d))).unwrap().unwrap();
    assert!(
        !record.pending(),
        "the record in the export folder is what the last export wrote"
    );
    // Our own file is replaced without asking.
    assert_eq!(export(&mut m), Ok(1));
    let e = m.edit.as_ref().unwrap();
    assert_eq!(std::fs::read(exported(&d)).unwrap(), *e.source);
}

/// The open session's source with its specular strength raised: an unrelated change that leaves the glossiness edit
/// applied and the block count the same.
fn changed_source(m: &MeshesModel) -> Vec<u8> {
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let cur = e.model.lighting[&shader].lighting.params.specular_strength;
    nif::edit::apply(
        &e.source,
        &[Op::SetField {
            at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
            field: Field::SpecularStrength,
            value: Value::F32((cur + 1.0).to_bits()),
            base: Value::F32(cur.to_bits()),
        }],
    )
    .unwrap()
    .bytes
}

/// Note GQ1: the exported file was built from the old source, so a source change makes the edit pending again.
#[test]
fn a_source_change_after_export_makes_it_pending_again() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(badge_of(&m, "x.nif"), Some(DocBadge::Exported));
    let src = changed_source(&m);
    let record = std::fs::read(nif_doc(&export_root(&d))).unwrap();
    // the export re-reads the source copy: the change is on disk too
    std::fs::write(d.path().join("mods/A/meshes/x.nif"), &src).unwrap();
    m.edit_with(|e| e.reload_source(src.clone()).unwrap());
    let e = m.edit.as_ref().unwrap();
    assert!(e.doc.ops.iter().all(|o| o.status == OpStatus::Applied));
    assert!(e.pending());
    assert!(e.doc.export.ops_hash.is_some(), "not None: the PGP warning");
    // ruling E6-A: the forced re-export is the session's (its chip), the record is what the last export wrote
    assert_eq!(chip_of(&m, "x.nif"), Some(DocBadge::Pending));
    assert_eq!(std::fs::read(nif_doc(&export_root(&d))).unwrap(), record);
    assert_eq!(export(&mut m), Ok(1));
    let e = m.edit.as_ref().unwrap();
    assert_eq!(*e.source, src);
    assert_eq!(std::fs::read(exported(&d)).unwrap(), *e.out);
    assert!(!e.pending(), "the export records a real hash again");
}

/// Review round 2 (B3 display, ruling E6-J): a draft from source S1 opened and exported against S2 is current: the
/// record names S2, so reopening (the draft still names S1) does not make it pending again.
#[test]
fn an_export_on_a_changed_source_is_current_after_a_reopen() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let src = changed_source(&m);
    m.close_edit();
    std::fs::write(d.path().join("mods/A/meshes/x.nif"), &src).unwrap();
    m.open_edit();
    assert_eq!(export(&mut m), Ok(1));
    assert!(!m.edit.as_ref().unwrap().pending(), "premise: exported");
    m.close_edit();
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    assert_eq!(*e.source, src);
    assert!(!e.pending(), "the record was exported from this source");
    assert_ne!(chip_of(&m, "x.nif"), Some(DocBadge::Pending));
}

/// Review round 2 (B3, ruling E6-J): an op that open re-anchors leaves the session unsaved, so Export saves the draft
/// (with the block it applies to now) before the NIF.
#[test]
fn an_op_reanchored_at_open_is_saved_by_the_export() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    m.close_edit();
    let mut doc = load(&autosave(&d)).unwrap().unwrap();
    let Op::SetField { at, .. } = &mut doc.ops[0].op else {
        panic!("{:?}", doc.ops[0].op)
    };
    let right = at.block;
    at.block = 9999; // the recorded index is gone: the one block of that role is found again
    save(&autosave(&d), &doc).unwrap();
    m.open_edit();
    assert_eq!(op_values(&m)[0].1, 12.5, "premise: the op applies");
    assert_eq!(export(&mut m), Ok(1));
    let Op::SetField { at, .. } = &load(&autosave(&d)).unwrap().unwrap().ops[0].op else {
        unreachable!()
    };
    assert_eq!(
        at.block, right,
        "the draft holds the block the NIF was written with"
    );
}

/// The same when the source changed while the edit was closed.
#[test]
fn reopening_an_exported_edit_with_a_changed_source_is_pending() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let src = changed_source(&m);
    m.close_edit();
    let record = std::fs::read(nif_doc(&export_root(&d))).unwrap();
    std::fs::write(d.path().join("mods/A/meshes/x.nif"), &src).unwrap();
    assert_eq!(
        badge_of(&m, "x.nif"),
        Some(DocBadge::Exported),
        "the closed NIF's disk chip reads the record"
    );
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    assert_eq!(*e.source, src);
    assert!(e.doc.ops.iter().all(|o| o.status == OpStatus::Applied));
    assert!(e.pending());
    assert!(e.doc.export.ops_hash.is_some(), "not None: the PGP warning");
    assert_eq!(chip_of(&m, "x.nif"), Some(DocBadge::Pending));
    // ruling E6-A: the open wrote nothing in the export folder; the record's source is what makes it pending
    assert_eq!(std::fs::read(nif_doc(&export_root(&d))).unwrap(), record);
    // closed again before any export: the next open works the forced re-export out again
    m.close_edit();
    assert_eq!(std::fs::read(nif_doc(&export_root(&d))).unwrap(), record);
    m.open_edit();
    assert!(m.edit.as_ref().unwrap().pending());
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(
        std::fs::read(exported(&d)).unwrap(),
        *m.edit.as_ref().unwrap().out
    );
}

/// Note GQ1: only an exported session is saved at open; a never-exported one keeps its document until the next save.
#[test]
fn reopening_a_never_exported_edit_with_a_changed_source_writes_no_document() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let doc = m.edit.as_ref().unwrap().draft_path.clone();
    let before = std::fs::read_to_string(&doc).unwrap();
    let src = changed_source(&m);
    m.close_edit();
    std::fs::write(d.path().join("mods/A/meshes/x.nif"), &src).unwrap();
    m.open_edit();
    assert_eq!(*m.edit.as_ref().unwrap().source, src);
    assert_eq!(
        std::fs::read_to_string(&doc).unwrap(),
        before,
        "no write at open"
    );
}

/// Review Focus 1: only a changed source forces the re-export.
#[test]
fn reopening_an_exported_edit_with_an_unchanged_source_is_not_pending() {
    let (_d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    m.close_edit();
    m.open_edit();
    assert!(!m.edit.as_ref().unwrap().pending());
    assert_eq!(badge_of(&m, "x.nif"), Some(DocBadge::Exported));
}

/// Note GD2: the footer keeps its status and destination lines; its button opens Review (the NIF edits export there,
/// with the textures) and writes nothing. The placement and Re-run lines are Review's and the worklist's now.
#[test]
fn the_footer_opens_review_and_writes_nothing() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let Op::SetField { at, .. } = &ops(&m)[0] else {
        unreachable!()
    };
    let revert = format!("Revert 1: {}: Glossiness", at.shape.as_deref().unwrap());
    let mut h = view(m);
    h.run_steps(3);
    h.get_by_label_contains(&writes_line(&d));
    h.get_by_label("Ready");
    assert!(h.query(export_nif()).is_none(), "no Export NIF button");
    assert!(
        h.query_by_label("Placement OK.").is_none(),
        "placement is on the Review row"
    );
    // Meshes UI T3: the pending list is closed while no row is red.
    assert!(h.query_by_label(&revert).is_none());
    h.get_by_label("Pending edits (1)").click();
    h.run_steps(3);
    h.get_by_role_and_label(AkRole::Button, &revert);
    assert!(!h.state().open_review_request);
    h.get(review_button()).click();
    h.run_steps(3);
    assert!(
        h.state().open_review_request,
        "Review… asks the app to open Review"
    );
    assert!(!exported(&d).exists(), "the click writes nothing");
}

/// Meshes UI T3: the retired Export NIF button (its name was its text); Note GD2 checks it is gone.
fn export_nif() -> egui_kittest::kittest::By<'static> {
    egui_kittest::kittest::By::new()
        .role(AkRole::Button)
        .label_contains("Export NIF")
}

/// Note GD2: the footer's Review… button.
fn review_button() -> egui_kittest::kittest::By<'static> {
    egui_kittest::kittest::By::new()
        .role(AkRole::Button)
        .label("Review…")
}

/// Meshes UI T3: the export block's destination line ("Writes … to …"), whole in its accessible name.
fn writes_line(d: &tempfile::TempDir) -> String {
    format!("Writes meshes\\x.nif to {}", exported(d).display())
}

/// A pending-list row (a label; its Revert button carries the same words).
fn row(text: &str) -> egui_kittest::kittest::By<'_> {
    egui_kittest::kittest::By::new()
        .role(AkRole::Label)
        .label_contains(text)
}

/// Meshes UI T3: a red row opens "Pending edits (N)" by itself, the block says why it is blocked, and the row is
/// named in words, not as a Rust field (`Slsf1`).
#[test]
fn a_red_row_opens_the_pending_list_and_rows_read_as_words() {
    let (_d, mut m) = export_session();
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let f1 = e.model.lighting[&shader].lighting.slsf1;
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    let set = e.model.lighting[&shader].texture_set.unwrap();
    let base = String::from_utf8_lossy(&e.model.texsets[&set].raw.slots[0]).into_owned();
    let on_shape = nif::edit::anchor_shape(&e.model, shape);
    m.edit_push(
        vec![Op::SetBits {
            at,
            field: Field::Slsf1,
            mask: 1 << 12,
            value: !f1 & (1 << 12),
            base: f1 & (1 << 12),
        }],
        None,
    );
    // A path outside Windows-1252 is refused: a red row.
    m.edit_push(
        vec![Op::SetTexturePath {
            at: on_shape,
            slot: 0,
            path: "textures\\\u{4e2d}.dds".into(),
            base,
        }],
        None,
    );
    let mut h = view(m);
    h.run_steps(3);
    h.get_by_label("Pending edits (2)");
    h.get_by_label("Blocked: 1 edit cannot be applied.");
    h.get(row(": Shader flags 1"));
    assert!(h.query_by_label_contains("Slsf1").is_none());
    h.get_by_label_contains(": Texture slot 1: ");
    // Closed by hand, Show opens it again.
    h.get_by_label("Pending edits (2)").click();
    h.run_steps(3);
    assert!(h.query(row(": Shader flags 1")).is_none());
    h.get_by_role_and_label(AkRole::Button, "Show pending edits")
        .click();
    h.run_steps(3);
    h.get(row(": Shader flags 1"));
}

/// A path a NIF can't hold: the row says why before the long path and in full, the field keeps the typed text with the
/// reason under it, and correcting it there replaces the refused edit.
#[test]
fn a_refused_path_stays_in_its_field_and_says_why() {
    let (_d, mut m) = export_session();
    m.open_edit();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(3);
    let bad = format!(
        "textures\\armor\\{}\\ża\u{142}oba.dds",
        "a_long_folder_name".repeat(4)
    );
    let field = "Diffuse path (slot 1)";
    let typed = |h: &mut Harness<'static, MeshesModel>, path: &str| {
        type_path(h, path);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
    };
    let shown = |h: &Harness<'static, MeshesModel>| {
        h.get_by_role_and_label(AkRole::TextInput, field).value()
    };
    typed(&mut h, &bad);
    let refused = |h: &Harness<'static, MeshesModel>| {
        let e = h.state().edit.as_ref().unwrap();
        e.outcomes
            .iter()
            .filter(|o| matches!(o, nif::edit::Outcome::Refused(_)))
            .count()
    };
    assert_eq!(refused(&h), 1);
    assert_eq!(shown(&h).as_deref(), Some(&*bad), "the typed text is kept");
    let row = h.get(row(": Texture slot 1: ")).rect();
    let text = support::painted_in(&h, row).replace('\n', "");
    let why = text.find('ż').expect("the character is named");
    assert!(why < text.find("textures").unwrap(), "{text}");
    assert!(
        !text.contains('…') && text.contains("oba.dds"),
        "cut: {text}"
    );
    assert!(!text.contains("\\\\"), "escaped: {text}");
    // Under the field, too.
    let at = h.get_by_role_and_label(AkRole::TextInput, field).rect();
    let below = h.get_by_label_contains("Not applied: ").rect();
    assert!(
        below.min.y >= at.max.y - 1.0 && below.min.y < at.max.y + 30.0,
        "{at:?} {below:?}"
    );
    // One letter fixed: the refused edit is gone, not left beside the new one.
    typed(&mut h, "textures\\armor\\zaloba.dds");
    assert_eq!(refused(&h), 0);
    assert_eq!(ops(h.state()).len(), 1);
    assert!(h.query_by_label_contains("Not applied: ").is_none());
    // The file's own path typed over a refused one takes the edit away.
    h.state_mut().undo_edit();
    h.state_mut().undo_edit();
    h.run_steps(3);
    assert_eq!((refused(&h), shown(&h).as_deref()), (1, Some(&*bad)));
    let e = h.state().edit.as_ref().unwrap();
    let set = e.model.lighting[&lit_shape(e).1].texture_set.unwrap();
    let own = nif::text::lossy(&e.model.texsets[&set].raw.slots[0]);
    typed(&mut h, &own);
    assert!(ops(h.state()).is_empty());
}

/// The width a drag of the edit panel leaves (Note KE1).
fn drag_edit_panel_to(ctx: &egui::Context, width: f32) {
    let id = sdc_gui::ui::panel_ids::chosen_width_id("meshes-edit");
    ctx.data_mut(|d| d.insert_persisted(id, width));
}

/// A refused path edit of `shape`'s slot 1.
fn refuse_path(m: &mut MeshesModel, shape: u32, path: &str) {
    let e = m.edit.as_ref().unwrap();
    let set = e.model.lighting[&e.model.shape(shape).unwrap().shader.unwrap()].texture_set;
    let base = nif::text::lossy(&e.model.texsets[&set.unwrap()].raw.slots[0]);
    let at = nif::edit::anchor_shape(&e.model, shape);
    let op = Op::SetTexturePath {
        at,
        slot: 0,
        path: path.into(),
        base,
    };
    m.edit_push(vec![op], None);
    let e = m.edit.as_ref().unwrap();
    assert!(
        matches!(e.outcomes.last(), Some(nif::edit::Outcome::Refused(_))),
        "{:?}",
        e.outcomes
    );
}

fn slot_1<'a>(h: &'a Harness<'static, MeshesModel>) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(AkRole::TextInput, "Diffuse path (slot 1)")
}

/// Two shapes with one texture set: what is typed for the one never reaches the other.
#[test]
fn a_refused_path_of_one_shape_does_not_reach_another_with_its_set() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    refuse_path(&mut m, a, "textures\\\u{142}.dds");
    let before = ops(&m);
    let mut h = view(m);
    h.run_steps(3);
    assert_eq!(slot_1(&h).value().as_deref(), Some("textures\\\u{142}.dds"));
    slot_1(&h).focus();
    h.run_steps(2);
    select(h.state_mut(), "B");
    h.run_steps(3);
    assert_eq!(ops(h.state()), before);
    assert_eq!(slot_1(&h).value().as_deref(), Some("textures\\a.dds"));
    assert!(h.query_by_label_contains("Not applied: ").is_none());
}

/// A new source with the shape in another block: the refused path is still that shape's.
#[test]
fn a_refused_path_follows_its_shape_to_another_block() {
    let file = |swap: bool| {
        let mut n = builder::Nif::new(100);
        let (a, b) = (n.string("A"), n.string("B"));
        let (x, y) = if swap { (b, a) } else { (a, b) };
        n.block("BSTriShape", one_tri(x, 2));
        n.block("BSTriShape", one_tri(y, 3));
        n.block("BSLightingShaderProperty", scenes::lsp(0, 4));
        n.block("BSLightingShaderProperty", scenes::lsp(0, 4));
        n.block("BSShaderTextureSet", scenes::texset(&["textures\\a.dds"]));
        n.bytes()
    };
    let mut m = direct(file(false));
    let a = select(&mut m, "A");
    refuse_path(&mut m, a, "textures\\\u{142}.dds");
    m.edit_with(|e| e.reload_source(file(true)).unwrap());
    let moved = select(&mut m, "A");
    assert_ne!(moved, a);
    let mut h = view(m);
    h.run_steps(3);
    assert_eq!(slot_1(&h).value().as_deref(), Some("textures\\\u{142}.dds"));
    type_path(&mut h, "textures\\l.dds");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(ops(h.state()).len(), 1);
    assert!(has_path(h.state(), "textures\\l.dds"));
}

/// The click that ends the typing may be a Revert: it acts on the row that was clicked, though the corrected path
/// took a row away before it.
#[test]
fn a_row_button_pressed_out_of_a_corrected_path_acts_on_its_own_row() {
    for (button, left) in [("Revert 1", 2), ("Revert 2", 1)] {
        let mut m = direct(scenes::shared_alpha_and_set());
        let a = select(&mut m, "A");
        refuse_path(&mut m, a, "textures\\\u{142}.dds");
        gloss(&mut m, 12.5);
        let mut h = view(m);
        h.run_steps(3);
        type_path(&mut h, "textures\\l.dds");
        let row = h.get_by(|n| {
            n.role() == AkRole::Button && n.label().is_some_and(|l| l.starts_with(button))
        });
        row.click();
        h.run_steps(4);
        assert!(has_path(h.state(), "textures\\l.dds"), "{button}");
        assert!(!has_path(h.state(), "textures\\\u{142}.dds"), "{button}");
        assert_eq!(ops(h.state()).len(), left, "{button}: {:?}", ops(h.state()));
    }
}

/// The edit panel, too, gets back what a narrow window took, by way of any width; at its default and dragged.
#[test]
fn a_narrowed_window_gives_the_edit_panel_its_width_back() {
    let (_d, m) = export_session();
    let mut m = m;
    m.open_edit();
    let mut h = view(m);
    h.run_steps(4);
    let rect = |h: &Harness<'static, MeshesModel>, id: &str| support::panel(&h.ctx, id);
    let sizes = |h: &mut Harness<'static, MeshesModel>, ws: &[f32]| {
        for w in ws {
            h.set_size(egui::vec2(*w, 900.0));
            h.run_steps(5);
        }
        [
            rect(h, "meshes-tree").width(),
            rect(h, "meshes-edit").width(),
        ]
    };
    let check = |h: &mut Harness<'static, MeshesModel>| {
        for w in [1000.0, 1100.0, 1400.0] {
            let straight = sizes(h, &[1400.0, w]);
            let detour = sizes(h, &[1400.0, 700.0, w]);
            let off = (straight[0] - detour[0])
                .abs()
                .max((straight[1] - detour[1]).abs());
            assert!(
                off < 1.0,
                "{w}: {straight:?} straight, {detour:?} by way of 700"
            );
        }
        sizes(h, &[1400.0])[1]
    };
    assert!((check(&mut h) - 380.0).abs() < 17.0);
    let r = rect(&h, "meshes-edit");
    let mouse = |h: &mut Harness<'static, MeshesModel>, x: f32, press: Option<bool>| {
        let pos = egui::pos2(x, r.center().y);
        h.event(egui::Event::PointerMoved(pos));
        if let Some(pressed) = press {
            h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
        h.run_steps(1);
    };
    mouse(&mut h, r.left(), None);
    mouse(&mut h, r.left(), Some(true));
    mouse(&mut h, r.left() - 100.0, None);
    mouse(&mut h, r.left() - 100.0, Some(false));
    h.run_steps(3);
    let dragged = check(&mut h);
    assert!((dragged - r.width() - 100.0).abs() < 12.0, "{dragged}");
}

/// Meshes UI T3: without an export folder Review… stays on. Note GH5: an untouched session reads the idle "No edits" line,
/// not a red block (an edit with no folder reads "Skipped until an export folder is chosen", pinned below).
#[test]
fn a_read_only_session_shows_the_no_export_folder_reason() {
    let m = direct(scenes::shared_alpha_and_set());
    let mut h = view(m);
    h.run_steps(3);
    h.get_by_label(NO_EDITS);
    assert!(h.query_by_label_contains("Blocked").is_none());
    // Note GD2: Review… stays on, so Review can show the reason on the NIF's row.
    assert!(!h.get(review_button()).accesskit_node().is_disabled());
}

// ---- v2 A19 review ----

/// Note GD2: the guard dialog is gone; a foreign file is answered on its Review row. After an unanswered export the
/// panel draws no dialog, and Enter writes nothing.
#[test]
fn a_foreign_file_opens_no_guard_dialog() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let p = exported(&d);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"theirs").unwrap();
    export_fails(&mut m, NIF_UNANSWERED);
    let mut h = view(m);
    h.run_steps(3);
    assert!(h
        .query_by_label("A file sdc did not write is already at this path.")
        .is_none());
    assert!(h
        .query_by_role_and_label(AkRole::Button, "Overwrite")
        .is_none());
    assert!(h
        .query_by_role_and_label(AkRole::Button, "Keep theirs")
        .is_none());
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(std::fs::read(&p).unwrap(), b"theirs");
}

#[test]
fn pending_walk_does_not_follow_directory_links() {
    let d = tempfile::tempdir().unwrap();
    let edits = d.path().join(".sdc").join("nif-edits");
    let sub = edits.join("meshes");
    std::fs::create_dir_all(&sub).unwrap();
    let mut doc = doc();
    doc.ops.push(DocOp {
        op: sample_op(),
        status: OpStatus::Applied,
    });
    save(&sub.join("x.nif.sdc-nifedit.toml"), &doc).unwrap();
    // A junction back to its own parent: a walk that follows it never ends (or lists the doc twice).
    let link = sub.join("loop");
    let ok = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&edits)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok && link.is_dir(), "the junction was made");
    let found = scanned_badges(d.path());
    assert_eq!(found, vec![("meshes/x.nif".to_string(), DocBadge::Pending)]);
    std::fs::remove_dir(&link).unwrap(); // the junction only, never its target
}

#[test]
fn a_path_typed_without_enter_is_committed_by_the_review_click() {
    let (d, mut m) = export_session();
    m.open_edit();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    gloss(&mut m, 12.5);
    let mut h = view(m);
    h.run_steps(3);
    let field = "Diffuse path (slot 1)";
    h.get_by_role_and_label(AkRole::TextInput, field).focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_role_and_label(AkRole::TextInput, field)
        .type_text("textures\\typed.dds");
    h.run_steps(1);
    // Note GD2: the click that leaves the field is Review…'s; the export is Review's (here, the model call it makes).
    h.get(review_button()).click();
    h.run_steps(4);
    assert!(h.state().open_review_request);
    assert_eq!(h.state_mut().export_nif_edits(), Ok(1));
    let bytes = std::fs::read(exported(&d)).expect("exported");
    let needle = b"textures\\typed.dds";
    assert!(
        bytes.windows(needle.len()).any(|w| w == needle),
        "the typed path is in the exported file"
    );
    let e = h.state().edit.as_ref().unwrap();
    assert!(!e.doc.pending(), "the export includes the typed edit");
}

/// Types `path` into slot 1 of the open edit, without Enter: the field keeps the focus.
fn type_path(h: &mut Harness<'static, MeshesModel>, path: &str) {
    let field = "Diffuse path (slot 1)";
    h.get_by_role_and_label(AkRole::TextInput, field).focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_role_and_label(AkRole::TextInput, field)
        .type_text(path);
    h.run_steps(1);
    assert!(
        !ops(h.state())
            .iter()
            .any(|o| matches!(o, Op::SetTexturePath { path: p, .. } if p == path)),
        "the path is not committed before the click"
    );
}

fn has_path(m: &MeshesModel, path: &str) -> bool {
    ops(m)
        .iter()
        .any(|o| matches!(o, Op::SetTexturePath { path: p, .. } if p == path))
}

/// Note HS15: a tab click ends the typing too; the old tab is drawn once more, so its field commits.
#[test]
fn a_path_typed_without_enter_survives_a_tab_click() {
    let (_d, mut m) = export_session();
    m.open_edit();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    gloss(&mut m, 12.5);
    let mut h = view(m);
    h.run_steps(3);
    type_path(&mut h, "textures\\typed.dds");
    h.get_by_label("Alpha tab").click();
    h.run_steps(4);
    assert!(
        has_path(h.state(), "textures\\typed.dds"),
        "{:?}",
        ops(h.state())
    );
}

/// Fix on a slot of a shared texture set changes the shape being edited, not the set's first owner.
#[test]
fn a_slot_fix_on_a_shared_set_is_for_the_selected_shape() {
    let mut m = direct(scenes::reversed_owners("Data\\textures\\a.dds"));
    select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(3);
    h.query_all_by_role(AkRole::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Fix slot 1: "))
        })
        .expect("the Fix button")
        .click();
    h.run_steps(3);
    let got = ops(h.state());
    let [Op::SetTexturePath { at, path, .. }] = &got[..] else {
        panic!("{got:?}")
    };
    assert_eq!(
        (at.shape.as_deref(), path.as_str()),
        (Some("A"), "textures\\a.dds")
    );
}

/// Note HS15: a click on another shape's card, or on Root, ends the typing too; the path goes to the shape it was
/// typed for.
#[test]
fn a_path_typed_without_enter_survives_a_click_on_another_card() {
    let mut lost = vec![];
    for root in [false, true] {
        let mut m = direct(scenes::reversed_owners("textures\\a.dds"));
        let shape = select(&mut m, "A");
        let other = shape_named(m.edit.as_ref().unwrap(), "B");
        let mut h = view(m);
        h.run_steps(3);
        type_path(&mut h, "textures\\typed.dds");
        if root {
            h.get_by_label("Root").click();
        } else {
            h.query_all_by_role(AkRole::Button)
                .find(|n| {
                    n.accesskit_node()
                        .label()
                        .is_some_and(|l| l.starts_with("Select shape") && l.ends_with(" B"))
                })
                .expect("B's header")
                .click();
        }
        h.run_steps(4);
        let e = h.state().edit.as_ref().unwrap();
        let want = if root {
            Selection::Root
        } else {
            Selection::Shape(other)
        };
        assert_eq!(e.selection, want, "the click still selects");
        let typed: Vec<u32> = ops(h.state())
            .iter()
            .filter_map(|o| match o {
                Op::SetTexturePath { at, path, .. } if path == "textures\\typed.dds" => {
                    Some(nif::edit::resolve(&e.model, at).unwrap().0)
                }
                _ => None,
            })
            .collect();
        if typed != [shape] {
            lost.push((root, typed));
        }
    }
    assert!(lost.is_empty(), "(on Root, committed for): {lost:?}");
}

/// L29: the window's close ends the typing too, in a path field and in a number box: the text is in the draft when the
/// window closes.
#[test]
fn a_value_typed_without_enter_survives_the_windows_close() {
    let (_t, _d, mut h) = review_app();
    let at = draft(h.state().model.root.as_deref().unwrap());
    let held = |h: &mut AppH| {
        let first = closes(h);
        h.run_steps(3);
        assert!(first || closes(h), "it closes once the text is taken");
    };
    let gloss_box = |h: &mut AppH| {
        h.query_all_by_label("Glossiness")
            .find(|n| n.accesskit_node().role() == AkRole::SpinButton)
            .expect("the Glossiness box")
            .focus();
        h.run_steps(2);
    };
    let e = h.state().meshes.edit.as_ref().unwrap();
    let (shape, _) = lit_shape(e);
    h.state_mut().meshes.select_edit(Selection::Shape(shape));
    h.run_steps(3);
    let field = "Diffuse path (slot 1)";
    h.get_by_role_and_label(AkRole::TextInput, field).focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_role_and_label(AkRole::TextInput, field)
        .type_text("textures\\typed.dds");
    h.run_steps(1);
    assert!(!has_path(&h.state().meshes, "textures\\typed.dds"));
    held(&mut h);
    assert!(
        has_path(&h.state().meshes, "textures\\typed.dds"),
        "the path"
    );
    gloss_box(&mut h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.query_all_by_label("Glossiness")
        .find(|n| n.accesskit_node().role() == AkRole::SpinButton)
        .expect("the Glossiness box")
        .type_text("61");
    h.run_steps(1);
    held(&mut h);
    let saved = load(&at).unwrap().unwrap().ops();
    assert!(
        saved.iter().any(|o| matches!(
            o,
            Op::SetField { value: Value::F32(v), .. } if *v == 61.0f32.to_bits()
        )),
        "the number: {saved:?}"
    );
}

/// Note HS15: a later control's click (here a flag's Fix) keeps the typed path as well as its own edit.
#[test]
fn a_path_typed_without_enter_survives_a_click_on_a_later_control() {
    let (_d, mut m) = export_session();
    m.open_edit();
    let (shape, shader) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    gloss(&mut m, 12.5);
    let e = m.edit.as_ref().unwrap();
    let lt = &e.model.lighting[&shader].lighting;
    assert_ne!(
        lt.shader_type, 5,
        "precondition: bit 21 is an error off Skin Tint"
    );
    let f1 = lt.slsf1;
    assert_eq!(f1 & (1 << 21), 0, "precondition: the skin tint flag is off");
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetBits {
            at,
            field: Field::Slsf1,
            mask: 1 << 21,
            value: 1 << 21,
            base: f1,
        }],
        None,
    );
    let mut h = view(m);
    h.run_steps(3);
    let clear = format!("Clear the flag: {SKIN_TINT} (Shader flags 1)");
    h.get_by_role_and_label(AkRole::Button, &clear)
        .scroll_to_me();
    h.run_steps(3);
    type_path(&mut h, "textures\\typed.dds");
    h.get_by_role_and_label(AkRole::Button, &clear).click();
    h.run_steps(4);
    let m = h.state();
    assert!(has_path(m, "textures\\typed.dds"), "{:?}", ops(m));
    assert!(
        ops(m).iter().any(|o| matches!(
            o,
            Op::SetBits { field: Field::Slsf1, mask, value: 0, .. } if *mask & (1 << 21) != 0
        )),
        "the flag's Fix is kept too: {:?}",
        ops(m)
    );
}

/// Note IW: a numeric field edited in the frame a flag's Fix is clicked is two edits in one frame; both apply.
#[test]
fn two_edits_in_one_frame_both_apply() {
    let (_d, mut m) = export_session();
    m.open_edit();
    let (shape, shader) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    let e = m.edit.as_ref().unwrap();
    let f1 = e.model.lighting[&shader].lighting.slsf1;
    assert_eq!(f1 & (1 << 21), 0, "precondition: the skin tint flag is off");
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetBits {
            at,
            field: Field::Slsf1,
            mask: 1 << 21,
            value: 1 << 21,
            base: f1,
        }],
        None,
    );
    let mut h = view(m);
    h.run_steps(3);
    let clear = format!("Clear the flag: {SKIN_TINT} (Shader flags 1)");
    h.get_by_role_and_label(AkRole::Button, &clear)
        .scroll_to_me();
    h.run_steps(3);
    gloss_and_fix_in_one_frame(&mut h, &[&clear]);
    let m = h.state();
    let at_gloss = |o: &Op| {
        matches!(
            o,
            Op::SetField { field: Field::Glossiness, value: Value::F32(b), .. } if *b == 77.5f32.to_bits()
        )
    };
    let at_clear = |o: &Op| {
        matches!(
            o,
            Op::SetBits { field: Field::Slsf1, mask, value: 0, .. } if *mask & (1 << 21) != 0
        )
    };
    let all = ops(m);
    let (g, c) = (all.iter().position(at_gloss), all.iter().position(at_clear));
    assert!(g.is_some() && c.is_some(), "both edits are kept: {all:?}");
    assert!(g < c, "widget order: Glossiness, then the Fix: {all:?}");
    assert!(!m.edit.as_ref().unwrap().doc.has_conflicts());
}

/// Types 77.5 into the focused-able Glossiness field and presses the buttons `clicks`, all in one frame.
fn gloss_and_fix_in_one_frame(h: &mut Harness<'static, MeshesModel>, clicks: &[&str]) {
    h.get_by_label("Glossiness").focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    // `Harness::step` runs one frame per queued event, so the events go straight into the frame's input: the typed
    // value commits on Enter in the frame the buttons are pressed (a pointer press would end the typing first).
    let mut events = vec![
        egui::Event::Text("77.5".into()),
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    for label in clicks {
        let (target_node, target_tree) = h
            .get_by_role_and_label(AkRole::Button, label)
            .accesskit_node()
            .locate();
        events.push(egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_node,
                target_tree,
                data: None,
            },
        ));
    }
    h.input_mut().events.extend(events);
    h.step();
    h.run_steps(4);
}

/// Note IW: a save retry by the frame's first edit finishes a waiting project switch; the frame's second edit and a
/// Revert click still land on the original draft, not on the destination's (which holds an op of its own).
#[test]
fn two_edits_in_one_frame_stay_in_one_session_across_a_switch() {
    let (d, mut m, p) = session_in_project("p", None);
    let q = project_folder(&d, "q");
    project_with_a_draft(&mut m, &q);
    m.set_project_root(Some(&p));
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(doc_values(&draft(&p)), [12.5], "premise: saved in P");
    let moved = d.path().join("moved");
    std::fs::rename(&p, &moved).unwrap();
    let blocker = d.path().join("nif-edits");
    std::fs::write(&blocker, b"no fallback here").unwrap();
    let (shape, shader) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    let e = m.edit.as_ref().unwrap();
    let f1 = e.model.lighting[&shader].lighting.slsf1;
    assert_eq!(f1 & (1 << 21), 0, "precondition: the skin tint flag is off");
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetBits {
            at,
            field: Field::Slsf1,
            mask: 1 << 21,
            value: 1 << 21,
            base: f1,
        }],
        None,
    );
    m.set_project_root(Some(&q));
    std::fs::rename(moved, &p).unwrap();
    std::fs::remove_file(blocker).unwrap();
    let mut h = view(m);
    h.run_steps(3);
    let clear = format!("Clear the flag: {SKIN_TINT} (Shader flags 1)");
    h.get_by_role_and_label(AkRole::Button, &clear)
        .scroll_to_me();
    h.run_steps(3);
    assert_eq!(h.state().edit.as_ref().unwrap().draft_path, draft(&p));
    h.get_by_label("Pending edits (2)").click();
    h.run_steps(3);
    let revert = format!("Revert 1: {}: Glossiness", "cylinder_1");
    gloss_and_fix_in_one_frame(&mut h, &[&clear, &revert]);
    let in_p = load(&draft(&p)).unwrap().unwrap().ops;
    assert!(
        !in_p.iter().any(|o| matches!(
            &o.op,
            Op::SetField { field: Field::Glossiness, value: Value::F32(b), .. } if *b == 12.5f32.to_bits()
        )),
        "the Revert took the original draft's first op: {in_p:?}"
    );
    assert!(
        in_p.iter().any(|o| matches!(
            &o.op,
            Op::SetBits {
                field: Field::Slsf1,
                value: 0,
                ..
            }
        )),
        "the Fix reached the original draft: {in_p:?}"
    );
    assert!(
        in_p.iter().any(|o| matches!(
            &o.op,
            Op::SetField { field: Field::Glossiness, value: Value::F32(b), .. } if *b == 77.5f32.to_bits()
        )),
        "the typed value reached the original draft: {in_p:?}"
    );
    // the destination's session is open (the switch finished) and keeps its own op, nothing of the frame's
    let m = h.state();
    assert_eq!(m.edit.as_ref().unwrap().draft_path, draft(&q));
    assert_eq!(doc_values(&draft(&q)), [7.5], "the destination's draft");
    assert_eq!(op_values(m), [(20.0, 7.5)], "the destination's session");
}

/// Note IW: Take source and Revert in one frame each remove an op by the index the panel drew; the first removal must
/// not shift the second (three ops [A, B, C], A conflicting: Take source on A and Revert on B leave exactly [C]).
#[test]
fn take_source_and_revert_in_one_frame_remove_the_rows_they_name() {
    let (d, mut m) = export_session();
    m.open_edit();
    let (shape, shader) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    gloss(&mut m, 12.5);
    let e = m.edit.as_ref().unwrap();
    let lt = &e.model.lighting[&shader].lighting;
    let (spec, emis) = (lt.params.specular_strength, lt.params.emissive_multiple);
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    let b = Op::SetField {
        at: at.clone(),
        field: Field::SpecularStrength,
        value: Value::F32(3.5f32.to_bits()),
        base: Value::F32(spec.to_bits()),
    };
    let c = Op::SetField {
        at,
        field: Field::EmissiveMultiple,
        value: Value::F32(2.5f32.to_bits()),
        base: Value::F32(emis.to_bits()),
    };
    m.edit_push(vec![b], None);
    m.edit_push(vec![c.clone()], None);
    // the source's own glossiness changes on disk: A conflicts
    let e = m.edit.as_ref().unwrap();
    let cur = nif::model::read_model(&e.source).unwrap().lighting[&shader]
        .lighting
        .params
        .glossiness;
    let theirs = nif::edit::apply(
        &e.source,
        &[Op::SetField {
            at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
            field: Field::Glossiness,
            value: Value::F32(7.0f32.to_bits()),
            base: Value::F32(cur.to_bits()),
        }],
    )
    .unwrap()
    .bytes;
    std::fs::write(d.path().join("mods/A/meshes/x.nif"), &theirs).unwrap();
    let r = export(&mut m);
    assert!(m.edit.as_ref().unwrap().doc.has_conflicts(), "{r:?}");
    assert_eq!(ops(&m).len(), 3);
    let mut h = view(m);
    h.run_steps(3);
    // a conflict row opens the pending list by itself (Meshes UI T3)
    let clicks: Vec<_> = ["Take source 1: ", "Revert 2: "]
        .into_iter()
        .map(|l| {
            let button = egui_kittest::kittest::By::new()
                .role(AkRole::Button)
                .label_contains(l);
            let (target_node, target_tree) = h.get(button).accesskit_node().locate();
            egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_node,
                target_tree,
                data: None,
            })
        })
        .collect();
    h.input_mut().events.extend(clicks);
    h.step();
    h.run_steps(3);
    assert_eq!(ops(h.state()), [c], "only C is left");
}

/// Note HS15 (pin: it passed before the fix too, and fails if the `same_slot` drop is removed): the same slot's Fix
/// clicked while a path is typed is dropped (the typed path wins), never a Conflict.
#[test]
fn a_same_slot_fix_while_a_path_is_typed_is_dropped() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let e = m.edit.as_ref().unwrap();
    let set = e.model.lighting[&e.model.shape(a).unwrap().shader.unwrap()]
        .texture_set
        .unwrap();
    let base = String::from_utf8_lossy(&e.model.texsets[&set].raw.slots[0]).into_owned();
    let at = nif::edit::anchor_shape(&e.model, a);
    m.edit_push(
        vec![Op::SetTexturePath {
            at,
            slot: 0,
            path: r"C:\Game\Data\textures\a.dds".into(),
            base,
        }],
        None,
    );
    let mut h = view(m);
    h.run_steps(2);
    type_path(&mut h, "textures\\typed.dds");
    h.get(
        egui_kittest::kittest::By::new()
            .role(AkRole::Button)
            .label_contains("Fix slot 1: "),
    )
    .click();
    h.run_steps(4);
    let m = h.state();
    assert!(has_path(m, "textures\\typed.dds"), "{:?}", ops(m));
    let slot0 = ops(m)
        .iter()
        .filter(|o| matches!(o, Op::SetTexturePath { slot: 0, .. }))
        .count();
    assert_eq!(
        slot0,
        2,
        "the setup edit and the typed path only: {:?}",
        ops(m)
    );
    assert!(!m.edit.as_ref().unwrap().doc.has_conflicts());
}

// ---- v2 A20: the shared Undo / Redo act on the NIF history while an edit is open in the Meshes view ----

/// One app-data redirect for every `SdcApp` test of this binary (as meshes_header.rs): the variables are process-wide,
/// so a test's own temp dir could be deleted under another test.
fn app_data() {
    static D: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    D.get_or_init(|| {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("appdata");
        std::fs::create_dir_all(&a).unwrap();
        std::env::set_var("LOCALAPPDATA", &a);
        std::env::set_var("APPDATA", &a);
        d
    });
}

type AppH = Harness<'static, sdc_gui::app::SdcApp>;

/// The app in the Meshes view with a Textures history step and an open NIF edit with `ops` NIF undo steps.
fn both_histories(ops: usize) -> (tempfile::TempDir, tempfile::TempDir, AppH) {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::pbr_opened(&t.path().join("mod"));
    assert!(model.can_undo() && !model.can_redo());
    let (d, h) = in_the_meshes_view(model, ops);
    (t, d, h)
}

fn in_the_meshes_view(model: sdc_gui::model::AppModel, ops: usize) -> (tempfile::TempDir, AppH) {
    in_the_meshes_view_sized(model, ops, egui::vec2(1400.0, 900.0))
}

fn in_the_meshes_view_sized(
    model: sdc_gui::model::AppModel,
    ops: usize,
    size: egui::Vec2,
) -> (tempfile::TempDir, AppH) {
    let (d, mut h) = in_the_meshes_view_steps(model, ops, size);
    h.run_steps(4);
    (d, h)
}

/// As `in_the_meshes_view_sized`, but no frame has run since the Meshes view was switched on.
fn in_the_meshes_view_steps(
    model: sdc_gui::model::AppModel,
    ops: usize,
    size: egui::Vec2,
) -> (tempfile::TempDir, AppH) {
    let d = files(false);
    let mut app = sdc_gui::app::SdcApp::new(model);
    app.meshes.procs = sdc_gui::model::meshes::no_procs;
    app.meshes.store_path = Some(d.path().join("scan.db"));
    scan_and_select(&mut app.meshes, d.path());
    // As the app's first frame sets it: the edit opens in the Textures export folder (Note CI29).
    let root = app.model.nif_export_root();
    app.meshes.set_nif_export_root(root);
    app.meshes.open_edit();
    assert_eq!(app.meshes.error, None);
    for i in 0..ops {
        tick(&mut app.meshes, 40.5 + i as f32);
        app.meshes.edit.as_mut().unwrap().flush();
    }
    let mut frame = eframe::Frame::_new_kittest();
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(size)
        .build_ui_state(
            move |ui, app: &mut sdc_gui::app::SdcApp| eframe::App::ui(app, ui, &mut frame),
            app,
        );
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    (d, h)
}

/// Beyond the brief's list: with no Textures history, Ctrl+Z and the header still undo the NIF step.
#[test]
fn ctrl_z_undoes_a_nif_edit_with_an_empty_textures_history() {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    assert!(!model.can_undo());
    let (_d, mut h) = in_the_meshes_view(model, 2);
    assert!(!support::header_undo(&h, "Undo")
        .accesskit_node()
        .is_disabled());
    press(&mut h, egui::Modifiers::COMMAND, egui::Key::Z);
    assert_eq!(nif(&h), (1, true));
    support::header_undo(&h, "Undo").click();
    h.run_steps(4);
    assert_eq!(nif(&h), (0, true));
    assert!(!h.state().model.can_undo() && !h.state().model.can_redo());
}

/// (NIF ops, NIF can redo).
fn nif(h: &AppH) -> (usize, bool) {
    let e = h.state().meshes.edit.as_ref().unwrap();
    (e.doc.ops.len(), e.history.can_redo())
}

/// (can undo, can redo, the undo label) of the Textures history.
fn textures(h: &AppH) -> (bool, bool, Option<String>) {
    let m = &h.state().model;
    (m.can_undo(), m.can_redo(), m.undo_label().map(String::from))
}

fn press(h: &mut AppH, mods: egui::Modifiers, key: egui::Key) {
    h.key_press_modifiers(mods, key);
    h.run_steps(4);
}

/// Closes the edit: the shared Undo / Redo go back to the Textures history.
fn close(h: &mut AppH) {
    h.state_mut().meshes.close_edit();
    h.run_steps(4);
}

#[test]
fn header_undo_follows_the_nif_history_while_editing() {
    let (_t, _d, mut h) = both_histories(1);
    let tex = textures(&h);
    support::header_undo(&h, "Undo").click();
    h.run_steps(4);
    assert_eq!(nif(&h), (0, true), "the NIF op is undone");
    assert_eq!(textures(&h), tex, "the Textures history is untouched");
    support::header_undo(&h, "Redo").click();
    h.run_steps(4);
    assert_eq!(nif(&h), (1, false));
    assert_eq!(textures(&h), tex);
    close(&mut h);
    support::header_undo(&h, "Undo").click();
    h.run_steps(4);
    assert!(
        h.state().model.can_redo(),
        "without an edit Undo is the Textures one"
    );
}

#[test]
fn ctrl_z_and_ctrl_y_follow_the_nif_history_while_editing() {
    use egui::{Key, Modifiers};
    let (_t, _d, mut h) = both_histories(2);
    let tex = textures(&h);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(nif(&h), (1, true));
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(nif(&h), (0, true));
    press(&mut h, Modifiers::COMMAND, Key::Y);
    assert_eq!(nif(&h), (1, true));
    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(nif(&h), (2, false));
    assert_eq!(textures(&h), tex, "the Textures history is untouched");
    close(&mut h);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert!(
        h.state().model.can_redo(),
        "without an edit Ctrl+Z is the Textures one"
    );
}

/// Ctrl+K, "Undo", Enter.
fn palette_undo(h: &mut AppH) {
    press(h, egui::Modifiers::COMMAND, egui::Key::K);
    h.event(egui::Event::Text("Undo".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(
        h.state().model.nav.palette.is_none(),
        "the palette ran a pick"
    );
}

#[test]
fn the_palette_undo_follows_the_nif_history_while_editing() {
    let (_t, _d, mut h) = both_histories(1);
    let tex = textures(&h);
    palette_undo(&mut h);
    assert!(
        sdc_gui::ui::header::meshes_view_active(&h.ctx),
        "the pick was the action, not a texture"
    );
    assert_eq!(nif(&h), (0, true));
    assert_eq!(textures(&h), tex);
    close(&mut h);
    palette_undo(&mut h);
    assert!(h.state().model.can_redo());
}

#[test]
fn header_undo_enabled_state_and_hover_follow_the_nif_history() {
    let (_t, _d, mut h) = both_histories(0);
    assert!(
        support::header_undo(&h, "Undo")
            .accesskit_node()
            .is_disabled(),
        "no NIF step to undo, though the Textures history has one"
    );
    support::header_undo(&h, "Undo").hover();
    h.run_steps(30);
    // Note FC12: the hover and the button name the NIF history.
    h.get_by_label("Nothing to undo in the NIF edit history");
    tick(&mut h.state_mut().meshes, 40.5);
    h.state_mut().meshes.edit.as_mut().unwrap().flush();
    h.run_steps(4);
    assert!(!support::header_undo(&h, "Undo")
        .accesskit_node()
        .is_disabled());
    assert!(support::header_undo(&h, "Redo")
        .accesskit_node()
        .is_disabled());
    support::header_undo(&h, "Undo").hover();
    h.run_steps(30);
    h.get_by_label_contains("(Ctrl+Z). Acts on the NIF edit history");
    support::header_undo(&h, "Undo").click();
    h.run_steps(4);
    support::header_undo(&h, "Redo").hover();
    h.run_steps(30);
    h.get_by_label_contains("Shift+Z). Acts on the NIF edit history");
}

#[test]
fn overlay_history_commands_leave_the_hidden_nif_edit_alone() {
    let (_t, _d, mut h) = both_histories(1);
    h.get_by_label("Settings…").click();
    h.run_steps(4);
    h.get_by_label("Back to meshes");
    let tex = textures(&h);
    support::header_undo(&h, "Undo").click();
    h.run_steps(4);
    assert!(
        h.state().model.can_redo(),
        "the overlay header undoes Textures"
    );
    press(&mut h, egui::Modifiers::COMMAND, egui::Key::Y);
    assert_eq!(textures(&h), tex, "the overlay shortcut redoes Textures");
    palette_undo(&mut h);
    assert!(
        h.state().model.can_redo(),
        "the overlay palette undoes Textures"
    );
    support::header_undo(&h, "Redo").click();
    h.run_steps(4);
    assert_eq!(textures(&h), tex);
    press(&mut h, egui::Modifiers::COMMAND, egui::Key::Z);
    assert!(h.state().model.can_redo());
    h.get_by_label("Back to meshes").click();
    h.run_steps(4);
    assert!(!h.state().model.centre_over_meshes);
    assert_eq!(
        nif(&h),
        (1, false),
        "Back must never apply a queued NIF undo"
    );
}

/// Review: in the Textures view the header Undo and Ctrl+Z act on Textures although a NIF edit is open.
#[test]
fn the_textures_view_undoes_textures_with_a_nif_edit_open() {
    let (_t, _d, mut h) = both_histories(1);
    sdc_gui::ui::header::set_meshes_view(&h.ctx, false);
    h.run_steps(4);
    support::header_undo(&h, "Undo").click();
    h.run_steps(4);
    assert!(h.state().model.can_redo(), "the header undid Textures");
    assert_eq!(nif(&h), (1, false), "the NIF history is untouched");
    h.state_mut().model.redo();
    h.run_steps(4);
    assert!(!h.state().model.can_redo());
    press(&mut h, egui::Modifiers::COMMAND, egui::Key::Z);
    assert!(h.state().model.can_redo(), "Ctrl+Z undid Textures");
    assert_eq!(nif(&h), (1, false));
}

#[test]
fn ctrl_z_does_nothing_in_a_text_field_a_popup_or_a_dialog() {
    use egui::{Key, Modifiers};
    let (_t, _d, mut h) = both_histories(1);
    // Meshes UI T2: with Edit open the mod filter is hidden (Shapes locked): a texture path field instead.
    let (shape, _) = lit_shape(h.state().meshes.edit.as_ref().unwrap());
    h.state_mut().meshes.select_edit(Selection::Shape(shape));
    h.run_steps(2);
    let tex = textures(&h);
    // A focused text field.
    h.query_all_by_role(AkRole::TextInput)
        .next()
        .expect("a text field")
        .focus();
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(nif(&h), (1, false), "not with a text field focused");
    assert_eq!(textures(&h), tex);
    h.key_press(Key::Escape);
    h.run_steps(4);
    // An open popup (the header's Open menu).
    support::header_undo(&h, "Open").click();
    h.run_steps(4);
    assert!(egui::Popup::is_any_open(&h.ctx), "the menu is open");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(nif(&h), (1, false), "not with a popup open");
    assert_eq!(textures(&h), tex);
    h.key_press(Key::Escape);
    h.run_steps(4);
    // A shared dialog.
    h.state_mut().model.dialog = Some(sdc_gui::model::Dialog::Error("x".into()));
    h.run_steps(4);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(nif(&h), (1, false), "not with a dialog open");
    assert_eq!(textures(&h), tex);
    // The guard: with nothing in the way, Ctrl+Z undoes the NIF step.
    h.state_mut().model.dialog = None;
    h.run_steps(4);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(nif(&h), (0, true));
    assert_eq!(textures(&h), tex);
}

/// Sets `mask` bits of SLSF2 on shape A's shader (the edit panel redraws on the next run).
fn set_slsf2(h: &mut Harness<'static, MeshesModel>, a: u32, mask: u32) {
    let m = h.state_mut();
    let e = m.edit.as_ref().unwrap();
    let at = nif::edit::anchor_role(&e.model, Some(a), Role::Shader).unwrap();
    let shader = e.model.shape(a).unwrap().shader.unwrap();
    let base = e.model.lighting[&shader].lighting.slsf2;
    m.edit_push(
        vec![Op::SetBits {
            at,
            field: Field::Slsf2,
            mask,
            value: mask,
            base,
        }],
        None,
    );
    h.run_steps(2);
}

#[test]
fn pbr_shape_labels_slsf2_bits_and_non_pbr_does_not() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    open_flags(&mut h); // Meshes UI T6: the flag lists start closed
    assert!(h.query_all_by_label_contains("PBR:").next().is_none());
    set_slsf2(&mut h, a, (1 << 23) | (1 << 24) | (1 << 25));
    h.get_by_label("PBR: Two-layer coat");
    h.get_by_label("PBR: Inner-layer parallax");
    // The checkbox keeps its name and adds the PBR meaning.
    h.get_by_role_and_label(
        egui::accesskit::Role::CheckBox,
        "Multi_Layer_Parallax (PBR: Two-layer coat)",
    );
}

#[test]
fn slsf2_warning_shows_under_the_flags() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    open_flags(&mut h); // Meshes UI T6: the flag lists start closed
    set_slsf2(&mut h, a, 1 << 12);
    h.get_by_label("Fit_Slope (SLSF2 12) does nothing without the PBR flag.");
}

// ---- v2 P14 (owner, 2026-10-20): the NIF export follows the Textures export folder ----

/// `files_with(false, modlist)` with `mods\MyOut` made before the scan (so a listed MyOut gets its mod row); scanned,
/// x.nif selected, the export root set to `root(instance)`.
fn session_into(
    modlist: &str,
    root: impl Fn(&Path) -> std::path::PathBuf,
) -> (tempfile::TempDir, MeshesModel) {
    let d = files_with(false, modlist);
    std::fs::create_dir_all(d.path().join("mods").join("MyOut")).unwrap();
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    m.set_nif_export_root(Some(root(d.path())));
    (d, m)
}

fn nif_doc(root: &Path) -> std::path::PathBuf {
    root.join(r".sdc\nif-edits\meshes\x.nif.sdc-nifedit.toml")
}

#[test]
fn export_goes_to_the_textures_export_folder_and_checks_that_mod() {
    let (d, mut m) = session_into("+PGP\n+MyOut\n+A\n", |r| r.join(r"mods\MyOut"));
    let out = d.path().join(r"mods\MyOut");
    m.open_edit();
    assert_eq!(m.error, None);
    assert_eq!(m.edit.as_ref().unwrap().placement, Some(Placement::Ok));
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    assert!(out.join(r"meshes\x.nif").is_file());
    assert!(nif_doc(&out).is_file());
    assert!(!d.path().join("mods").join(EDIT_MOD).exists());
    assert_eq!(badge_of(&m, "x.nif"), Some(DocBadge::Exported));
}

#[test]
fn placement_names_the_export_folder_mod() {
    let (_d, mut m) = session_into("+PGP\n+A\n+MyOut\n", |r| r.join(r"mods\MyOut"));
    m.open_edit();
    let p = m.edit.as_ref().unwrap().placement.clone().unwrap();
    assert_eq!(p, Placement::Below("A".into()));
    assert_eq!(
        p.text("MyOut"),
        "The edit mod loses to A. Drag 'MyOut' below A in MO2."
    );
}

/// Where a session with no project open saves its draft (Review E6; Note GD5 (c)):
/// `<scan.db's folder>\nif-edits\<hash>.toml`. The export folder plays no part.
fn autosave(d: &tempfile::TempDir) -> std::path::PathBuf {
    d.path()
        .join("nif-edits")
        .join(format!("{}.toml", sha256_hex(b"meshes\\x.nif")))
}

// ---- Review E6: the draft lives with the project, the export folder keeps only a record ----

/// Where a session in `project` saves its draft of `meshes\x.nif`.
fn draft(p: &Path) -> std::path::PathBuf {
    p.join(r"_sdc\nif-edits\meshes\x.nif.sdc-nifedit.toml")
}

/// `export_session`'s export folder (`mods\sdc NIF Edits`).
fn export_root(d: &tempfile::TempDir) -> std::path::PathBuf {
    d.path().join("mods").join(EDIT_MOD)
}

/// A folder `name` in the session's temp dir, made.
fn project_folder(d: &tempfile::TempDir, name: &str) -> std::path::PathBuf {
    let p = d.path().join(name);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// `export_session` with the project `name` opened (a folder in its temp dir) and `export` chosen as the export
/// folder (None: `mods\sdc NIF Edits`, as every session of this binary has).
fn session_in_project(
    name: &str,
    export: Option<&Path>,
) -> (tempfile::TempDir, MeshesModel, std::path::PathBuf) {
    let (d, mut m) = export_session();
    if let Some(e) = export {
        m.set_nif_export_root(Some(e.to_path_buf()));
    }
    let p = project_folder(&d, name);
    m.set_project_root(Some(&p));
    (d, m, p)
}

/// Every `*.toml` under `dir`, oldest name first.
fn tomls_under(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for f in rd {
        let p = f.unwrap().path();
        if p.is_dir() {
            out.extend(tomls_under(&p));
        } else if p.extension().is_some_and(|x| x == "toml") {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// The values the document's ops set, as `op_values` reads them from a session.
fn doc_values(p: &Path) -> Vec<f32> {
    load(p)
        .unwrap()
        .unwrap_or_else(|| panic!("{} holds no document", p.display()))
        .ops
        .iter()
        .map(|d| match &d.op {
            Op::SetField {
                value: Value::F32(v),
                ..
            } => f32::from_bits(*v),
            o => panic!("{o:?}"),
        })
        .collect()
}

/// Project B with its own draft of `meshes\x.nif` (one op, 7.5), made by a session of its own that is then closed.
/// The model is left with project B open and no session.
fn project_with_a_draft(m: &mut MeshesModel, b: &Path) -> Vec<u8> {
    m.set_project_root(Some(b));
    m.open_edit();
    gloss(m, 7.5);
    m.close_edit();
    assert!(draft(b).exists(), "B holds its own draft");
    std::fs::read(draft(b)).unwrap()
}

/// The kept autosave of the NIF's draft `id`.
fn kept(d: &tempfile::TempDir, id: &str) -> std::path::PathBuf {
    kept_autosave_path(d.path(), "meshes\\x.nif", id)
}

/// The id the draft in `p` carries.
fn id_of(p: &Path) -> String {
    load(&draft(p))
        .unwrap()
        .unwrap()
        .id
        .expect("a saved draft has its id")
}

fn export_review(d: &tempfile::TempDir) -> sdc_gui::model::AppModel {
    app_data();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(export_root(d)),
        ..Default::default()
    };
    sdc_gui::model::AppModel::new(settings, None, support::session())
}

#[test]
fn the_record_names_its_draft_by_id_not_by_path() {
    let (d, mut m, p) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let rec = nif_doc(&export_root(&d));
    let id = id_of(&p);
    assert!(valid_id(&id));
    assert_eq!(load(&rec).unwrap().unwrap().export.owner, Some(id));
    let text = std::fs::read_to_string(rec).unwrap().replace(r"\\", r"\");
    assert!(!text.contains(p.to_str().unwrap()));
}

#[test]
fn the_owner_survives_the_autosave_moving_into_a_project() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let id = load(&autosave(&d)).unwrap().unwrap().id.unwrap();
    let p = project_folder(&d, "p");
    m.set_project_root(Some(&p));
    assert_eq!(id_of(&p), id, "the autosave's id moves with its ops");
    gloss(&mut m, 13.5);
    assert_eq!(review_row(&m).foreign, None);
    assert_eq!(export(&mut m), Ok(1));
    let rec = load(&nif_doc(&export_root(&d))).unwrap().unwrap();
    assert_eq!(rec.export.owner, Some(id));
    assert_eq!(
        rec.export.sha256,
        Some(sha256_hex(&std::fs::read(exported(&d)).unwrap()))
    );
}

#[test]
fn a_carry_checks_the_kept_autosave_for_the_incoming_id() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let plain = autosave(&d);
    let before = std::fs::read(&plain).unwrap();
    let doc = load(&plain).unwrap().unwrap();
    let k = kept(&d, doc.id.as_deref().unwrap());
    save(&k, &with_value(doc, 8.5)).unwrap();
    ahead(&k, 3600);
    let p = project_folder(&d, "p");
    m.set_project_root(Some(&p));
    assert!(
        !draft(&p).exists(),
        "carry created a draft behind the newer kept autosave"
    );
    assert_eq!(std::fs::read(&plain).unwrap(), before);
    assert_eq!(doc_values(&k), [8.5]);
    assert!(review_row(&m).blocked.unwrap().contains("autosave"));
}

#[test]
fn a_retried_carry_checks_the_kept_autosave_before_saving() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    m.open_edit();
    gloss(&mut m, 12.5);
    let plain = autosave(&d);
    let before = std::fs::read(&plain).unwrap();
    let doc = load(&plain).unwrap().unwrap();
    let k = kept(&d, doc.id.as_deref().unwrap());
    std::fs::write(p.join("_sdc"), b"blocked").unwrap();
    m.set_project_root(Some(&p));
    assert!(review_row(&m).blocked.is_some());
    std::fs::remove_file(p.join("_sdc")).unwrap();
    save(&k, &with_value(doc, 8.5)).unwrap();
    ahead(&k, 3600);
    gloss(&mut m, 13.5);
    assert!(
        !draft(&p).exists(),
        "the retry wrote behind a new kept autosave"
    );
    assert_eq!(std::fs::read(&plain).unwrap(), before);
    assert_eq!(doc_values(&k), [8.5]);
    assert!(review_row(&m).blocked.is_some());
}

#[test]
fn the_owner_survives_a_renamed_project_folder() {
    let (d, mut m, p) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let id = id_of(&p);
    let p2 = d.path().join("renamed");
    std::fs::rename(&p, &p2).unwrap();
    m.set_project_root(Some(&p2));
    assert!(!p.exists());
    assert_eq!(id_of(&p2), id);
    gloss(&mut m, 13.5);
    assert_eq!(review_row(&m).foreign, None);
    assert_eq!(export(&mut m), Ok(1));
    let rec = load(&nif_doc(&export_root(&d))).unwrap().unwrap();
    assert_eq!(rec.export.owner, Some(id));
    assert_eq!(
        rec.export.sha256,
        Some(sha256_hex(&std::fs::read(exported(&d)).unwrap()))
    );
}

#[test]
fn a_legacy_draft_exported_with_no_new_edit_is_listed_and_saved_first() {
    use sdc_gui::model::review::NIF_DRAFT_HOVER;
    let (d, mut m, p) = saved_in_p();
    m.close_edit();
    let path = draft(&p);
    let mut old = load(&path).unwrap().unwrap();
    old.id = None;
    save(&path, &old).unwrap();
    m.open_edit();
    let mut model = export_review(&d);
    model.set_nif_review_rows(m.nif_review_rows());
    assert!(
        model
            .review_writes()
            .also_updated
            .iter()
            .any(|w| w.path == path && w.hover == NIF_DRAFT_HOVER),
        "Review lists the legacy draft before Export assigns its id"
    );
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(
        load(&nif_doc(&export_root(&d)))
            .unwrap()
            .unwrap()
            .export
            .owner,
        Some(id_of(&p))
    );
}

#[test]
fn a_failed_pre_record_write_stops_before_the_nif() {
    let (d, mut m, _p) = saved_in_p();
    std::fs::write(export_root(&d).join(".sdc"), b"plain file").unwrap();
    let why = export(&mut m).unwrap_err();
    assert!(
        !exported(&d).exists(),
        "a failed pre-record wrote the NIF: {why}"
    );
    assert!(why.contains("x.nif"), "{why}");
    assert!(m.edit.as_ref().unwrap().pending());
}

#[test]
fn a_failed_record_write_after_the_nif_leaves_the_pre_record() {
    let (d, mut m, p) = saved_in_p();
    let e = d.path().join(r"mods\MyOut");
    m.set_nif_export_root(Some(e.clone()));
    let copies = [copy_at(&e, "out", 9)];
    let source = || pick_source(&copies, Path::new(r"C:\elsewhere"), "meshes/x.nif");
    assert!(source().is_some());
    m.fail_record_write_after_nif_for_test();
    export_fails(&mut m, "is in place, but its record");
    assert!(e.join(r"meshes\x.nif").is_file());
    let pre = load(&nif_doc(&e))
        .unwrap()
        .expect("the pre-record survives the final failure");
    assert_eq!(pre.export.owner, Some(id_of(&p)));
    assert_eq!(
        (pre.export.sha256, pre.export.at, pre.export.ops_hash),
        (None, None, None)
    );
    assert!(pre.ops.is_empty());
    assert!(
        source().is_none(),
        "the partial export cannot be its own source"
    );
    assert_eq!(export(&mut m), Ok(1), "one-shot fault");
    let old = load(&nif_doc(&e)).unwrap().unwrap();
    gloss(&mut m, 13.5);
    m.fail_record_write_after_nif_for_test();
    export_fails(&mut m, "is in place, but its record");
    let pre = load(&nif_doc(&e)).unwrap().unwrap();
    assert_eq!(pre.export, old.export);
    assert_eq!(pre.ops, old.ops);
}

#[test]
fn an_export_from_another_project_asks_before_overwriting() {
    let (d, mut m, _p) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let original = std::fs::read(exported(&d)).unwrap();
    let rec = nif_doc(&export_root(&d));
    let before = std::fs::read(&rec).unwrap();
    let b = project_folder(&d, "b");
    m.set_project_root(Some(&b));
    gloss(&mut m, 13.5);
    assert_eq!(review_row(&m).foreign, Some(sha(&original)));
    export_fails(&mut m, NIF_UNANSWERED);
    assert_eq!(std::fs::read(exported(&d)).unwrap(), original);
    assert_eq!(std::fs::read(&rec).unwrap(), before);
    answer(&mut m, GuardChoice::Overwrite);
    assert_eq!(export(&mut m), Ok(1));
    assert_ne!(std::fs::read(exported(&d)).unwrap(), original);
    assert_eq!(load(&rec).unwrap().unwrap().export.owner, Some(id_of(&b)));
}

#[test]
fn a_restarted_cross_project_export_asks_again_after_the_final_write_failed() {
    for (value, old_pre_record) in [(13.5, false), (12.5, false), (12.5, true)] {
        let (d, mut m, a) = saved_in_p();
        assert_eq!(export(&mut m), Ok(1));
        let path = nif_doc(&export_root(&d));
        let previous = load(&path).unwrap().unwrap();
        let b = project_folder(&d, "b");
        m.set_project_root(Some(&b));
        gloss(&mut m, value);
        answer(&mut m, GuardChoice::Overwrite);
        m.fail_record_write_after_nif_for_test();
        export_fails(&mut m, "is in place, but its record");
        let mut pre = load(&path).unwrap().unwrap();
        assert_ne!(id_of(&a), id_of(&b));
        assert_eq!(pre.export.owner, Some(id_of(&b)));
        assert_eq!(pre.export.sha256, previous.export.sha256);
        assert_eq!(pre.ops, previous.ops);
        let installed = std::fs::read(exported(&d)).unwrap();
        let live_row = m.nif_review_rows();
        drop(m);
        if old_pre_record {
            // The first owner-aware writer left A's document ID in B's pre-record.
            pre.id.clone_from(&previous.id);
            save(&path, &pre).unwrap();
        }
        let mut m = restart(&d, &b);
        m.open_edit();
        assert_eq!(
            (live_row.len(), m.nif_review_rows().len()),
            (1, 1),
            "missing repair row for {value}"
        );
        assert_eq!(live_row[0].blocked, None);
        if old_pre_record {
            use sdc_gui::model::meshes::nif_edit::installed_reads;
            let reads = (installed_reads(), load_count());
            for value in [21.5, 22.5, 23.5] {
                tick(&mut m, value);
                m.nif_review_rows();
            }
            assert_eq!(
                (installed_reads(), load_count()),
                reads,
                "a drag reread the old transfer record or installed NIF"
            );
            assert!(m.undo_edit());
            gloss(&mut m, 19.5);
            m.set_nif_export_root(Some(d.path().join("other export")));
            m.set_nif_export_root(Some(export_root(&d)));
            assert!(m.undo_edit());
            assert_eq!(
                m.nif_review_rows().len(),
                1,
                "undo hid the old pre-record's repair"
            );
        }
        assert_eq!(review_row(&m).foreign, Some(sha(&installed)));
        export_fails(&mut m, NIF_UNANSWERED);
        assert_eq!(load(&path).unwrap().unwrap(), pre);
        answer(&mut m, GuardChoice::Overwrite);
        assert_eq!(export(&mut m), Ok(1));
        assert_eq!(doc_values(&path), [value]);
        assert_eq!(load(&path).unwrap().unwrap().id, Some(id_of(&b)));
    }
}

#[test]
fn another_owners_record_with_unexported_ops_stays_protected() {
    let (d, mut m, _a) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let path = nif_doc(&export_root(&d));
    let edited = with_value(load(&path).unwrap().unwrap(), 8.5);
    save(&path, &edited).unwrap();
    let nif = std::fs::read(exported(&d)).unwrap();
    let b = project_folder(&d, "b");
    m.set_project_root(Some(&b));
    gloss(&mut m, 13.5);
    m.freeze_move_asides();
    let backup = review_row(&m).record_move_aside.unwrap();
    std::fs::write(&backup, b"already occupied").unwrap();
    m.set_nif_answer("meshes/x.nif", GuardChoice::Overwrite, sha(&nif));
    export_fails(&mut m, "changed since Review opened");
    assert_eq!(load(&path).unwrap().unwrap(), edited);
    assert_eq!(std::fs::read(exported(&d)).unwrap(), nif);
    m.freeze_move_asides();
    let backup = review_row(&m).record_move_aside.unwrap();
    m.set_nif_answer("meshes/x.nif", GuardChoice::Overwrite, sha(&nif));
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(load(&backup).unwrap().unwrap(), edited);
}

#[test]
fn another_owner_is_foreign_even_when_the_draft_knows_the_same_nif_hash() {
    let (d, mut m, _a) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let nif = std::fs::read(exported(&d)).unwrap();
    m.set_nif_export_root(Some(d.path().join("other")));
    let b = project_folder(&d, "b");
    m.set_project_root(Some(&b));
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    gloss(&mut m, 13.5);
    m.set_nif_export_root(Some(export_root(&d)));
    assert_eq!(
        m.edit.as_ref().unwrap().doc.export.sha256,
        Some(sha256_hex(&nif))
    );
    assert_eq!(review_row(&m).foreign, Some(sha(&nif)));
    export_fails(&mut m, NIF_UNANSWERED);
    assert_eq!(std::fs::read(exported(&d)).unwrap(), nif);
}

#[test]
fn undo_to_zero_cannot_replace_a_drifted_nif_in_another_owners_folder() {
    let (d, mut m, _a) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let installed = exported(&d);
    let record = nif_doc(&export_root(&d));
    let original = std::fs::read(&record).unwrap();
    std::fs::write(&installed, b"replacement").unwrap();
    let b = project_folder(&d, "b");
    m.set_project_root(Some(&b));
    assert!(m.nif_review_rows().is_empty(), "untouched B stays idle");
    m.set_nif_export_root(Some(d.path().join("B exports")));
    gloss(&mut m, 14.5);
    assert_eq!(export(&mut m), Ok(1));
    assert!(m.undo_edit());
    m.set_nif_export_root(Some(export_root(&d)));
    m.set_nif_answer("meshes/x.nif", GuardChoice::Overwrite, sha(b"replacement"));
    export_fails(&mut m, NIF_UNDONE);
    assert_eq!(std::fs::read(installed).unwrap(), b"replacement");
    assert_eq!(std::fs::read(record).unwrap(), original);
}

#[test]
fn an_open_session_sees_the_new_owner_when_the_record_mtime_changes() {
    let (d, mut a, _p) = saved_in_p();
    assert_eq!(export(&mut a), Ok(1));
    let original = std::fs::read(exported(&d)).unwrap();
    let mut b = restart(&d, &project_folder(&d, "b"));
    b.open_edit();
    gloss(&mut b, 12.5);
    answer(&mut b, GuardChoice::Overwrite);
    assert_eq!(export(&mut b), Ok(1));
    ahead(&nif_doc(&export_root(&d)), 3600);
    assert_eq!(std::fs::read(exported(&d)).unwrap(), original);
    gloss(&mut a, 13.5);
    a.set_nif_export_root(Some(export_root(&d))); // the app's next frame
    assert_eq!(review_row(&a).foreign, Some(sha(&original)));
    export_fails(&mut a, NIF_UNANSWERED);
}

#[test]
fn changing_the_edit_refreshes_the_cached_foreign_hash() {
    let (d, mut m, _p) = saved_in_p();
    let path = exported(&d);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"first").unwrap();
    let time = std::fs::metadata(&path).unwrap().modified().unwrap();
    answer(&mut m, GuardChoice::KeepTheirs);
    std::fs::write(&path, b"other").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    gloss(&mut m, 13.5);
    assert_eq!(review_row(&m).foreign, Some(sha(b"other")));
    assert_eq!(review_row(&m).answer, None);
}

#[test]
fn a_first_pre_record_still_identifies_an_undone_partial_after_restart() {
    let (d, mut m, p) = saved_in_p();
    m.fail_record_write_after_nif_for_test();
    export_fails(&mut m, "is in place, but its record");
    assert!(m.undo_edit());
    drop(m);
    let mut m = restart(&d, &p);
    m.open_edit();
    assert!(
        m.edit.as_ref().unwrap().pending(),
        "the installed NIF has a pre-record, but no recorded hash"
    );
    assert_eq!(review_row(&m).blocked.as_deref(), Some(NIF_UNDONE));
    export_fails(&mut m, NIF_UNDONE);
    assert!(!m.edit.as_ref().unwrap().history.can_redo());
    let mut h = view(m);
    h.run_steps(4);
    assert!(
        h.query_by_label("Reapply the NIF edit, then export again to save its record.")
            .is_some(),
        "the footer must offer reapply when the reopened edit has no redo history"
    );
    assert!(h.query_by_label_contains("Redo the NIF edit").is_none());
    assert!(
        h.query_by_label_contains("redo it and export").is_none(),
        "the adjacent blocker must not prescribe redo either"
    );
}

#[test]
fn another_projects_record_does_not_make_this_session_pending() {
    let (d, mut m, _p) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let b = project_folder(&d, "b");
    m.set_project_root(Some(&b));
    assert!(!m.edit.as_ref().unwrap().pending(), "B has no draft");
    assert!(m.nif_review_rows().is_empty());
    let mut h = view(m);
    h.run_steps(10);
    h.state_mut().set_project_root(None);
    assert!(!b.join("_sdc").exists());
}

#[test]
fn export_lists_and_writes_the_draft_only_when_it_changed() {
    use sdc_gui::model::review::NIF_DRAFT_HOVER;
    let (d, mut m, p) = saved_in_p();
    let mut model = export_review(&d);
    let path = draft(&p);
    let old = std::time::UNIX_EPOCH + Duration::from_secs(1);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    model.set_nif_review_rows(m.nif_review_rows());
    assert!(!model
        .review_writes()
        .also_updated
        .iter()
        .any(|w| w.hover == NIF_DRAFT_HOVER));
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), old);
    tick(&mut m, 40.5);
    assert!(
        review_row(&m).draft_unsaved,
        "an unflushed slider drag needs a draft write"
    );
    model.set_nif_review_rows(m.nif_review_rows());
    assert!(model
        .review_writes()
        .also_updated
        .iter()
        .any(|w| w.path == path && w.hover == NIF_DRAFT_HOVER));
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(doc_values(&path), [12.5, 40.5]);
}

#[test]
fn a_source_change_at_export_waits_for_review_to_list_the_new_draft_write() {
    use sdc_gui::model::review::NIF_DRAFT_HOVER;
    let (d, mut m, p) = saved_in_p();
    let mut model = export_review(&d);
    let out = export_root(&d);
    let roots = [p.as_path(), out.as_path()];
    model.set_nif_review_rows(m.nif_review_rows());
    assert!(!model
        .review_writes()
        .also_updated
        .iter()
        .any(|w| w.hover == NIF_DRAFT_HOVER));
    let before = support::tree_hashes(&roots);
    let source = changed_source(&m);
    std::fs::write(d.path().join(r"mods\A\meshes\x.nif"), &source).unwrap();
    let first = export(&mut m);
    assert_eq!(
        before,
        support::tree_hashes(&roots),
        "the newly needed draft write was absent from Review"
    );
    assert!(first.unwrap_err().contains("source NIF changed"));
    model.set_nif_review_rows(m.nif_review_rows());
    assert!(model
        .review_writes()
        .also_updated
        .iter()
        .any(|w| w.path == draft(&p) && w.hover == NIF_DRAFT_HOVER));
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(
        load(&draft(&p)).unwrap().unwrap().source.sha256,
        sha256_hex(&source)
    );
}

#[test]
fn review_lists_the_files_changed_by_the_nif_export() {
    use std::collections::BTreeSet;
    let (d, mut m, p) = saved_in_p();
    let mut model = export_review(&d);
    let root = export_root(&d);
    let roots = [p.as_path(), root.as_path()];
    tick(&mut m, 40.5);
    let before = support::tree_hashes(&roots);
    model.set_nif_review_rows(m.nif_review_rows());
    let listed: BTreeSet<_> = support::listed(&model.review_writes())
        .into_iter()
        .map(|w| w.path)
        .collect();
    assert_eq!(export(&mut m), Ok(1));
    let after = support::tree_hashes(&roots);
    let changed = after
        .keys()
        .chain(before.keys())
        .filter(|p| before.get(*p) != after.get(*p))
        .cloned()
        .collect();
    assert_eq!(
        listed, changed,
        "Review and Export agree on every changed file"
    );

    // Keep applies even if an edit subsequently makes the output equal the installed, unrecorded NIF (E6-S2).
    std::fs::remove_file(nif_doc(&root)).unwrap();
    m.set_nif_export_root(None);
    m.set_nif_export_root(Some(root.clone()));
    assert!(m.undo_edit());
    answer(&mut m, GuardChoice::KeepTheirs);
    model.set_nif_review_rows(m.nif_review_rows());
    assert!(model.review_writes().also_updated.is_empty());
    assert!(m.redo_edit());
    model.set_nif_review_rows(m.nif_review_rows());
    assert!(model.review_writes().also_updated.is_empty());
    let before = support::tree_hashes(&roots);
    export_fails(&mut m, NIF_KEPT);
    assert_eq!(before, support::tree_hashes(&roots));
}

/// The files a save moved aside from the kept autosave `k` (`<stem>.<seconds>.toml` in its folder), oldest name first.
fn moved_aside_from(k: &Path) -> Vec<std::path::PathBuf> {
    kept_beside(k)
}

/// Sets the modified time of `p` an hour back, so a newer file beside it wins a GD11 comparison.
fn make_old(p: &Path) {
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(old)
        .unwrap();
}

#[test]
fn an_edit_is_saved_with_the_project_not_in_the_export_folder() {
    let (d, mut m, p) = session_in_project("proj", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(draft(&p).exists(), "the draft is saved under the project");
    assert!(
        !nif_doc(&export_root(&d)).exists(),
        "nothing is written to the export folder before an export"
    );
}

#[test]
fn with_no_project_the_edit_is_saved_in_local_app_data() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(autosave(&d).exists(), "the autosave beside the store");
    assert!(!nif_doc(&export_root(&d)).exists());
}

#[test]
fn changing_the_export_folder_writes_nothing() {
    let (d, mut m, p) = session_in_project("proj", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(
        draft(&p).exists(),
        "premise: the draft is under the project"
    );
    let before = std::fs::read(draft(&p)).unwrap();
    let new = d.path().join(r"mods\MyOut");
    m.set_nif_export_root(Some(new.clone()));
    assert_eq!(m.nif_export_root.as_deref(), Some(new.as_path()));
    assert_eq!(std::fs::read(draft(&p)).unwrap(), before);
    assert!(!nif_doc(&new).exists());
    assert!(
        std::fs::read_dir(&new).map_or(true, |mut r| r.next().is_none()),
        "the new folder is still empty"
    );
    assert_eq!(op_values(&m).len(), 1, "the edit stays open as it was");
}

#[test]
fn a_project_switch_saves_to_the_old_project_and_ends_the_edit() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    let b_bytes = project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    m.set_project_root(Some(&b));
    assert_eq!(doc_values(&draft(&a)), [12.5], "A's draft holds A's edit");
    assert_eq!(
        std::fs::read(draft(&b)).unwrap(),
        b_bytes,
        "B's is untouched"
    );
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [7.5],
        "the open session holds B's ops"
    );
    assert_eq!(
        tomls_under(&b.join(r"_sdc\nif-edits")),
        [draft(&b)],
        "nothing of A's reached B"
    );
}

#[test]
fn closing_the_project_saves_the_draft_and_ends_the_edit() {
    let (d, mut m, a) = session_in_project("a", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    m.set_project_root(None);
    assert_eq!(doc_values(&draft(&a)), [12.5]);
    assert!(!autosave(&d).exists(), "nothing goes to the autosave");
    assert!(
        m.edit.as_ref().is_some_and(|e| e.doc.ops.is_empty()),
        "the reopened session has no ops"
    );
}

#[test]
fn opening_a_project_carries_the_autosave_into_it() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(
        autosave(&d).exists(),
        "premise: the edit is in the autosave"
    );
    let p = project_folder(&d, "p");
    m.set_project_root(Some(&p));
    // ruling E6-H1: the carry writes the project's draft itself, then removes the autosave
    assert_eq!(doc_values(&draft(&p)), [12.5]);
    assert!(!autosave(&d).exists(), "the autosave is deleted (GD5 (c))");
    assert!(m.edit.as_ref().unwrap().touched());
    assert_eq!(op_values(&m).len(), 1, "the same session goes on");
    assert_eq!(m.edit.as_ref().unwrap().draft_path, draft(&p));
}

/// Ruling r3-1: a session nothing was done in writes nothing and makes no folder.
#[test]
fn an_untouched_session_writes_nothing_on_a_switch() {
    let (d, mut m, a) = session_in_project("a", None);
    m.open_edit();
    let b = project_folder(&d, "b");
    m.set_project_root(Some(&b));
    assert!(m.edit.is_some(), "premise: the NIF reopens in B");
    m.set_project_root(None);
    assert!(m.edit.is_some(), "premise: and again with no project");
    assert!(!a.join("_sdc").exists());
    assert!(!b.join("_sdc").exists());
    assert!(
        !d.path().join("nif-edits").exists(),
        "no file and no folder in the autosave place"
    );
}

#[test]
fn a_removed_project_folder_keeps_the_edit_on_a_switch() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    let b_bytes = project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    let id = id_of(&a);
    std::fs::remove_dir_all(&a).unwrap();
    m.messages.clear();
    m.set_project_root(Some(&b));
    m.set_nif_export_root(m.nif_export_root.clone()); // the next frame moves the session's lines to Messages
    assert!(!a.exists(), "the removed folder is not made again");
    assert_eq!(
        doc_values(&kept(&d, &id)),
        [12.5],
        "the kept autosave holds the edit"
    );
    assert!(
        m.messages
            .iter()
            .any(|l| l.starts_with("Could not save the edits of meshes\\x.nif to ")),
        "{:?}",
        m.messages
    );
    assert_eq!(std::fs::read(draft(&b)).unwrap(), b_bytes);
    // ruling E6-K (replaces "the session is B's"): no open finds a kept autosave of a removed project, so the
    // session stays, its edit kept on disk and open here
    assert_eq!(vals(&m), [12.5], "the session stays");
}

/// Ruling r3-2: the fallback is keyed on the draft's id; another draft's kept autosave and the plain autosave stay.
#[test]
fn a_fallback_never_overwrites_another_kept_autosave() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    let id = id_of(&a);
    // another project's kept autosave of this NIF, and the plain no-project autosave (older than B's draft)
    let other = kept(&d, "0123456789abcdef");
    save(&other, &doc()).unwrap();
    save(&autosave(&d), &doc()).unwrap();
    make_old(&autosave(&d));
    let (other_bytes, plain_bytes) = (
        std::fs::read(&other).unwrap(),
        std::fs::read(autosave(&d)).unwrap(),
    );
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    assert_eq!(
        doc_values(&kept(&d, &id)),
        [12.5],
        "its own file is written"
    );
    assert_eq!(std::fs::read(&other).unwrap(), other_bytes);
    assert_eq!(std::fs::read(autosave(&d)).unwrap(), plain_bytes);
}

/// Ruling r3-2: a renamed project keeps its draft id, so opening it again brings back the edit the old path could not
/// save (a drag that was not flushed).
#[test]
fn a_renamed_project_gets_its_unflushed_edit_back() {
    let (d, mut m, p) = session_in_project("p", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    make_old(&draft(&p));
    tick(&mut m, 40.5); // a drag, not flushed
    assert_eq!(op_values(&m).len(), 2);
    let id = id_of(&p);
    let p2 = d.path().join("p2");
    std::fs::rename(&p, &p2).unwrap();
    m.set_project_root(Some(&p2));
    assert!(!p.exists(), "the old path is not made again");
    assert!(kept(&d, &id).exists(), "the drag was kept at the switch");
    let v: Vec<f32> = op_values(&m).iter().map(|v| v.1).collect();
    assert_eq!(v, [12.5, 40.5], "the kept autosave is newer than the draft");
    gloss(&mut m, 13.5);
    assert!(!kept(&d, &id).exists(), "its next save removes it");
    assert_eq!(doc_values(&draft(&p2)), [12.5, 40.5, 13.5]);
}

#[test]
fn another_project_never_loads_a_kept_autosave_that_is_not_its_own() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    let id = id_of(&a);
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    // ruling E6-K: the switch waits (no open finds a removed project's kept autosave). Ruling E6-P2 (was: undone to no
    // ops the switch finishes): a home that is gone cannot tell, so undone it still waits; once the user puts A's
    // folder back (empty) the session matches it and the switch finishes
    assert_eq!(vals(&m), [12.5], "premise: the switch waits");
    assert!(m.undo_edit());
    m.set_project_root(Some(&b));
    assert!(
        m.edit.as_ref().unwrap().draft_path.starts_with(&a),
        "undone, the switch still waits: A is gone"
    );
    std::fs::create_dir(&a).unwrap();
    m.set_project_root(None);
    m.set_project_root(Some(&b));
    let a_kept = std::fs::read(kept(&d, &id)).unwrap();
    let values = |m: &MeshesModel| op_values(m).iter().map(|v| v.1).collect::<Vec<_>>();
    assert_eq!(values(&m), [7.5], "B's session holds B's ops only");
    m.set_project_root(None);
    assert!(
        m.edit.as_ref().unwrap().doc.ops.is_empty(),
        "no project: only the plain autosave is read"
    );
    assert_eq!(std::fs::read(kept(&d, &id)).unwrap(), a_kept);
    // B opened afresh reads its own draft again
    m.set_project_root(Some(&b));
    assert_eq!(values(&m), [7.5]);
    assert_eq!(std::fs::read(kept(&d, &id)).unwrap(), a_kept);
}

/// Note KO: a close tried while a project switch waits is judged as that switch, and leaves its reason as it was.
#[test]
fn a_close_during_a_waiting_project_switch_keeps_its_reason() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    let blocker = d.path().join("nif-edits");
    std::fs::write(&blocker, b"a file where the autosave folder goes").unwrap();
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    let block = |m: &MeshesModel| m.edit.as_ref().unwrap().export_block().unwrap();
    let before = block(&m);
    assert!(before.contains("while changing the project"), "{before}");
    let (why, edit) = m.may_close(None).unwrap_err();
    assert!(!why.contains("still open"), "{why}");
    assert_eq!(block(&m), before);
    let tries = m.switch_save_attempts_for_test();
    assert_eq!(m.may_close(Some(edit)), Ok(()));
    assert_eq!(
        m.switch_save_attempts_for_test(),
        tries,
        "nothing is written after that answer"
    );
}

/// Ruling r3-3, r4-2: both saves fail, so the edit stays open and blocked; nothing is retried per frame, only by the
/// next edit.
#[test]
fn when_both_saves_fail_the_edit_stays_open_and_export_is_blocked() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    let id = id_of(&a);
    let blocker = d.path().join("nif-edits");
    std::fs::write(&blocker, b"a file where the autosave folder goes").unwrap();
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    assert!(m.edit.is_some(), "the session is not dropped");
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [12.5],
        "it still holds A's edit, not B's"
    );
    let why = m.edit.as_ref().unwrap().export_block().unwrap();
    assert!(
        why.starts_with("Could not save the edits of meshes\\x.nif while changing the project: "),
        "{why}"
    );
    // what the modder sees: Export this NIF's greyed hover and the Review row
    assert_eq!(m.quick_export_block().as_deref(), Some(why.as_str()));
    assert_eq!(review_row(&m).blocked.as_deref(), Some(why.as_str()));
    let (tries, lines, stamp) = (
        m.switch_save_attempts_for_test(),
        m.messages.len(),
        std::fs::metadata(&blocker).unwrap().modified().unwrap(),
    );
    assert_eq!(tries, 1, "one attempt of the two saves");
    for _ in 0..10 {
        m.set_project_root(Some(&b));
        assert_eq!(m.quick_export_block().as_deref(), Some(why.as_str()));
        assert_eq!(review_row(&m).blocked.as_deref(), Some(why.as_str()));
    }
    assert_eq!(
        m.switch_save_attempts_for_test(),
        tries,
        "no per-frame retry"
    );
    assert_eq!(m.messages.len(), lines);
    assert_eq!(
        std::fs::metadata(&blocker).unwrap().modified().unwrap(),
        stamp
    );
    // the autosave folder works again: the next edit tries again and keeps the edits. Ruling E6-K (replaces "B
    // opens"): no open finds a removed project's kept autosave, so the session stays and the switch waits
    std::fs::remove_file(&blocker).unwrap();
    gloss(&mut m, 13.5);
    assert_eq!(m.switch_save_attempts_for_test(), tries + 1);
    assert_eq!(doc_values(&kept(&d, &id)), [12.5, 13.5]);
    assert_eq!(vals(&m), [12.5, 13.5], "the session stays");
}

/// Recursively copies `from` to `to` (a project folder).
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for f in std::fs::read_dir(from).unwrap() {
        let p = f.unwrap().path();
        let t = to.join(p.file_name().unwrap());
        if p.is_dir() {
            copy_dir(&p, &t);
        } else {
            std::fs::copy(&p, &t).unwrap();
        }
    }
}

/// Ruling r4-3: a copy of a project holds the same draft id; its fallback moves the original's kept autosave aside.
#[test]
fn a_copied_project_never_replaces_the_kept_autosave_of_its_original() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 7.5);
    let id = id_of(&a);
    let a2 = d.path().join("a2");
    copy_dir(&a, &a2);
    assert_eq!(id_of(&a2), id, "the copy keeps the draft's id");
    gloss(&mut m, 12.5);
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    let k = kept(&d, &id);
    assert_eq!(doc_values(&k), [7.5, 12.5], "A's edit is kept");
    // ruling E6-K: the switch waits (no open finds a removed project's kept autosave). Ruling E6-P2 (was: undone to no
    // ops the session matches the removed project and ends): a home that is gone cannot tell, so undone it still
    // waits; once the user puts A's folder back (empty) the session matches it and ends, its last state in the kept
    // autosave
    assert!(m.undo_edit() && m.undo_edit());
    m.set_project_root(Some(&b));
    assert!(
        m.edit.as_ref().unwrap().draft_path.starts_with(&a),
        "undone, the switch still waits: A is gone"
    );
    std::fs::create_dir(&a).unwrap();
    m.set_project_root(None);
    m.set_project_root(Some(&b));
    assert!(
        m.edit.as_ref().unwrap().draft_path.starts_with(&b),
        "premise: the NIF opened in B"
    );
    assert!(
        load(&k).unwrap().unwrap().ops.is_empty(),
        "A's last state is kept"
    );
    let a_edit = std::fs::read(&k).unwrap();
    // A2's own draft is the newer file, so its session does not take the original's kept autosave
    make_old(&k);
    let now = std::time::SystemTime::now();
    std::fs::File::options()
        .write(true)
        .open(draft(&a2))
        .unwrap()
        .set_modified(now)
        .unwrap();
    m.set_project_root(Some(&a2));
    assert_eq!(op_values(&m).len(), 1, "A2's session holds A2's draft");
    gloss(&mut m, 9.5);
    std::fs::remove_dir_all(&a2).unwrap();
    m.set_project_root(Some(&b));
    assert_eq!(
        doc_values(&k),
        [7.5, 9.5],
        "the kept autosave now holds A2's edit"
    );
    let aside = moved_aside_from(&k);
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), a_edit);
}

/// Ruling r4-5: back in its own project, a session whose switch failed saves there and goes on.
#[test]
fn returning_to_the_own_project_after_both_saves_failed_keeps_the_session() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    let glossiness = |m: &MeshesModel| {
        let e = m.edit.as_ref().unwrap();
        e.model.lighting[&lit_shape(e).1].lighting.params.glossiness
    };
    let source_value = glossiness(&m);
    gloss(&mut m, 12.5);
    gloss(&mut m, 13.5);
    let shape = lit_shape(m.edit.as_ref().unwrap()).0;
    m.select_edit(Selection::Shape(shape));
    // A's folder stays, but `_sdc` is a plain file: no draft can be written there; and no autosave folder either
    std::fs::remove_dir_all(a.join("_sdc")).unwrap();
    std::fs::write(a.join("_sdc"), b"a file").unwrap();
    std::fs::write(d.path().join("nif-edits"), b"a file").unwrap();
    m.set_project_root(Some(&b));
    let why = m.edit.as_ref().unwrap().export_block().unwrap();
    assert!(why.contains("while changing the project"), "{why}");
    let before = ops(&m);
    std::fs::remove_file(a.join("_sdc")).unwrap();
    m.set_project_root(Some(&a));
    let e = m.edit.as_ref().unwrap();
    assert!(
        !e.export_block()
            .is_some_and(|w| w.contains("while changing the project")),
        "the switch reason is gone"
    );
    assert_eq!(doc_values(&draft(&a)), [12.5, 13.5]);
    assert_eq!(ops(&m), before, "the same session, its ops unchanged");
    assert_eq!(e.selection, Selection::Shape(shape));
    assert!(
        m.undo_edit() && m.undo_edit(),
        "both steps are still undoable"
    );
    assert!(m.edit.as_ref().unwrap().doc.ops.is_empty());
    assert_eq!(glossiness(&m), source_value, "the source's value is back");
}

/// Review E6 (Important 5, ruling E6-E): a draft id read from disk is used only when it is 16 hex characters; any
/// other is no id (a new one in memory), so it never becomes part of a kept autosave's file name.
#[test]
fn a_draft_id_from_disk_is_used_only_when_it_is_16_hex_characters() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    m.close_edit();
    let mut doc = load(&draft(&a)).unwrap().unwrap();
    doc.id = Some(r"x\..\..\escape".into());
    save(&draft(&a), &doc).unwrap();
    m.open_edit();
    gloss(&mut m, 13.5);
    let id = m.edit.as_ref().unwrap().doc.id.clone().unwrap();
    assert!(
        id.len() == 16 && id.bytes().all(|c| c.is_ascii_hexdigit()),
        "{id}"
    );
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    assert!(!d.path().join("escape.toml").exists());
    assert_eq!(doc_values(&kept(&d, &id)), [12.5, 13.5]);
}

/// Ruling E6-E: a project folder that goes away after `save_in` checked it is not made again by the save: the folders
/// under it are made one level at a time, and the first fails.
#[test]
fn a_project_folder_removed_during_the_save_is_not_made_again() {
    let (d, mut m) = export_session();
    let a = project_folder(&d, "a");
    m.set_project_root(Some(&a));
    m.open_edit();
    let gone = a.clone();
    sdc_gui::model::meshes::edit_doc::set_write_hook(Some(Box::new(move |stage| {
        if stage == "root checked" {
            let _ = std::fs::remove_dir_all(&gone);
        }
    })));
    gloss(&mut m, 12.5);
    sdc_gui::model::meshes::edit_doc::set_write_hook(None);
    assert!(!a.exists(), "the removed project is not made again");
    assert!(m.error.is_some(), "the save says it failed");
    assert!(
        m.edit.as_ref().unwrap().touched(),
        "and the edit is unsaved"
    );
}

/// Ruling E6-E: the kept autosave is published without a replace: a file that takes its name while it is written
/// (another Tessalith) is never replaced.
#[test]
fn a_kept_autosave_never_replaces_a_file_that_takes_its_name() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    let id = id_of(&a);
    std::fs::remove_dir_all(&a).unwrap();
    let k = kept(&d, &id);
    let theirs = k.clone();
    sdc_gui::model::meshes::edit_doc::set_write_hook(Some(Box::new(move |stage| {
        if stage == "kept written" {
            std::fs::write(&theirs, b"another instance's").unwrap();
        }
    })));
    m.set_project_root(Some(&b));
    sdc_gui::model::meshes::edit_doc::set_write_hook(None);
    assert_eq!(std::fs::read(&k).unwrap(), b"another instance's");
    assert!(m.edit.is_some(), "no save worked: the session stays");
    assert_eq!(op_values(&m)[0].1, 12.5);
}

/// Review E6 (Important 7, ruling E6-E): an export whose draft save fails stops before the NIF and says so.
#[test]
fn an_export_stops_when_the_draft_cannot_be_saved() {
    let (d, mut m, p) = session_in_project("p", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    tick(&mut m, 40.5); // a drag not saved yet
    read_only(&draft(&p), true);
    let r = export(&mut m);
    read_only(&draft(&p), false);
    let why = r.unwrap_err();
    assert!(why.contains("could not be saved"), "{why}");
    assert!(!exported(&d).exists(), "no NIF written");
    assert!(!nif_doc(&export_root(&d)).exists());
}

/// Review round 2 (Important B6, ruling E6-I): a partial export (the NIF written, its record not) keeps the row until
/// an export writes the record, even when the ops are undone back to the recorded ones; that export replaces the NIF
/// it wrote without asking.
#[test]
fn a_partial_export_keeps_its_row_until_it_is_repaired() {
    let (d, mut m, _p) = session_in_project("p", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let (rec, nif_x) = (
        nif_doc(&export_root(&d)),
        std::fs::read(exported(&d)).unwrap(),
    );
    gloss(&mut m, 13.5);
    m.fail_record_write_after_nif_for_test();
    let why = export(&mut m).unwrap_err();
    assert!(why.contains("is in place, but its record"), "{why}");
    assert_ne!(
        std::fs::read(exported(&d)).unwrap(),
        nif_x,
        "premise: NIF Y is in place"
    );
    assert!(m.undo_edit());
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [12.5]
    );
    assert!(
        m.edit.as_ref().unwrap().pending(),
        "the installed NIF is not the recorded one"
    );
    let row = review_row(&m);
    assert_eq!(row.blocked, None, "Export can repair it");
    assert_eq!(row.foreign, None, "the NIF in place is this session's");
    // ruling E6-N (was: the reason kept in `export_note`): the reason is worked out from disk and is the enabled
    // Export this NIF's hover
    assert_eq!(
        m.quick_export_note(),
        Some(NIF_NOT_RECORDED),
        "the reason stays"
    );
    assert_eq!(m.quick_export_block(), None);
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(std::fs::read(exported(&d)).unwrap(), nif_x, "NIF X again");
    let r = load(&rec).unwrap().unwrap();
    assert_eq!(doc_values(&rec), [12.5]);
    assert_eq!(r.export.sha256, Some(sha256_hex(&nif_x)));
    assert!(m.nif_review_rows().is_empty(), "the row is gone");
}

/// A new model on the same folders (a restart), project `p` opened and x.nif selected.
fn restart(d: &tempfile::TempDir, p: &Path) -> MeshesModel {
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let x = m
        .nifs
        .iter()
        .find(|n| n.path.ends_with("x.nif"))
        .unwrap()
        .copy_id;
    m.select_nif(x);
    m.set_project_root(Some(p));
    m
}

/// In project `p`: export X (12.5), edit to Y, the record cannot be replaced so the export leaves NIF Y without its
/// record, undo to X. The record is writable again afterwards. Returns NIF X's bytes.
fn partial_y_undone_to_x(d: &tempfile::TempDir, m: &mut MeshesModel) -> Vec<u8> {
    m.open_edit();
    gloss(m, 12.5);
    assert_eq!(export(m), Ok(1));
    let nif_x = std::fs::read(exported(d)).unwrap();
    gloss(m, 13.5);
    m.fail_record_write_after_nif_for_test();
    let why = export(m).unwrap_err();
    assert!(why.contains("is in place, but its record"), "{why}");
    assert!(m.undo_edit());
    assert_eq!(vals(m), [12.5], "premise: undone to X");
    nif_x
}

/// The open edit is pending with its row, not blocked, and says why. Once the session that wrote NIF Y is gone, Y is
/// a file this session did not write, so the row asks Keep or Overwrite for it (the remembered hash is gone).
fn pending_and_repairable(m: &MeshesModel) {
    assert!(m.edit.as_ref().unwrap().pending(), "pending");
    let row = review_row(m);
    assert_eq!(row.blocked, None, "Export can repair it");
    assert_eq!(m.quick_export_note(), Some(NIF_NOT_RECORDED), "the reason");
}

/// Review round 3 (B4, B3, B7, ruling E6-N): export state comes from disk whenever a session meets a folder: the
/// record's ops, its source and its NIF against the installed one.
#[test]
fn export_state_is_read_from_disk_not_remembered() {
    table(&[
        ("restart after a partial export undone", || {
            let (d, mut m, p) = session_in_project("p", None);
            partial_y_undone_to_x(&d, &mut m);
            drop(m);
            let mut m = restart(&d, &p);
            m.open_edit();
            assert_eq!(vals(&m), [12.5], "premise: the draft holds X");
            pending_and_repairable(&m);
        }),
        ("Close edit and reopen", || {
            let (d, mut m, _p) = session_in_project("p", None);
            partial_y_undone_to_x(&d, &mut m);
            m.close_edit();
            m.open_edit();
            pending_and_repairable(&m);
        }),
        ("select another NIF and come back", || {
            let (d, mut m, _p) = session_in_project("p", None);
            partial_y_undone_to_x(&d, &mut m);
            let x = m.selected_nif.unwrap();
            m.select_nif(y_nif(&m));
            m.select_nif(x);
            m.open_edit();
            pending_and_repairable(&m);
        }),
        ("export folder A to B and back to A", || {
            let (d, mut m, _p) = session_in_project("p", None);
            partial_y_undone_to_x(&d, &mut m);
            let (a, b) = (export_root(&d), d.path().join(r"mods\Other"));
            std::fs::create_dir_all(&b).unwrap();
            m.set_nif_export_root(Some(b));
            m.set_nif_export_root(Some(a));
            pending_and_repairable(&m);
        }),
        (
            "a first export left partial and undone to no ops is blocked with its reason",
            || {
                let (d, mut m, _p) = session_in_project("p", None);
                m.open_edit();
                gloss(&mut m, 12.5);
                m.fail_record_write_after_nif_for_test();
                assert!(export(&mut m).is_err());
                assert!(exported(&d).is_file(), "premise: the NIF was written");
                assert!(m.undo_edit());
                let why = m.quick_export_block().unwrap_or_default();
                assert!(why.contains("holds an edit that was undone"), "{why}");
                assert_eq!(review_row(&m).blocked.as_deref(), Some(why.as_str()));
            },
        ),
        ("source S1 to S2 and back to S1 ends current", || {
            let (d, mut m, _p) = session_in_project("p", None);
            m.open_edit();
            gloss(&mut m, 12.5);
            assert_eq!(export(&mut m), Ok(1));
            let s1 = std::fs::read(d.path().join("mods/A/meshes/x.nif")).unwrap();
            let s2 = changed_source(&m);
            m.edit_with(|e| e.reload_source(s2).unwrap());
            assert!(m.edit.as_ref().unwrap().pending(), "premise: S2 is stale");
            m.edit_with(|e| e.reload_source(s1).unwrap());
            assert!(
                !m.edit.as_ref().unwrap().pending(),
                "S1 is what the record names"
            );
        }),
    ]);
}

/// Ruling E6-I: a partial export belongs to its folder: in another folder whose record is current, the session is not
/// pending.
#[test]
fn a_partial_export_does_not_follow_the_session_to_another_folder() {
    let (d, mut m, _p) = session_in_project("p", None);
    let (a, b) = (export_root(&d), d.path().join(r"mods\Other"));
    std::fs::create_dir_all(&b).unwrap();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1), "X recorded in A");
    m.set_nif_export_root(Some(b.clone()));
    assert_eq!(export(&mut m), Ok(1), "X recorded in B");
    m.set_nif_export_root(Some(a.clone()));
    gloss(&mut m, 13.5);
    m.fail_record_write_after_nif_for_test();
    let why = export(&mut m).unwrap_err();
    assert!(why.contains("is in place, but its record"), "{why}");
    assert!(m.undo_edit());
    assert!(m.edit.as_ref().unwrap().pending(), "premise: partial in A");
    m.set_nif_export_root(Some(b.clone()));
    assert!(
        !m.edit.as_ref().unwrap().pending(),
        "B's record is current for these ops"
    );
}

/// Review E6 (Important 7, ruling E6-E): when the NIF is written and its record is not, the export is not reported as
/// done: the export state stays where it was and the row stays pending with the reason. The next export of the same
/// edit replaces the NIF it wrote itself without asking (the bytes are the same).
#[test]
fn an_export_whose_record_fails_is_not_reported_as_done() {
    let (d, mut m, _p) = session_in_project("p", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    let rec = nif_doc(&export_root(&d));
    m.fail_record_write_after_nif_for_test();
    let r = export(&mut m);
    let why = r.unwrap_err();
    assert!(why.contains("is in place, but its record"), "{why}");
    assert!(exported(&d).is_file(), "the NIF was written");
    let e = m.edit.as_ref().unwrap();
    assert_eq!(
        e.doc.export.sha256, None,
        "the export state is not advanced"
    );
    assert!(e.pending());
    assert!(
        !m.messages.iter().any(|l| l.starts_with("Exported ")),
        "{:?}",
        m.messages
    );
    assert_eq!(review_row(&m).foreign, None, "its own bytes: no question");
    assert_eq!(export(&mut m), Ok(1));
    assert!(load(&rec).unwrap().unwrap().export.sha256.is_some());
}

/// `doc` with its first op's value set to `v`.
fn with_value(mut doc: EditDoc, v: f32) -> EditDoc {
    if let Op::SetField { value, .. } = &mut doc.ops[0].op {
        *value = Value::F32(v.to_bits());
    }
    doc
}

/// Review round 2 (Critical B2, ruling E6-F): an equal draft id is not ownership. A copy B of project A (same id)
/// never replaces A's record when that record holds an op B's draft lacks.
#[test]
fn a_copied_project_never_replaces_the_record_of_its_original() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b2"));
    std::fs::remove_dir(&b).unwrap();
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 7.5);
    copy_dir(&a, &b);
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let rec = nif_doc(&export_root(&d));
    let before = std::fs::read(&rec).unwrap();
    m.set_project_root(Some(&b));
    assert_eq!(id_of(&b), id_of(&a), "premise: the copy keeps the id");
    gloss(&mut m, 9.5);
    assert!(review_row(&m).blocked.is_some(), "A's record holds 12.5");
    export_fails(&mut m, "holds other edits");
    assert_eq!(std::fs::read(&rec).unwrap(), before);
}

/// Review round 2 (Critical B3, ruling E6-F): a draft replaced on disk after it was opened (another edit) is not the
/// session's: leaving moves it aside before the session's edits are written.
#[test]
fn leaving_never_overwrites_a_draft_replaced_on_disk() {
    let (_d, mut m, p) = session_in_project("p", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    let other = with_value(load(&draft(&p)).unwrap().unwrap(), 9.5);
    save(&draft(&p), &other).unwrap();
    let theirs = std::fs::read(draft(&p)).unwrap();
    m.close_edit();
    let aside = kept_beside(&draft(&p));
    assert_eq!(aside.len(), 1, "the other edit is kept aside: {aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), theirs);
    assert_eq!(
        doc_values(&draft(&p)),
        [12.5],
        "the session's edit is saved"
    );
}

/// Review round 2 (B1 table, ruling E6-F): the plain autosave a project session recovered is deleted after the
/// project save only while it holds the bytes the session loaded; other bytes at that name stay.
#[test]
fn a_reused_autosave_name_is_not_deleted() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    m.close_edit();
    let p = project_folder(&d, "p");
    m.set_project_root(Some(&p));
    m.open_edit();
    assert_eq!(
        op_values(&m)[0].1,
        12.5,
        "premise: the autosave is recovered"
    );
    let other = with_value(load(&autosave(&d)).unwrap().unwrap(), 9.5);
    save(&autosave(&d), &other).unwrap();
    let theirs = std::fs::read(autosave(&d)).unwrap();
    gloss(&mut m, 13.5);
    assert_eq!(doc_values(&draft(&p)), [12.5, 13.5]);
    assert_eq!(
        std::fs::read(autosave(&d)).unwrap(),
        theirs,
        "another session's autosave stays"
    );
}

/// Review round 2 (Important B2, ruling E6-F): moving the record that blocks the export away clears the block on the
/// next frame, without reopening the edit.
#[test]
fn moving_a_blocking_record_away_clears_the_block() {
    let (d, mut m) = export_session();
    old_record_in_export_folder(&d, &mut m, false);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(review_row(&m).blocked.is_some(), "premise: blocked");
    let rec = nif_doc(&export_root(&d));
    std::fs::rename(&rec, d.path().join("moved.toml")).unwrap();
    let root = m.nif_export_root.clone();
    m.set_nif_export_root(root); // the app's next frame
    assert_eq!(review_row(&m).blocked, None, "the block is read again");
    // with the record gone, the NIF there is no longer recorded as Tessalith's (E6-E1): it asks, then exports
    answer(&mut m, GuardChoice::Overwrite);
    assert_eq!(export(&mut m), Ok(1));
}

/// Review round 3 (B6, ruling E6-O): a blocking record is read once per change of its file, also when it does not
/// load, and Export reads the record itself (no length-and-time shortcut).
#[test]
fn a_changed_record_is_read_once_and_export_reads_it_again() {
    table(&[
        (
            "a record replaced by one that does not load is read once and blocks with that",
            || {
                let (d, mut m) = export_session();
                old_record_in_export_folder(&d, &mut m, false);
                m.open_edit();
                gloss(&mut m, 12.5);
                assert!(review_row(&m).blocked.is_some(), "premise: blocked");
                std::fs::write(nif_doc(&export_root(&d)), b"not a document [[[").unwrap();
                let root = m.nif_export_root.clone();
                let before = load_count();
                for _ in 0..10 {
                    m.set_nif_export_root(root.clone()); // idle frames
                }
                assert_eq!(load_count() - before, 1, "read once");
                let why = review_row(&m).blocked.unwrap_or_default();
                assert!(why.contains("cannot be read"), "{why}");
            },
        ),
        (
            "a blocker replaced by a prefix of the same length and time does not block Export",
            || {
                let (d, mut m) = export_session();
                old_record_in_export_folder(&d, &mut m, false);
                m.open_edit();
                gloss(&mut m, 12.5);
                assert!(review_row(&m).blocked.is_some(), "premise: blocked");
                let rec = nif_doc(&export_root(&d));
                let (old, meta) = (
                    std::fs::read(&rec).unwrap(),
                    std::fs::metadata(&rec).unwrap(),
                );
                let mut empty = load(&rec).unwrap().unwrap();
                empty.ops.clear();
                let mut text = empty.to_text().into_bytes();
                assert!(text.len() < old.len(), "premise: shorter");
                text.push(b'#');
                text.resize(old.len(), b' ');
                std::fs::write(&rec, &text).unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(&rec)
                    .unwrap()
                    .set_modified(meta.modified().unwrap())
                    .unwrap();
                assert!(
                    load(&rec).unwrap().unwrap().ops.is_empty(),
                    "premise: a valid prefix"
                );
                assert_eq!(export(&mut m), Ok(1));
            },
        ),
    ]);
}

/// Ruling E6-F: the record this session wrote stays its own after a carry-over changed its id, even when its ops no
/// longer start the session's (an undone export), which the prefix rule alone would refuse.
#[test]
fn the_record_a_session_wrote_stays_its_own_after_an_undo() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let p = project_folder(&d, "p");
    m.set_project_root(Some(&p));
    assert!(m.undo_edit(), "premise: carried with its history");
    assert!(m.edit.as_ref().unwrap().doc.ops.is_empty());
    assert_eq!(review_row(&m).blocked, None);
    assert_eq!(export(&mut m), Ok(1));
    assert!(load(&nif_doc(&export_root(&d)))
        .unwrap()
        .unwrap()
        .ops
        .is_empty());
}

/// Project `p` whose draft (one op, 7.5, an hour old) lost at open to a newer kept autosave of its id holding `kept`
/// (written from the draft with `edit`); the session is open on the kept autosave. Returns (P, the kept path).
fn open_on_a_newer_kept_autosave(
    d: &tempfile::TempDir,
    m: &mut MeshesModel,
    edit: impl FnOnce(EditDoc) -> EditDoc,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let p = project_folder(d, "p");
    project_with_a_draft(m, &p);
    let k = kept(d, &id_of(&p));
    save(&k, &edit(load(&draft(&p)).unwrap().unwrap())).unwrap();
    make_old(&draft(&p));
    m.open_edit();
    (p, k)
}

/// Review round 2 (Critical 1, ruling E6-G): the project cannot be written (its draft is held open by another
/// program), the kept autosave the session opened is removed and every op reverted. The draft still holds 7.5, which
/// the next open would load, so Select does not drop the session unsaved: here the kept autosave takes the empty state.
#[cfg(windows)]
#[test]
fn reverting_to_no_ops_over_a_draft_with_ops_is_saved_before_leaving() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let (d, mut m) = export_session();
    let (p, k) = open_on_a_newer_kept_autosave(&d, &mut m, |doc| with_value(doc, 9.5));
    assert_eq!(op_values(&m)[0].1, 9.5, "premise: the kept autosave opened");
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(draft(&p))
        .unwrap();
    std::fs::remove_file(&k).unwrap();
    m.edit_with(|e| e.revert(0));
    let x = m.selected_nif.unwrap();
    m.select_nif(y_nif(&m));
    // Review round 3 (B5, ruling E6-K): checked before the unlock. The draft the next open picks cannot be read, so
    // the leave is refused even though its kept autosave save worked, and that save holds the revert.
    assert_eq!(
        m.selected_nif,
        Some(x),
        "the selection stays: the draft cannot be read"
    );
    assert!(m.edit.is_some());
    assert!(
        load(&k).unwrap().unwrap().ops.is_empty(),
        "the kept autosave holds the revert"
    );
    drop(lock);
    m.select_nif(x);
    m.open_edit();
    assert!(
        m.edit.as_ref().unwrap().doc.ops.is_empty(),
        "the revert holds: {:?}",
        op_values(&m)
    );
}

/// Review round 2 (Important B3, ruling E6-G): ops equal to the OLDER of two files are not durable when the newer
/// one would win at the next open. While neither file can be written (both held open, readable, by another program)
/// Close is refused; once they can, Close saves and the revert holds.
#[cfg(windows)]
#[test]
fn matching_the_older_draft_is_not_durable_when_a_newer_kept_autosave_wins() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let (d, mut m) = export_session();
    let (p, k) = open_on_a_newer_kept_autosave(&d, &mut m, |doc| {
        let mut two = doc.clone();
        two.ops.push(with_value(doc, 9.5).ops.remove(0));
        two
    });
    assert_eq!(op_values(&m).len(), 2, "premise: the kept autosave opened");
    let hold = |f: &Path| {
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ: readable, not movable, replaceable or deletable
            .open(f)
            .unwrap()
    };
    let locks = (hold(&draft(&p)), hold(&k));
    m.edit_with(|e| e.revert(1));
    m.close_edit();
    assert!(m.edit.is_some(), "the older draft is not what opens next");
    drop(locks);
    m.close_edit();
    m.open_edit();
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [7.5],
        "the revert holds"
    );
    assert_eq!(doc_values(&draft(&p)), [7.5]);
}

/// The session's op values.
fn vals(m: &MeshesModel) -> Vec<f32> {
    op_values(m).iter().map(|v| v.1).collect()
}

/// Ruling E6-K's check after a leave: the session on `x` is still open with `want`, or a fresh open of `x` loads
/// `want` (the leave made those ops what the next open loads).
fn still_open_or_loads(m: &mut MeshesModel, x: Option<i64>, want: &[f32]) {
    if m.edit.is_some() && m.selected_nif == x {
        assert_eq!(vals(m), want, "still open with the current ops");
        return;
    }
    if m.selected_nif != x {
        m.select_nif(x.unwrap());
    }
    m.open_edit();
    assert_eq!(vals(m), want, "a fresh open loads the current ops");
}

/// Runs each named row; a failing row is reported by name and the others still run.
fn table(rows: &[(&str, fn())]) {
    let failed: Vec<&str> = rows
        .iter()
        .filter(|(_, row)| std::panic::catch_unwind(row).is_err())
        .map(|(name, _)| *name)
        .collect();
    assert!(failed.is_empty(), "rows failed: {failed:?}");
}

/// Holds `f` open the way another program can: readable, not replaceable, movable or deletable (`share` 1), or not
/// even readable (`share` 0).
#[cfg(windows)]
fn hold(f: &Path, share: u32) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(share)
        .open(f)
        .unwrap()
}

/// Review round 3 (Critical 1 and round-one B3, ruling E6-K): a session is dropped only when, at the drop and after
/// the leave's saves, the next open would load its ops; when it cannot tell, it is not dropped. Each row ends with the
/// session still open or a fresh open loading the current ops.
#[cfg(windows)]
#[test]
fn a_session_is_dropped_only_when_the_next_open_loads_its_ops() {
    table(&[
        ("a save that worked earlier is no permission later", || {
            let (d, mut m) = export_session();
            let a = unsaveable_edit(&d, &mut m);
            let x = m.selected_nif;
            m.close_edit();
            assert!(m.edit.is_some(), "premise: refused");
            std::fs::remove_file(a.join("_sdc")).unwrap(); // the project folder is repaired
            gloss(&mut m, 13.5);
            assert!(draft(&a).exists(), "premise: the retry saved the draft");
            assert!(m.edit.is_some(), "premise: the session goes on");
            std::fs::remove_file(draft(&a)).unwrap();
            m.select_nif(y_nif(&m));
            still_open_or_loads(&mut m, x, &[12.5, 13.5]);
        }),
        (
            "a draft dated in the future wins over the kept autosave",
            || {
                let (d, mut m) = export_session();
                let p = project_folder(&d, "p");
                project_with_a_draft(&mut m, &p);
                let x = m.selected_nif;
                m.open_edit();
                let later = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
                std::fs::File::options()
                    .write(true)
                    .open(draft(&p))
                    .unwrap()
                    .set_modified(later)
                    .unwrap();
                let lock = hold(&draft(&p), 1);
                gloss(&mut m, 12.5);
                m.close_edit();
                drop(lock);
                still_open_or_loads(&mut m, x, &[7.5, 12.5]);
            },
        ),
        (
            "a draft with no id cannot lead the next open to the kept autosave",
            || {
                let (d, mut m) = export_session();
                let p = project_folder(&d, "p");
                project_with_a_draft(&mut m, &p);
                let x = m.selected_nif;
                let mut legacy = load(&draft(&p)).unwrap().unwrap();
                legacy.id = None;
                save(&draft(&p), &legacy).unwrap();
                m.open_edit();
                let lock = hold(&draft(&p), 1);
                gloss(&mut m, 12.5);
                m.close_edit();
                drop(lock);
                still_open_or_loads(&mut m, x, &[7.5, 12.5]);
            },
        ),
        (
            "a newer kept autosave that cannot be read is not an answer",
            || {
                let (d, mut m) = export_session();
                let (p, k) = open_on_a_newer_kept_autosave(&d, &mut m, |doc| {
                    let mut two = doc.clone();
                    two.ops.push(with_value(doc, 9.5).ops.remove(0));
                    two
                });
                let x = m.selected_nif;
                assert_eq!(vals(&m), [7.5, 9.5], "premise: the kept autosave opened");
                let draft_lock = hold(&draft(&p), 1);
                m.edit_with(|e| e.revert(1));
                let kept_lock = hold(&k, 0);
                m.close_edit();
                drop((draft_lock, kept_lock));
                still_open_or_loads(&mut m, x, &[7.5]);
            },
        ),
    ]);
}

/// Review round 3 (B2, ruling E6-H1; was `a_recovered_plain_autosave_is_durable_where_it_is` under E6-G): a project
/// session whose ops sit only in the plain autosave it recovered is not durable (that file is shared by every project),
/// so leaving writes the project's draft, keeps the old one aside and removes the autosave it took.
#[test]
fn a_recovered_plain_autosave_is_saved_into_the_project_on_leaving() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    let theirs = project_with_a_draft(&mut m, &p);
    make_old(&draft(&p));
    m.set_project_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    m.close_edit();
    let mine = std::fs::read(autosave(&d)).unwrap();
    m.set_project_root(Some(&p));
    m.open_edit();
    assert_eq!(
        op_values(&m)[0].1,
        12.5,
        "premise: the autosave is recovered"
    );
    m.close_edit();
    assert!(m.edit.is_none(), "premise: closed");
    assert_eq!(doc_values(&draft(&p)), [12.5], "the project holds the edit");
    let aside = kept_beside(&draft(&p));
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), theirs);
    assert!(
        !autosave(&d).exists(),
        "the autosave it took is removed: {}",
        mine.len()
    );
}

/// Sets the modified time of `p` `secs` seconds back.
fn age(p: &Path, secs: u64) {
    let t = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
    std::fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

/// Project P with its draft (7.5) and a kept autosave of its id (9.5), and a live session with no project whose edit
/// (12.5) is in the plain autosave. The files' ages are set by the caller. Returns (P, the kept path).
fn three_versions(
    d: &tempfile::TempDir,
    m: &mut MeshesModel,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let p = project_folder(d, "p");
    project_with_a_draft(m, &p);
    let k = kept(d, &id_of(&p));
    save(&k, &with_value(load(&draft(&p)).unwrap().unwrap(), 9.5)).unwrap();
    m.set_project_root(None);
    m.open_edit();
    gloss(m, 12.5);
    (p, k)
}

/// Review round 2 (Important 4, ruling E6-H): P's draft < P's kept autosave < the live edit: the newest, the live
/// edit, goes into P; the two older files keep their bytes.
#[test]
fn the_newest_of_three_versions_is_carried_into_the_project() {
    let (d, mut m) = export_session();
    let (p, k) = three_versions(&d, &mut m);
    age(&draft(&p), 7200);
    age(&k, 3600);
    let (theirs, kept_bytes) = (
        std::fs::read(draft(&p)).unwrap(),
        std::fs::read(&k).unwrap(),
    );
    m.set_project_root(Some(&p));
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [12.5],
        "the live edit is the newest"
    );
    assert_eq!(m.edit.as_ref().unwrap().draft_path, draft(&p));
    gloss(&mut m, 13.5);
    assert_eq!(doc_values(&draft(&p)), [12.5, 13.5]);
    let aside = kept_beside(&draft(&p));
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), theirs);
    let older = moved_aside_from(&k);
    assert_eq!(
        older.len(),
        1,
        "the older kept autosave is moved aside: {older:?}"
    );
    assert_eq!(std::fs::read(&older[0]).unwrap(), kept_bytes);
}

/// Ruling E6-H: when the project's side wins (here its kept autosave), Messages name the plain autosave the live edit
/// stays in.
#[test]
fn a_project_side_win_names_the_live_autosave_it_leaves() {
    let (d, mut m) = export_session();
    let (p, k) = three_versions(&d, &mut m);
    age(&draft(&p), 7200);
    age(&autosave(&d), 3600);
    let mine = std::fs::read(autosave(&d)).unwrap();
    m.messages.clear();
    m.set_project_root(Some(&p));
    assert_eq!(op_values(&m)[0].1, 9.5, "the kept autosave is the newest");
    assert!(
        m.messages.iter().any(|l| *l
            == format!(
                "Older edits of meshes/x.nif stay autosaved in {}.",
                autosave(&d).display()
            )),
        "{:?}",
        m.messages
    );
    assert_eq!(std::fs::read(autosave(&d)).unwrap(), mine);
    assert!(k.exists());
}

/// A session with no project and one edit (12.5), carried into a fresh project `p` and left there with no further
/// change. Returns `p`.
fn carried_into_p(d: &tempfile::TempDir, m: &mut MeshesModel) -> std::path::PathBuf {
    let p = project_folder(d, "p");
    m.open_edit();
    gloss(m, 12.5);
    m.set_project_root(Some(&p));
    assert_eq!(vals(m), [12.5], "premise: carried");
    p
}

/// Review round 3 (Critical B2, ruling E6-H1): a carried edit's home is the project's own files. After a carry with no
/// further change, whatever happens to the shared plain autosave, the project loads the carried ops.
#[test]
fn a_carried_edit_lives_in_the_project_whatever_the_plain_autosave_does() {
    table(&[
        ("quit and reopen the project", || {
            let (d, mut m) = export_session();
            carried_into_p(&d, &mut m);
            m.close_edit();
            m.open_edit();
            assert_eq!(vals(&m), [12.5]);
        }),
        (
            "open the NIF with no project, then the project again",
            || {
                let (d, mut m) = export_session();
                let p = carried_into_p(&d, &mut m);
                m.set_project_root(None);
                assert!(m.edit.is_some(), "premise: opened with no project");
                m.set_project_root(Some(&p));
                assert_eq!(vals(&m), [12.5]);
            },
        ),
        ("switch to another project and edit there", || {
            let (d, mut m) = export_session();
            let p = carried_into_p(&d, &mut m);
            m.set_project_root(Some(&project_folder(&d, "q")));
            gloss(&mut m, 50.0);
            m.set_project_root(Some(&p));
            assert_eq!(vals(&m), [12.5]);
        }),
        ("edit another NIF", || {
            let (d, mut m) = export_session();
            carried_into_p(&d, &mut m);
            let x = m.selected_nif.unwrap();
            m.select_nif(y_nif(&m));
            m.open_edit();
            gloss(&mut m, 50.0);
            m.select_nif(x);
            m.open_edit();
            assert_eq!(vals(&m), [12.5]);
        }),
        (
            "a carry whose draft cannot be written keeps the plain autosave and says why",
            || {
                let (d, mut m) = export_session();
                let p = project_folder(&d, "p");
                m.open_edit();
                gloss(&mut m, 12.5);
                let mine = std::fs::read(autosave(&d)).unwrap();
                std::fs::write(p.join("_sdc"), b"a file").unwrap(); // the project's draft cannot be written
                m.set_project_root(Some(&p));
                assert_eq!(vals(&m), [12.5], "the carried session stays");
                assert_eq!(
                    std::fs::read(autosave(&d)).unwrap(),
                    mine,
                    "the plain autosave stays"
                );
                let why = m.edit.as_ref().unwrap().export_block().unwrap_or_default();
                assert!(why.starts_with("Could not save the edits of"), "{why}");
                m.close_edit();
                assert!(m.edit.is_some(), "not durable in P: the leave is refused");
            },
        ),
        ("the plain autosave is deleted", || {
            let (d, mut m) = export_session();
            carried_into_p(&d, &mut m);
            m.close_edit();
            if autosave(&d).exists() {
                std::fs::remove_file(autosave(&d)).unwrap();
            }
            m.open_edit();
            assert_eq!(vals(&m), [12.5]);
        }),
    ]);
}

/// Review round 2 (Important B5, ruling E6-H): redo history alone writes nothing into a project: the carried
/// session's ops (none) are what the project would load (the empty autosave), so no draft is made and the autosave
/// stays.
#[test]
fn redo_history_alone_writes_nothing_into_a_project() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(m.undo_edit());
    let empty = std::fs::read(autosave(&d)).unwrap();
    let p = project_folder(&d, "p");
    m.set_project_root(Some(&p));
    let e = m.edit.as_ref().unwrap();
    assert!(
        e.history.can_redo(),
        "premise: the session is carried with its redo"
    );
    assert!(!draft(&p).exists(), "no draft for history alone");
    assert!(!p.join("_sdc").exists());
    assert_eq!(
        std::fs::read(autosave(&d)).unwrap(),
        empty,
        "the autosave stays"
    );
}

/// Sets the modified time of `p` to that of `like`.
fn same_time(p: &Path, like: &Path) {
    let t = std::fs::metadata(like).unwrap().modified().unwrap();
    std::fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

/// Project `p` with its own draft of x.nif (7.5), then a session with no project with one edit (12.5) saved in the
/// plain autosave. Returns (P's draft bytes, the autosave's bytes).
fn live_edit_beside_a_project_draft(
    d: &tempfile::TempDir,
    m: &mut MeshesModel,
    p: &Path,
) -> (Vec<u8>, Vec<u8>) {
    let theirs = project_with_a_draft(m, p);
    m.set_project_root(None);
    m.open_edit();
    gloss(m, 12.5);
    (theirs, std::fs::read(autosave(d)).unwrap())
}

/// Review E6 (Important 4, ruling E6-D): opening a project whose draft is newer than the live edit (in its autosave)
/// opens the project's draft, as `open` would; the live edit stays in the autosave, and neither file is written.
#[test]
fn opening_a_project_with_a_newer_draft_opens_that_draft() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    let (theirs, mine) = live_edit_beside_a_project_draft(&d, &mut m, &p);
    make_old(&autosave(&d));
    let mine_time = std::fs::metadata(autosave(&d)).unwrap().modified().unwrap();
    m.messages.clear();
    m.set_project_root(Some(&p));
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [7.5],
        "the newer draft wins"
    );
    assert_eq!(std::fs::read(draft(&p)).unwrap(), theirs);
    assert_eq!(std::fs::read(autosave(&d)).unwrap(), mine);
    assert_eq!(
        std::fs::metadata(autosave(&d)).unwrap().modified().unwrap(),
        mine_time,
        "the autosave was not written"
    );
    assert!(
        m.messages
            .iter()
            .any(|l| l.starts_with("Older edits of meshes/x.nif stay autosaved in ")),
        "{:?}",
        m.messages
    );
}

/// Ruling E6-D, Note GD24: at equal times the project's draft wins, as at open.
#[test]
fn opening_a_project_with_a_draft_of_the_same_time_opens_that_draft() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    let (theirs, mine) = live_edit_beside_a_project_draft(&d, &mut m, &p);
    same_time(&autosave(&d), &draft(&p));
    m.set_project_root(Some(&p));
    assert_eq!(op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(), [7.5]);
    assert_eq!(std::fs::read(draft(&p)).unwrap(), theirs);
    assert_eq!(std::fs::read(autosave(&d)).unwrap(), mine);
}

/// Ruling E6-D: the project's kept autosave of its draft's id takes part, as at open: newer than the draft, it opens.
#[test]
fn opening_a_project_checks_its_kept_autosave() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    let (theirs, mine) = live_edit_beside_a_project_draft(&d, &mut m, &p);
    let id = id_of(&p);
    let mut k = load(&draft(&p)).unwrap().unwrap();
    if let Op::SetField { value, .. } = &mut k.ops[0].op {
        *value = Value::F32(9.5f32.to_bits());
    }
    save(&kept(&d, &id), &k).unwrap();
    make_old(&draft(&p));
    make_old(&autosave(&d));
    m.set_project_root(Some(&p));
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [9.5],
        "the kept autosave is the newest"
    );
    assert_eq!(std::fs::read(draft(&p)).unwrap(), theirs);
    assert_eq!(
        std::fs::read(autosave(&d)).unwrap(),
        mine,
        "the live edit stays"
    );
}

/// Ruling E6-D: a carried edit takes the project draft's id (so its kept autosave and a renamed project still
/// match), and keeps its own when the project has no draft.
#[test]
fn a_carried_edit_takes_the_project_drafts_id() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    live_edit_beside_a_project_draft(&d, &mut m, &p);
    let theirs = id_of(&p);
    make_old(&draft(&p));
    m.set_project_root(Some(&p));
    assert_eq!(op_values(&m)[0].1, 12.5, "premise: the live edit is newer");
    assert_eq!(
        m.edit.as_ref().unwrap().doc.id.as_deref(),
        Some(theirs.as_str()),
        "the carried session takes P's id"
    );
    // ruling E6-H1: the carry saves into P, under P's id
    assert_eq!(doc_values(&draft(&p)), [12.5]);
    assert_eq!(id_of(&p), theirs);
    // With no draft in Q, the plain autosave's id moves with its ops.
    let q = project_folder(&d, "q");
    m.set_project_root(None);
    gloss(&mut m, 13.5);
    let live = load(&autosave(&d)).unwrap().unwrap().id.unwrap();
    m.set_project_root(Some(&q));
    assert_eq!(vals(&m), [13.5], "premise: carried");
    assert_eq!(
        m.edit.as_ref().unwrap().doc.id.as_deref(),
        Some(live.as_str()),
        "the autosave keeps its id"
    );
    assert_eq!(id_of(&q), live);
}

/// Ruling E6-D: a kept autosave older than the project's draft does not open, and the next save moves it to
/// `<sha>.<id>.<secs>.toml`, bytes unchanged.
#[test]
fn an_older_kept_autosave_is_moved_aside_by_the_next_save() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    project_with_a_draft(&mut m, &p);
    let id = id_of(&p);
    let mut k = load(&draft(&p)).unwrap().unwrap();
    if let Op::SetField { value, .. } = &mut k.ops[0].op {
        *value = Value::F32(9.5f32.to_bits());
    }
    save(&kept(&d, &id), &k).unwrap();
    make_old(&kept(&d, &id));
    let old = std::fs::read(kept(&d, &id)).unwrap();
    m.open_edit();
    assert_eq!(op_values(&m)[0].1, 7.5, "the newer draft opens");
    gloss(&mut m, 13.5);
    assert!(!kept(&d, &id).exists(), "its name is free again");
    let aside = moved_aside_from(&kept(&d, &id));
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), old);
}

/// Review round 3 (B1, ruling E6-L): a fingerprint belongs to ops the session adopted or wrote; a file with other bytes
/// at a remembered name is not the session's to delete or move.
#[test]
fn a_file_is_cleaned_up_only_while_it_holds_the_ops_the_session_took() {
    table(&[
        ("a carry leaves another session's plain autosave", || {
            let (d, mut m) = export_session();
            let p = project_folder(&d, "p");
            m.set_nif_export_root(None);
            m.open_edit();
            gloss(&mut m, 12.5);
            read_only(&autosave(&d), true); // the plain autosave cannot be replaced: Close is refused
            gloss(&mut m, 13.5);
            m.close_edit();
            assert!(m.edit.is_some(), "premise: Close refused");
            read_only(&autosave(&d), false);
            gloss(&mut m, 14.5); // the retry saves
            let other = with_value(load(&autosave(&d)).unwrap().unwrap(), 99.5);
            save(&autosave(&d), &other).unwrap(); // another session's edit at the same name
            let theirs = std::fs::read(autosave(&d)).unwrap();
            m.set_project_root(Some(&p));
            let kept_somewhere = tomls_under(&d.path().join("nif-edits"))
                .iter()
                .any(|f| std::fs::read(f).unwrap() == theirs);
            assert!(kept_somewhere, "the other session's edit still exists");
        }),
        (
            "a carry leaves a plain autosave with the same ops in other bytes",
            || {
                // added after mutation l survived: with equal ops no save runs before the carry, so the bytes the carry
                // reads are not the session's; only the fingerprint tells them apart
                let (d, mut m) = export_session();
                let p = project_folder(&d, "p");
                m.set_nif_export_root(None);
                m.open_edit();
                gloss(&mut m, 12.5);
                let mut other = load(&autosave(&d)).unwrap().unwrap();
                other.id = Some("0123456789abcdef".into()); // another session's document of the same ops
                save(&autosave(&d), &other).unwrap();
                let theirs = std::fs::read(autosave(&d)).unwrap();
                m.set_project_root(Some(&p));
                assert_eq!(doc_values(&draft(&p)), [12.5], "premise: carried and saved");
                assert_eq!(
                    std::fs::read(autosave(&d)).unwrap(),
                    theirs,
                    "not the session's to delete"
                );
            },
        ),
        (
            "a kept autosave that lost and was replaced since is not moved",
            || {
                let (d, mut m) = export_session();
                let p = project_folder(&d, "p");
                project_with_a_draft(&mut m, &p);
                let k = kept(&d, &id_of(&p));
                save(&k, &with_value(load(&draft(&p)).unwrap().unwrap(), 9.5)).unwrap();
                make_old(&k);
                m.open_edit();
                assert_eq!(vals(&m), [7.5], "premise: the draft won");
                save(&k, &with_value(load(&draft(&p)).unwrap().unwrap(), 99.5)).unwrap();
                let replaced = std::fs::read(&k).unwrap();
                gloss(&mut m, 12.5);
                assert_eq!(
                    std::fs::read(&k).unwrap(),
                    replaced,
                    "the replacement stays where it is"
                );
                assert!(moved_aside_from(&k).is_empty());
            },
        ),
    ]);
}

/// Sets the modified time of `p` `secs` seconds ahead of now (a file dated in the future).
fn ahead(p: &Path, secs: u64) {
    let t = std::time::SystemTime::now() + std::time::Duration::from_secs(secs);
    std::fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

/// Project `p` with one edit (12.5) saved in its draft by the open session. Returns (d, m, p).
fn saved_in_p() -> (tempfile::TempDir, MeshesModel, std::path::PathBuf) {
    let (d, mut m, p) = session_in_project("p", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(doc_values(&draft(&p)), [12.5], "premise: saved in P");
    (d, m, p)
}

mod task9 {
    use super::*;
    use sdc_gui::model::meshes::nif_edit::record_move_aside;
    use std::path::PathBuf;

    fn legacy(exported: bool) -> (tempfile::TempDir, MeshesModel, PathBuf, EditDoc) {
        let (d, mut m, p) = saved_in_p();
        m.close_edit();
        let mut old = load(&draft(&p)).unwrap().unwrap();
        old.id = None;
        if exported {
            old.export.sha256 = Some("a".repeat(64));
            old.export.ops_hash = Some("b".repeat(64));
        }
        save(&nif_doc(&export_root(&d)), &old).unwrap();
        std::fs::remove_file(draft(&p)).unwrap();
        m.open_edit();
        (d, m, p, old)
    }

    #[test]
    fn a_plain_autosave_matching_a_legacy_record_is_carried_into_the_project() {
        let (d, mut m) = export_session();
        let p = project_folder(&d, "p");
        m.open_edit();
        gloss(&mut m, 12.5);
        let mut old = load(&autosave(&d)).unwrap().unwrap();
        old.id = None;
        old.export.sha256 = Some("a".repeat(64));
        old.export.ops_hash = Some("b".repeat(64));
        assert!(old.export.owner.is_none() && old.pending());
        let record = nif_doc(&export_root(&d));
        save(&record, &old).unwrap();
        let bytes = std::fs::read(&record).unwrap();
        assert!(!draft(&p).exists());

        m.set_project_root(Some(&p));
        assert!(
            draft(&p).is_file(),
            "the carry must write the project draft"
        );
        assert_eq!(doc_values(&draft(&p)), [12.5]);
        assert!(!autosave(&d).exists());
        assert_eq!(std::fs::read(record).unwrap(), bytes);
    }

    #[test]
    fn close_keeps_a_failed_revert_of_a_legacy_draft() {
        let (_d, mut m, p, _) = legacy(false);
        let parent = draft(&p).parent().unwrap().to_owned();
        std::fs::remove_dir(&parent).unwrap();
        std::fs::write(&parent, b"cannot create the draft here").unwrap();
        assert_eq!(vals(&m), [12.5]);
        m.edit_with(|e| e.revert(0));
        assert!(vals(&m).is_empty());
        assert!(!draft(&p).exists());
        m.close_edit();
        assert!(m.edit.is_some(), "Close would reopen the legacy op");
        std::fs::remove_file(&parent).unwrap();
        m.close_edit();
        assert!(m.edit.is_none());
        m.open_edit();
        assert!(vals(&m).is_empty(), "the saved revert survives reopen");
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_winning_plain_autosave_stops_before_displacing_the_draft() {
        let (d, mut m, p) = saved_in_p();
        m.close_edit();
        let plain = autosave(&d);
        save(
            &plain,
            &with_value(load(&draft(&p)).unwrap().unwrap(), 17.5),
        )
        .unwrap();
        ahead(&plain, 3600);
        m.open_edit();
        assert_eq!(vals(&m), [17.5]);
        let lock = hold(&plain, 1);
        let roots = [p.as_path(), plain.parent().unwrap()];
        let before = support::tree_hashes(&roots);
        gloss(&mut m, 13.5);
        assert_eq!(
            support::tree_hashes(&roots),
            before,
            "neither file may move before the winner can be removed"
        );
        assert!(review_row(&m).draft_unsaved);
        drop(lock);
        let during_write = plain.clone();
        let mut lock = None;
        set_write_hook(Some(Box::new(move |stage| {
            if stage == "root checked" && lock.is_none() {
                lock = Some(hold(&during_write, 1));
            }
        })));
        gloss(&mut m, 14.5);
        set_write_hook(None);
        assert_eq!(doc_values(&draft(&p)), [17.5, 13.5, 14.5]);
        assert!(review_row(&m).draft_unsaved, "cleanup must be retried");
        gloss(&mut m, 15.5);
        assert!(!plain.exists(), "retry still owns the winning plain file");
        m.close_edit();
        m.open_edit();
        assert_eq!(vals(&m), [17.5, 13.5, 14.5, 15.5]);
    }

    #[cfg(windows)]
    #[test]
    fn failed_draft_saves_leave_no_record_backups_on_retry() {
        let (d, mut m, p, _) = unseen();
        tick(&mut m, 40.5);
        let _lock = hold(&draft(&p), 1);
        let out = export_root(&d);
        let roots = [p.as_path(), out.as_path()];
        let before = support::tree_hashes(&roots);
        for _ in 0..2 {
            export_fails(&mut m, "edits could not be saved");
            assert_eq!(
                support::tree_hashes(&roots),
                before,
                "failed prerequisite left a backup"
            );
        }
    }

    #[test]
    fn equal_installed_bytes_still_ask_and_review_marks_the_nif() {
        let (d, mut m, p, rec) = unseen();
        let out = export_root(&d);
        let path = exported(&d);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &*m.edit.as_ref().unwrap().out).unwrap();
        let roots = [p.as_path(), out.as_path()];
        let before = support::tree_hashes(&roots);
        export_fails(&mut m, NIF_UNANSWERED);
        assert_eq!(before, support::tree_hashes(&roots));
        answer(&mut m, GuardChoice::Overwrite);
        m.freeze_move_asides();
        let aside = record_move_aside(&rec).unwrap();
        let mut model = export_review(&d);
        model.set_nif_review_rows(m.nif_review_rows());
        let writes = model.review_writes();
        assert_eq!(export(&mut m), Ok(1));
        let after = support::tree_hashes(&roots);
        assert_eq!(before[&path], after[&path]);
        assert_ne!(before[&rec], after[&rec]);
        assert_eq!(before[&rec], after[&aside]);
        let diff = support::compare_listing(&writes, &before, &after, None, &Default::default());
        assert!(diff.violations.is_empty(), "{:?}", diff.violations);
        assert!(writes
            .also_updated
            .iter()
            .any(|w| w.path == path && w.marked));
    }

    #[test]
    fn quick_export_repairs_its_partial_record_while_review_stays_open() {
        let (_t, _d, mut h) = review_app();
        let e = h.state().meshes.edit.as_ref().unwrap();
        let rec = e.record_path.clone().unwrap();
        let (owner, ops_hash) = (e.doc.id.clone(), e.doc.ops_hash());
        let (_, nif, output) = nif_out(&h);
        let old = with_value(e.doc.clone(), 17.5);
        save(&rec, &old).unwrap();
        let original = std::fs::read(&rec).unwrap();
        h.state_mut().model.open_review();
        h.run_steps(4);
        let backup = review_row(&h.state().meshes).record_move_aside.unwrap();
        assert!(!backup.exists());
        let click = |h: &mut AppH| {
            right_click_3d(h);
            h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
                .click();
            h.run_steps(4);
            assert!(h.state().model.review.is_some());
        };

        h.state_mut().meshes.fail_record_write_after_nif_for_test();
        click(&mut h);
        assert!(h
            .state()
            .model
            .messages
            .entries()
            .any(|e| e.text.contains("simulated final record write failure")));
        let pre = load(&rec).unwrap().unwrap();
        assert!(owner.is_some());
        assert_eq!(pre.export.owner, owner);
        assert_eq!(pre.ops, old.ops);
        assert!(pre.export.sha256.is_none());
        assert_eq!(std::fs::read(&backup).unwrap(), original);
        assert_eq!(std::fs::read(nif).unwrap(), output);

        click(&mut h);
        let repaired = load(&rec).unwrap().unwrap();
        assert_eq!(
            repaired.export.sha256,
            Some(sha256_hex(&output)),
            "the second click must repair the record"
        );
        assert_eq!(repaired.export.ops_hash, Some(ops_hash));
        assert_eq!(std::fs::read(&backup).unwrap(), original);
        assert_eq!(moved_aside_from(&rec), [backup]);
    }

    #[test]
    fn two_quick_export_clicks_keep_the_open_reviews_backup_name() {
        let (_t, _d, mut h) = review_app();
        let e = h.state().meshes.edit.as_ref().unwrap();
        let rec = e.record_path.clone().unwrap();
        save(&rec, &with_value(e.doc.clone(), 17.5)).unwrap();
        h.state_mut().model.open_review();
        h.run_steps(4);
        let aside = record_move_aside(&rec).unwrap();
        assert!(h
            .state()
            .model
            .review_writes()
            .also_updated
            .iter()
            .any(|w| w.path == aside));
        std::fs::write(&aside, b"occupied").unwrap();
        let before = support::tree_hashes(&[rec.parent().unwrap()]);
        for attempt in 1..=2 {
            right_click_3d(&mut h);
            h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
                .click();
            h.run_steps(4);
            assert!(h.state().model.review.is_some());
            assert_eq!(
                support::tree_hashes(&[rec.parent().unwrap()]),
                before,
                "quick click {attempt}"
            );
            assert!(h
                .state()
                .model
                .messages
                .entries()
                .any(|e| e.text.contains("changed since Review opened")));
        }
    }

    #[test]
    fn an_old_draft_in_the_export_folder_moves_at_the_next_save() {
        let (d, mut m, p, _) = legacy(false);
        let record = nif_doc(&export_root(&d));
        assert_eq!(vals(&m), [12.5]);
        gloss(&mut m, 13.5);
        assert_eq!(doc_values(&draft(&p)), [12.5, 13.5]);
        assert!(!record.exists());
        assert!(m.messages.contains(&format!(
            "Moved the edits of meshes\\x.nif from {} to {}.",
            record.display(),
            draft(&p).display()
        )));
    }

    #[test]
    fn an_old_exported_draft_keeps_its_record() {
        let (d, mut m, p, old) = legacy(true);
        assert_eq!(vals(&m), [12.5]);
        gloss(&mut m, 13.5);
        assert_eq!(doc_values(&draft(&p)), [12.5, 13.5]);
        assert_eq!(
            load(&nif_doc(&export_root(&d))).unwrap().unwrap().export,
            old.export
        );
    }

    #[test]
    fn badges_read_drafts_and_records() {
        let (d, m, p) = saved_in_p();
        let mut rec = load(&draft(&p)).unwrap().unwrap();
        rec.source.data_path = "meshes/y.nif".into();
        rec.export.sha256 = Some("a".repeat(64));
        rec.export.ops_hash = Some(rec.ops_hash());
        save(
            &doc_path(&export_root(&d), &rec.source.data_path).unwrap(),
            &rec,
        )
        .unwrap();
        assert_eq!(
            badge_of(&m, "x.nif").map(DocBadge::chip),
            Some("Edit pending")
        );
        assert_eq!(badge_of(&m, "y.nif").map(DocBadge::chip), Some("Edited"));
        let record = nif_doc(&export_root(&d));
        rec.source.data_path = "meshes/x.nif".into();
        save(&record, &rec).unwrap();
        assert_eq!(badge_of(&m, "x.nif"), Some(DocBadge::Exported));
        save(&draft(&p), &with_value(rec, 9.5)).unwrap();
        assert_eq!(badge_of(&m, "x.nif"), Some(DocBadge::Pending));
    }

    #[test]
    fn a_pre_record_is_never_taken_as_an_old_draft() {
        let (d, mut m, _p) = saved_in_p();
        let e = export_root(&d);
        m.fail_record_write_after_nif_for_test();
        export_fails(&mut m, "is in place");
        m.close_edit();
        m.set_project_root(None);
        m.open_edit();
        assert!(vals(&m).is_empty());
        gloss(&mut m, 13.5);
        assert!(nif_doc(&e).is_file());
        assert!(pick_source(
            &[copy_at(&e, "out", 9)],
            Path::new("elsewhere"),
            "meshes/x.nif"
        )
        .is_none());
        // A transfer pre-record can retain pending ops from its predecessor.
        m.close_edit();
        let mut pre = load(&nif_doc(&e)).unwrap().unwrap();
        pre.ops = load(&autosave(&d)).unwrap().unwrap().ops;
        std::fs::remove_file(autosave(&d)).unwrap();
        save(&nif_doc(&e), &pre).unwrap();
        m.open_edit();
        assert!(
            vals(&m).is_empty(),
            "the owner identifies a transfer pre-record with ops"
        );
    }

    fn unseen() -> (tempfile::TempDir, MeshesModel, PathBuf, PathBuf) {
        let (d, m, p) = saved_in_p();
        let rec = nif_doc(&export_root(&d));
        save(&rec, &with_value(load(&draft(&p)).unwrap().unwrap(), 17.5)).unwrap();
        (d, m, p, rec)
    }

    #[test]
    fn zero_ops_and_no_record_refuse_even_after_reopen_or_replacement() {
        for partial in [false, true] {
            let (d, mut m, _) = saved_in_p();
            if partial {
                m.fail_record_write_after_nif_for_test();
                export_fails(&mut m, "is in place");
            } else {
                assert_eq!(export(&mut m), Ok(1));
            }
            assert!(m.undo_edit());
            std::fs::remove_file(nif_doc(&export_root(&d))).unwrap();
            if partial {
                std::fs::write(exported(&d), b"changed externally").unwrap();
            } else {
                m.close_edit();
                m.open_edit();
            }
            let out = export_root(&d);
            let before = support::tree_hashes(&[&out]);
            export_fails(&mut m, NIF_INSTALLED_UNRECORDED);
            assert_eq!(before, support::tree_hashes(&[&out]));
        }
    }

    // Cache a parse failure, then repair the bytes without changing the cache's length or timestamp.
    fn repair_partial_record(h: &mut AppH) {
        let path = h
            .state()
            .meshes
            .edit
            .as_ref()
            .unwrap()
            .record_path
            .clone()
            .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, vec![0xff; bytes.len()]).unwrap();
        make_old(&path);
        h.run_steps(3);
        assert!(review_row(&h.state().meshes)
            .blocked
            .unwrap()
            .contains("cannot be read"));
        let modified = path.metadata().unwrap().modified().unwrap();
        std::fs::write(&path, bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        h.run_steps(3);
        assert!(
            review_row(&h.state().meshes).blocked.is_some(),
            "the metadata cache still holds the blocker"
        );
    }

    #[test]
    fn review_refreshes_a_repaired_record_with_unchanged_metadata() {
        let (_t, _d, mut h) = review_app();
        let m = &mut h.state_mut().meshes;
        m.fail_record_write_after_nif_for_test();
        export_fails(m, "is in place");
        repair_partial_record(&mut h);
        h.state_mut().model.open_review();
        h.run_steps(4);
        assert_eq!(
            h.state().model.nif_review_rows()[0].blocked,
            None,
            "Review rereads the record"
        );
        h.get_by_label_contains("its record could not be saved");
    }

    #[test]
    fn partial_export_shows_its_repair_in_review_and_the_foreign_hover() {
        let (_t, _d, mut h) = review_app();
        let m = &mut h.state_mut().meshes;
        m.fail_record_write_after_nif_for_test();
        export_fails(m, "is in place");
        assert_eq!(m.quick_export_note(), Some(NIF_NOT_RECORDED));
        assert_eq!(chip_of(m, "x.nif"), Some(DocBadge::Pending));
        repair_partial_record(&mut h);
        right_click_3d(&mut h);
        assert!(
            !is_disabled(&h, EXPORT_THIS_NIF),
            "the menu rereads the repaired record"
        );
        h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
            .hover();
        h.run_steps(TOOLTIP_STEPS);
        h.get_by_label(NIF_NOT_RECORDED);
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        h.state_mut().meshes.close_edit();
        h.state_mut().meshes.open_edit();
        h.run_steps(4);
        right_click_3d(&mut h);
        let button = h
            .get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
            .rect()
            .center();
        h.hover_at(button);
        h.run_steps(TOOLTIP_STEPS);
        h.get_by_label_contains("Open Review to answer Keep or Overwrite for the installed NIF");
        h.state_mut().model.open_review();
        h.run_steps(4);
        h.get_by_label_contains(NIF_NOT_RECORDED);
    }

    #[test]
    fn final_wave_review_press_refuses_an_unlisted_draft_in_the_app() {
        let (_t, _d, mut h) = review_app();
        h.state_mut().model.open_review();
        h.run_steps(4);
        let draft = h.state().meshes.edit.as_ref().unwrap().draft_path.clone();
        assert!(!h
            .state()
            .model
            .review_writes()
            .also_updated
            .iter()
            .any(|w| w.path == draft));
        h.state_mut().model.export_from_review();
        tick(&mut h.state_mut().meshes, 31.5);
        let before = std::fs::read(&draft).unwrap();
        assert!(h.state_mut().model.wait_idle(Duration::from_secs(60)));
        h.run_steps(4);
        assert_eq!(std::fs::read(&draft).unwrap(), before);
        assert!(
            h.state()
                .meshes
                .edit
                .as_ref()
                .unwrap()
                .export_note
                .as_ref()
                .is_some_and(|(why, failed)| *failed && why.contains("Review did not list")),
            "the app did not enforce the paths at the press"
        );
    }

    #[test]
    fn opening_review_in_the_app_freezes_the_record_backup() {
        let (_t, _d, mut h) = review_app();
        let edit = h.state().meshes.edit.as_ref().unwrap();
        let rec = edit.record_path.clone().unwrap();
        let old = with_value(edit.doc.clone(), 17.5);
        save(&rec, &old).unwrap();
        let label = support::header_export_label(&h);
        h.get_by_role_and_label(AkRole::Button, &label).click();
        for _ in 0..4 {
            h.step();
            if h.state().model.review.is_some() {
                break;
            }
        }
        assert!(h.state().model.review.is_some(), "the header opened Review");
        let aside = record_move_aside(&rec).unwrap();
        let listed = |app: &sdc_gui::app::SdcApp| {
            app.model
                .review_writes()
                .also_updated
                .iter()
                .any(|w| w.path == aside)
        };
        assert!(listed(h.state()));
        assert!(
            h.query_all_by_label_contains(aside.file_name().unwrap().to_str().unwrap())
                .next()
                .is_some(),
            "the first drawn inventory names the backup"
        );
        assert!(
            h.state()
                .model
                .review_writes_at_open()
                .also_updated
                .iter()
                .any(|w| w.path == aside),
            "the inventory snapshot is the one the app showed on the opening frame"
        );
        make_old(&rec);
        h.run_steps(4);
        assert!(listed(h.state()));
        export_fails(&mut h.state_mut().meshes, "changed since Review opened");
        assert!(!aside.exists());
        h.state_mut().model.close_review();
        h.run_steps(4);
        h.get_by_label("Textures view").click();
        h.run_steps(4);
        assert!(!sdc_gui::ui::header::meshes_view_active(&h.ctx));
        let label = support::header_export_label(&h);
        h.get_by_role_and_label(AkRole::Button, &label).click();
        for _ in 0..4 {
            h.step();
            if h.state().model.review.is_some() {
                break;
            }
        }
        let fresh = record_move_aside(&rec).unwrap();
        assert_ne!(fresh, aside);
        assert!(h
            .state()
            .model
            .review_writes_at_open()
            .also_updated
            .iter()
            .any(|w| w.path == fresh));
        h.get_by_label_contains(fresh.file_name().unwrap().to_str().unwrap());
        assert!(h
            .state()
            .model
            .review_writes()
            .also_updated
            .iter()
            .any(|w| w.path == fresh));
        assert_eq!(export(&mut h.state_mut().meshes), Ok(1));
    }

    #[test]
    fn a_recovered_draft_backup_is_listed_before_export() {
        let (d, mut m) = export_session();
        let (p, k) = open_on_a_newer_kept_autosave(&d, &mut m, |doc| with_value(doc, 9.5));
        // The scan store, its autosaves, the project and the export folder all live under this root.
        let roots = [d.path()];
        let before = support::tree_hashes(&roots);
        m.freeze_move_asides();
        let mut model = export_review(&d);
        model.set_nif_review_rows(m.nif_review_rows());
        let writes = model.review_writes();
        assert_eq!(export(&mut m), Ok(1));
        let backups = moved_aside_from(&draft(&p));
        assert_eq!(backups.len(), 1);
        assert_eq!(doc_values(&backups[0]), [7.5]);
        assert!(writes.also_updated.iter().any(|w| w.path == backups[0]));
        assert!(!k.exists());
        let diff = support::compare_listing(
            &writes,
            &before,
            &support::tree_hashes(&roots),
            Some(d.path()),
            &Default::default(),
        );
        assert!(diff.violations.is_empty(), "{:?}", diff.violations);
        assert!(writes.also_updated.iter().any(|w| w.path == k && w.marked));
    }

    #[test]
    fn a_taken_record_backup_name_stops_before_any_write() {
        let (d, mut m, p, rec) = unseen();
        make_old(&rec);
        let secs = rec
            .metadata()
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let stem = rec.file_stem().unwrap().to_str().unwrap();
        let first = rec.with_file_name(format!("{stem}.{secs}.toml"));
        let second = rec.with_file_name(format!("{stem}.{secs}-2.toml"));
        std::fs::write(first, b"existing").unwrap();
        assert_eq!(record_move_aside(&rec).unwrap(), second);
        m.freeze_move_asides();
        std::fs::write(&second, b"taken").unwrap();
        let out = export_root(&d);
        let roots = [p.as_path(), out.as_path()];
        let before = support::tree_hashes(&roots);
        export_fails(&mut m, "changed since Review opened");
        assert_eq!(before, support::tree_hashes(&roots));
    }

    #[test]
    fn saving_a_migrated_draft_keeps_a_changed_legacy_file() {
        let (d, mut m, p, old) = legacy(false);
        let rec = nif_doc(&export_root(&d));
        save(&rec, &with_value(old, 17.5)).unwrap();
        gloss(&mut m, 13.5);
        assert_eq!(doc_values(&draft(&p)), [12.5, 13.5]);
        assert_eq!(doc_values(&rec), [17.5]);
    }

    #[test]
    fn review_lists_the_old_document_removed_after_switching_export_folders() {
        let (d, mut m, p, _) = legacy(false);
        let original = export_root(&d);
        let old = nif_doc(&original);
        let next = project_folder(&d, "next-export");
        m.set_nif_export_root(Some(next.clone()));
        let mut model = export_review(&d);
        model.set_export_folder(next.clone());
        m.freeze_move_asides();
        model.set_nif_review_rows(m.nif_review_rows());
        let writes = model.review_writes();
        assert!(
            writes.also_updated.iter().any(|w| w.path == old),
            "Review omitted the old document"
        );
        let roots = [original.as_path(), next.as_path(), p.as_path()];
        let before = support::tree_hashes(&roots);
        assert_eq!(export(&mut m), Ok(1));
        assert!(!old.exists());
        let diff = support::compare_listing(
            &writes,
            &before,
            &support::tree_hashes(&roots),
            None,
            &Default::default(),
        );
        assert!(diff.violations.is_empty(), "{:?}", diff.violations);
    }

    #[test]
    fn a_taken_draft_backup_is_reported_on_the_pending_row() {
        let (d, mut m) = export_session();
        let (p, _) = open_on_a_newer_kept_autosave(&d, &mut m, |doc| with_value(doc, 9.5));
        m.freeze_move_asides();
        let offered = review_row(&m).draft_backup.unwrap();
        std::fs::write(&offered, b"taken").unwrap();
        assert!(export(&mut m).is_err());
        let mut model = export_review(&d);
        model.set_nif_review_rows(m.nif_review_rows());
        model.open_review();
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(1400.0, 900.0))
            .build_ui_state(sdc_gui::ui::review::tab, model);
        h.run_steps(4);
        h.get_by_label_contains("The draft changed since Review opened.");
        assert_eq!(doc_values(&draft(&p)), [7.5]);
        assert_eq!(std::fs::read(&offered).unwrap(), b"taken");
        assert!(!exported(&d).exists());
        m.freeze_move_asides();
        assert_eq!(export(&mut m), Ok(1));
        assert_eq!(doc_values(&draft(&p)), [9.5]);
    }

    #[test]
    fn refreshing_the_record_updates_the_live_repair_chip() {
        let (d, mut m, _) = saved_in_p();
        assert_eq!(export(&mut m), Ok(1));
        assert_eq!(chip_of(&m, "x.nif"), Some(DocBadge::Exported));
        std::fs::write(exported(&d), b"external NIF").unwrap();
        m.refresh_export_record();
        assert!(m.edit.as_ref().unwrap().pending());
        assert_eq!(chip_of(&m, "x.nif"), Some(DocBadge::Pending));
        m.close_edit();
        // Note KG: closed, it still has something to export, so the chip and the row stay.
        assert_eq!(chip_of(&m, "x.nif"), Some(DocBadge::Pending));
        assert_eq!(review_row(&m).path, "meshes/x.nif");
    }

    #[test]
    fn nif_review_lists_every_file_the_export_changes() {
        let (d, mut m, p, rec) = unseen();
        let out = export_root(&d);
        let roots = [p.as_path(), out.as_path()];
        let before = support::tree_hashes(&roots);
        let aside = record_move_aside(&rec).unwrap();
        let mut model = export_review(&d);
        m.freeze_move_asides();
        model.set_nif_review_rows(m.nif_review_rows());
        let writes = model.review_writes();
        assert!(writes.also_updated.iter().any(|w| w.path == aside && w.hover ==
            "Edits not yet exported that were saved in this folder. They are kept under this name, not overwritten."));
        assert_eq!(export(&mut m), Ok(1));
        assert_eq!(doc_values(&aside), [17.5]);
        let after = support::tree_hashes(&roots);
        let diff = support::compare_listing(&writes, &before, &after, None, &Default::default());
        assert!(diff.violations.is_empty(), "{:?}", diff.violations);
        assert_eq!(
            diff.changed,
            support::listed(&writes)
                .into_iter()
                .map(|w| w.path)
                .collect()
        );
    }

    #[test]
    fn a_record_rewritten_after_review_opened_stops_its_export() {
        let (d, mut m, p, rec) = unseen();
        m.freeze_move_asides();
        make_old(&rec);
        let out = export_root(&d);
        let roots = [p.as_path(), out.as_path()];
        let before = support::tree_hashes(&roots);
        export_fails(
            &mut m,
            "The edit file beside meshes\\x.nif changed since Review opened. Open Review again.",
        );
        assert_eq!(before, support::tree_hashes(&roots));
    }

    #[test]
    fn replacing_a_draft_after_review_cannot_create_an_unlisted_backup() {
        let (d, mut m, p) = saved_in_p();
        tick(&mut m, 40.5);
        m.freeze_move_asides();
        assert!(review_row(&m).draft_backup.is_none());
        save(
            &draft(&p),
            &with_value(load(&draft(&p)).unwrap().unwrap(), 17.5),
        )
        .unwrap();
        let out = export_root(&d);
        let roots = [p.as_path(), out.as_path()];
        let before = support::tree_hashes(&roots);
        export_fails(&mut m, "draft changed since Review opened");
        assert_eq!(before, support::tree_hashes(&roots));
    }

    #[cfg(windows)]
    #[test]
    fn final_wave_failed_pre_record_removes_its_backup() {
        let (d, mut m, _, rec) = unseen();
        m.freeze_move_asides();
        let aside = record_move_aside(&rec).unwrap();
        read_only(&rec, true);
        let result = export(&mut m);
        read_only(&rec, false);
        assert!(result.is_err());
        assert!(!exported(&d).exists());
        assert!(!aside.exists(), "failed pre-record left its backup");
        assert_eq!(export(&mut m), Ok(1));
    }

    #[cfg(windows)]
    #[test]
    fn final_wave_legacy_cleanup_reports_the_saved_draft() {
        let (d, mut m, p, _) = legacy(false);
        let old = nif_doc(&export_root(&d));
        let lock = hold(&old, 1);
        tick(&mut m, 30.5);
        let result = export(&mut m);
        drop(lock);
        assert!(draft(&p).is_file());
        assert!(old.is_file());
        let why = result.expect_err("failed cleanup must stop before the NIF");
        assert!(why.contains("draft was saved"), "{why}");
        assert!(!exported(&d).exists());
        assert_eq!(export(&mut m), Ok(1));
    }

    #[test]
    fn a_quick_export_moves_an_unseen_record_aside_without_review() {
        let (d, mut m, _, rec) = unseen();
        let aside = record_move_aside(&rec).unwrap();
        m.quick_export();
        assert!(exported(&d).is_file());
        assert_eq!(doc_values(&aside), [17.5]);
        assert_eq!(m.quick_export_result.take(), Some(Ok(1)));
    }
}

/// Review round 4 (Critical "Rename P to P2 ..." and Important "deny metadata access ...", ruling E6-P): a leave is
/// allowed only where the next open loads the live ops: the session's home, or a switch destination whose draft carries
/// this session's draft id, checked as the home is (its own files, then the selection with the plain autosave). Each
/// row's first words are the review's sequence.
#[test]
fn a_leave_is_allowed_only_where_the_next_open_loads_the_ops() {
    let mut rows: Vec<(&str, fn())> = vec![
        (
            "rename P to P2, leave P's draft holding X, put a newer plain autosave holding Y, open P2",
            || {
                let (d, mut m, p) = saved_in_p();
                make_old(&draft(&p));
                let p2 = d.path().join("p2");
                std::fs::rename(&p, &p2).unwrap();
                let y = with_value(load(&draft(&p2)).unwrap().unwrap(), 99.5);
                save(&autosave(&d), &y).unwrap();
                age(&autosave(&d), 60); // newer than P's draft, older than anything the switch writes
                m.set_project_root(Some(&p2));
                assert_eq!(
                    vals(&m),
                    [12.5],
                    "the switch is refused or P2 loads the live ops, never Y"
                );
            },
        ),
        (
            "a destination whose draft has the same ops under another id is not the session's place",
            || {
                let (d, mut m, p) = saved_in_p();
                let q = project_folder(&d, "q");
                let mut theirs = load(&draft(&p)).unwrap().unwrap();
                theirs.id = Some("0123456789abcdef".into());
                save(&draft(&q), &theirs).unwrap();
                let id = id_of(&p);
                std::fs::remove_dir_all(&p).unwrap();
                m.set_project_root(Some(&q));
                assert_eq!(
                    m.edit.as_ref().unwrap().draft_path,
                    draft(&p),
                    "the home decides: the session stays"
                );
                assert_eq!(doc_values(&kept(&d, &id)), [12.5], "kept under its own id");
            },
        ),
        (
            "a no-project destination is not the session's place, whatever the plain autosave holds",
            || {
                let (d, mut m, p) = saved_in_p();
                std::fs::create_dir_all(autosave(&d).parent().unwrap()).unwrap();
                std::fs::copy(draft(&p), autosave(&d)).unwrap(); // the shared file holds the same ops
                let id = id_of(&p);
                std::fs::remove_dir_all(&p).unwrap();
                m.set_project_root(None);
                assert_eq!(
                    m.edit.as_ref().unwrap().draft_path,
                    draft(&p),
                    "the home decides: the session stays"
                );
                assert_eq!(doc_values(&kept(&d, &id)), [12.5], "kept under its own id");
            },
        ),
    ];
    rows.extend(windows_rows_p());
    table(&rows);
}

/// E6-P's rows that need Windows (a junction).
#[cfg(windows)]
fn windows_rows_p() -> Vec<(&'static str, fn())> {
    vec![(
        "open the newer kept edit, revert to the older draft's ops while the draft cannot be replaced, deny metadata \
         access to the kept directory, then Close and restore access",
        a_kept_autosave_that_cannot_be_checked_is_not_absent,
    )]
}

#[cfg(not(windows))]
fn windows_rows_p() -> Vec<(&'static str, fn())> {
    vec![]
}

/// Points `link` at `target` with a directory junction (no privilege needed). A junction at its own path is a loop:
/// every path through it fails with "cannot be resolved" (error 1921), not "not found".
#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let ok = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "mklink /J {}", link.display());
}

/// E6-P's unknown row: the kept autosave's folder cannot be checked (a junction loop stands in for denied metadata
/// access: an ACL deny does not stop Windows reading a file's attributes), so whether the newer kept edit is there is
/// unknown, and unknown is not absent.
#[cfg(windows)]
fn a_kept_autosave_that_cannot_be_checked_is_not_absent() {
    let (d, mut m) = export_session();
    let (p, k) = open_on_a_newer_kept_autosave(&d, &mut m, |doc| {
        let mut two = doc.clone();
        two.ops.push(with_value(doc, 9.5).ops.remove(0));
        two
    });
    assert_eq!(vals(&m), [7.5, 9.5], "premise: the kept autosave opened");
    let lock = hold(&draft(&p), 1);
    m.edit_with(|e| e.revert(1));
    assert_eq!(vals(&m), [7.5], "premise: reverted to the draft's ops");
    let (dir, real) = (d.path().join("nif-edits"), d.path().join("nif-edits-real"));
    std::fs::rename(&dir, &real).unwrap();
    junction(&dir, &dir);
    let unknown = std::fs::metadata(&k).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound);
    m.close_edit();
    let refused = m.edit.is_some();
    std::fs::remove_dir(&dir).unwrap(); // the junction only
    std::fs::rename(&real, &dir).unwrap();
    drop(lock);
    assert!(unknown, "premise: the kept autosave cannot be checked");
    assert!(refused, "Close is refused while it cannot tell");
    m.close_edit();
    assert!(m.edit.is_none(), "with access back, Close saves and ends");
    m.open_edit();
    assert_eq!(vals(&m), [7.5], "the reverted op is not restored");
}

/// Review round 4 (Critical "Export X in A, copy that record to export folder B ...", Important "Open P with an older
/// kept loser ..." and "Give kept, draft and plain successively later future timestamps ...", ruling E6-Q): a
/// remembered fingerprint belongs to the one pathname it was taken from, and a remembered loser is kept.
#[test]
fn ownership_is_of_one_pathname() {
    let mut rows: Vec<(&str, fn())> = vec![
        (
            "export X in A, copy that record to export folder B, add Y, select B, undo Y and X, then Export",
            || {
                let (d, mut m, _p) = saved_in_p();
                let (a, b) = (export_root(&d), d.path().join(r"mods\Other"));
                assert_eq!(export(&mut m), Ok(1), "X recorded in A");
                std::fs::create_dir_all(nif_doc(&b).parent().unwrap()).unwrap();
                std::fs::copy(nif_doc(&a), nif_doc(&b)).unwrap();
                let theirs = std::fs::read(nif_doc(&b)).unwrap();
                gloss(&mut m, 13.5);
                m.set_nif_export_root(Some(b.clone()));
                assert!(m.undo_edit() && m.undo_edit());
                assert!(m.edit.as_ref().unwrap().doc.ops.is_empty(), "premise: no ops");
                let r = export(&mut m);
                assert_eq!(
                    std::fs::read(nif_doc(&b)).unwrap(),
                    theirs,
                    "B's record still has its bytes: {r:?}"
                );
                assert!(!b.join(r"meshes\x.nif").exists(), "no NIF in B: {r:?}");
                let why = r.unwrap_err();
                assert!(why.contains("holds other edits"), "the export says why: {why}");
            },
        ),
        (
            "give kept, draft and plain successively later future timestamps, then carry the winning plain edit into \
             P and quit",
            || {
                let (d, mut m) = export_session();
                let (p, k) = three_versions(&d, &mut m);
                ahead(&k, 3600);
                ahead(&draft(&p), 7200);
                ahead(&autosave(&d), 10800);
                m.set_project_root(Some(&p));
                assert_eq!(vals(&m), [12.5], "premise: the live edit is the newest");
                drop(m); // quit
                let mut m = restart(&d, &p);
                m.open_edit();
                assert_eq!(vals(&m), [12.5], "the carried ops load");
            },
        ),
    ];
    rows.extend(windows_rows_q());
    table(&rows);
}

/// E6-Q's rows that need Windows (a share-mode lock).
#[cfg(windows)]
fn windows_rows_q() -> Vec<(&'static str, fn())> {
    vec![
        (
            "open P with an older kept loser, replace the loser with another edit, make P's draft unreplaceable, edit \
             and Close",
            a_replaced_kept_loser_stays_at_its_name,
        ),
        (
            "the same, with one edit saved into the draft before the draft becomes unreplaceable",
            a_replaced_kept_loser_stays_remembered_after_a_draft_save,
        ),
    ]
}

/// E6-Q's cleanup row: a draft save that finds the loser replaced leaves it and keeps it remembered, so the later kept
/// fallback still compares it (forgetting it let the fallback move the replacement aside by a second route).
#[cfg(windows)]
fn a_replaced_kept_loser_stays_remembered_after_a_draft_save() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    project_with_a_draft(&mut m, &p);
    let k = kept(&d, &id_of(&p));
    save(&k, &with_value(load(&draft(&p)).unwrap().unwrap(), 9.5)).unwrap();
    make_old(&k);
    m.open_edit();
    assert_eq!(vals(&m), [7.5], "premise: the draft won");
    save(&k, &with_value(load(&draft(&p)).unwrap().unwrap(), 99.5)).unwrap();
    let replaced = std::fs::read(&k).unwrap();
    gloss(&mut m, 12.5);
    assert_eq!(
        doc_values(&draft(&p)),
        [7.5, 12.5],
        "premise: the draft saved"
    );
    let lock = hold(&draft(&p), 1);
    gloss(&mut m, 13.5);
    m.close_edit();
    let (bytes, aside, open) = (
        std::fs::read(&k).unwrap(),
        moved_aside_from(&k),
        m.edit.is_some(),
    );
    drop(lock);
    assert_eq!(bytes, replaced, "its bytes are still at its name");
    assert!(aside.is_empty(), "nothing moved aside: {aside:?}");
    assert!(open, "the leave is refused: nowhere took the edit");
}

#[cfg(not(windows))]
fn windows_rows_q() -> Vec<(&'static str, fn())> {
    vec![]
}

/// E6-Q's kept-fallback row: the fallback writer compares the remembered loser for its pathname, as the cleanup does.
#[cfg(windows)]
fn a_replaced_kept_loser_stays_at_its_name() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    project_with_a_draft(&mut m, &p);
    let k = kept(&d, &id_of(&p));
    save(&k, &with_value(load(&draft(&p)).unwrap().unwrap(), 9.5)).unwrap();
    make_old(&k);
    m.open_edit();
    assert_eq!(vals(&m), [7.5], "premise: the draft won");
    save(&k, &with_value(load(&draft(&p)).unwrap().unwrap(), 99.5)).unwrap();
    let replaced = std::fs::read(&k).unwrap();
    let lock = hold(&draft(&p), 1);
    gloss(&mut m, 12.5);
    m.close_edit();
    let (bytes, aside, open) = (
        std::fs::read(&k).unwrap(),
        moved_aside_from(&k),
        m.edit.is_some(),
    );
    drop(lock);
    assert_eq!(bytes, replaced, "its bytes are still at its name");
    assert!(aside.is_empty(), "nothing moved aside: {aside:?}");
    assert!(open, "the leave is refused: nowhere took the edit");
}

/// Review round 4 (Critical "Edit without a project, make plain unwritable, request fresh P ..." and Important "Carry
/// X into P with `_sdc` blocked by a file ...", ruling E6-R): every route by which a no-project edit enters P runs the
/// one carry, and its failure stays until P's own files would load the live ops.
#[test]
fn every_route_into_a_project_runs_the_one_carry() {
    table(&[
        (
            "edit without a project, make plain unwritable, request fresh P, restore write access, and make one more \
             edit",
            || {
                let (d, mut m) = export_session();
                let p = project_folder(&d, "p");
                m.open_edit();
                gloss(&mut m, 12.5);
                read_only(&autosave(&d), true);
                gloss(&mut m, 13.5); // not saved
                m.set_project_root(Some(&p));
                assert_eq!(
                    m.edit.as_ref().unwrap().draft_path,
                    autosave(&d),
                    "premise: the switch waits"
                );
                read_only(&autosave(&d), false);
                gloss(&mut m, 14.5);
                assert_eq!(
                    doc_values(&draft(&p)),
                    [12.5, 13.5, 14.5],
                    "P's draft holds the edit after the retry"
                );
                if autosave(&d).exists() {
                    std::fs::remove_file(autosave(&d)).unwrap();
                }
                drop(m); // quit
                let mut m = restart(&d, &p);
                m.open_edit();
                assert_eq!(vals(&m), [12.5, 13.5, 14.5], "reopening P loads it");
            },
        ),
        (
            "carry X into P with _sdc blocked by a file, leave the obstruction in place, make edit Y, then quit and \
             reopen P",
            || {
                let (d, mut m) = export_session();
                let p = project_folder(&d, "p");
                m.open_edit();
                gloss(&mut m, 12.5);
                std::fs::write(p.join("_sdc"), b"a file").unwrap();
                m.set_project_root(Some(&p));
                assert_eq!(vals(&m), [12.5], "premise: carried, P's draft not written");
                gloss(&mut m, 13.5);
                let why = m.edit.as_ref().unwrap().export_block().unwrap_or_default();
                assert!(
                    why.starts_with("Could not save the edits of"),
                    "the reason is still shown: {why}"
                );
                assert_eq!(m.quick_export_block().as_deref(), Some(why.as_str()));
                std::fs::remove_file(p.join("_sdc")).unwrap();
                gloss(&mut m, 14.5);
                assert_eq!(
                    doc_values(&draft(&p)),
                    [12.5, 13.5, 14.5],
                    "the next save writes P's draft"
                );
                assert!(!m
                    .edit
                    .as_ref()
                    .unwrap()
                    .export_block()
                    .is_some_and(|w| w.starts_with("Could not save the edits of")));
                drop(m); // quit
                let mut m = restart(&d, &p);
                m.open_edit();
                assert_eq!(vals(&m), [12.5, 13.5, 14.5], "reopening P loads X and Y");
            },
        ),
        (
            "a refused Close whose retry reaches only the kept autosave keeps its reason (nothing waits)",
            || {
                let (d, mut m, a) = session_in_project("a", None);
                m.open_edit();
                std::fs::write(a.join("_sdc"), b"a file").unwrap(); // the project's draft cannot be written
                gloss(&mut m, 12.5);
                m.close_edit();
                assert!(m.edit.is_some(), "premise: Close refused");
                gloss(&mut m, 13.5);
                let id = m.edit.as_ref().unwrap().doc.id.clone().unwrap();
                assert_eq!(doc_values(&kept(&d, &id)), [12.5, 13.5], "premise: kept only");
                let why = m.edit.as_ref().unwrap().export_block().unwrap_or_default();
                assert!(
                    why.starts_with("Could not save the edits of"),
                    "the reason is still shown: {why}"
                );
            },
        ),
    ]);
}

/// Review round 4 (Critical "Export X, undo to zero, move its record away ..." and Important "Produce drift in A, then
/// choose an empty B ...", ruling E6-S): Export decides on the record and the installed NIF it reads then; derived
/// export state belongs to the present folder's files only.
#[test]
fn export_decides_on_what_it_reads_then() {
    table(&[
        (
            "export X, undo to zero, move its record away while the session stays open, then click Export",
            || {
                let (d, mut m, _p) = saved_in_p();
                assert_eq!(export(&mut m), Ok(1));
                let nif_x = std::fs::read(exported(&d)).unwrap();
                assert!(m.undo_edit());
                let rec = nif_doc(&export_root(&d));
                std::fs::rename(&rec, d.path().join("moved.toml")).unwrap();
                m.messages.clear();
                let r = export(&mut m);
                assert_eq!(
                    std::fs::read(exported(&d)).unwrap(),
                    nif_x,
                    "the NIF is not replaced: {r:?}"
                );
                assert!(!rec.exists(), "no empty record is written: {r:?}");
                assert!(
                    !m.messages.iter().any(|l| l.starts_with("Exported ")),
                    "{:?}",
                    m.messages
                );
            },
        ),
        (
            "with the record in place, replace the installed NIF and answer Overwrite with zero ops",
            || {
                let (d, mut m, _p) = saved_in_p();
                assert_eq!(export(&mut m), Ok(1));
                assert!(m.undo_edit());
                std::fs::write(exported(&d), b"another program's NIF").unwrap();
                answer(&mut m, GuardChoice::Overwrite);
                let r = export(&mut m);
                assert_eq!(
                    std::fs::read(exported(&d)).unwrap(),
                    b"another program's NIF",
                    "not replaced: {r:?}"
                );
                let why = r.unwrap_err();
                assert!(why.contains("holds an edit that was undone"), "blocked: {why}");
            },
        ),
        (
            "produce drift in A, then choose an empty B with no record or installed NIF",
            || {
                let (d, mut m, _p) = session_in_project("p", None);
                partial_y_undone_to_x(&d, &mut m);
                assert_eq!(m.quick_export_note(), Some(NIF_NOT_RECORDED), "premise: drift in A");
                let b = d.path().join(r"mods\Other");
                std::fs::create_dir_all(&b).unwrap();
                m.set_nif_export_root(Some(b));
                assert_eq!(m.quick_export_note(), None, "no hover from A");
                assert!(m.undo_edit(), "to zero ops in B");
                let why = m.quick_export_block().unwrap_or_default();
                assert!(!why.contains("undone"), "no block from A: {why}");
                let row = m.nif_review_rows().first().and_then(|r| r.blocked.clone());
                assert!(!row.is_some_and(|w| w.contains("undone")), "no row block from A");
            },
        ),
    ]);
}

// ---- Review round 5 ----

/// Review round 5 (Critical "Save X in P, rename P to P2, undo X ..." and Important "put an older autosave at the kept
/// or plain name, deny reads of its contents ...", rulings E6-P2, E6-P3): a home that is gone, and a candidate whose
/// contents cannot be read, are "cannot tell", never "no edits" or "older".
#[test]
fn a_vanished_home_or_an_unreadable_candidate_cannot_tell() {
    let mut rows: Vec<(&str, fn())> =
        vec![(
        "save X in P, rename P to P2, undo X while the editor still points at P, then select P2",
        || {
            let (d, mut m, p) = saved_in_p();
            let p2 = d.path().join("p2");
            std::fs::rename(&p, &p2).unwrap();
            assert!(m.undo_edit());
            assert!(vals(&m).is_empty(), "premise: undone");
            m.set_project_root(Some(&p2));
            assert!(vals(&m).is_empty(), "refused, or P2 loads the undo: never X");
            m.close_edit();
            if m.edit.is_none() {
                m.open_edit();
            }
            assert!(vals(&m).is_empty(), "the next open loads the undo");
        },
    )];
    rows.extend(windows_rows_p3());
    table(&rows);
}

/// E6-P3's rows that need Windows (a share-mode lock that leaves attributes readable and contents not).
#[cfg(windows)]
fn windows_rows_p3() -> Vec<(&'static str, fn())> {
    vec![
        (
            "save X in P, put an older autosave at the kept name, deny reads of its contents, then Close",
            || older_candidate_unreadable(true),
        ),
        (
            "save X in P, put an older autosave at the plain name, deny reads of its contents, then Close",
            || older_candidate_unreadable(false),
        ),
    ]
}

#[cfg(not(windows))]
fn windows_rows_p3() -> Vec<(&'static str, fn())> {
    vec![]
}

/// E6-P3's row: an older candidate (the kept autosave of the draft's id, or the plain autosave) whose contents cannot
/// be read keeps the session open until it can be read.
#[cfg(windows)]
fn older_candidate_unreadable(at_kept: bool) {
    let (d, mut m, p) = saved_in_p();
    let f = match at_kept {
        true => kept(&d, &id_of(&p)),
        false => autosave(&d),
    };
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    save(&f, &with_value(load(&draft(&p)).unwrap().unwrap(), 99.5)).unwrap();
    age(&f, 3600);
    let lock = hold(&f, 0);
    let attributes = std::fs::metadata(&f).is_ok();
    m.close_edit();
    let refused = m.edit.is_some();
    drop(lock);
    assert!(attributes, "premise: its attributes are readable");
    assert!(refused, "Close is refused while it cannot be read");
    m.close_edit();
    assert!(m.edit.is_none(), "once it can be read, Close ends");
    m.open_edit();
    assert_eq!(vals(&m), [12.5], "the older autosave does not open");
}

/// Review round 5 (Important "Open a future-dated draft with an older kept loser, lock the draft against replacement,
/// edit, attempt Close, then edit again", ruling E6-Q2): once the session's kept file is published at the loser's name,
/// the loser it displaced is retired; the session's own file there is replaced by its next save.
#[cfg(windows)]
#[test]
fn a_loser_the_session_displaced_is_retired() {
    table(&[
        (
            "open a future-dated draft with an older kept loser, lock the draft against replacement, edit, attempt \
             Close, then edit again",
            || displaced_loser(false),
        ),
        (
            "the same with the draft replaced by another program before the lock",
            || displaced_loser(true),
        ),
    ]);
}

/// E6-Q2's rows; `foreign_draft`: the draft holds bytes the session never loaded, so its save stops before the draft.
#[cfg(windows)]
fn displaced_loser(foreign_draft: bool) {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    project_with_a_draft(&mut m, &p);
    let k = kept(&d, &id_of(&p));
    save(&k, &with_value(load(&draft(&p)).unwrap().unwrap(), 9.5)).unwrap();
    make_old(&k);
    ahead(&draft(&p), 3600);
    m.open_edit();
    assert_eq!(vals(&m), [7.5], "premise: the draft won");
    if foreign_draft {
        save(
            &draft(&p),
            &with_value(load(&draft(&p)).unwrap().unwrap(), 8.5),
        )
        .unwrap();
        ahead(&draft(&p), 3600);
    }
    let lock = hold(&draft(&p), 1);
    gloss(&mut m, 12.5);
    m.close_edit();
    let refused = m.edit.is_some();
    gloss(&mut m, 13.5);
    let kept_now = load(&k).ok().flatten().map(|_| doc_values(&k));
    drop(lock);
    assert!(refused, "premise: the future-dated draft still wins");
    assert_eq!(
        kept_now,
        Some(vec![7.5, 12.5, 13.5]),
        "the latest edit is kept on disk"
    );
}

/// Review round 5 (Critical "Give kept, draft and plain successively later future timestamps, hold kept readable but
/// deny its rename, carry plain into P, then quit and reopen", ruling E6-R2): a carry that cannot move the loser aside
/// replaces no draft and deletes no plain autosave; it stays failed with its reason.
#[cfg(windows)]
#[test]
fn a_carry_finishes_only_when_its_cleanup_did() {
    let (d, mut m) = export_session();
    let (p, k) = three_versions(&d, &mut m);
    ahead(&k, 3600);
    ahead(&draft(&p), 7200);
    ahead(&autosave(&d), 10800);
    let (theirs, plain) = (
        std::fs::read(draft(&p)).unwrap(),
        std::fs::read(autosave(&d)).unwrap(),
    );
    let lock = hold(&k, 1);
    m.set_project_root(Some(&p));
    let why = m.edit.as_ref().unwrap().export_block().unwrap_or_default();
    let (draft_now, plain_now) = (
        std::fs::read(draft(&p)).ok(),
        std::fs::read(autosave(&d)).ok(),
    );
    drop(lock);
    assert_eq!(draft_now, Some(theirs), "P's draft is not replaced");
    assert_eq!(plain_now, Some(plain), "the plain autosave stays");
    assert!(
        why.starts_with("Could not save the edits of"),
        "the failed carry says why: {why}"
    );
    drop(m); // quit
    let mut m = restart(&d, &p);
    m.open_edit();
    assert_eq!(vals(&m), [12.5], "the carried ops load");
}

#[cfg(windows)]
#[test]
fn returning_to_the_project_of_a_failed_carry_preserves_both_drafts() {
    let (d, mut m) = export_session();
    let (p, k) = three_versions(&d, &mut m);
    let plain = autosave(&d);
    ahead(&k, 3600);
    ahead(&draft(&p), 7200);
    ahead(&plain, 10800);
    let original = std::fs::read(draft(&p)).unwrap();
    let carried = std::fs::read(&plain).unwrap();
    let _lock = hold(&k, 1);
    m.set_project_root(Some(&p));
    assert!(review_row(&m).blocked.is_some());
    m.set_project_root(Some(&project_folder(&d, "q")));
    assert_eq!(m.edit.as_ref().unwrap().draft_path, draft(&p));
    m.set_project_root(Some(&p));
    assert!(
        std::fs::read(draft(&p)).unwrap() == original
            && std::fs::read(&plain).ok() == Some(carried),
        "returning to P replaced its draft or removed the plain autosave"
    );
    assert_eq!(doc_values(&k), [9.5]);
    assert!(review_row(&m).blocked.is_some());
}

#[cfg(windows)]
#[test]
fn reopening_after_a_failed_draft_save_loads_the_winning_kept_edit() {
    let (d, mut m) = export_session();
    let (p, k) = open_on_a_newer_kept_autosave(&d, &mut m, |doc| with_value(doc, 9.5));
    ahead(&k, 3600);
    assert_eq!(vals(&m), [9.5]);
    let lock = hold(&draft(&p), 1);
    export_fails(&mut m, "could not be saved");
    drop(m);
    drop(lock);
    let mut m = restart(&d, &p);
    m.open_edit();
    assert_eq!(vals(&m), [9.5], "the newer kept edit still wins at reopen");
    assert_eq!(doc_values(&k), [9.5]);
}

#[cfg(windows)]
#[test]
fn a_locked_future_winner_stops_the_draft_before_a_new_edit_is_written() {
    let (d, mut m) = export_session();
    let (p, k) = open_on_a_newer_kept_autosave(&d, &mut m, |doc| with_value(doc, 9.5));
    ahead(&k, 3600);
    let lock = hold(&k, 1);
    gloss(&mut m, 13.5);
    assert_eq!(
        doc_values(&draft(&p)),
        [7.5],
        "the draft stays untouched until the winner can be removed"
    );
    assert_eq!(doc_values(&k), [9.5]);
    drop(lock);
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(doc_values(&draft(&p)), [9.5, 13.5]);
    assert!(!k.exists());
}

#[test]
fn export_stops_when_the_listed_backup_of_a_deferred_kept_edit_is_taken() {
    let (d, mut m, p) = saved_in_p();
    m.close_edit();
    let k = kept(&d, &id_of(&p));
    save(&k, &with_value(load(&draft(&p)).unwrap().unwrap(), 8.5)).unwrap();
    make_old(&k);
    let kept_bytes = std::fs::read(&k).unwrap();
    m.open_edit();
    assert_eq!(vals(&m), [12.5]);
    assert!(!autosave(&d).exists());
    tick(&mut m, 40.5);
    let row = review_row(&m);
    assert!(row.draft_unsaved);
    let offered = row.kept_backup.unwrap().path;
    let mut model = export_review(&d);
    model.set_nif_review_rows(m.nif_review_rows());
    assert!(support::listed(&model.review_writes())
        .iter()
        .any(|w| w.path == offered));
    std::fs::write(&offered, b"already taken").unwrap();

    let result = export(&mut m);
    assert!(
        !exported(&d).exists(),
        "Export wrote the NIF after its listed backup failed"
    );
    assert!(!nif_doc(&export_root(&d)).exists());
    let why = result.unwrap_err();
    assert!(
        why.contains(&row.path) && why.contains(offered.to_str().unwrap()),
        "{why}"
    );
    assert!(m.edit.as_ref().unwrap().pending());
    assert_eq!(std::fs::read(&offered).unwrap(), b"already taken");
    assert_eq!(std::fs::read(&k).unwrap(), kept_bytes);

    let retry = review_row(&m).kept_backup.unwrap().path;
    assert_ne!(retry, offered);
    model.set_nif_review_rows(m.nif_review_rows());
    model.open_review();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(sdc_gui::ui::review::tab, model);
    h.run_steps(4);
    let (_, failure) = why.split_once(offered.to_str().unwrap()).unwrap();
    let reason = format!(
        "{} · Last backup failed ({}{failure})",
        row.path,
        offered.display()
    );
    h.get_by_label_contains(&reason);
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(std::fs::read(retry).unwrap(), kept_bytes);
    assert_eq!(std::fs::read(offered).unwrap(), b"already taken");
}

#[test]
fn retry_after_a_failed_draft_write_backs_up_the_displaced_edits_again() {
    let (d, mut m) = export_session();
    let (p, _) = open_on_a_newer_kept_autosave(&d, &mut m, |doc| with_value(doc, 9.5));
    let path = draft(&p);
    let displaced = std::fs::read(&path).unwrap();
    assert_eq!(vals(&m), [9.5]);
    let moved = d.path().join("moved");
    let (from, to) = (p.clone(), moved.clone());
    set_write_hook(Some(Box::new(move |stage| {
        if stage == "root checked" {
            std::fs::rename(&from, &to).unwrap();
        }
    })));
    let first = export(&mut m);
    set_write_hook(None);
    assert!(first.unwrap_err().contains("could not be saved"));
    std::fs::rename(moved, p).unwrap();
    let backups = moved_aside_from(&path);
    assert_eq!(backups.len(), 1);
    assert_eq!(std::fs::read(&backups[0]).unwrap(), displaced);
    std::fs::remove_file(&backups[0]).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), displaced);

    assert_eq!(export(&mut m), Ok(1));
    let backups = moved_aside_from(&path);
    assert_eq!(
        backups.len(),
        1,
        "retry overwrote the only copy of the displaced edits"
    );
    assert_eq!(std::fs::read(&backups[0]).unwrap(), displaced);
    assert_eq!(doc_values(&path), [9.5]);
}

#[test]
fn a_project_moved_during_the_draft_write_can_still_find_its_kept_edit() {
    let (d, mut m) = export_session();
    let (p, k) = open_on_a_newer_kept_autosave(&d, &mut m, |doc| with_value(doc, 9.5));
    ahead(&k, 3600);
    let moved = d.path().join("moved");
    let (from, to) = (p.clone(), moved.clone());
    set_write_hook(Some(Box::new(move |stage| {
        if stage == "root checked" {
            std::fs::rename(&from, &to).unwrap();
        }
    })));
    let result = export(&mut m);
    set_write_hook(None);
    assert!(result.unwrap_err().contains("could not be saved"));
    drop(m);
    let mut m = restart(&d, &moved);
    m.open_edit();
    assert_eq!(
        vals(&m),
        [9.5],
        "the draft still identifies its winning kept autosave"
    );
}

#[cfg(windows)]
#[test]
fn a_zero_op_overwrite_retries_after_the_locked_nif_is_released() {
    let (d, mut m, _a) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let installed = exported(&d);
    let before = std::fs::read(&installed).unwrap();
    let record = nif_doc(&export_root(&d));
    let b = project_folder(&d, "b");
    m.set_project_root(Some(&b));
    m.set_nif_export_root(Some(d.path().join("B exports")));
    gloss(&mut m, 14.5);
    assert_eq!(export(&mut m), Ok(1));
    assert!(m.undo_edit());
    m.set_nif_export_root(Some(export_root(&d)));
    answer(&mut m, GuardChoice::Overwrite);
    let lock = hold(&installed, 1);
    export_fails(&mut m, "Cannot write");
    let pre = load(&record).unwrap().unwrap();
    assert_eq!(pre.export.owner, Some(id_of(&b)));
    assert_eq!(pre.export.sha256, Some(sha256_hex(&before)));
    assert_eq!(std::fs::read(&installed).unwrap(), before);
    drop(lock);
    m.set_nif_answer("meshes/x.nif", GuardChoice::Overwrite, sha(&before));
    assert_eq!(export(&mut m), Ok(1), "retry the authorized zero-op write");
    assert_eq!(
        std::fs::read(&installed).unwrap(),
        m.edit.as_ref().unwrap().out.as_slice()
    );
    let done = load(&record).unwrap().unwrap();
    assert_eq!(done.id, Some(id_of(&b)));
    assert!(done.ops.is_empty());
    assert_eq!(
        done.export.sha256,
        Some(sha256_hex(&std::fs::read(installed).unwrap()))
    );
}

/// Review round 5 (Critical "Make plain unwritable, request Q, restore plain, then choose writable P ...", Important
/// "Wait for P because plain is unwritable, make P's draft unreadable ..." and the out-of-scope "Fail a carry into P,
/// request Q while P is still blocked ...", rulings E6-R3, E6-R4): one waiting target, the latest request; a failure
/// clears only when the next open at home loads the ops.
#[test]
fn one_waiting_target_and_a_failure_clears_only_when_durable() {
    table(&[
        (
            "make plain unwritable, request Q, restore plain, then choose writable P before making the retry edit",
            || {
                let (d, mut m) = export_session();
                let (p, q) = (project_folder(&d, "p"), project_folder(&d, "q"));
                m.open_edit();
                gloss(&mut m, 12.5);
                read_only(&autosave(&d), true);
                gloss(&mut m, 13.5);
                m.set_project_root(Some(&q));
                assert_eq!(
                    m.edit.as_ref().unwrap().draft_path,
                    autosave(&d),
                    "premise: Q waits"
                );
                read_only(&autosave(&d), false);
                m.set_project_root(Some(&p));
                m.set_project_root(Some(&p)); // the next frame
                gloss(&mut m, 14.5);
                assert_eq!(m.edit.as_ref().unwrap().draft_path, draft(&p), "the edit is P's");
                assert_eq!(doc_values(&draft(&p)), [12.5, 13.5, 14.5]);
                assert!(!q.join("_sdc").exists(), "nothing is written to Q");
            },
        ),
        (
            "wait for P because plain is unwritable, make P's draft unreadable, restore plain, edit to retry, then \
             Export",
            || {
                let (d, mut m) = export_session();
                let p = project_folder(&d, "p");
                m.open_edit();
                gloss(&mut m, 12.5);
                read_only(&autosave(&d), true);
                gloss(&mut m, 13.5);
                m.set_project_root(Some(&p));
                std::fs::create_dir_all(draft(&p).parent().unwrap()).unwrap();
                std::fs::write(draft(&p), b"not a document [[[").unwrap();
                read_only(&autosave(&d), false);
                gloss(&mut m, 14.5);
                let r = export(&mut m);
                assert!(!exported(&d).exists(), "nothing is exported: {r:?}");
                assert!(!nif_doc(&export_root(&d)).exists(), "no record: {r:?}");
                let why = r.unwrap_err();
                assert!(why.contains("while changing the project"), "the reason: {why}");
                assert_eq!(std::fs::read(draft(&p)).unwrap(), b"not a document [[[");
            },
        ),
        (
            "fail a carry into P, request Q while P is still blocked, replace plain with a future-dated different \
             edit, repair P, return to P, then Export",
            || {
                let (d, mut m) = export_session();
                let (p, q) = (project_folder(&d, "p"), project_folder(&d, "q"));
                m.open_edit();
                gloss(&mut m, 12.5);
                std::fs::write(p.join("_sdc"), b"a file").unwrap();
                m.set_project_root(Some(&p));
                m.set_project_root(Some(&q));
                assert_eq!(
                    m.edit.as_ref().unwrap().draft_path,
                    draft(&p),
                    "premise: P's session waits"
                );
                let other = with_value(load(&autosave(&d)).unwrap().unwrap(), 99.5);
                save(&autosave(&d), &other).unwrap();
                ahead(&autosave(&d), 3600);
                std::fs::remove_file(p.join("_sdc")).unwrap();
                m.set_project_root(Some(&p));
                let r = export(&mut m);
                assert!(!exported(&d).exists(), "nothing is exported: {r:?}");
                let why = r.unwrap_err();
                assert!(why.contains("Could not save the edits of"), "the reason stays: {why}");
            },
        ),
    ]);
}

/// Review round 5 (Important "Export X, leave X applied, move its record away, then run Review's texture Export ...",
/// "Export X, undo to zero, move the record away and click Export" and "Export X, leave the session current, replace
/// its record with malformed contents ...", rulings E6-S2, E6-S3): a present unrecorded NIF needs its answer, and an
/// Export that does nothing says why.
#[test]
fn export_asks_for_an_unrecorded_nif_and_says_why_it_does_nothing() {
    table(&[
        (
            "export X, leave X applied, move its record away, then run Review's texture Export with the installed X \
             still present",
            || {
                let (d, mut m, _p) = saved_in_p();
                assert_eq!(export(&mut m), Ok(1));
                let t = std::fs::metadata(exported(&d)).unwrap().modified().unwrap();
                let rec = nif_doc(&export_root(&d));
                std::fs::rename(&rec, d.path().join("moved.toml")).unwrap();
                let r = export(&mut m);
                assert!(!rec.exists(), "no record is written: {r:?}");
                assert_eq!(
                    std::fs::metadata(exported(&d)).unwrap().modified().unwrap(),
                    t,
                    "the NIF is not replaced: {r:?}"
                );
                let why = r.unwrap_err();
                assert!(why.contains(NIF_UNANSWERED), "the question: {why}");
            },
        ),
        (
            "export X, undo to zero, move the record away and click Export",
            || {
                let (d, mut m, _p) = saved_in_p();
                assert_eq!(export(&mut m), Ok(1));
                let nif_x = std::fs::read(exported(&d)).unwrap();
                assert!(m.undo_edit());
                let rec = nif_doc(&export_root(&d));
                std::fs::rename(&rec, d.path().join("moved.toml")).unwrap();
                let r = export(&mut m);
                assert_eq!(std::fs::read(exported(&d)).unwrap(), nif_x, "{r:?}");
                assert!(!rec.exists(), "{r:?}");
                let why = r.unwrap_err();
                assert!(why.contains("holds no record of it"), "the reason: {why}");
            },
        ),
        (
            "export X, leave the session current, replace its record with malformed contents, then run Review's \
             texture Export",
            || {
                let (d, mut m, _p) = saved_in_p();
                assert_eq!(export(&mut m), Ok(1));
                let nif_x = std::fs::read(exported(&d)).unwrap();
                let rec = nif_doc(&export_root(&d));
                std::fs::write(&rec, b"not a document [[[").unwrap();
                let r = export(&mut m);
                assert_eq!(std::fs::read(exported(&d)).unwrap(), nif_x, "{r:?}");
                assert_eq!(std::fs::read(&rec).unwrap(), b"not a document [[[", "{r:?}");
                let why = r.unwrap_err();
                assert!(why.contains("cannot be read"), "the read error: {why}");
            },
        ),
    ]);
}

/// Note GD21 (replaces `a_recovered_empty_autosave_stays_on_a_folder_change`): an autosave with no ops (every edit
/// undone) and no history, newer than the project's draft, is recovered when the project opens: the session holds
/// that empty state, unsaved, and the project's draft is kept aside at its first save.
#[test]
fn a_recovered_empty_autosave_stays_when_a_project_is_opened() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    let theirs = project_with_a_draft(&mut m, &p);
    m.set_project_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(m.undo_edit());
    m.close_edit();
    assert!(load(&autosave(&d)).unwrap().unwrap().ops.is_empty());
    make_old(&draft(&p));
    m.open_edit(); // no project: the empty autosave, no history
    let e = m.edit.as_ref().unwrap();
    assert!(e.doc.ops.is_empty() && !e.history.can_undo() && !e.history.can_redo());
    m.set_project_root(Some(&p));
    let e = m.edit.as_ref().unwrap();
    assert!(e.doc.ops.is_empty(), "the recovered empty state stays");
    assert!(e.touched(), "unsaved");
    assert_eq!(e.draft_path, draft(&p));
    m.edit_with(|e| e.flush());
    assert!(load(&draft(&p)).unwrap().unwrap().ops.is_empty());
    let aside = kept_beside(&draft(&p));
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), theirs);
}

/// Project `a`'s session of x.nif with one edit (12.5) that can be saved nowhere: after the NIF opened, `a\_sdc` and
/// the autosave folder `d\nif-edits` became plain files. Returns `a`.
fn unsaveable_edit(d: &tempfile::TempDir, m: &mut MeshesModel) -> std::path::PathBuf {
    let a = project_folder(d, "a");
    m.set_project_root(Some(&a));
    m.open_edit();
    std::fs::write(a.join("_sdc"), b"a file").unwrap();
    std::fs::write(d.path().join("nif-edits"), b"a file").unwrap();
    gloss(m, 12.5);
    assert!(m.error.is_some(), "premise: the edit's save failed");
    a
}

fn y_nif(m: &MeshesModel) -> i64 {
    m.nifs
        .iter()
        .find(|n| n.path.ends_with("y.nif"))
        .unwrap()
        .copy_id
}

/// Review E6 (Critical 1, ruling E6-C): selecting another NIF never drops an edit that could be saved nowhere: the
/// selection stays, and the footer and the model's error say why.
#[test]
fn selecting_another_nif_keeps_an_edit_that_cannot_be_saved() {
    let (d, mut m) = export_session();
    unsaveable_edit(&d, &mut m);
    let x = m.selected_nif;
    m.select_nif(y_nif(&m));
    assert!(m.edit.is_some(), "the session is not dropped");
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [12.5]
    );
    assert_eq!(m.selected_nif, x, "the selection stays");
    let why = m.edit.as_ref().unwrap().export_block().unwrap();
    assert!(
        why.starts_with("Could not save the edits of meshes\\x.nif: "),
        "{why}"
    );
    assert_eq!(m.error.as_deref(), Some(why.as_str()));
}

/// Ruling E6-C: Close edit and the Edit toggle (`open_edit`) keep such an edit too, history and all.
#[test]
fn closing_or_reopening_keeps_an_edit_that_cannot_be_saved() {
    let (d, mut m) = export_session();
    unsaveable_edit(&d, &mut m);
    m.close_edit();
    assert!(m.edit.is_some(), "Close edit does not drop it");
    m.open_edit();
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [12.5],
        "no new session over it"
    );
    assert!(
        m.edit.as_ref().unwrap().history.can_undo(),
        "the same session"
    );
}

/// Ruling E6-C1: the way out without quitting. Undo back to what is on disk (no draft here: no ops) and the NIF closes
/// with nothing written, redo history and all; the on-disk state is the session's, so nothing is lost.
#[test]
fn undoing_back_to_the_saved_state_lets_an_unsaveable_edit_go() {
    let (d, mut m) = export_session();
    let a = unsaveable_edit(&d, &mut m);
    let y = y_nif(&m);
    m.select_nif(y);
    assert_eq!(op_values(&m).len(), 1, "premise: refused while unsaved");
    assert!(m.undo_edit());
    assert!(
        m.edit.as_ref().unwrap().history.can_redo(),
        "premise: redo left"
    );
    m.select_nif(y);
    assert_eq!(m.selected_nif, Some(y), "the other NIF is selected");
    assert!(m.edit.is_none(), "the session ended");
    assert_eq!(std::fs::read(a.join("_sdc")).unwrap(), b"a file");
    assert_eq!(
        std::fs::read(d.path().join("nif-edits")).unwrap(),
        b"a file"
    );
    assert_eq!(
        std::fs::read_dir(&a).unwrap().count(),
        1,
        "no file was made in the project"
    );
}

/// Review E6 (Important 8, ruling E6-C): after a failed switch a drag tick is the next edit: it tries the two saves at
/// once, not at the drag's end.
#[test]
fn a_drag_after_a_failed_switch_tries_the_saves_again() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    let id = id_of(&a);
    let blocker = d.path().join("nif-edits");
    std::fs::write(&blocker, b"a file").unwrap();
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    let tries = m.switch_save_attempts_for_test();
    std::fs::remove_file(&blocker).unwrap();
    tick(&mut m, 40.5);
    // the tick's retry (one attempt); ruling E6-K: the session stays, as no open finds a removed project's kept
    // autosave
    assert_eq!(m.switch_save_attempts_for_test(), tries + 1);
    assert_eq!(doc_values(&kept(&d, &id)), [12.5, 40.5]);
    assert_eq!(vals(&m), [12.5, 40.5], "the session stays");
    // the switch waits (E6-K): each further tick saves once, and Messages name the kept autosave once
    for v in [41.5, 42.5, 43.5] {
        tick(&mut m, v);
    }
    assert_eq!(m.switch_save_attempts_for_test(), tries + 4);
    m.set_nif_export_root(m.nif_export_root.clone()); // the next frame moves the session's lines to Messages
    let named = m
        .messages
        .iter()
        .filter(|l| l.contains("They are kept in"))
        .count();
    assert_eq!(named, 1, "{:?}", m.messages);
    assert_eq!(
        doc_values(&kept(&d, &id)),
        [12.5, 43.5],
        "the drag's last tick is kept"
    );
}

/// Review E6 (Important 8, ruling E6-C): a return to the session's own project that cannot save there keeps the
/// switch's reason; the next edit that saves into the project goes on in the same session.
#[test]
fn a_failed_return_to_the_own_project_keeps_the_reason_until_a_save_works() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    gloss(&mut m, 13.5);
    std::fs::remove_dir_all(a.join("_sdc")).unwrap();
    std::fs::write(a.join("_sdc"), b"a file").unwrap();
    std::fs::write(d.path().join("nif-edits"), b"a file").unwrap();
    m.set_project_root(Some(&b));
    let why = m.edit.as_ref().unwrap().export_block().unwrap();
    assert!(why.contains("while changing the project"), "{why}");
    for _ in 0..3 {
        m.set_project_root(Some(&a)); // A still cannot be written
    }
    assert_eq!(
        m.edit.as_ref().unwrap().export_block(),
        Some(why),
        "the reason stays until a save works"
    );
    std::fs::remove_file(a.join("_sdc")).unwrap();
    gloss(&mut m, 14.5);
    assert_eq!(doc_values(&draft(&a)), [12.5, 13.5, 14.5]);
    let e = m.edit.as_ref().unwrap();
    assert!(!e
        .export_block()
        .is_some_and(|w| w.contains("while changing the project")));
    assert!(
        m.undo_edit() && m.undo_edit() && m.undo_edit(),
        "the same session goes on in A"
    );
}

/// Review E6 (Important 8, ruling E6-C): a session that cannot be saved says so on Export this NIF and in Review even
/// when its edits are the ones last exported (no "No edits").
#[test]
fn an_unsaveable_edit_equal_to_its_export_still_says_why() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    assert!(!m.edit.as_ref().unwrap().pending(), "premise: exported");
    std::fs::write(d.path().join("nif-edits"), b"a file").unwrap();
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    let why = m.edit.as_ref().unwrap().export_block().unwrap();
    assert!(why.contains("while changing the project"), "{why}");
    assert_eq!(
        m.quick_export_block().as_deref(),
        Some(why.as_str()),
        "Export this NIF says why"
    );
    assert_eq!(review_row(&m).blocked.as_deref(), Some(why.as_str()));
    export_fails(&mut m, "while changing the project");
}

/// Review round 2 (Important 8, ruling E6-J): with no export folder chosen, Export this NIF gives the failed switch's
/// reason, not the missing folder.
#[test]
fn with_no_export_folder_quick_export_gives_the_switch_failure() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    m.set_nif_export_root(None);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    std::fs::write(d.path().join("nif-edits"), b"a file").unwrap();
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    assert!(m.nif_export_root.is_none(), "premise: no folder");
    let why = m.edit.as_ref().unwrap().export_block().unwrap();
    assert!(why.contains("while changing the project"), "{why}");
    assert_eq!(m.quick_export_block().as_deref(), Some(why.as_str()));
}

/// Sets or clears the read-only attribute of `p` (Windows refuses to replace a read-only file).
fn read_only(p: &Path, on: bool) {
    let mut perm = std::fs::metadata(p).unwrap().permissions();
    perm.set_readonly(on);
    std::fs::set_permissions(p, perm).unwrap();
}

/// Review E6 (Critical 2, ruling E6-B): an edit whose save fails is unsaved, even when an older draft with the id is
/// still on disk, so the project switch keeps it (here in the kept autosave) instead of dropping it.
#[test]
fn a_failed_save_of_an_edit_is_kept_by_the_next_switch() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    let id = id_of(&a);
    read_only(&draft(&a), true); // the draft stays, but cannot be replaced
    gloss(&mut m, 13.5);
    assert!(m.error.is_some(), "premise: the save failed");
    m.set_project_root(Some(&b));
    read_only(&draft(&a), false);
    assert_eq!(
        load(&kept(&d, &id)).unwrap().map(|k| k.ops.len()),
        Some(2),
        "the edit the failed save left is kept"
    );
    assert_eq!(doc_values(&draft(&a)), [12.5], "the old draft is as it was");
}

/// Ruling E6-B with E6-E: an edit whose save failed stays unsaved, so Export tries the draft again first and, when it
/// still fails, writes no NIF.
#[test]
fn an_export_after_a_failed_save_tries_the_draft_first() {
    let (d, mut m, p) = session_in_project("p", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    read_only(&draft(&p), true);
    gloss(&mut m, 13.5);
    let r = export(&mut m);
    read_only(&draft(&p), false);
    let why = r.unwrap_err();
    assert!(why.contains("could not be saved"), "{why}");
    assert!(!exported(&d).exists(), "no NIF written");
}

/// Ruling E6-B (review Q6): a draft written before drafts had an id is not rewritten by a switch just to add one.
#[test]
fn a_switch_never_writes_a_draft_only_for_its_id() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    m.close_edit();
    let mut legacy = load(&draft(&a)).unwrap().unwrap();
    legacy.id = None;
    save(&draft(&a), &legacy).unwrap();
    let before = std::fs::read(draft(&a)).unwrap();
    m.open_edit();
    assert!(
        m.edit.as_ref().unwrap().touched(),
        "premise: the draft's edit is open"
    );
    m.set_project_root(Some(&b));
    assert_eq!(
        std::fs::read(draft(&a)).unwrap(),
        before,
        "nothing new to save: the draft is not written"
    );
}

#[test]
fn export_still_writes_the_record_in_the_export_folder() {
    let (d, mut m) = export_session();
    // an ordinary folder: `sdc NIF Edits` is never a source anyway (GD28), so it would not show GQ3 at work
    let e = d.path().join(r"mods\MyOut");
    m.set_nif_export_root(Some(e.clone()));
    m.open_edit();
    gloss(&mut m, 12.5);
    let c = [copy_at(&e, "out", 9)];
    assert!(
        pick_source(&c, Path::new(r"C:\elsewhere"), "meshes/x.nif").is_some(),
        "premise: before the export the folder is a source like any other"
    );
    assert_eq!(export(&mut m), Ok(1));
    let rec = load(&nif_doc(&e)).unwrap().expect("the record is written");
    let want = sha256_hex(&std::fs::read(e.join(r"meshes\x.nif")).unwrap());
    assert_eq!(rec.export.sha256.as_deref(), Some(want.as_str()));
    // Note GQ3: the export folder holds our record, so it is never taken as a source
    assert!(pick_source(&c, Path::new(r"C:\elsewhere"), "meshes/x.nif").is_none());
}

/// An export of x.nif (one op, 7.5) that an earlier Tessalith left in the export folder (`mods\sdc NIF Edits`): its
/// record carries no draft id and, when `stale`, names another source. The session is closed and no draft is left, so
/// the next session has none of those ops. Returns the record's bytes.
fn old_record_in_export_folder(d: &tempfile::TempDir, m: &mut MeshesModel, stale: bool) -> Vec<u8> {
    m.open_edit();
    gloss(m, 7.5);
    assert_eq!(export(m), Ok(1));
    m.close_edit();
    let p = nif_doc(&export_root(d));
    let mut r = load(&p).unwrap().unwrap();
    r.id = None;
    r.export.owner = None;
    if stale {
        r.source.sha256 = "0".repeat(64);
    }
    save(&p, &r).unwrap();
    std::fs::remove_file(autosave(d)).unwrap();
    std::fs::read(&p).unwrap()
}

/// Review E6 (Critical 3, ruling E6-A): opening a NIF writes nothing in the export folder, even when its record was
/// made from another source (the forced re-export is worked out in memory).
#[test]
fn opening_never_rewrites_an_older_record_in_the_export_folder() {
    let (d, mut m) = export_session();
    let before = old_record_in_export_folder(&d, &mut m, true);
    m.open_edit();
    assert_eq!(m.error, None);
    let e = m.edit.as_ref().unwrap();
    assert!(
        e.doc.ops.is_empty(),
        "premise: the session has none of the record's ops"
    );
    assert!(e.pending(), "the record names another source: export again");
    assert_eq!(
        std::fs::read(nif_doc(&export_root(&d))).unwrap(),
        before,
        "the record holds its edits as before"
    );
}

/// Ruling E6-A: a source reload changes the session, never the record in the export folder.
#[test]
fn a_source_reload_never_rewrites_the_record() {
    let (d, mut m) = export_session();
    let before = old_record_in_export_folder(&d, &mut m, false);
    m.open_edit();
    let src = changed_source(&m);
    std::fs::write(d.path().join("mods/A/meshes/x.nif"), &src).unwrap();
    m.edit_with(|e| e.reload_source(src.clone()).unwrap());
    assert!(m.edit.as_ref().unwrap().pending());
    assert_eq!(
        std::fs::read(nif_doc(&export_root(&d))).unwrap(),
        before,
        "the reload wrote nothing in the export folder"
    );
}

/// Ruling E6-A: a record holding edits this draft never had (an earlier Tessalith's document) is not replaced by an
/// export; the row says why and nothing is written.
#[test]
fn export_never_replaces_an_older_record_with_other_edits() {
    let (d, mut m) = export_session();
    let before = old_record_in_export_folder(&d, &mut m, false);
    let nif_before = std::fs::read(exported(&d)).unwrap();
    m.open_edit();
    gloss(&mut m, 12.5);
    let why = review_row(&m).blocked.expect("the row is blocked");
    assert!(why.contains("or an earlier Tessalith"), "{why}");
    export_fails(&mut m, "or an earlier Tessalith");
    assert_eq!(std::fs::read(nif_doc(&export_root(&d))).unwrap(), before);
    assert_eq!(std::fs::read(exported(&d)).unwrap(), nif_before);
}

/// Ruling E6-A with E6-D: a carry-over gives the session another id (the project draft's, or a new one), yet the
/// record it exported itself stays its own, in that session and after a reopen (its ops start the session's).
#[test]
fn a_carried_edit_still_replaces_the_record_it_exported() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let p = project_folder(&d, "p");
    m.set_project_root(Some(&p));
    assert_eq!(op_values(&m).len(), 1, "premise: carried into the project");
    gloss(&mut m, 13.5);
    assert_eq!(review_row(&m).blocked, None);
    assert_eq!(export(&mut m), Ok(1));
    gloss(&mut m, 14.5);
    m.close_edit();
    // a record written under the old id (before the carry-over) and reopened in the project
    let rec = nif_doc(&export_root(&d));
    let mut r = load(&rec).unwrap().unwrap();
    r.id = Some("0123456789abcdef".into());
    save(&rec, &r).unwrap();
    m.open_edit();
    gloss(&mut m, 15.5);
    assert_eq!(review_row(&m).blocked, None, "its ops start the session's");
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(doc_values(&rec), [12.5, 13.5, 14.5, 15.5]);
}

/// The guard of ruling E6-A's block: the draft's own record is replaced by every later export, in the same session and
/// in the next one.
#[test]
fn a_draft_replaces_its_own_record_at_every_export() {
    let (d, mut m, _p) = session_in_project("proj", None);
    m.open_edit();
    gloss(&mut m, 7.5);
    assert_eq!(export(&mut m), Ok(1));
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    m.close_edit();
    m.open_edit();
    gloss(&mut m, 13.5);
    assert_eq!(review_row(&m).blocked, None);
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(doc_values(&nif_doc(&export_root(&d))), [7.5, 12.5, 13.5]);
}

/// L141: a NIF published whose record save failed counts as written, so its row leaves the not-written list.
#[test]
fn a_nif_published_without_its_record_counts_as_written() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 7.5);
    m.fail_record_write_after_nif_for_test();
    export_fails(&mut m, "its record could not be saved");
    assert_eq!(m.take_nif_written(), [exported(&d)]);
}

/// A reopened draft still knows its own last export after a revert, and after a revert with another value.
#[test]
fn a_reopened_draft_replaces_its_own_record_after_a_revert() {
    for again in [None, Some(12.5)] {
        let (d, mut m) = export_session();
        m.open_edit();
        gloss(&mut m, 7.5);
        assert_eq!(export(&mut m), Ok(1));
        m.edit_with(|e| e.revert(0));
        if let Some(v) = again {
            gloss(&mut m, v);
        }
        m.close_edit();
        m.open_edit();
        assert_eq!(review_row(&m).blocked, None, "{again:?}");
        assert_eq!(export(&mut m), Ok(1), "{again:?}");
        assert_eq!(
            doc_values(&nif_doc(&export_root(&d))),
            Vec::from_iter(again)
        );
    }
}

/// The same after ops the open re-anchored, at the second reopen.
#[test]
fn a_reanchored_draft_replaces_its_own_record_at_the_second_reopen() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    m.close_edit();
    let record = nif_doc(&export_root(&d));
    for p in [autosave(&d), record] {
        let mut doc = load(&p).unwrap().unwrap();
        let Op::SetField { at, .. } = &mut doc.ops[0].op else {
            panic!("{:?}", doc.ops[0].op)
        };
        at.block = 9999;
        if doc.export.ops_hash.is_some() {
            doc.export.ops_hash = Some(doc.ops_hash());
        }
        save(&p, &doc).unwrap();
    }
    m.open_edit();
    m.close_edit();
    m.open_edit();
    assert_eq!(m.edit.as_ref().unwrap().export_block(), None);
    gloss(&mut m, 13.5);
    assert_eq!(export(&mut m), Ok(1));
}

/// Ruling E6-A: choosing a folder whose record was exported from another source makes the edit pending there, worked
/// out in memory (the record is not rewritten).
#[test]
fn choosing_a_folder_whose_record_names_another_source_makes_the_edit_pending() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    assert!(!m.edit.as_ref().unwrap().pending());
    let p = nif_doc(&export_root(&d));
    let mut r = load(&p).unwrap().unwrap();
    r.source.sha256 = "0".repeat(64);
    save(&p, &r).unwrap();
    let before = std::fs::read(&p).unwrap();
    m.set_nif_export_root(Some(d.path().join(r"mods\MyOut")));
    m.set_nif_export_root(Some(export_root(&d)));
    assert!(
        m.edit.as_ref().unwrap().pending(),
        "the folder's export was made from another source"
    );
    assert_eq!(std::fs::read(&p).unwrap(), before);
}

/// Note GD5: no export folder, no default mod. The edit opens and works, autosaves to the app's folder, and its
/// export is blocked with FB1's reason; choosing a folder later lets it export there, and the draft stays put.
#[test]
fn no_export_folder_blocks_the_nif_row() {
    let (d, mut m) = export_session();
    m.set_nif_export_root(None);
    assert_eq!(m.edit_mod(), None);
    m.open_edit();
    assert_eq!(m.error, None, "the edit opens");
    // Note GH5: nothing edited yet reads NO_EDITS; the first edit brings the folder's reason.
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.blocked.as_deref(), Some(NO_EDITS));
    assert_eq!(NO_EXPORT_FOLDER, "No export folder chosen");
    gloss(&mut m, 12.5);
    assert_eq!(
        m.edit.as_ref().unwrap().blocked.as_deref(),
        Some(NO_EXPORT_FOLDER)
    );
    assert_eq!(m.edit.as_ref().unwrap().draft_path, autosave(&d));
    assert_eq!(load(&autosave(&d)).unwrap().unwrap().ops.len(), 1);
    assert!(
        !nif_doc(&d.path().join("mods").join(EDIT_MOD)).exists(),
        "no default mod"
    );
    let mut model = export_review(&d);
    model.set_nif_review_rows(m.nif_review_rows());
    assert!(model
        .review_writes()
        .also_updated
        .iter()
        .all(|w| w.kind != sdc_gui::model::review::WriteKind::Nif));
    export_fails(&mut m, NO_EXPORT_FOLDER);
    // a crash: the next session finds the autosave
    m.close_edit();
    m.open_edit();
    assert_eq!(op_values(&m).len(), 1, "recovered from the autosave");
    // a folder is chosen: the draft stays in the autosave (it follows the project, not the folder), and the export
    // leaves its record in the folder (Review E6; was GD5 (a)-(c): the edit moved to the folder)
    let out = d.path().join(r"mods\MyOut");
    m.set_nif_export_root(Some(out.clone()));
    assert_eq!(m.edit.as_ref().unwrap().draft_path, autosave(&d));
    assert!(!nif_doc(&out).exists(), "the switch writes nothing");
    gloss(&mut m, 13.5);
    assert_eq!(load(&autosave(&d)).unwrap().unwrap().ops.len(), 2);
    assert!(!nif_doc(&out).exists(), "an edit writes no record");
    assert_eq!(m.edit.as_ref().unwrap().blocked, None);
    assert_eq!(export(&mut m), Ok(1));
    assert!(nif_doc(&out).is_file(), "the export writes its record");
}

/// Note GD11: an autosave this session never loaded is never deleted. Edit without a project, close, open a
/// project, reopen: the autosave (newer than the project's none) is offered, and its first save there migrates it.
#[test]
fn an_autosave_is_recovered_when_a_project_is_opened_before_reopening() {
    let (d, mut m) = export_session();
    m.set_nif_export_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    m.close_edit();
    assert!(autosave(&d).is_file());
    let out = project_folder(&d, "proj");
    m.set_project_root(Some(&out));
    m.messages.clear();
    m.open_edit();
    assert_eq!(m.error, None);
    assert_eq!(op_values(&m).len(), 1, "the autosaved edit is offered");
    assert_eq!(
        m.messages,
        vec![format!(
            "Recovered the edits of meshes/x.nif autosaved in {}.",
            autosave(&d).display()
        )]
    );
    gloss(&mut m, 13.5);
    assert_eq!(
        load(&draft(&out)).unwrap().unwrap().ops.len(),
        2,
        "the autosave is not lost"
    );
    assert!(
        !autosave(&d).exists(),
        "migrated into the project, then removed"
    );
}

/// Note GD11: a project draft newer than the autosave wins; the autosave stays, named in Messages, and a save in
/// the project leaves it alone.
#[test]
fn an_older_autosave_stays_when_the_projects_draft_is_newer() {
    let (d, mut m) = export_session();
    m.set_nif_export_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    m.close_edit();
    let aside = d.path().join("autosave.aside");
    std::fs::rename(autosave(&d), &aside).unwrap();
    let out = project_folder(&d, "proj");
    m.set_project_root(Some(&out));
    m.open_edit();
    gloss(&mut m, 7.5);
    m.close_edit();
    std::fs::rename(&aside, autosave(&d)).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(autosave(&d))
        .unwrap()
        .set_modified(old)
        .unwrap();
    m.messages.clear();
    m.open_edit();
    assert_eq!(op_values(&m).len(), 1);
    assert_eq!(op_values(&m)[0].1, 7.5, "the newer project draft wins");
    assert_eq!(
        m.messages,
        vec![format!(
            "Older edits of meshes/x.nif stay autosaved in {}.",
            autosave(&d).display()
        )]
    );
    gloss(&mut m, 13.5);
    assert!(autosave(&d).is_file(), "an autosave never loaded stays");
}

/// An autosave of one op (12.5) older than the project's draft (one op, 7.5), and the session open on the draft:
/// the autosave is not loaded (GD11). Returns the autosave's bytes and the project.
fn older_autosave_open_on_newer_draft(
    d: &tempfile::TempDir,
    m: &mut MeshesModel,
) -> (Vec<u8>, std::path::PathBuf) {
    m.set_nif_export_root(None);
    m.open_edit();
    gloss(m, 12.5);
    m.close_edit();
    let mine = std::fs::read(autosave(d)).unwrap();
    let aside = d.path().join("autosave.aside");
    std::fs::rename(autosave(d), &aside).unwrap();
    let proj = project_folder(d, "proj");
    m.set_project_root(Some(&proj));
    m.open_edit();
    gloss(m, 7.5);
    m.close_edit();
    std::fs::rename(&aside, autosave(d)).unwrap();
    make_old(&autosave(d));
    m.open_edit();
    assert_eq!(op_values(m)[0].1, 7.5, "the project's draft opens");
    m.messages.clear();
    (mine, proj)
}

/// Note GD24: an autosave and a project draft with the same modified time: the draft opens, the autosave stays
/// (named in Messages) and a save in the project leaves it.
#[test]
fn equal_times_keep_the_project_draft_and_the_autosave() {
    let (d, mut m) = export_session();
    let (mine, out) = older_autosave_open_on_newer_draft(&d, &mut m);
    m.close_edit();
    let t = std::fs::metadata(draft(&out)).unwrap().modified().unwrap();
    std::fs::File::options()
        .write(true)
        .open(autosave(&d))
        .unwrap()
        .set_modified(t)
        .unwrap();
    m.messages.clear();
    m.open_edit();
    assert_eq!(op_values(&m)[0].1, 7.5, "the project's draft opens");
    assert_eq!(
        m.messages,
        vec![format!(
            "Older edits of meshes/x.nif stay autosaved in {}.",
            autosave(&d).display()
        )]
    );
    gloss(&mut m, 13.5);
    assert_eq!(
        std::fs::read(autosave(&d)).unwrap(),
        mine,
        "the autosave stays as it was"
    );
}

/// The files beside the autosave that a save moved aside (`<stem>.<seconds>.toml`).
fn kept_aside(d: &tempfile::TempDir) -> Vec<std::path::PathBuf> {
    kept_beside(&autosave(d))
}

/// The files a save moved aside from `a` (`<stem>.<seconds>.toml` in its folder), oldest name first.
fn kept_beside(a: &Path) -> Vec<std::path::PathBuf> {
    let stem = format!("{}.", a.file_stem().unwrap().to_string_lossy());
    let mut v: Vec<_> = std::fs::read_dir(a.parent().unwrap())
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p != a && p.file_name().unwrap().to_string_lossy().starts_with(&stem))
        .collect();
    v.sort();
    v
}

/// Note GD26: a move-aside name already taken (this second's and the next two) is skipped: the move takes a free
/// later name, and the files already there are unchanged. (Review E6: the file moved aside is the project's draft that
/// a carried-over edit replaces; the autosave is never written without being the session's.)
#[test]
fn a_move_aside_skips_names_already_taken() {
    let (d, mut m) = export_session();
    let proj = project_folder(&d, "proj");
    let theirs = project_with_a_draft(&mut m, &proj);
    m.set_project_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    let a = draft(&proj);
    let stem = a.file_stem().unwrap().to_string_lossy().into_owned();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let taken: Vec<_> = (now..now + 3)
        .map(|s| a.with_file_name(format!("{stem}.{s}.toml")))
        .collect();
    for t in &taken {
        std::fs::write(t, b"another instance's").unwrap();
    }
    m.set_project_root(Some(&proj));
    for t in &taken {
        assert_eq!(
            std::fs::read(t).unwrap(),
            b"another instance's",
            "{t:?} unchanged"
        );
    }
    let new: Vec<_> = kept_beside(&a)
        .into_iter()
        .filter(|p| !taken.contains(p))
        .collect();
    assert_eq!(new.len(), 1, "{new:?}");
    assert_eq!(std::fs::read(&new[0]).unwrap(), theirs);
}

/// Note GD25: a newer autosave recovered over a project draft with other edits never overwrites it: the first save
/// moves the project's draft aside, and Messages names the kept file.
#[test]
fn a_recovered_autosave_keeps_the_project_draft_it_replaced() {
    let (d, mut m) = export_session();
    let out = project_folder(&d, "proj");
    m.set_nif_export_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    m.close_edit();
    let aside = d.path().join("autosave.aside");
    std::fs::rename(autosave(&d), &aside).unwrap();
    m.set_project_root(Some(&out));
    m.open_edit();
    gloss(&mut m, 7.5);
    m.close_edit();
    let theirs = std::fs::read(draft(&out)).unwrap();
    std::fs::rename(&aside, autosave(&d)).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(autosave(&d))
        .unwrap()
        .set_modified(later)
        .unwrap();
    m.messages.clear();
    m.open_edit();
    assert_eq!(op_values(&m)[0].1, 12.5, "the newer autosave opens");
    gloss(&mut m, 13.5);
    let kept = kept_beside(&draft(&out));
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        std::fs::read(&kept[0]).unwrap(),
        theirs,
        "the project's edits survive"
    );
    assert_eq!(load(&draft(&out)).unwrap().unwrap().ops.len(), 2);
    m.set_nif_export_root(m.nif_export_root.clone()); // the next frame moves the session's lines to Messages
    assert_eq!(
        m.messages.last(),
        Some(&format!(
            "The edit document {} held edits of meshes/x.nif that this session did not open: kept as {}.",
            draft(&out).display(),
            kept[0].display()
        ))
    );
}

/// Note GD25: a touched session carried into a project with its own draft of the NIF never overwrites it: the first
/// save there (the carry-over's, ruling E6-H1) moves that draft aside.
#[test]
fn opening_a_project_keeps_the_draft_it_replaced() {
    let (d, mut m) = export_session();
    let out = project_folder(&d, "proj");
    let theirs = project_with_a_draft(&mut m, &out);
    m.set_project_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    m.set_project_root(Some(&out));
    let kept = kept_beside(&draft(&out));
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        std::fs::read(&kept[0]).unwrap(),
        theirs,
        "the project's edits survive"
    );
    assert_eq!(doc_values(&draft(&out)), [12.5]);
    gloss(&mut m, 13.5);
    gloss(&mut m, 14.5);
    assert_eq!(kept_beside(&draft(&out)).len(), 1, "moved aside once");
    assert_eq!(doc_values(&draft(&out)), [12.5, 13.5, 14.5]);
}

/// Note GD19 (replaces the failed folder change's fallback, which is gone with GD12): a project switch whose save
/// fails keeps the edits in a kept autosave, and the plain autosave an older session left is not replaced by it.
#[test]
fn a_failed_project_switch_leaves_the_plain_autosave_alone() {
    let (d, mut m) = export_session();
    let (mine, proj) = older_autosave_open_on_newer_draft(&d, &mut m);
    gloss(&mut m, 13.5);
    let id = id_of(&proj);
    std::fs::remove_dir_all(&proj).unwrap();
    let other = project_folder(&d, "other");
    m.set_project_root(Some(&other));
    assert_eq!(doc_values(&kept(&d, &id)), [7.5, 13.5]);
    assert_eq!(
        std::fs::read(autosave(&d)).unwrap(),
        mine,
        "the plain autosave is as it was"
    );
    assert_eq!(
        kept_aside(&d),
        [kept(&d, &id)],
        "only the kept autosave is beside it, nothing was moved aside"
    );
}

/// Note GD19 (replaces "clearing the folder never overwrites an unloaded autosave"): closing the project opens the
/// autosave an older session left (it is the session's document then, so nothing is overwritten) and leaves the
/// project's draft as it was.
#[test]
fn closing_the_project_opens_the_autosave_and_leaves_the_draft() {
    let (d, mut m) = export_session();
    let (mine, proj) = older_autosave_open_on_newer_draft(&d, &mut m);
    let theirs = std::fs::read(draft(&proj)).unwrap();
    m.set_project_root(None);
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [12.5],
        "the autosave's edit opens"
    );
    assert_eq!(std::fs::read(draft(&proj)).unwrap(), theirs);
    gloss(&mut m, 13.5);
    assert_eq!(load(&autosave(&d)).unwrap().unwrap().ops.len(), 2);
    assert!(kept_aside(&d).is_empty(), "{mine:?} was loaded, not moved");
}

#[test]
fn an_export_folder_outside_the_instance_is_not_checked_and_still_exports() {
    let o = tempfile::tempdir().unwrap();
    let out = o.path().join("out");
    let (_d, mut m) = session_into("+PGP\n+A\n", |_| out.clone());
    m.open_edit();
    let p = m.edit.as_ref().unwrap().placement.clone();
    assert_eq!(p, Some(Placement::NotInMo2));
    assert_eq!(
        Placement::NotInMo2.text("out"),
        "The export folder is not an MO2 mod here: load order not checked."
    );
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    assert!(out.join(r"meshes\x.nif").is_file());
    assert!(nif_doc(&out).is_file());
}

/// Note GD5 (a) (Review E6: the draft stays where it is): a folder change keeps the open session as it is and writes
/// nothing; it takes the new folder's record (what was exported there), and no Messages line says a thing moved.
#[test]
fn changing_the_export_folder_keeps_the_edit_in_memory() {
    let (d, mut m) = export_session();
    let out = d.path().join(r"mods\MyOut");
    let old = d.path().join("mods").join(EDIT_MOD);
    // MyOut already holds the record of an export of x.nif (one op, 7.5).
    m.set_nif_export_root(Some(out.clone()));
    m.open_edit();
    gloss(&mut m, 7.5);
    assert_eq!(export(&mut m), Ok(1));
    m.close_edit();
    let theirs = std::fs::read(nif_doc(&out)).unwrap();
    let their_hash = load(&nif_doc(&out)).unwrap().unwrap().export.sha256;
    assert!(their_hash.is_some(), "premise: the record has an export");
    std::fs::remove_file(autosave(&d)).unwrap(); // the session below starts clean
                                                 // Back to the first folder: an edit there, a shape selected and a drag in progress (not saved yet).
    m.set_nif_export_root(Some(old.clone()));
    m.open_edit();
    assert_eq!(m.edit.as_ref().unwrap().doc.ops.len(), 0);
    gloss(&mut m, 12.5);
    let shape = lit_shape(m.edit.as_ref().unwrap()).0;
    m.select_edit(Selection::Shape(shape));
    tick(&mut m, 40.5);
    m.messages.clear();
    let draft_before = std::fs::read(autosave(&d)).unwrap();
    m.set_nif_export_root(Some(out.clone()));
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.draft_path, autosave(&d), "the draft stays");
    assert_eq!(e.record_path, Some(nif_doc(&out)));
    assert_eq!(e.export_path, out.join(r"meshes\x.nif"));
    assert_eq!(op_values(&m).len(), 2, "the live edit stays");
    assert_eq!(op_values(&m)[0].1, 12.5);
    assert_eq!(
        e.selection,
        Selection::Shape(shape),
        "the selection is kept"
    );
    assert_eq!(
        e.doc.export.sha256, None,
        "the draft keeps its own export state"
    );
    assert_eq!(
        review_row(&m).foreign,
        Some(sha(&std::fs::read(&e.export_path).unwrap()))
    );
    assert_eq!(
        std::fs::read(nif_doc(&out)).unwrap(),
        theirs,
        "the switch writes no record"
    );
    assert_eq!(
        std::fs::read(autosave(&d)).unwrap(),
        draft_before,
        "the switch does not save the drag"
    );
    assert!(!nif_doc(&old).exists());
    assert!(m.messages.is_empty(), "{:?}", m.messages);
    // dirty: closing the edit saves the drag in the draft
    m.close_edit();
    assert_eq!(load(&autosave(&d)).unwrap().unwrap().ops.len(), 2);
}

/// Note GD12 (an export folder whose record does not load): the root is not taken, the row is blocked with the
/// reason, the draft goes on saving where it is, and a later root that works clears it.
#[test]
fn a_malformed_document_in_the_new_folder_blocks_the_row() {
    let (d, mut m) = export_session();
    let old = d.path().join("mods").join(EDIT_MOD);
    assert_eq!(m.nif_export_root.as_deref(), Some(old.as_path()));
    m.open_edit();
    gloss(&mut m, 12.5);
    let bad = d.path().join(r"mods\Bad");
    std::fs::create_dir_all(nif_doc(&bad).parent().unwrap()).unwrap();
    std::fs::write(nif_doc(&bad), b"not = [toml").unwrap();
    m.set_nif_export_root(Some(bad.clone()));
    assert_eq!(
        m.nif_export_root.as_deref(),
        Some(old.as_path()),
        "the new root is not taken"
    );
    let why = review_row(&m).blocked.expect("the row is blocked");
    let head = format!("could not open the edit document in {}: ", bad.display());
    assert!(why.starts_with(&head), "{why}");
    gloss(&mut m, 13.5);
    assert!(!nif_doc(&old).exists(), "no record in the old folder");
    export_fails(&mut m, &head);
    assert!(!old.join(r"meshes\x.nif").exists());
    assert_eq!(
        load(&autosave(&d)).unwrap().unwrap().ops.len(),
        2,
        "the draft keeps saving"
    );
    // asked again (the next frame): still blocked; a root that works clears it
    m.set_nif_export_root(Some(bad.clone()));
    assert!(review_row(&m).blocked.is_some());
    let good = d.path().join(r"mods\Good");
    m.set_nif_export_root(Some(good.clone()));
    assert_eq!(m.nif_export_root.as_deref(), Some(good.as_path()));
    assert_eq!(review_row(&m).blocked, None);
    assert_eq!(export(&mut m), Ok(1));
    assert!(
        nif_doc(&good).is_file(),
        "the record is in the folder that worked"
    );
    assert_eq!(load(&autosave(&d)).unwrap().unwrap().ops.len(), 2);
}

/// Note HS12: a touched edit never takes as its export folder the folder holding its source copy (an export there
/// would replace the source); the row is blocked as GD12's, in any spelling of that folder.
#[test]
fn an_export_folder_holding_the_source_copy_is_not_taken() {
    let (d, mut m) = export_session();
    m.set_nif_export_root(None);
    m.open_edit();
    let src = d.path().join(r"mods\A");
    assert_eq!(
        m.edit.as_ref().unwrap().source_copy.origin,
        "A",
        "precondition: the source is A's copy"
    );
    let before = std::fs::read(src.join(r"meshes\x.nif")).unwrap();
    gloss(&mut m, 12.5);
    // Review Focus 5: the same folder in another case and with a trailing separator
    let other = std::path::PathBuf::from(format!("{}\\", d.path().join(r"MODS\a").display()));
    for root in [src.clone(), other] {
        m.set_nif_export_root(Some(root.clone()));
        assert_eq!(m.nif_export_root, None, "{} is not taken", root.display());
        let e = m.edit.as_ref().unwrap();
        assert_ne!(e.export_path, src.join(r"meshes\x.nif"));
        let why = review_row(&m).blocked.expect("the row is blocked");
        assert!(why.contains(&root.display().to_string()), "{why}");
        assert!(why.contains("holds the mesh"), "{why}");
        export_fails(&mut m, "holds the mesh");
    }
    assert_eq!(std::fs::read(src.join(r"meshes\x.nif")).unwrap(), before);
    assert!(!nif_doc(&src).exists());
    gloss(&mut m, 13.5);
    assert_eq!(
        load(&autosave(&d)).unwrap().unwrap().ops.len(),
        2,
        "the work is kept in the autosave meanwhile"
    );
    let good = d.path().join(r"mods\Good");
    m.set_nif_export_root(Some(good.clone()));
    assert_eq!(m.nif_export_root.as_deref(), Some(good.as_path()));
    assert_eq!(review_row(&m).blocked, None);
}

/// Note GD20: a failed folder change reads the new folder's document once, not each frame; a change to the file (its
/// length or time) reads it again.
#[test]
fn a_failed_folder_change_reads_the_document_once_until_it_changes() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let bad = d.path().join(r"mods\Bad");
    std::fs::create_dir_all(nif_doc(&bad).parent().unwrap()).unwrap();
    std::fs::write(nif_doc(&bad), b"not = [toml").unwrap();
    let n = load_count();
    for _ in 0..5 {
        m.set_nif_export_root(Some(bad.clone()));
    }
    assert_eq!(load_count() - n, 1, "one read over five frames");
    assert!(review_row(&m).blocked.is_some());
    std::fs::write(nif_doc(&bad), b"still = [not toml").unwrap();
    for _ in 0..5 {
        m.set_nif_export_root(Some(bad.clone()));
    }
    assert_eq!(load_count() - n, 2, "read again after the file changed");
    assert!(review_row(&m).blocked.is_some());
}

/// Note GD23: after an export, idle frames hash nothing: the Review rows and the panel read the cached pending state.
#[test]
fn idle_frames_after_an_export_hash_nothing() {
    let (_d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let root = m.nif_export_root.clone();
    let mut h = view(m);
    h.run_steps(2);
    let _ = h.state().nif_review_rows();
    let n = ops_hash_count();
    use sdc_gui::model::meshes::nif_edit::{backup_probes, record_move_aside};
    let record = h
        .state()
        .edit
        .as_ref()
        .unwrap()
        .record_path
        .as_ref()
        .unwrap();
    let probes = backup_probes();
    let _ = record_move_aside(record).unwrap();
    assert!(backup_probes() > probes, "a sibling lookup is counted");
    let probes = backup_probes();
    let loads = load_count();
    let reads = sdc_gui::model::meshes::nif_edit::installed_reads();
    let attempts = h.state().switch_save_attempts_for_test();
    for _ in 0..10 {
        h.state_mut().set_project_root(None);
        let _ = h.state().nif_review_rows();
        h.state_mut().set_nif_export_root(root.clone());
        h.run_steps(1);
    }
    assert_eq!(loads, load_count(), "idle switch read an edit document");
    assert_eq!(
        reads,
        sdc_gui::model::meshes::nif_edit::installed_reads(),
        "idle switch read the installed NIF"
    );
    assert_eq!(
        attempts,
        h.state().switch_save_attempts_for_test(),
        "idle switch tried to save"
    );
    assert_eq!(ops_hash_count() - n, 0, "no hash over ten idle frames");
    assert_eq!(
        backup_probes(),
        probes,
        "no backup-name probe over ten idle frames"
    );
    gloss(h.state_mut(), 13.5);
    assert_eq!(review_row(h.state()).blocked, None);
    assert!(ops_hash_count() > n, "an edit is hashed again");
}

/// Note GD13 (Review E6: a folder change is a light switch): a session undone back to the source after an export keeps
/// its document and its redo when the export folder changes, and nothing says a thing moved.
#[test]
fn an_undone_session_keeps_its_live_document_on_a_folder_change() {
    let (d, mut m) = export_session();
    let out = d.path().join(r"mods\MyOut");
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    assert!(m.undo_edit());
    assert!(m.edit.as_ref().unwrap().doc.ops.is_empty());
    m.messages.clear();
    m.set_nif_export_root(Some(out.clone()));
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.record_path, Some(nif_doc(&out)));
    assert!(e.doc.ops.is_empty(), "the live (undone) document stays");
    assert!(e.history.can_redo(), "its redo stays");
    assert_eq!(e.doc.export.sha256, None, "nothing was exported to MyOut");
    assert!(m.messages.is_empty(), "{:?}", m.messages);
    assert!(m.redo_edit());
    assert_eq!(op_values(&m)[0].1, 12.5);
}

/// Note GD13, GD21 (Review E6: the carry-over into a project): a session undone back to the source is not idle: opening
/// a project keeps its live document and its redo, and the project's draft is kept aside at the next save (said in
/// Messages). Ruling E6-H1: the empty carried edit differs from the project's draft, so the carry writes it and the
/// draft is kept aside then.
#[test]
fn an_undone_session_stays_when_a_project_is_opened() {
    let (d, mut m) = export_session();
    let proj = project_folder(&d, "proj");
    let theirs = project_with_a_draft(&mut m, &proj);
    m.set_project_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(m.undo_edit());
    m.messages.clear();
    m.set_project_root(Some(&proj));
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.draft_path, draft(&proj));
    assert!(e.doc.ops.is_empty(), "the live (undone) document stays");
    assert!(e.history.can_redo(), "its redo stays");
    assert_eq!(
        m.messages.first(),
        Some(&format!(
            "Project opened: the open edit of meshes/x.nif goes to {}; the edits saved there are kept aside at the next save.",
            draft(&proj).display()
        ))
    );
    let aside = kept_beside(&draft(&proj));
    assert_eq!(aside.len(), 1, "the carry keeps the draft aside");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), theirs);
    assert!(load(&draft(&proj)).unwrap().unwrap().ops.is_empty());
    assert!(m.redo_edit());
    assert_eq!(kept_beside(&draft(&proj)).len(), 1, "moved aside once");
    assert_eq!(doc_values(&draft(&proj)), [12.5]);
}

/// Note GD27: a save that fails leaves the session unsaved: a recovered empty autosave whose save into the project
/// fails is still touched, and a project switch then keeps it in the kept autosave.
#[test]
fn a_failed_save_keeps_a_recovered_empty_autosave_touched() {
    let (d, mut m) = export_session();
    m.set_nif_export_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(m.undo_edit());
    m.close_edit();
    let good = project_folder(&d, "good");
    m.set_project_root(Some(&good));
    m.open_edit();
    assert!(
        m.edit.as_ref().unwrap().doc.ops.is_empty(),
        "the empty autosave is recovered"
    );
    std::fs::create_dir_all(draft(&good)).unwrap(); // the save cannot write a directory
    m.edit_with(|e| e.flush());
    let e = m.edit.as_ref().unwrap();
    assert!(e.error.is_some() || m.error.is_some(), "the save failed");
    assert!(e.touched(), "still unsaved");
    let id = e.doc.id.clone().unwrap();
    m.set_project_root(Some(&project_folder(&d, "other")));
    assert!(
        load(&kept(&d, &id)).unwrap().unwrap().ops.is_empty(),
        "the recovered state is kept"
    );
}

/// Note GD12: back to the folder the session never left, the block clears and the draft goes on saving.
#[test]
fn going_back_from_a_failed_folder_change_clears_the_block() {
    let (d, mut m) = export_session();
    let old = d.path().join("mods").join(EDIT_MOD);
    m.open_edit();
    gloss(&mut m, 12.5);
    let bad = d.path().join(r"mods\Bad");
    std::fs::create_dir_all(nif_doc(&bad).parent().unwrap()).unwrap();
    std::fs::write(nif_doc(&bad), b"not = [toml").unwrap();
    m.set_nif_export_root(Some(bad));
    gloss(&mut m, 13.5);
    assert!(review_row(&m).blocked.is_some());
    m.set_nif_export_root(Some(old.clone()));
    assert_eq!(review_row(&m).blocked, None);
    assert_eq!(load(&autosave(&d)).unwrap().unwrap().ops.len(), 2);
}

/// Note GD5, GD13 (Review E6: the new folder's saved edit is no longer loaded into an idle session): a session with
/// no edits keeps its empty document when the folder changes, and takes only the new folder's export record.
#[test]
fn an_idle_session_takes_only_the_new_folders_record() {
    let (d, mut m) = export_session();
    let out = d.path().join(r"mods\MyOut");
    m.set_nif_export_root(Some(out.clone()));
    m.open_edit();
    gloss(&mut m, 7.5);
    assert_eq!(export(&mut m), Ok(1));
    m.close_edit();
    // An ownerless record remains readable even by a new session with no draft of its own.
    let path = nif_doc(&out);
    let mut legacy = load(&path).unwrap().unwrap();
    legacy.export.owner = None;
    save(&path, &legacy).unwrap();
    std::fs::remove_file(autosave(&d)).unwrap();
    m.set_nif_export_root(Some(d.path().join("mods").join(EDIT_MOD)));
    m.open_edit();
    m.messages.clear();
    m.set_nif_export_root(Some(out.clone()));
    assert_eq!(
        op_values(&m).len(),
        0,
        "MyOut's record is not loaded as edits"
    );
    let e = m.edit.as_ref().unwrap();
    assert!(e.doc.export.sha256.is_some(), "it is its export state");
    assert!(m.messages.is_empty());
}

#[test]
fn the_destination_line_shows_the_real_path() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let full = writes_line(&d);
    let mut h = view(m);
    h.run_steps(3);
    let name = h.get_by_label_contains(&full).value();
    assert_eq!(name, Some(format!("{full}\n{WRITES_NOTE}")));
    assert!(h.query_by_label(WRITES_NOTE).is_none());
}

/// The sentence the Writes line's accessible name and hover carry after the line.
const WRITES_NOTE: &str =
    "The source file is never changed. Change the folder with Export to ▾ in the header.";

/// The text of the `Shape::Text` galleys whose centre lies inside `cell`, as painted last frame (a label's node
/// rect is a little taller and narrower than its glyph bounds).
fn painted_text_in(h: &Harness<'static, MeshesModel>, cell: egui::Rect) -> String {
    h.output()
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) if cell.contains(t.visual_bounding_rect().center()) => {
                Some(t.galley.rows.iter().map(|r| r.text()).collect::<String>())
            }
            _ => None,
        })
        .collect()
}

/// Review E23, CZ2: the Writes line is cut in the middle to the footer's width in pixels (the export path first,
/// then the data path), keeps its file name, and carries the whole line and the source-file sentence in its name.
#[test]
fn the_writes_line_fits_and_keeps_the_full_line() {
    let d = files(false);
    put(
        d.path(),
        "mods/A/meshes/a very long folder/another long folder/x.nif",
        None,
    );
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let deep = d
        .path()
        .join("mods")
        .join("a deep folder for the export")
        .join("with several more folders")
        .join(EDIT_MOD);
    std::fs::create_dir_all(&deep).unwrap();
    m.set_nif_export_root(Some(deep));
    let long = m
        .nifs
        .iter()
        .find(|n| {
            n.path.ends_with("another long folder\\x.nif")
                || n.path.ends_with("another long folder/x.nif")
        })
        .expect("the long-path nif")
        .copy_id;
    m.select_nif(long);
    m.open_edit();
    gloss(&mut m, 12.5);
    let e = m.edit.as_ref().unwrap();
    let data = e.data_path.replace('/', "\\");
    let export = e.export_path.display().to_string().replace('/', "\\");
    let full = format!("Writes {data} to {export}");
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1536.0, 864.0))
        .build_ui_state(
            |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            m,
        );
    h.run_steps(4);
    let node = h.get_by_label_contains(&full);
    let shown = painted_text_in(&h, node.rect());
    let panel = support::panel(&h.ctx, "meshes-edit");
    assert!(shown.starts_with("Writes "), "{shown}");
    assert!(shown.ends_with("x.nif"), "{shown}");
    assert!(shown.chars().count() < full.chars().count(), "{shown}");
    assert!(
        node.rect().width() <= panel.width(),
        "{:?} {panel:?}",
        node.rect()
    );
    assert_eq!(node.value(), Some(format!("{full}\n{WRITES_NOTE}")));
    assert!(h.query_by_label(WRITES_NOTE).is_none());
}

#[test]
fn the_app_passes_the_textures_export_folder_to_the_meshes_view() {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let first = model.export_root();
    let (_d, mut h) = in_the_meshes_view(model, 1);
    assert_eq!(
        h.state().meshes.nif_export_root.as_deref(),
        Some(first.as_path())
    );
    // Export to ▾ changes (Note GD5, Review E6): the open edit takes the new folder for its record only; its draft is
    // with the opened project (the app's first frame carried it there) and nothing is written to either folder.
    let want = t.path().join("other");
    h.state_mut().model.set_export_folder(want.clone());
    assert_eq!(h.state().model.export_root(), want);
    h.run_steps(2);
    let m = &h.state().meshes;
    assert_eq!(m.nif_export_root.as_deref(), Some(want.as_path()));
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.record_path, Some(nif_doc(&want)));
    assert!(
        e.draft_path.starts_with(t.path().join("mod")),
        "the draft is under the project: {}",
        e.draft_path.display()
    );
    assert_eq!(e.doc.ops.len(), 1, "the live edit stays");
    // ruling E6-H1: the first frame's carry-over wrote the project's draft
    assert_eq!(load(&e.draft_path).unwrap().unwrap().ops.len(), 1);
    assert!(!nif_doc(&first).exists() && !nif_doc(&want).exists());
    assert!(
        h.state()
            .model
            .messages
            .entries()
            .all(|m| !m.text.contains("Export folder changed")),
        "no line says the edit moved"
    );
}

// ---- v2 B3: the clock, the per-frame cbuffer path ----

use render3d::{EditKind, ShapeId};
use sdc_gui::model::viewport3d::V3Reply;

/// `bytes` with a free BSLightingShaderPropertyFloatController var 20 (U offset), Loop + Active (0x48), start 0,
/// stop 1, LINEAR keys (0, 0) → (1, 1), put first in the first lit shape's controller chain.
fn with_uv_ctrl(bytes: &[u8]) -> Vec<u8> {
    with_uv_ctrl_timed(bytes, 0x48, [1.0, 0.0, 0.0, 1.0])
}

/// [`with_uv_ctrl`] with the controller's `flags` and (frequency, phase, start, stop).
fn with_uv_ctrl_timed(bytes: &[u8], flags: u16, timing: [f32; 4]) -> Vec<u8> {
    with_float_ctrl(bytes, flags, timing, 20)
}

/// [`with_uv_ctrl_timed`] for the controller variable `var` (20: a UV offset U; 8: the Env map scale).
fn with_float_ctrl(bytes: &[u8], flags: u16, timing: [f32; 4], var: u32) -> Vec<u8> {
    let m = nif::model::read_model(bytes).unwrap();
    let lsp = m
        .shapes
        .iter()
        .find_map(|s| s.shader.filter(|b| m.lighting.contains_key(b)))
        .unwrap();
    let net = m.lighting[&lsp].prop.net.clone();
    let mut doc = nif::write::NifDoc::open(bytes).unwrap();
    let at = net.controller_at() - doc.header().offsets()[lsp as usize];
    let key = |time: f32, value: f32| Key {
        time,
        value,
        forward: None,
        backward: None,
        tbc: None,
    };
    let keys = KeyData::Float(KeyGroup {
        key_type: Some(1),
        keys: vec![key(0.0, 0.0), key(1.0, 1.0)],
    });
    let data = doc
        .append(b"NiFloatData", nif::keys::encode_data(&keys))
        .unwrap();
    let interp = doc
        .append(
            b"NiFloatInterpolator",
            builder::W::default().f(0.0).i32(data as i32).0,
        )
        .unwrap();
    let ctrl = doc
        .append(
            b"BSLightingShaderPropertyFloatController",
            builder::W::default()
                .i32(net.controller)
                .u16(flags)
                .fs(&timing)
                .i32(lsp as i32)
                .i32(interp as i32)
                .u32(var)
                .0,
        )
        .unwrap();
    doc.patch(lsp, at, &(ctrl as i32).to_le_bytes()).unwrap();
    let out = doc.bytes();
    let back = nif::model::read_model(&out).unwrap();
    assert!(back.lighting[&lsp].prop.ctrls.contains(&ctrl));
    assert!(back.ctrls[&ctrl].known, "{:?}", back.ctrls[&ctrl]);
    out
}

/// A scanned session whose x.nif has `with_uv_ctrl`, the edit open, the first load sent and answered.
fn playing_session() -> (tempfile::TempDir, MeshesModel, Receiver<V3Cmd>) {
    session_on(&with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif")))
}

/// [`playing_session`] on the given x.nif bytes.
fn session_on(nif: &[u8]) -> (tempfile::TempDir, MeshesModel, Receiver<V3Cmd>) {
    let d = files(false);
    put(d.path(), "mods/A/meshes/x.nif", Some(nif));
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let cmds = attach(&mut m);
    m.open_edit();
    assert_eq!(m.error, None);
    m.tick_anim(0.0); // makes the clock
    m.v3.request_frame(64, 64);
    let Some(V3Cmd::LoadParsed { id, nif, .. }) = cmds
        .try_iter()
        .find(|c| matches!(c, V3Cmd::LoadParsed { .. }))
    else {
        panic!("the first LoadParsed")
    };
    m.v3.handle(V3Reply::Loaded {
        id,
        report: render3d::LoadReport {
            shapes: nif.shapes.len(),
            ..Default::default()
        },
        bounds: Some(([0.0; 3], 1.0)),
    });
    cmds.try_iter().for_each(drop);
    (d, m, cmds)
}

/// Review Focus 5: 300 playing ticks send only SetMaterial and Render (no load, no shader, feature or deferred
/// command), and every material differs from the static one only in cbuffer fields.
#[test]
fn playback_is_cbuffer_only() {
    let (_d, mut m, cmds) = playing_session();
    let c = m.v3.clock.expect("an animated session has a clock");
    assert_eq!((c.t, c.playing, c.range), (0.0, false, (0.0, 1.0)));
    let animated = m.edit.as_ref().unwrap().frame_materials(0.0);
    assert!(!animated.is_empty());
    let base: std::collections::BTreeMap<ShapeId, nif::material::MaterialState> =
        m.edit.as_ref().unwrap().materials().into_iter().collect();
    m.v3.clock.as_mut().unwrap().play();
    let (mut sets, mut renders) = (vec![], vec![]);
    for _ in 0..300 {
        m.tick_anim(1.0 / 60.0);
        m.v3.request_frame(64, 64);
        for c in cmds.try_iter() {
            match c {
                V3Cmd::SetMaterial { id, material, .. } => sets.push((id, material)),
                V3Cmd::Render { time, .. } => renders.push(time),
                _ => panic!("only SetMaterial and Render during playback"),
            }
        }
    }
    assert_eq!(renders.len(), 300, "one Render per tick");
    assert_eq!(
        sets.len(),
        300 * animated.len(),
        "one SetMaterial per animated shape per tick"
    );
    assert!(
        renders.iter().all(|t| (0.0..=1.0).contains(t)),
        "looping stays in range"
    );
    let mut cbuffer = 0;
    for (id, mat) in &sets {
        let k = render3d::classify(&base[id], mat, &[], false);
        assert!(
            matches!(k, EditKind::Cbuffer | EditKind::Same),
            "{id:?}: {k:?}"
        );
        cbuffer += (k == EditKind::Cbuffer) as usize;
        let mut back = mat.clone();
        back.params.uv_offset[0] = base[id].params.uv_offset[0];
        assert_eq!(&back, &base[id], "only U offset is animated");
    }
    assert!(cbuffer > 0);
    // The 30th tick is t = 0.5 (dt 1/60 < MAX_DT): U offset follows the LINEAR curve.
    assert!((sets[29 * animated.len()].1.params.uv_offset[0] - renders[29]).abs() < 1e-5);
    assert!((renders[29] - 0.5).abs() < 1e-4);
}

/// Note KN: a mesh whose particles alone move gets the clip clock, still until Play. They run on when it loops.
#[test]
fn particles_play_with_the_clip_clock() {
    let (_d, mut m, cmds) = session_on(&scenes::flame(false));
    m.v3.report.as_mut().unwrap().shapes = 1;
    let c = m.v3.clock.expect("a clock");
    assert_eq!(
        (c.t, c.particles, c.playing, c.range),
        (0.0, 0.0, false, (0.0, 10.0))
    );
    let sent = |m: &mut MeshesModel| {
        m.v3.request_frame(64, 64);
        cmds.try_iter()
            .filter_map(|c| match c {
                V3Cmd::Render { particles, .. } => Some(particles),
                _ => None,
            })
            .last()
    };
    assert_eq!(sent(&mut m), Some(0.0));
    m.v3.clock.as_mut().unwrap().play();
    for _ in 0..660 {
        m.tick_anim(1.0 / 60.0);
    }
    let c = m.v3.clock.unwrap();
    assert!(
        (c.t - 1.0).abs() < 0.01 && (c.particles - 11.0).abs() < 0.01,
        "{c:?}"
    );
    assert_eq!(sent(&mut m), Some(c.particles));
    m.v3.clock.as_mut().unwrap().scrub(2.5);
    m.tick_anim(1.0 / 60.0);
    assert_eq!(sent(&mut m), Some(2.5));
    // Hidden, there is nothing to play.
    m.v3.look.effects = false;
    m.tick_anim(0.0);
    assert_eq!(m.v3.clock, None);
    m.v3.look.effects = true;
    m.v3.set_debug(sdc_gui::model::viewport3d::DebugView::Normals);
    m.tick_anim(0.0);
    assert_eq!(m.v3.clock, None, "a debug view draws no particles");
    m.v3.set_debug(sdc_gui::model::viewport3d::DebugView::Lit);
    m.edit.as_mut().unwrap().solo = true;
    m.tick_anim(0.0);
    assert_eq!(m.v3.clock, None);
    // On the In game side the controls are gone, so the clock may not run on.
    m.edit.as_mut().unwrap().solo = false;
    m.tick_anim(0.0);
    m.v3.clock.as_mut().unwrap().play();
    m.view_source = false;
    m.tick_anim(0.1);
    assert!(!m.v3.clock.unwrap().playing);
}

/// Note KW: Collision shows a file that has nothing else, and not beside a shape that is looked at alone.
#[test]
fn collision_is_shown_where_nothing_else_is() {
    let (_d, mut m, cmds) = playing_session();
    let sent = |m: &mut MeshesModel| {
        m.v3.request_frame(64, 64);
        let looks = cmds.try_iter().filter_map(|c| match c {
            V3Cmd::Render { look, .. } => Some(look.collision),
            _ => None,
        });
        looks.last()
    };
    m.v3.report.as_mut().unwrap().shapes = 1;
    assert_eq!(sent(&mut m), Some(false));
    m.v3.look.collision = true;
    assert_eq!(sent(&mut m), Some(true));
    m.v3.solo = true;
    assert_eq!(sent(&mut m), Some(false));
    m.v3.solo = false;
    m.v3.shapes.clear();
    m.v3.report.as_mut().unwrap().shapes = 0;
    m.v3.look.sun = 2.0;
    assert_eq!(sent(&mut m), None);
    m.v3.report.as_mut().unwrap().collision = 1;
    assert_eq!(sent(&mut m), Some(true));
    m.v3.look.collision = false;
    assert_eq!(sent(&mut m), None);
}

/// H14: a settled animation (same animated set, the time shown) runs no departure pass per tick; a change of the set
/// still restores the shapes that left it.
#[test]
fn a_settled_animation_runs_no_departure_pass_per_tick() {
    let (_d, mut m, cmds) = playing_session();
    m.tick_anim(0.0); // the helper's tick came before the load acknowledgement
    let e = m.edit.as_ref().unwrap();
    let animated: Vec<ShapeId> = e
        .frame_materials(0.0)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert!(!animated.is_empty(), "an animated set");
    let file = e.materials();
    let c = m.v3.clock.expect("a clock");
    assert!(c.t.is_finite() && !c.playing && c.range.1 > 0.0, "{c:?}");
    assert!(e.anim_settled());
    let n = anim_scans();
    for _ in 0..10 {
        m.tick_anim(0.0);
    }
    assert_eq!(anim_scans() - n, 0, "ten settled ticks scan nothing");
    // The set changes (a clip with no tracks): the departed shape shows its file material again.
    cmds.try_iter().for_each(drop);
    m.edit_with(|e| e.set_playing(Playing::Clip(9999)));
    m.tick_anim(0.0);
    assert_eq!(anim_scans() - n, 1, "the change is scanned once");
    m.v3.request_frame(64, 64);
    let sent: Vec<_> = cmds.try_iter().collect();
    for (id, file_material) in &file {
        if animated.contains(id) {
            assert!(
                sent.iter().any(|c| matches!(
                    c,
                    V3Cmd::SetMaterial { id: to, material, .. } if to == id && material == file_material
                )),
                "{id:?} left the set and is sent its own file material"
            );
        }
    }
}

#[test]
fn scrub_sets_time_and_pauses() {
    let (_d, mut m, cmds) = playing_session();
    m.v3.clock.as_mut().unwrap().play();
    m.tick_anim(0.02);
    m.v3.request_frame(64, 64);
    cmds.try_iter().for_each(drop);
    m.v3.clock.as_mut().unwrap().scrub(0.25);
    m.tick_anim(0.02);
    let c = m.v3.clock.unwrap();
    assert_eq!(
        (c.t, c.playing),
        (0.25, false),
        "a paused clock does not move"
    );
    m.v3.request_frame(64, 64);
    let got: Vec<V3Cmd> = cmds.try_iter().collect();
    assert!(got.iter().any(
        |c| matches!(c, V3Cmd::SetMaterial { material, .. } if material.params.uv_offset[0] == 0.25)
    ));
    assert!(got
        .iter()
        .any(|c| matches!(c, V3Cmd::Render { time, .. } if *time == 0.25)));
    m.tick_anim(0.02);
    m.v3.request_frame(64, 64);
    assert!(
        cmds.try_recv().is_err(),
        "paused and shown: nothing more is sent"
    );
}

/// F6 and F21: In game pauses the clock and sends nothing; closing the session drops the clock.
#[test]
fn the_clock_pauses_in_game_and_goes_with_the_session() {
    let (_d, mut m, cmds) = playing_session();
    m.v3.clock.as_mut().unwrap().play();
    m.set_view_source(false);
    assert!(m.v3.nif_view, "In game (simulated) is the edit preview too");
    assert!(m.v3.clock.is_some());
    m.tick_anim(0.02);
    assert!(!m.v3.clock.unwrap().playing);
    assert!(!cmds
        .try_iter()
        .any(|c| matches!(c, V3Cmd::SetMaterial { .. })));
    m.close_edit();
    assert_eq!(m.v3.clock, None);
}

/// The places sent since the last call, and whether a load was.
fn sent_places(cmds: &Receiver<V3Cmd>) -> Vec<Vec<render3d::Place>> {
    let of = |c| match c {
        V3Cmd::SetPlaces { places, .. } => Some(places),
        _ => None,
    };
    cmds.try_iter().filter_map(of).collect()
}

/// A door (`scenes::door`) in the editor, its clip not picked.
fn door_session(clips: &[&str]) -> (tempfile::TempDir, MeshesModel, Receiver<V3Cmd>, Playing) {
    let (d, m, cmds) = session_on(&scenes::door(clips, false));
    let clip = m.edit.as_ref().unwrap().model.sequences[0].block;
    (d, m, cmds, Playing::Clip(clip))
}

/// Where the door's leaf (block 4) points: 1 along X when shut, 0 when open.
fn leaf(places: &[render3d::Place]) -> f32 {
    places.iter().find(|p| p.id.0 == 4).unwrap().world[0][0]
}

/// Note KU: a mesh opens as it is stored, whatever its clips do.
#[test]
fn opening_sends_no_places() {
    let (_d, mut m, cmds, _) = door_session(&["Open"]);
    m.tick_anim(0.1);
    assert_eq!(sent_places(&cmds).len(), 0);
    // A clip that starts by itself in the game waits for Play too.
    let (_d, mut m, cmds, _) = door_session(&["SpecialIdle"]);
    m.tick_anim(0.1);
    assert!(m.v3.clock.is_some());
    assert_eq!(sent_places(&cmds).len(), 0);
    m.v3.clock.as_mut().unwrap().play();
    m.tick_anim(0.5);
    assert!(leaf(&sent_places(&cmds)[0]) < 1.0);
}

#[test]
fn play_moves_the_nodes() {
    let (_d, mut m, cmds, open) = door_session(&["Open"]);
    m.edit_with(|e| e.set_playing(open));
    m.tick_anim(0.0);
    assert_eq!(m.v3.clock.unwrap().range, (0.0, 1.0), "node tracks alone");
    assert_eq!(leaf(&sent_places(&cmds)[0]), 1.0, "its start");
    m.v3.clock.as_mut().unwrap().play();
    // A tick is never longer than a thirtieth of a second.
    for _ in 0..24 {
        m.tick_anim(1.0 / 30.0);
    }
    let sent = sent_places(&cmds);
    let x: Vec<f32> = sent.iter().map(|p| leaf(p)).collect();
    assert_eq!(x.len(), 24);
    assert!(x.is_sorted_by(|a, b| a > b) && x[23] < 0.5, "{x:?}");
    // Paused, it stays there and sends nothing more.
    m.v3.clock.as_mut().unwrap().playing = false;
    m.tick_anim(0.25);
    m.tick_anim(0.25);
    assert_eq!(sent_places(&cmds).len(), 0);
}

#[test]
fn the_picker_switches_motion() {
    let (_d, mut m, cmds, open) = door_session(&["Open", "Vanish"]);
    let vanish = Playing::Clip(m.edit.as_ref().unwrap().model.sequences[1].block);
    m.edit_with(|e| e.set_playing(open));
    m.tick_anim(0.0);
    m.v3.clock.as_mut().unwrap().scrub(0.75);
    m.tick_anim(0.0);
    let p = sent_places(&cmds).pop().unwrap();
    assert!(leaf(&p) < 0.5 && p.iter().all(|p| !p.hidden));
    m.edit_with(|e| e.set_playing(vanish));
    m.tick_anim(0.0);
    let p = sent_places(&cmds).pop().unwrap();
    assert!(leaf(&p) == 1.0 && p.iter().any(|p| p.hidden && p.id.0 == 4));
    // Nothing moves by itself: the mesh as it is stored.
    m.edit_with(|e| e.set_playing(Playing::Free));
    m.tick_anim(0.0);
    assert_eq!(sent_places(&cmds), [vec![]]);
    m.tick_anim(0.0);
    assert_eq!(sent_places(&cmds).len(), 0);
}

#[test]
fn in_game_puts_everything_back() {
    let (_d, mut m, cmds, open) = door_session(&["Open"]);
    m.edit_with(|e| e.set_playing(open));
    m.tick_anim(0.0);
    m.v3.clock.as_mut().unwrap().scrub(0.75);
    m.tick_anim(0.0);
    assert!(leaf(&sent_places(&cmds).pop().unwrap()) < 0.5);
    // Both ways load the mesh anew, which starts at rest.
    for (source, moves) in [(false, false), (true, true)] {
        m.set_view_source(source);
        m.v3.request_frame(64, 64);
        let load = |c: V3Cmd| matches!(c, V3Cmd::LoadParsed { .. });
        assert!(cmds.try_iter().any(load), "{source}");
        m.tick_anim(0.0);
        let p = sent_places(&cmds).pop();
        assert_eq!(p.is_some_and(|p| leaf(&p) < 0.5), moves, "{source}");
    }
}

/// A new texture loads the mesh anew: a paused door must not snap shut.
#[test]
fn an_edit_that_reloads_keeps_the_pose() {
    let (_d, mut m, cmds, open) = door_session(&["Open"]);
    m.edit_with(|e| e.set_playing(open));
    m.tick_anim(0.0);
    m.v3.clock.as_mut().unwrap().scrub(0.75);
    m.tick_anim(0.0);
    sent_places(&cmds);
    assert!(m.show_edit_preview_for_test());
    m.tick_anim(0.0);
    assert_eq!(sent_places(&cmds).len(), 0, "no load sent yet");
    m.v3.request_frame(64, 64);
    let id = cmds.try_iter().find_map(|c| match c {
        V3Cmd::LoadParsed { id, .. } => Some(id),
        _ => None,
    });
    m.tick_anim(0.0);
    let last = cmds.try_iter().find_map(|c| match c {
        V3Cmd::SetPlaces { content, places } => Some((content, places)),
        _ => None,
    });
    let (content, places) = last.unwrap();
    assert_eq!(Some(content), id);
    assert!(leaf(&places) < 0.5);
}

/// What a clip does that the 3D view leaves out is told beside the picker.
#[test]
fn the_picker_says_what_isnt_shown() {
    let mut b = scenes::door(&["Open"], false);
    // The node's name in the clip is one the mesh lacks.
    let h = nif::header::Header::parse(&b).unwrap();
    let seq = h.offsets[scenes::block_of(&h, "NiControllerSequence")];
    let post = i32::from_le_bytes(b[h.offsets[0]..h.offsets[0] + 4].try_into().unwrap());
    let at = seq + 4 + 4 + 4 + 4 + 4 + 1;
    let kind = b[at + 8..at + 12].to_vec();
    b[at..at + 4].copy_from_slice(&kind);
    assert!(post >= 0);
    let (_d, mut m, _cmds) = session_on(&b);
    let clip = m.edit.as_ref().unwrap().model.sequences[0].block;
    m.edit_with(|e| e.set_playing(Playing::Clip(clip)));
    let notes = &m.edit.as_ref().unwrap().motion.left_out;
    assert!(notes[0].contains("no such node"), "{notes:?}");
    m.select_edit(Selection::Shape(4));
    let mut h = view(m);
    h.run_steps(3);
    h.get_by_label("Controllers tab").click();
    h.run_steps(3);
    h.get_by_label("1 part of the motion isn't shown");
}

/// A mesh without clips has the line too.
#[test]
fn free_motion_that_isnt_shown_is_told() {
    let mut n = Nif::new(100);
    let names = ["Root", "Bird"].map(|s| n.string(s));
    n.block("NiNode", scenes::node(names[0], &[], &[1]));
    n.block("BSTriShape", scenes::bstri_named(names[1], 2, -1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    let to = W::default().i32(4);
    n.block("NiTransformController", scenes::ctrl_body(-1, 0x48, 0, to));
    n.block("NiPathInterpolator", vec![0; 24]);
    n.roots = vec![0];
    let mut m = direct(n.bytes());
    m.select_edit(Selection::Shape(1));
    let mut h = view(m);
    h.run_steps(3);
    h.get_by_label("Controllers tab").click();
    h.run_steps(3);
    h.get_by_label("1 part of the motion isn't shown");
}

/// A clip with times that are no numbers isn't played, and doesn't leave the clip before it standing.
#[test]
fn a_clip_with_invalid_times_puts_everything_back() {
    let mut b = scenes::door(&["Open", "Bad"], false);
    let h = nif::header::Header::parse(&b).unwrap();
    let bad = (0..h.sizes.len()).rfind(|i| h.kind(*i) == b"NiControllerSequence");
    // Cycle, frequency, start and stop end 10 bytes before the block does.
    let end = h.offsets[bad.unwrap()] + h.sizes[bad.unwrap()] as usize - 10;
    assert_eq!(b[end - 4..end], 1f32.to_le_bytes());
    b[end - 4..end].copy_from_slice(&f32::INFINITY.to_le_bytes());
    let (_d, mut m, cmds) = session_on(&b);
    let clips: Vec<u32> = m
        .edit
        .as_ref()
        .unwrap()
        .model
        .sequences
        .iter()
        .map(|s| s.block)
        .collect();
    m.edit_with(|e| e.set_playing(Playing::Clip(clips[0])));
    m.tick_anim(0.0);
    m.v3.clock.as_mut().unwrap().scrub(0.75);
    m.tick_anim(0.0);
    assert!(leaf(&sent_places(&cmds).pop().unwrap()) < 0.5);
    m.edit_with(|e| e.set_playing(Playing::Clip(clips[1])));
    m.tick_anim(0.0);
    m.tick_anim(0.0);
    assert!(m.edit.as_ref().unwrap().anim_invalid());
    assert_eq!(sent_places(&cmds), [vec![]]);
}

/// A material goes back too, also when no node moves.
#[test]
fn a_clip_with_invalid_times_puts_the_material_back() {
    let mut b = with_idle_clip("Glow");
    let (seq, end) = {
        let h = nif::header::Header::parse(&b).unwrap();
        let seq = (0..h.sizes.len()).find(|i| h.kind(*i) == b"NiControllerSequence");
        let seq = seq.unwrap();
        // The stop, before its manager, root name and note count.
        (seq as u32, h.offsets[seq] + h.sizes[seq] as usize - 10)
    };
    assert_eq!(b[end - 4..end], 1f32.to_le_bytes());
    b[end - 4..end].copy_from_slice(&f32::INFINITY.to_le_bytes());
    let (_d, mut m, cmds) = session_on(&b);
    let shape = lit_shape(m.edit.as_ref().unwrap()).0;
    let stored = m.edit.as_ref().unwrap().materials();
    let stored = stored.iter().find(|(id, _)| id.0 == shape).unwrap();
    let stored = stored.1.params.emissive_color;
    let last = |m: &mut MeshesModel| {
        m.tick_anim(0.0);
        let sent = cmds.try_iter().filter_map(|c| match c {
            V3Cmd::SetMaterial { material, .. } => Some(material.params.emissive_color),
            _ => None,
        });
        sent.last()
    };
    assert_eq!(last(&mut m), Some(IDLE_FIRST), "held in Free chains");
    m.edit_with(|e| e.set_playing(Playing::Clip(seq)));
    assert_eq!(last(&mut m), Some(stored));
    assert_eq!(last(&mut m), None);
    assert!(m.edit.as_ref().unwrap().anim_invalid());
}

/// The controls under the 3D view drive the clock.
#[test]
fn play_and_pause_buttons_drive_the_clock() {
    let (_d, m, _cmds) = playing_session();
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_label("Play").click();
    h.run_steps(3);
    let c = h.state().v3.clock.unwrap();
    assert!(c.playing && c.t > 0.0, "{c:?}");
    h.get_by_label("Pause").click();
    h.run_steps(2);
    assert!(!h.state().v3.clock.unwrap().playing);
    h.get_by_label("Loop");
    h.get_by_role_and_label(AkRole::Slider, "Time");
}

/// Rule 3.1: at 1100, 1280 and 1600 px the clock rows (Play, Loop, Speed, the Time slider and its text) stay
/// inside the centre column.
#[test]
fn the_clock_row_fits_the_centre_column() {
    for w in [1100.0, 1280.0, 1600.0] {
        let (_d, m, _cmds) = playing_session();
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(w, 800.0))
            .build_ui_state(
                |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
                m,
            );
        h.run_steps(3);
        let rect = |id: &str| support::panel(&h.ctx, id);
        rect("meshes-3d-anim");
        // A panel grows to its content, so the bound is the centre column: between the tree and the edit panel.
        let (lo, hi) = (rect("meshes-tree").max.x, rect("meshes-edit").min.x);
        let mut nodes = h.query_all_by_label("Time").collect::<Vec<_>>();
        nodes.push(h.get_by_label("Play"));
        nodes.push(h.get_by_label("Loop"));
        // v2 B8: the edit-mode toggle above them, too.
        nodes.push(h.get_by_label("In game"));
        nodes.push(h.get_by_label("Source"));
        let speed: Vec<_> = h.query_all_by_label("Speed").collect();
        assert!(!speed.is_empty(), "the Speed label and its value");
        nodes.extend(speed);
        assert!(nodes.len() >= 4);
        for n in nodes {
            let r = n.rect();
            assert!(
                r.max.x <= hi + 0.5 && r.min.x >= lo - 0.5,
                "{w} px: {r:?} outside {lo}..{hi}"
            );
        }
    }
}

// ---- v2 B3 fix round 1 (B-P33): the clock range is in scene time ----

/// The U offset sent for clock time `t` (scrubbed, then one tick).
fn u_at(m: &mut MeshesModel, cmds: &Receiver<V3Cmd>, t: f32) -> f32 {
    cmds.try_iter().for_each(drop);
    m.v3.clock.as_mut().unwrap().scrub(t);
    m.tick_anim(0.0);
    cmds.try_iter()
        .find_map(|c| match c {
            V3Cmd::SetMaterial { material, .. } => Some(material.params.uv_offset[0]),
            _ => None,
        })
        .expect("a SetMaterial")
}

/// A 0-1 controller at frequency 0.5 takes 2 s of scene time: the clock plays the whole curve.
#[test]
fn half_speed_plays_the_whole_curve() {
    let nif = with_uv_ctrl_timed(
        &fixture("TestNifFile_Skinned_SE.nif"),
        0x48,
        [0.5, 0.0, 0.0, 1.0],
    );
    let (_d, mut m, cmds) = session_on(&nif);
    assert_eq!(m.v3.clock.unwrap().range, (0.0, 2.0));
    assert!((u_at(&mut m, &cmds, 1.9) - 0.95).abs() < 1e-5);
}

/// A frequency-1 Reverse (ping-pong) controller over 0-1 needs 2 s for both legs: the clock reaches the way back.
#[test]
fn ping_pong_reaches_its_reverse_leg() {
    let nif = with_uv_ctrl_timed(
        &fixture("TestNifFile_Skinned_SE.nif"),
        0x48 | (1 << 1),
        [1.0, 0.0, 0.0, 1.0],
    );
    let (_d, mut m, cmds) = session_on(&nif);
    assert_eq!(m.v3.clock.unwrap().range, (0.0, 2.0));
    assert!((u_at(&mut m, &cmds, 0.5) - 0.5).abs() < 1e-5);
    assert!(
        (u_at(&mut m, &cmds, 1.75) - 0.25).abs() < 1e-5,
        "the reverse leg"
    );
}

/// B-P33 Important 2: a controller whose stop is +inf or NaN gets no clock and no slider, and the panel says why.
#[test]
fn invalid_controller_times_turn_playback_off() {
    for stop in [f32::INFINITY, f32::NAN] {
        let nif = with_uv_ctrl_timed(
            &fixture("TestNifFile_Skinned_SE.nif"),
            0x48,
            [1.0, 0.0, 0.0, stop],
        );
        let (_d, m, _cmds) = session_on(&nif);
        assert_eq!(m.v3.clock, None, "stop {stop}");
        assert!(m.edit.as_ref().unwrap().anim_invalid());
        let mut h = view(m);
        h.run_steps(2);
        h.get_by_label(ANIM_INVALID);
        assert!(h.query_by_label("Play").is_none(), "stop {stop}");
        assert_eq!(h.query_all_by_label("Time").count(), 0, "stop {stop}");
        assert_eq!(h.state().v3.clock, None);
    }
}

// ---- v2 B6: the Controllers tab (curve, key table, scrub, add and remove) ----

use nif::keys::encode_data;

fn float_keys(m: &MeshesModel, ctrl: u32) -> KeyGroup<f32> {
    match &m.edit.as_ref().unwrap().keys[&(ctrl, None)] {
        Ok(KeyData::Float(g)) => g.clone(),
        k => panic!("{k:?}"),
    }
}

/// Press on the node labelled `label`, move `dy` px up in three steps, release.
fn drag_up(h: &mut Harness<'static, MeshesModel>, label: &str, dy: f32) {
    h.get_by_label(label).scroll_to_me();
    h.run_steps(2);
    let c = h.get_by_label(label).rect().center();
    drag_from(h, c, dy);
}

/// Press at `c`, move `dy` px up in three steps, release.
fn drag_from(h: &mut Harness<'static, MeshesModel>, c: egui::Pos2, dy: f32) {
    h.hover_at(c);
    h.run_steps(1);
    h.drag_at(c);
    h.run_steps(1);
    for k in 1..=3 {
        h.hover_at(c - egui::vec2(0.0, dy * k as f32 / 3.0)); // the first step is past max_click_dist (6 px)
        h.run_steps(1);
    }
    h.drop_at(c - egui::vec2(0.0, dy));
    h.run_steps(3);
}

/// A handle drag is one SetKeys with the base it started from, one undo step; the release flushes, so the next
/// drag is a second op.
#[test]
fn dragging_a_key_records_one_undo_step() {
    let b = scenes::keyed_pair(scenes::Share::No, [1, 2]); // ctrl 2: var 11, LINEAR (0,0) (1,1), data 6
    let orig = nif::keys::read_data(&nif::header::Header::parse(&b).unwrap(), &b, 6).unwrap();
    let mut m = direct(b);
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    assert!(
        ops(h.state()).is_empty(),
        "drawing the curve records nothing"
    );
    drag_up(&mut h, "Emissive multiple key 2", 30.0);
    let got = ops(h.state());
    assert_eq!(got.len(), 1, "{got:?}");
    let Op::SetKeys {
        clip, keys, base, ..
    } = &got[0]
    else {
        panic!("{got:?}")
    };
    assert_eq!(*clip, None);
    assert_eq!(
        encode_data(base),
        encode_data(&orig),
        "the op keeps the keys the drag started from"
    );
    let g = float_keys(h.state(), 2);
    assert_eq!(
        &KeyData::Float(g.clone()),
        keys,
        "the patched file has the op's keys"
    );
    assert_eq!(
        (g.keys[0].time, g.keys[0].value),
        (0.0, 0.0),
        "the other key is untouched"
    );
    assert_eq!(g.keys[1].time, 1.0, "a vertical drag keeps the time");
    assert!(g.keys[1].value > 1.0, "dragged up: {}", g.keys[1].value);
    assert_eq!(
        h.state().edit.as_ref().unwrap().outcomes,
        vec![nif::edit::Outcome::Applied]
    );
    // The release flushed: a second drag is a second op. (Before any undo: `restore` also ends a drag, so a drag
    // after an undo/redo would be a new op even without the release's flush.)
    drag_up(&mut h, "Emissive multiple key 2", 30.0);
    assert_eq!(ops(h.state()).len(), 2, "{:?}", ops(h.state()));
    // One undo step per drag, back to the source.
    assert!(h.state_mut().undo_edit());
    assert_eq!(ops(h.state()).len(), 1);
    assert!(h.state_mut().undo_edit());
    assert!(ops(h.state()).is_empty());
    assert!(!h.state().edit.as_ref().unwrap().history.can_undo());
}

/// A typed key value is stored with its exact bits; a typed decreasing time is kept (never clamped) and its
/// validate_ops error shows under the controller.
#[test]
fn key_table_edit_sets_exact_value() {
    let mut m = direct(scenes::keyed_pair(scenes::Share::No, [1, 2]));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    edit_number(&mut h, "Emissive multiple key 2 value", "0.3");
    let got = ops(h.state());
    assert_eq!(got.len(), 1, "{got:?}");
    let g = float_keys(h.state(), 2);
    assert_eq!(g.keys[1].value.to_bits(), 0.3f32.to_bits());
    assert_eq!(g.keys[1].time, 1.0);
    // The bytes on file: data block 6 (unshared, re-emitted in place, B4).
    let e = h.state().edit.as_ref().unwrap();
    let on_file = nif::keys::read_data(
        &nif::header::Header::parse(&e.patched).unwrap(),
        &e.patched,
        6,
    )
    .unwrap();
    assert_eq!(encode_data(&on_file), encode_data(&KeyData::Float(g)));
    // A QUADRATIC tangent (ctrl 3, var 20).
    edit_number(&mut h, "U offset key 1 backward", "-2.5");
    let KeyData::Float(q) = h.state().edit.as_ref().unwrap().keys[&(3, None)]
        .clone()
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        q.keys[0].backward.map(f32::to_bits),
        Some((-2.5f32).to_bits())
    );
    // Decreasing time: kept as typed, Error shown, no clamp.
    edit_number(&mut h, "Emissive multiple key 2 time", "-1");
    assert_eq!(float_keys(h.state(), 2).keys[1].time, -1.0);
    h.get_by_label("Key times must not decrease");
    let e = h.state().edit.as_ref().unwrap();
    assert!(
        e.op_warnings
            .iter()
            .any(|w| w.target == Target::Block { block: 2 }),
        "{:?}",
        e.op_warnings
    );
    // 3 typed edits; the time edit also moves the stop to the last key (B-P44) in the same step.
    assert_eq!(ops(h.state()).len(), 4, "each typed edit is its own step");
}

/// D9: Add controller appends a free controller and sets BSX bit 0; the Extra data tab then shows Animated ticked
/// and locked. Remove unlinks it; the bit stays (add-only) and is no longer locked.
#[test]
fn add_controller_ticks_and_locks_bsx_animated() {
    let mut m = direct(scenes::emit_scene("BSX", 0x82, true)); // S -> BSLSP 2, no controllers; root BSX 0x82
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    assert!(!h
        .get_by_role_and_label(AkRole::CheckBox, "Animated")
        .accesskit_node()
        .is_disabled());
    tab(&mut h, "Controllers");
    h.get_by_label("No controllers.");
    h.get_by_role_and_label(AkRole::ComboBox, "Add controller variable")
        .click();
    h.run_steps(3);
    h.get_by_role_and_label(AkRole::Button, "Emissive multiple (11)")
        .click();
    h.run_steps(3);
    h.get_by_label("Add controller to shader property").click();
    h.run_steps(4);
    let got = ops(h.state());
    let e = h.state().edit.as_ref().unwrap();
    let v = e
        .model
        .lighting
        .values()
        .next()
        .unwrap()
        .lighting
        .params
        .emissive_multiple;
    let Some(Op::AddController {
        class,
        var,
        keys,
        flags,
        freq,
        start,
        stop,
        ..
    }) = got.first()
    else {
        panic!("{got:?}")
    };
    assert_eq!(
        (class.as_str(), *var),
        ("BSLightingShaderPropertyFloatController", Some(11))
    );
    assert_eq!((*flags, *freq, *start, *stop), (0x48, 1.0, 0.0, 1.0));
    let KeyData::Float(g) = keys else {
        panic!("{keys:?}")
    };
    assert_eq!(g.key_type, Some(1));
    assert_eq!(
        g.keys.iter().map(|k| (k.time, k.value)).collect::<Vec<_>>(),
        [(0.0, v), (1.0, v)]
    );
    assert_eq!(e.outcomes, vec![nif::edit::Outcome::Applied]);
    assert_eq!(
        e.model.lighting.values().next().unwrap().prop.ctrls.len(),
        1
    );
    let bsx = e
        .model
        .extras
        .values()
        .find(|x| &*x.kind == "BSXFlags")
        .and_then(|x| x.value.clone());
    assert_eq!(bsx, Some(ExtraValue::Bsx(0x83)));
    tab(&mut h, "Extra data");
    let a = h.get_by_role_and_label(AkRole::CheckBox, "Animated");
    assert!(
        a.accesskit_node().is_disabled(),
        "locked while a free controller exists"
    );
    assert_eq!(
        a.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    tab(&mut h, "Controllers");
    h.get_by_label("Remove Emissive multiple controller")
        .click();
    h.run_steps(4);
    assert!(matches!(
        ops(h.state()).last(),
        Some(Op::RemoveController { .. })
    ));
    assert!(h
        .state()
        .edit
        .as_ref()
        .unwrap()
        .model
        .lighting
        .values()
        .next()
        .unwrap()
        .prop
        .ctrls
        .is_empty());
    tab(&mut h, "Extra data");
    let a = h.get_by_role_and_label(AkRole::CheckBox, "Animated");
    assert!(
        !a.accesskit_node().is_disabled(),
        "no free controller: unlocked"
    );
    assert_eq!(
        a.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "D9 is add-only"
    );
}

/// A click on the curve moves the clock (B3) to that time and pauses it; the next frame sends the material at
/// that time and renders with it.
#[test]
fn scrub_moves_the_preview_time() {
    let (_d, mut m, cmds) = playing_session();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    m.v3.clock.as_mut().unwrap().play();
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_label("U offset curve").scroll_to_me();
    h.run_steps(2);
    let r = h.get_by_label("U offset curve").rect();
    // curve.rs PAD = 6 px; the var-20 controller spans [0, 1] (start 0, stop 1, keys at 0 and 1).
    let p = egui::pos2(r.left() + 6.0 + 0.25 * (r.width() - 12.0), r.top() + 10.0);
    cmds.try_iter().for_each(drop);
    h.hover_at(p);
    h.run_steps(1);
    h.drag_at(p);
    h.run_steps(1);
    h.drop_at(p);
    h.run_steps(3);
    let c = h.state().v3.clock.unwrap();
    assert!(!c.playing, "a scrub pauses");
    assert!((c.t - 0.25).abs() < 0.01, "{c:?}");
    let sent: Vec<V3Cmd> = cmds.try_iter().collect();
    assert!(
        sent.iter().any(|x| matches!(x, V3Cmd::SetMaterial { material, .. } if material.params.uv_offset[0] == c.t)),
        "the animated material at the scrubbed time"
    );
    assert!(sent
        .iter()
        .any(|x| matches!(x, V3Cmd::Render { time, .. } if *time == c.t)));
}

/// Play Backwards mirrors the key time: a click on the curve still puts the cursor where it was clicked.
#[test]
fn scrub_on_a_backwards_controller_lands_under_the_pointer() {
    let bytes = fixture("TestNifFile_Skinned_SE.nif");
    let (_d, mut m, _cmds) = session_on(&with_uv_ctrl_timed(&bytes, 0x58, [1.0, 0.0, 0.0, 1.0]));
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_label("U offset curve").scroll_to_me();
    h.run_steps(2);
    let r = h.get_by_label("U offset curve").rect();
    let p = egui::pos2(r.left() + 6.0 + 0.25 * (r.width() - 12.0), r.top() + 10.0);
    h.hover_at(p);
    h.run_steps(1);
    h.drag_at(p);
    h.run_steps(1);
    h.drop_at(p);
    h.run_steps(3);
    let c = h.state().v3.clock.unwrap();
    // Backwards: key time 0.25 is shown at scene time 0.75.
    assert!((c.t - 0.75).abs() < 0.01, "{c:?}");
}

/// Removing a playing shape's only controller sends its file material once: the viewport must not keep the last
/// animated frame.
#[test]
fn a_removed_controller_restores_the_file_material() {
    let (_d, mut m, cmds) = playing_session();
    let (shape, lsp) = lit_shape(m.edit.as_ref().unwrap());
    let file_u = m.edit.as_ref().unwrap().model.lighting[&lsp]
        .lighting
        .params
        .uv_offset[0];
    m.v3.clock.as_mut().unwrap().scrub(0.5);
    m.tick_anim(0.0);
    assert!(cmds.try_iter().any(
        |c| matches!(c, V3Cmd::SetMaterial { material, .. } if material.params.uv_offset[0] == 0.5)
    ));
    let e = m.edit.as_ref().unwrap();
    let ctrl = e.model.lighting[&lsp].prop.ctrls[0];
    let c = &e.model.ctrls[&ctrl];
    let at = Anchor {
        block: ctrl,
        kind: c.class.to_string(),
        shape: e
            .model
            .shape(shape)
            .and_then(|s| s.name.as_deref().map(str::to_string)),
        role: Role::Ctrl {
            owner: nif::edit::Owner::Shader,
            class: c.class.to_string(),
            var: c.var,
            nth: 0,
        },
    };
    m.edit_push(vec![Op::RemoveController { at }], None);
    assert_eq!(
        m.edit.as_ref().unwrap().outcomes.last(),
        Some(&nif::edit::Outcome::Applied)
    );
    cmds.try_iter().for_each(drop);
    m.tick_anim(0.0);
    let sent: Vec<V3Cmd> = cmds.try_iter().collect();
    assert!(
        sent.iter().any(|c| matches!(c, V3Cmd::SetMaterial { id, material, .. } if id.0 == shape && material.params.uv_offset[0] == file_u)),
        "no file material in {} commands (V3Cmd is not Debug)",
        sent.len()
    );
    assert_eq!(m.v3.clock, None, "nothing animated: no clock");
}

// ---- v2 B6 fix round 1 (B-P35) ----

/// Replaces the keys of shape "S"'s float controller `var` (one undo step), before any drawing.
fn set_float_keys(m: &mut MeshesModel, var: u32, keys: KeyData) {
    let e = m.edit.as_ref().unwrap();
    let role = Role::Ctrl {
        owner: nif::edit::Owner::Shader,
        class: "BSLightingShaderPropertyFloatController".into(),
        var: Some(var),
        nth: 0,
    };
    let at = nif::edit::anchor_role(&e.model, Some(shape_named(e, "S")), role).unwrap();
    let base = e.keys[&(at.block, None)].clone().unwrap();
    m.edit_push(
        vec![Op::SetKeys {
            at,
            clip: None,
            clip_name: None,
            keys,
            base,
        }],
        None,
    );
}

fn lin2(a: f32, b: f32) -> KeyData {
    KeyData::Float(KeyGroup {
        key_type: Some(1),
        keys: vec![fkey(0.0, a, None), fkey(1.0, b, None)],
    })
}

/// B-P35 I1: the clip-shared guard is the alpha's (D9); a shared shader with a managed controller still adds.
#[test]
fn a_shared_shader_with_a_managed_controller_keeps_add_enabled() {
    // A and B share BSLSP 3; the added U offset controller has bit 0x20 (managed).
    let b = with_uv_ctrl_timed(
        &scenes::shared_alpha_with_testref_chain(),
        0x68,
        [1.0, 0.0, 0.0, 1.0],
    );
    let mut m = direct(b);
    select(&mut m, "A");
    let e = m.edit.as_ref().unwrap();
    let lsp = e.model.lighting.values().next().unwrap();
    assert!(lsp.prop.users.len() > 1 && lsp.prop.ctrls.iter().any(|&c| e.model.managed(c)));
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    let add = h.get_by_label("Add controller to shader property");
    assert!(!add.accesskit_node().is_disabled());
}

/// B-P35 I2: a tangent handle that projects outside the graph cannot start a drag there.
#[test]
fn a_drag_where_a_tangent_handle_projects_outside_the_graph_changes_no_keys() {
    let mut m = direct(scenes::keyed_pair(scenes::Share::No, [1, 2]));
    select(&mut m, "S");
    let KeyData::Float(mut q) = m.edit.as_ref().unwrap().keys[&(3, None)].clone().unwrap() else {
        panic!()
    };
    q.keys[0].backward = Some(100.0); // ctrl 3: QUADRATIC (0,0) -> (1,1)
    set_float_keys(&mut m, 20, KeyData::Float(q));
    let mut h = view(m);
    // Tall enough that nothing scrolls: an animated scroll_to_me would move the content under the drag.
    h.set_size(egui::vec2(1400.0, 1400.0));
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.run_steps(2);
    let graph = h.get_by_label("U offset curve").rect();
    let p = h
        .get_by_label("U offset key 1 backward handle")
        .rect()
        .center();
    assert!(
        p.y < graph.top() && p.y > 150.0,
        "the handle projects above the graph, on screen: {p:?} {graph:?}"
    );
    let before = (
        ops(h.state()),
        h.state().edit.as_ref().unwrap().keys.clone(),
    );
    drag_from(&mut h, p, 20.0);
    let e = h.state().edit.as_ref().unwrap();
    assert_eq!(ops(h.state()), before.0, "no op");
    assert_eq!(e.keys, before.1, "no key changed");
}

/// B-P35 I3: a flat curve at 1e8 maps to finite handle positions inside the graph.
#[test]
fn a_flat_curve_at_1e8_has_finite_handles() {
    let mut m = direct(scenes::keyed_pair(scenes::Share::No, [1, 2]));
    select(&mut m, "S");
    set_float_keys(&mut m, 11, lin2(1e8, 1e8));
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    let graph = h.get_by_label("Emissive multiple curve").rect();
    for k in ["Emissive multiple key 1", "Emissive multiple key 2"] {
        let c = h.get_by_label(k).rect().center();
        assert!(
            c.x.is_finite() && c.y.is_finite() && graph.contains(c),
            "{k}: {c:?} in {graph:?}"
        );
    }
}

/// B-P35 I3: keys the graph cannot map (an infinite value) show a line instead of the graph; the table stays.
#[test]
fn an_infinite_key_shows_the_out_of_range_line() {
    let mut m = direct(scenes::keyed_pair(scenes::Share::No, [1, 2]));
    select(&mut m, "S");
    set_float_keys(&mut m, 11, lin2(0.0, f32::INFINITY));
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_label("These keys are out of range for the graph.");
    assert!(h.query_by_label("Emissive multiple curve").is_none());
    h.get_by_label("U offset curve");
    h.get_by_label("Emissive multiple key 2 value");
}

/// Adds an LSCC "Emissive colour" (var 1, LINEAR keys `k1` at 0 and `k2` at 1) to `shape`'s shader as the last
/// op; returns the new controller's block.
fn add_colour_ctrl(m: &mut MeshesModel, shape: u32, k1: [f32; 3], k2: [f32; 3]) -> u32 {
    let e = m.edit.as_ref().unwrap();
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    let key = |time: f32, value: [f32; 3]| Key {
        time,
        value,
        forward: None,
        backward: None,
        tbc: None,
    };
    m.edit_push(
        vec![Op::AddController {
            at: at.clone(),
            class: "BSLightingShaderPropertyColorController".into(),
            var: Some(1),
            keys: KeyData::Pos(KeyGroup {
                key_type: Some(1),
                keys: vec![key(0.0, k1), key(1.0, k2)],
            }),
            flags: 0x48,
            freq: 1.0,
            start: 0.0,
            stop: 1.0,
        }],
        None,
    );
    let e = m.edit.as_ref().unwrap();
    assert!(e.outcomes.iter().all(|o| *o == nif::edit::Outcome::Applied));
    let ctrls = &e.model.lighting[&at.block].prop.ctrls;
    *ctrls.last().unwrap()
}

/// `emit_scene` with an LSCC on S (see `add_colour_ctrl`).
fn colour_scene(k1: [f32; 3], k2: [f32; 3]) -> (MeshesModel, u32) {
    let mut m = direct(scenes::emit_scene("BSX", 0x82, true));
    let s = select(&mut m, "S");
    let ctrl = add_colour_ctrl(&mut m, s, k1, k2);
    (m, ctrl)
}

/// C5b: a colour curve has a colour strip under its graph (the graph keeps its height); a float curve has none.
#[test]
fn colour_strip_shows_on_colour_curves_only() {
    let (m, _) = colour_scene([0.2, 0.4, 0.6], [0.5, 0.5, 0.5]);
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    let graph = h.get_by_label("Emissive colour curve").rect();
    let strip = h.get_by_label("Emissive colour colour strip").rect();
    assert!(strip.top() >= graph.bottom(), "{strip:?} under {graph:?}");
    assert_eq!(graph.height(), 120.0, "the graph is unchanged");

    let mut h = view(clip_scene());
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_label("Emissive multiple curve");
    h.get_by_label("U offset curve");
    assert!(h.query_by_label("Emissive multiple colour strip").is_none());
    assert!(h.query_by_label("U offset colour strip").is_none());
}

/// C5b-D5: a click or drag on the colour strip scrubs like the graph.
#[test]
fn clicking_the_colour_strip_scrubs() {
    let (_d, mut m, _cmds) = playing_session();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    add_colour_ctrl(&mut m, shape, [0.2, 0.4, 0.6], [0.8, 0.6, 0.4]);
    m.select_edit(Selection::Shape(shape));
    m.tick_anim(0.0);
    m.v3.clock.as_mut().unwrap().play();
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    // the strip sits further down than the scrub test's curve: wait for the scroll to settle
    reveal(&mut h, "Emissive colour colour strip");
    let r = h.get_by_label("Emissive colour colour strip").rect();
    // curve.rs PAD = 6 px; the colour controller spans [0, 1].
    let p = egui::pos2(r.left() + 6.0 + 0.25 * (r.width() - 12.0), r.center().y);
    h.hover_at(p);
    h.run_steps(1);
    h.drag_at(p);
    h.run_steps(1);
    h.drop_at(p);
    h.run_steps(3);
    let c = h.state().v3.clock.unwrap();
    assert!(!c.playing, "a scrub pauses");
    assert!((c.t - 0.25).abs() < 0.01, "{c:?}");
}

fn pos_keys(m: &MeshesModel, ctrl: u32) -> KeyGroup<[f32; 3]> {
    match &m.edit.as_ref().unwrap().keys[&(ctrl, None)] {
        Ok(KeyData::Pos(g)) => g.clone(),
        k => panic!("{k:?}"),
    }
}

/// Note IW: two removals in one frame leave the rows below them indexing the shortened keys (no panic, one key left).
#[test]
fn two_colour_key_removals_in_one_frame_leave_one_key() {
    let (m, ctrl) = colour_scene([0.2, 0.4, 0.6], [0.8, 0.6, 0.4]);
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_role_and_label(AkRole::Button, "Add key to Emissive colour")
        .click();
    h.run_steps(3);
    assert_eq!(pos_keys(h.state(), ctrl).keys.len(), 3);
    let clicks: Vec<_> = [
        "Remove Emissive colour key 1",
        "Remove Emissive colour key 2",
    ]
    .iter()
    .map(|l| {
        let (target_node, target_tree) = h
            .get_by_role_and_label(AkRole::Button, l)
            .accesskit_node()
            .locate();
        egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_node,
            target_tree,
            data: None,
        })
    })
    .collect();
    h.input_mut().events.extend(clicks);
    h.step();
    h.run_steps(3);
    assert_eq!(pos_keys(h.state(), ctrl).keys.len(), 1);
}

/// B-P35 minor: a colour key's handle moves its own channel only.
#[test]
fn dragging_one_colour_channel_changes_only_it() {
    let (m, ctrl) = colour_scene([0.2, 0.4, 0.6], [0.8, 0.6, 0.4]);
    let pos = |m: &MeshesModel| pos_keys(m, ctrl);
    let before = pos(&m);
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    drag_up(&mut h, "Emissive colour key 2 G", 30.0);
    assert_eq!(ops(h.state()).len(), 2, "{:?}", ops(h.state()));
    let after = pos(h.state());
    let bits = |k: &Key<[f32; 3]>| (k.time.to_bits(), k.value.map(f32::to_bits));
    assert_eq!(
        bits(&after.keys[0]),
        bits(&before.keys[0]),
        "key 1 untouched"
    );
    assert_eq!(after.keys[1].time.to_bits(), before.keys[1].time.to_bits());
    assert_eq!(
        after.keys[1].value[0].to_bits(),
        before.keys[1].value[0].to_bits(),
        "R"
    );
    assert_eq!(
        after.keys[1].value[2].to_bits(),
        before.keys[1].value[2].to_bits(),
        "B"
    );
    assert!(
        after.keys[1].value[1] > 0.6,
        "G dragged up: {:?}",
        after.keys[1]
    );
}

/// Sets the popup DragValue (sRGB byte) of the open colour picker at `index` (0 R, 1 G, 2 B) to `byte`.
fn type_picker_byte(h: &mut Harness<'static, MeshesModel>, index: usize, byte: u8) {
    // The picker's own R/G/B DragValues: egui 0.37 names each by its prefix (0.36.2 left them unnamed).
    let mut spins: Vec<_> = h
        .query_all(egui_kittest::kittest::by().role(AkRole::SpinButton))
        .filter(|n| picker_channel(&n.accesskit_node()))
        .map(|n| (n.rect().min.x, n.accesskit_node().id()))
        .collect();
    assert_eq!(spins.len(), 3, "the picker's R, G and B");
    spins.sort_by(|a, b| a.0.total_cmp(&b.0));
    let id = spins[index].1;
    h.get(egui_kittest::kittest::by().predicate(move |n| n.id() == id))
        .focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get(egui_kittest::kittest::by().predicate(move |n| n.id() == id))
        .type_text(&byte.to_string());
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// Owner follow-up: a colour key row has a picker swatch. A picker change is one merged SetKeys on that key (the
/// same path as an R/G/B drag) until the popup closes; channels the picker did not change keep their exact bits.
#[test]
fn key_table_colour_picker_sets_the_key_colour() {
    let (m, ctrl) = colour_scene([0.2, 0.4, 0.6], [0.8, 0.6, 0.4]);
    let before = pos_keys(&m, ctrl);
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    let sw = "Emissive colour key 2 colour";
    let n = h.get_by_role_and_label(AkRole::ColorWell, sw);
    assert!(!n.accesskit_node().is_disabled());
    n.click();
    h.run_steps(3);
    type_picker_byte(&mut h, 1, 51); // G
    type_picker_byte(&mut h, 1, 102); // G again, same popup: merged
    h.key_press(egui::Key::Escape); // closes the popup: the step ends
    h.run_steps(3);
    let got = ops(h.state());
    assert_eq!(got.len(), 2, "AddController + one SetKeys: {got:?}");
    let Op::SetKeys { clip, base, .. } = &got[1] else {
        panic!("{got:?}")
    };
    assert_eq!(*clip, None);
    assert_eq!(
        encode_data(base),
        encode_data(&KeyData::Pos(before.clone())),
        "the step keeps the keys it started from"
    );
    let after = pos_keys(h.state(), ctrl);
    let bits = |k: &Key<[f32; 3]>| (k.time.to_bits(), k.value.map(f32::to_bits));
    assert_eq!(
        bits(&after.keys[0]),
        bits(&before.keys[0]),
        "key 1 untouched"
    );
    let (b, a) = (&before.keys[1], &after.keys[1]);
    assert_eq!(a.time.to_bits(), b.time.to_bits());
    assert_eq!(a.value[0].to_bits(), b.value[0].to_bits(), "R");
    assert_eq!(a.value[2].to_bits(), b.value[2].to_bits(), "B");
    // C-P17': the key stores sRGB, so the picker's byte 102 is the stored value itself (0.4), not its linear.
    assert!(
        (a.value[1] * 255.0 - 102.0).abs() < 0.01,
        "G: {}",
        a.value[1]
    );
    // The popup closed and flushed: a second picker change is a second step.
    h.get_by_role_and_label(AkRole::ColorWell, sw).click();
    h.run_steps(3);
    type_picker_byte(&mut h, 2, 51); // B
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(ops(h.state()).len(), 3, "{:?}", ops(h.state()));
    assert!(h.state_mut().undo_edit());
    assert!(h.state_mut().undo_edit());
    assert_eq!(ops(h.state()).len(), 1, "one undo step per popup");
    assert_eq!(bits(&pos_keys(h.state(), ctrl).keys[1]), bits(b));
}

/// Whether `n` is one of the open colour picker's channel boxes: egui 0.37 names a DragValue by its prefix, and the
/// picker's are "R", "G" and "B" (the key table's own boxes say "… key 2 G").
fn picker_channel(n: &egui_kittest::kittest::AccessKitNode<'_>) -> bool {
    matches!(n.label().as_deref(), Some("R" | "G" | "B"))
}

/// The open colour picker's R, G and B bytes (its own DragValues, named by their prefix), left to right.
fn picker_bytes(h: &Harness<'static, MeshesModel>) -> Vec<f64> {
    let mut spins: Vec<_> = h
        .query_all(egui_kittest::kittest::by().role(AkRole::SpinButton))
        .filter(|n| picker_channel(&n.accesskit_node()))
        .map(|n| (n.rect().min.x, n.accesskit_node().numeric_value().unwrap()))
        .collect();
    spins.sort_by(|a, b| a.0.total_cmp(&b.0));
    spins.into_iter().map(|s| s.1).collect()
}

/// sRGB 0.5 is byte 127.5 (ecolor rounds it to 127); as linear it would show 188.
fn assert_srgb_half(bytes: &[f64]) {
    assert_eq!(bytes.len(), 3, "{bytes:?}");
    assert!(
        bytes.iter().all(|b| (127.0..=128.0).contains(b)),
        "{bytes:?}"
    );
}

/// C-P17': NIF colours are sRGB, so a key of 0.5 shows sRGB byte ~128 in the picker (not 188, its value as linear).
#[test]
fn key_table_colour_picker_shows_the_key_as_srgb() {
    let (m, _) = colour_scene([0.2, 0.4, 0.6], [0.5, 0.5, 0.5]);
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_role_and_label(AkRole::ColorWell, "Emissive colour key 2 colour")
        .click();
    h.run_steps(3);
    assert_srgb_half(&picker_bytes(&h));
}

fn specular(m: &MeshesModel, a: u32) -> [f32; 3] {
    let e = m.edit.as_ref().unwrap();
    e.model.lighting[&e.model.shape(a).unwrap().shader.unwrap()]
        .lighting
        .params
        .specular_color
}

/// `shared_alpha_and_set` with shape A selected and its Specular colour set to `v`; returns A.
fn specular_scene(v: [f32; 3]) -> (MeshesModel, u32) {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let e = m.edit.as_ref().unwrap();
    let at = nif::edit::anchor_role(&e.model, Some(a), Role::Shader).unwrap();
    let base = specular(&m, a);
    let ops = (0..3usize)
        .map(|i| Op::SetField {
            at: at.clone(),
            field: Field::SpecularColor(i as u8),
            value: Value::F32(v[i].to_bits()),
            base: Value::F32(base[i].to_bits()),
        })
        .collect();
    m.edit_push(ops, None);
    (m, a)
}

/// Note KF: at the edit panel's default width all three numbers of a colour are whole; 0.65098 is 166/255.
#[test]
fn a_colours_three_numbers_fit_the_default_panel() {
    // 166/255 and 1/255 show as 0.6509804 and 0.003921569, the longest usual exact texts.
    for v in [166.0f32 / 255.0, 1.0 / 255.0] {
        let (m, _) = specular_scene([v; 3]);
        let mut h = view(m);
        // Short enough for the scroll bar, which takes room from the row.
        h.set_size(egui::vec2(1400.0, 600.0));
        h.run_steps(4);
        h.get_by_label("Specular colour B").scroll_to_me();
        h.run_steps(4);
        let bar = h.get_by_role(AkRole::ScrollBar).rect();
        let mut centres = vec![];
        for c in ["R", "G", "B"] {
            let r = h.get_by_label(&format!("Specular colour {c}")).rect();
            assert!(
                r.right() <= bar.left(),
                "{c} {r:?} is under the bar {bar:?}"
            );
            assert!(r.width() > 50.0, "{c} {r:?} is too narrow for {v}");
            centres.push(r.center().y);
        }
        assert!(centres.windows(2).all(|w| w[0] == w[1]), "{v}: {centres:?}");
    }
}

/// Note KF: in the narrowest panel, too, the numbers stay on one line under the swatch, whatever their length.
#[test]
fn a_colours_three_numbers_stay_on_one_line() {
    for v in [
        [0.65098, 0.65098, 0.65098],
        [-0.65098, 12.34567, 0.5],
        [1.0 / 255.0; 3],
    ] {
        let (m, _) = specular_scene(v);
        let mut h = view(m);
        for width in [300.0, 380.0, 400.0, 500.0] {
            drag_edit_panel_to(&h.ctx, width);
            h.run_steps(4);
            let r = ["R", "G", "B"].map(|c| h.get_by_label(&format!("Specular colour {c}")).rect());
            assert!(
                r[0].center().y == r[1].center().y && r[1].center().y == r[2].center().y,
                "{width} {v:?}: {r:?}"
            );
            assert!(
                r[0].right() < r[1].left() && r[1].right() < r[2].left(),
                "{width} {v:?}: {r:?}"
            );
        }
    }
}

/// Note KF: with a row wider than the panel the fields scroll sideways; the numbers keep their place under the swatch.
#[test]
fn scrolling_sideways_moves_no_colour_number_to_another_line() {
    let (m, _) = specular_scene([0.65098, 0.65098, 0.65098]);
    let mut h = view(m);
    drag_edit_panel_to(&h.ctx, 300.0);
    h.run_steps(4);
    open_flags(&mut h);
    h.get_by_label("Specular colour R").scroll_to_me();
    h.run_steps(12);
    let at = |h: &Harness<'static, MeshesModel>| {
        let swatch = h
            .get_by_role_and_label(AkRole::ColorWell, "Specular colour")
            .rect();
        (
            swatch.min,
            h.get_by_label("Specular colour R").rect().min - swatch.min,
        )
    };
    let (start, place) = at(&h);
    let panel = support::panel(&h.ctx, "meshes-edit");
    h.event(egui::Event::PointerMoved(egui::pos2(
        panel.center().x,
        start.y,
    )));
    for _ in 0..4 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(-20.0, 0.0),
            source: egui::MouseWheelSource::Wheel,
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        });
        h.run_steps(12);
        let (now, after) = at(&h);
        assert!(
            (after - place).length() < 1.0,
            "{place:?} became {after:?} at {now:?}"
        );
    }
    assert!(at(&h).0.x < start.x - 20.0, "the fixture scrolls sideways");
}

/// Note KF: PGPatcher's copy of a mesh can't be read, but its source can: In game has no 3D frame, and Edit, which
/// opens the source, stays on.
#[test]
fn an_unreadable_pgpatcher_copy_keeps_edit_for_its_source() {
    let d = files_pair(&two_named(false), b"not a nif");
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    assert!(m.pair.is_some(), "x.nif has a PGPatcher copy");
    assert!(
        m.shapes.is_empty() && !m.view_source,
        "In game shows the broken copy"
    );
    let mut h = view(m);
    h.run_steps(4);
    assert!(!h.get_by_label("Edit").accesskit_node().is_disabled());
    assert!(h.query_by_label("View ▾").is_none(), "no 3D controls");
    h.get_by_label("Source").click();
    h.run_steps(4);
    h.get_by_label("View ▾");
    h.get_by_label("Edit").click();
    h.run_steps(4);
    assert!(h.state().edit.is_some(), "{:?}", h.state().error);
}

/// Note KF: the mesh's name over the 3D view and in the edit panel keeps its file name when it is cut.
#[test]
fn a_long_mesh_path_keeps_its_file_name_in_both_headings() {
    let path = format!(
        "meshes/{}cuirass_final_1.nif",
        "a long folder name/".repeat(6)
    );
    let mut m = MeshesModel::empty();
    let bytes = scenes::shared_alpha_and_set();
    m.edit = Some(NifEdit::open(bytes, copy("A", 1, false), &path, None, None, None).unwrap());
    let mut h = view(m);
    h.run_steps(4);
    let shown: Vec<String> = h
        .output()
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.job.text.contains("a long folder") => {
                Some(t.galley.rows.iter().map(|r| r.text()).collect())
            }
            _ => None,
        })
        .collect();
    assert!(shown.len() >= 2, "{shown:?}");
    // The whole path is the name of both, whatever is painted.
    let whole = path.strip_prefix("meshes/").unwrap();
    h.get_by_label(&path);
    h.get_by_label(whole);
    for t in &shown {
        assert!(
            t.contains('…') && t.ends_with("cuirass_final_1.nif"),
            "{t:?}"
        );
    }
}

/// C-P25: a Shader tab colour outside 0-1 (or NaN) gets a disabled swatch with the reason on hover, like the key
/// swatch; the picker would clamp it.
#[test]
fn shader_colour_picker_is_disabled_outside_0_1() {
    for v in [[2.0, 0.5, 0.5], [0.5, -0.25, 0.5], [0.5, 0.5, f32::NAN]] {
        let (m, _) = specular_scene(v);
        let mut h = view(m);
        h.run_steps(2);
        let sw = h.get_by_role_and_label(AkRole::ColorWell, "Specular colour");
        assert!(sw.accesskit_node().is_disabled(), "{v:?}");
        let c = sw.rect().center();
        h.hover_at(c);
        h.run_steps(TOOLTIP_STEPS);
        h.get_by_label("Values outside 0-1: edit R, G and B directly.");
    }
}

/// C-P17': the Shader tab's colour picker shows the stored colour as sRGB and stores what is picked as sRGB; the
/// channels the picker did not change keep their exact bits, and the R/G/B fields show the raw stored floats.
#[test]
fn shader_colour_picker_shows_and_stores_srgb() {
    let (m, a) = specular_scene([0.5; 3]);
    let spec = |m: &MeshesModel| specular(m, a);
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::ColorWell, "Specular colour")
        .click();
    h.run_steps(3);
    assert_srgb_half(&picker_bytes(&h));
    type_picker_byte(&mut h, 1, 102); // G
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    let c = spec(h.state());
    assert_eq!(c[0].to_bits(), 0.5f32.to_bits(), "R untouched");
    assert_eq!(c[2].to_bits(), 0.5f32.to_bits(), "B untouched");
    assert!(
        (c[1] * 255.0 - 102.0).abs() < 0.01,
        "G stored as sRGB: {}",
        c[1]
    );
    let g = h.get_by_label("Specular colour G");
    assert_eq!(g.accesskit_node().numeric_value(), Some(c[1] as f64));
}

/// Note GQ2: the Shader tab's colour picker ends its undo step when its popup closes (like the key swatch): a second
/// popup pick is a second step, and one undo keeps the first pick.
#[test]
fn shader_colour_picker_flushes_on_popup_close() {
    let (mut m, a) = specular_scene([0.5; 3]);
    // `direct` has no document path (nothing to save): give it one.
    let d = tempfile::tempdir().unwrap();
    m.edit.as_mut().unwrap().draft_path = d.path().join("x.toml");
    let mut h = view(m);
    h.run_steps(2);
    let well = |h: &mut Harness<'static, MeshesModel>| {
        h.get_by_role_and_label(AkRole::ColorWell, "Specular colour")
            .click();
        h.run_steps(3);
    };
    well(&mut h);
    type_picker_byte(&mut h, 1, 102); // G
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    // A pick is 3 ops (R, G, B); the scene is 3 more.
    assert_eq!(ops(h.state()).len(), 6, "scene + the first pick");
    // The close flushed the merged step to disk.
    let e = h.state().edit.as_ref().unwrap();
    assert_eq!(load(&e.draft_path).unwrap().unwrap().ops.len(), 6, "saved");
    well(&mut h);
    type_picker_byte(&mut h, 2, 51); // B
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(ops(h.state()).len(), 9, "the second pick is its own step");
    assert!(h.state_mut().undo_edit());
    let c = specular(h.state(), a);
    assert_eq!(ops(h.state()).len(), 6, "one undo");
    assert!(
        (c[1] * 255.0 - 102.0).abs() < 0.01,
        "first pick kept: {c:?}"
    );
    assert_eq!(c[2].to_bits(), 0.5f32.to_bits(), "B back to before");
}

/// Owner follow-up: a key outside 0-1 (an HDR emissive colour) gets a disabled swatch with the reason on hover; the
/// picker would clamp it. The in-range key on the same table keeps its picker.
#[test]
fn key_table_colour_picker_is_disabled_for_hdr_values() {
    let (m, _) = colour_scene([2.0, 0.5, 0.5], [0.8, 0.6, 0.4]);
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    let hdr = h.get_by_role_and_label(AkRole::ColorWell, "Emissive colour key 1 colour");
    assert!(hdr.accesskit_node().is_disabled());
    let c = hdr.rect().center();
    let ok = h.get_by_role_and_label(AkRole::ColorWell, "Emissive colour key 2 colour");
    assert!(!ok.accesskit_node().is_disabled());
    h.hover_at(c);
    h.run();
    h.get_by_label("Values outside 0-1: edit R, G and B directly.");
}

/// B-P35 minor (D11): TBC, XYZ and CONST keys are drawn, but their handles, table cells and buttons are disabled
/// and a drag records nothing.
/// Review minor: NaN and negative channels disable the swatch too (never clamped by the picker).
#[test]
fn key_table_colour_picker_is_disabled_for_nan_and_negative_values() {
    let (m, _) = colour_scene([f32::NAN, 0.5, 0.5], [0.5, -0.25, 0.5]);
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    for k in [1, 2] {
        let n = format!("Emissive colour key {k} colour");
        let sw = h.get_by_role_and_label(AkRole::ColorWell, &n);
        assert!(sw.accesskit_node().is_disabled(), "{n}");
    }
}

/// Review minor (D11): a TBC, XYZ or CONST colour key's swatch is disabled like its cells, though in range.
#[test]
fn key_table_colour_picker_is_disabled_for_tbc_xyz_and_const_keys() {
    for t in [3, 4, 5] {
        let (mut m, ctrl) = colour_scene([0.2, 0.4, 0.6], [0.8, 0.6, 0.4]);
        let role = Role::Ctrl {
            owner: nif::edit::Owner::Shader,
            class: "BSLightingShaderPropertyColorController".into(),
            var: Some(1),
            nth: 0,
        };
        let e = m.edit.as_ref().unwrap();
        let at = nif::edit::anchor_role(&e.model, Some(shape_named(e, "S")), role).unwrap();
        let base = pos_keys(&m, ctrl);
        let mut keys = base.clone();
        keys.key_type = Some(t);
        for k in &mut keys.keys {
            k.tbc = (t == 3).then_some([0.0; 3]);
        }
        m.edit_push(
            vec![Op::SetKeys {
                at,
                clip: None,
                clip_name: None,
                keys: KeyData::Pos(keys),
                base: KeyData::Pos(base),
            }],
            None,
        );
        assert_eq!(
            pos_keys(&m, ctrl).key_type,
            Some(t),
            "{:?}",
            m.edit.as_ref().unwrap().outcomes
        );
        let mut h = view(m);
        h.run_steps(2);
        tab(&mut h, "Controllers");
        h.get_by_label("These keys are previewed, not edited.");
        let sw = h.get_by_role_and_label(AkRole::ColorWell, "Emissive colour key 2 colour");
        assert!(sw.accesskit_node().is_disabled(), "type {t}");
    }
}

#[test]
fn tbc_xyz_and_const_keys_are_drawn_not_edited() {
    for t in [3, 4, 5] {
        let mut m = direct(scenes::keyed_pair(scenes::Share::No, [t, 1]));
        select(&mut m, "S");
        let mut h = view(m);
        h.run_steps(2);
        tab(&mut h, "Controllers");
        h.get_by_label("Emissive multiple curve");
        h.get_by_label("These keys are previewed, not edited.");
        assert!(
            h.query_by_label("Emissive multiple interpolation")
                .is_none(),
            "type {t}"
        );
        for l in [
            "Emissive multiple key 1",
            "Emissive multiple key 1 time",
            "Emissive multiple key 1 value",
            "Remove Emissive multiple key 1",
            "Add key to Emissive multiple",
        ] {
            assert!(
                h.get_by_label(l).accesskit_node().is_disabled(),
                "type {t}: {l}"
            );
        }
        drag_up(&mut h, "Emissive multiple key 2", 30.0);
        assert!(ops(h.state()).is_empty(), "type {t}: {:?}", ops(h.state()));
    }
}

// ---- v2 B7: managed clips (the Preview selector, the clip list, clip key edits) ----

/// `with_uv_ctrl(bytes)` plus, first in the same chain, a manager-controlled LSCF var 11 (Emissive multiple, flags
/// 0x68, a NiBlendFloatInterpolator), and a NiControllerSequence "Glow" whose one CB names it by ref with a keyed
/// NiFloatInterpolator LINEAR (0, 0) -> (1, 4); Loop, frequency 1, start 0, stop 1; text keys "start" at 0, "end"
/// at 1. Returns the bytes and the sequence block.
fn with_clip(bytes: &[u8]) -> (Vec<u8>, u32) {
    let keys = KeyData::Float(KeyGroup {
        key_type: Some(1),
        keys: [(0.0, 0.0), (1.0, 4.0)]
            .map(|(time, value)| Key {
                time,
                value,
                forward: None,
                backward: None,
                tbc: None,
            })
            .into(),
    });
    with_clip_at(bytes, true, 0.0, Some(keys), [1.0, 0.0, 1.0], 0)
}

/// [`with_clip`] with the CB bound by ref or (ref -1) by strings only, the CB interpolator's value, its keys (None:
/// data -1, the empty group), the sequence's (frequency, start, stop) and its cycle type (0 Loop, 1 Reverse).
fn with_clip_at(
    bytes: &[u8],
    by_ref: bool,
    value: f32,
    keys: Option<KeyData>,
    timing: [f32; 3],
    cycle: u32,
) -> (Vec<u8>, u32) {
    let m = nif::model::read_model(bytes).unwrap();
    let (shape, lsp) = m
        .shapes
        .iter()
        .find_map(|s| {
            s.shader
                .filter(|b| m.lighting.contains_key(b))
                .map(|b| (s, b))
        })
        .unwrap();
    let net = m.lighting[&lsp].prop.net.clone();
    let mut doc = nif::write::NifDoc::open(bytes).unwrap();
    let at = net.controller_at() - doc.header().offsets()[lsp as usize];
    let blend = doc
        .append(
            b"NiBlendFloatInterpolator",
            builder::W::default().u8(1).u8(0).f(0.0).f(0.0).0,
        )
        .unwrap();
    let ctrl = doc
        .append(
            b"BSLightingShaderPropertyFloatController",
            scenes::ctrl_body(
                net.controller,
                0x68,
                lsp as i32,
                builder::W::default().i32(blend as i32).u32(11),
            ),
        )
        .unwrap();
    doc.patch(lsp, at, &(ctrl as i32).to_le_bytes()).unwrap();
    let data = keys.map_or(-1, |k| {
        doc.append(b"NiFloatData", nif::keys::encode_data(&k))
            .unwrap() as i32
    });
    let interp = doc
        .append(
            b"NiFloatInterpolator",
            builder::W::default().f(value).i32(data).0,
        )
        .unwrap();
    let s = |doc: &mut nif::write::NifDoc, x: &[u8]| doc.string(x).unwrap();
    let (start, end) = (s(&mut doc, b"start"), s(&mut doc, b"end"));
    let tk = doc
        .append(
            b"NiTextKeyExtraData",
            builder::W::default()
                .i32(-1)
                .u32(2)
                .f(0.0)
                .i32(start)
                .f(1.0)
                .i32(end)
                .0,
        )
        .unwrap();
    let (name, prop, ctype, cid) = (
        s(&mut doc, b"Glow"),
        s(&mut doc, b"BSLightingShaderProperty"),
        s(&mut doc, b"BSLightingShaderPropertyFloatController"),
        s(&mut doc, b"11"),
    );
    let seq = builder::W::default()
        .i32(name)
        .u32(1)
        .u32(0)
        .i32(interp as i32)
        .i32(if by_ref { ctrl as i32 } else { -1 })
        .u8(0)
        .i32(shape.net.name)
        .i32(prop)
        .i32(ctype)
        .i32(cid)
        .i32(-1)
        .f(1.0)
        .i32(tk as i32)
        .u32(cycle)
        .fs(&timing)
        .i32(-1)
        .i32(-1)
        .u16(0)
        .0;
    let seq = doc.append(b"NiControllerSequence", seq).unwrap();
    let out = doc.bytes();
    let back = nif::model::read_model(&out).unwrap();
    assert!(back.problems.is_empty(), "{:?}", back.problems);
    assert!(back.managed(ctrl));
    assert_eq!(back.lighting[&lsp].prop.ctrls[0], ctrl);
    assert_eq!(back.sequences.len(), 1);
    assert_eq!(back.sequences[0].text_keys.len(), 2);
    assert_eq!(
        nif::anim::clips_of(&back, &out, ctrl),
        vec![seq],
        "the CB binds"
    );
    (out, seq)
}

/// G6, D4: Free runs the free chain and keeps the managed emissive at the property value; selecting the clip runs
/// the CB interpolator and pauses the free chain; back to Free swaps back. The UI selector and the clip's key table
/// drive the same model.
#[test]
fn clip_preview_swaps_interpolators_only_while_selected() {
    let (nif, seq) = with_clip(&with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif")));
    let (_d, mut m, cmds) = session_on(&nif);
    let (shape, lsp) = lit_shape(m.edit.as_ref().unwrap());
    let base = m.edit.as_ref().unwrap().model.lighting[&lsp]
        .lighting
        .params
        .clone();
    let at = |m: &MeshesModel, t: f32| {
        let f = m.edit.as_ref().unwrap().frame_materials(t);
        f.into_iter()
            .find(|(id, _)| id.0 == shape)
            .unwrap()
            .1
            .params
    };
    let p = at(&m, 0.5);
    assert_eq!(
        (p.uv_offset[0], p.emissive_multiple),
        (0.5, base.emissive_multiple),
        "Free"
    );
    m.edit_with(|e| e.set_playing(Playing::Clip(seq)));
    let p = at(&m, 0.5);
    assert_eq!(
        (p.uv_offset[0], p.emissive_multiple),
        (base.uv_offset[0], 2.0),
        "the clip"
    );
    assert_eq!(
        m.edit.as_ref().unwrap().anim_range(),
        Some((0.0, 1.0)),
        "the clip's start and stop"
    );
    m.edit_with(|e| e.set_playing(Playing::Free));
    let p = at(&m, 0.5);
    assert_eq!(
        (p.uv_offset[0], p.emissive_multiple),
        (0.5, base.emissive_multiple),
        "Free again"
    );
    // The UI.
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    // Meshes UI T4: the clip is one weak line under its controller.
    h.get_by_label("In clip Glow · Loop · 0 to 1 s");
    h.get_by_label("Text keys: start at 0 s, end at 1 s");
    h.get_by_label("Pick this clip in Preview to see and edit its keys.");
    h.get_by_role_and_label(AkRole::ComboBox, "Preview animation")
        .click();
    h.run_steps(3);
    h.get_by_role_and_label(AkRole::Button, "Glow").click();
    h.run_steps(3);
    assert_eq!(h.state().edit.as_ref().unwrap().playing, Playing::Clip(seq));
    // The clip's own key table edits that clip (SetKeys with clip Some).
    edit_number(&mut h, "Emissive multiple in Glow key 2 value", "3");
    let last = ops(h.state()).pop();
    assert!(
        matches!(last, Some(Op::SetKeys { clip: Some(s), .. }) if s == seq),
        "{last:?}"
    );
    assert_eq!(
        h.state().edit.as_ref().unwrap().outcomes.last(),
        Some(&nif::edit::Outcome::Applied)
    );
    assert_eq!(
        at(h.state(), 0.5).emissive_multiple,
        1.5,
        "the edited clip curve: (0,0) -> (1,3)"
    );
    h.get_by_role_and_label(AkRole::ComboBox, "Preview animation")
        .click();
    h.run_steps(3);
    h.get_by_role_and_label(AkRole::Button, "Free chains")
        .click();
    h.run_steps(3);
    assert_eq!(h.state().edit.as_ref().unwrap().playing, Playing::Free);
    drop(cmds);
}

// ---- v2 B7 fix round 1 (B-P36) ----

const IDLE_FIRST: [f32; 3] = [0.9, 0.3, 0.1];
const IDLE_LAST: [f32; 3] = [0.1, 0.2, 0.3];

/// The skinned fixture with, first in the lit shape's chain, a manager-controlled LSCC "Emissive colour" (var 1, flags
/// 0x68, a NiBlendPoint3Interpolator) driven by a NiControllerSequence `name` (one CB bound by ref, NiPosData LINEAR
/// `IDLE_FIRST` at 0 and `IDLE_LAST` at 1; Loop, frequency 1, 0 to 1) that a NiControllerManager on the root lists.
fn with_idle_clip(name: impl AsRef<[u8]>) -> Vec<u8> {
    let bytes = fixture("TestNifFile_Skinned_SE.nif");
    let m = nif::model::read_model(&bytes).unwrap();
    let (shape, lsp) = m
        .shapes
        .iter()
        .find_map(|s| {
            s.shader
                .filter(|b| m.lighting.contains_key(b))
                .map(|b| (s, b))
        })
        .unwrap();
    let net = m.lighting[&lsp].prop.net.clone();
    let root = m.root.unwrap();
    let root_net = m.root_net.clone().unwrap();
    let mut doc = nif::write::NifDoc::open(&bytes).unwrap();
    let at = net.controller_at() - doc.header().offsets()[lsp as usize];
    let inv = f32::from_bits(0xFF7F_FFFF);
    let blend = doc
        .append(
            b"NiBlendPoint3Interpolator",
            nif::clips::encode_blend_interp("NiBlendPoint3Interpolator", &[inv; 3]).unwrap(),
        )
        .unwrap();
    let ctrl = doc
        .append(
            b"BSLightingShaderPropertyColorController",
            scenes::ctrl_body(
                net.controller,
                0x68,
                lsp as i32,
                builder::W::default().i32(blend as i32).u32(1),
            ),
        )
        .unwrap();
    doc.patch(lsp, at, &(ctrl as i32).to_le_bytes()).unwrap();
    let key = |time: f32, value: [f32; 3]| Key {
        time,
        value,
        forward: None,
        backward: None,
        tbc: None,
    };
    let keys = KeyData::Pos(KeyGroup {
        key_type: Some(1),
        keys: vec![key(0.0, IDLE_FIRST), key(1.0, IDLE_LAST)],
    });
    let data = doc
        .append(b"NiPosData", nif::keys::encode_data(&keys))
        .unwrap();
    let interp = doc
        .append(
            b"NiPoint3Interpolator",
            builder::W::default().fs(&IDLE_FIRST).i32(data as i32).0,
        )
        .unwrap();
    let s = |doc: &mut nif::write::NifDoc, x: &[u8]| doc.string(x).unwrap();
    let (start, end) = (s(&mut doc, b"start"), s(&mut doc, b"end"));
    let tk = doc
        .append(
            b"NiTextKeyExtraData",
            builder::W::default()
                .i32(-1)
                .u32(2)
                .f(0.0)
                .i32(start)
                .f(1.0)
                .i32(end)
                .0,
        )
        .unwrap();
    let (name, prop, ctype, cid) = (
        s(&mut doc, name.as_ref()),
        s(&mut doc, b"BSLightingShaderProperty"),
        s(&mut doc, b"BSLightingShaderPropertyColorController"),
        s(&mut doc, b"1"),
    );
    let seq = builder::W::default()
        .i32(name)
        .u32(1)
        .u32(0)
        .i32(interp as i32)
        .i32(ctrl as i32)
        .u8(0)
        .i32(shape.net.name)
        .i32(prop)
        .i32(ctype)
        .i32(cid)
        .i32(-1)
        .f(1.0)
        .i32(tk as i32)
        .u32(0)
        .fs(&[1.0, 0.0, 1.0])
        .i32(-1)
        .i32(-1)
        .u16(0)
        .0;
    let seq = doc.append(b"NiControllerSequence", seq).unwrap();
    let manager = doc
        .append(
            b"NiControllerManager",
            scenes::ctrl_body(
                root_net.controller,
                0x48,
                root as i32,
                builder::W::default().u8(0).u32(1).i32(seq as i32).i32(-1),
            ),
        )
        .unwrap();
    let at = root_net.controller_at() - doc.header().offsets()[root as usize];
    doc.patch(root, at, &(manager as i32).to_le_bytes())
        .unwrap();
    let out = doc.bytes();
    let back = nif::model::read_model(&out).unwrap();
    assert!(back.problems.is_empty(), "{:?}", back.problems);
    assert!(back.managed(ctrl));
    assert_eq!(back.sequences.len(), 1);
    out
}

/// [`with_idle_clip`] `name` in a scanned session. Returns the session, the shape and the sequence block.
fn idle_session(name: &str) -> (tempfile::TempDir, MeshesModel, Receiver<V3Cmd>, u32, u32) {
    let (d, m, cmds) = session_on(&with_idle_clip(name));
    let e = m.edit.as_ref().unwrap();
    let (shape, lsp) = lit_shape(e);
    assert_eq!(e.playing, Playing::Free);
    assert_ne!(
        e.model.lighting[&lsp].lighting.params.emissive_color,
        IDLE_FIRST
    );
    let seq = e.model.sequences[0].block;
    (d, m, cmds, shape, seq)
}

/// `shape`'s emissive colour in the preview at clock time `t`.
fn emissive_at(m: &MeshesModel, shape: u32, t: f32) -> [f32; 3] {
    m.edit
        .as_ref()
        .unwrap()
        .frame_materials(t)
        .into_iter()
        .find(|(id, _)| id.0 == shape)
        .unwrap()
        .1
        .params
        .emissive_color
}

/// C-P32 (IDLE-NM, the C5 in-game check): with no clip playing, a managed controller previews its clip's first key,
/// not the property value; the clip itself still plays its keys. C-P34 (b): with only held values the range has
/// zero length, so there is no clock (no controls), and the held values still reach the viewport.
#[test]
fn an_idle_clip_previews_its_first_key() {
    let (_d, mut m, cmds, shape, seq) = idle_session("Glow");
    for t in [0.0, 0.5, 1.0] {
        assert_eq!(emissive_at(&m, shape, t), IDLE_FIRST, "Free at {t}");
    }
    assert_eq!(m.edit.as_ref().unwrap().anim_range(), None, "held only");
    cmds.try_iter().for_each(drop);
    m.tick_anim(0.0);
    assert!(m.v3.clock.is_none(), "no clock, no controls");
    assert!(
        cmds.try_iter().any(|c| matches!(c, V3Cmd::SetMaterial { material, .. } if material.params.emissive_color == IDLE_FIRST)),
        "the held value is shown"
    );
    m.edit_with(|e| e.set_playing(Playing::Clip(seq)));
    assert_eq!(emissive_at(&m, shape, 1.0), IDLE_LAST, "the clip");
}

/// C-P34 (a), AUTO-SI: under Free chains the SpecialIdle clip plays by itself, with its own timing, and the clock
/// spans it.
#[test]
fn a_special_idle_clip_plays_under_free_chains() {
    let (_d, mut m, _cmds, shape, _) = idle_session(nif::anim::CONVERT_NAME);
    assert_eq!(emissive_at(&m, shape, 0.0), IDLE_FIRST);
    assert_eq!(emissive_at(&m, shape, 1.0), IDLE_LAST);
    let mid = emissive_at(&m, shape, 0.5);
    assert!((mid[0] - 0.5).abs() < 1e-6, "{mid:?}");
    assert_eq!(m.edit.as_ref().unwrap().anim_range(), Some((0.0, 1.0)));
    m.tick_anim(0.0);
    assert_eq!(m.v3.clock.unwrap().range, (0.0, 1.0));
}

/// The managed controller with_clip puts first in the lit shape's chain.
fn clip_ctrl(e: &NifEdit) -> u32 {
    let (_, lsp) = lit_shape(e);
    e.model.lighting[&lsp].prop.ctrls[0]
}

/// Review I2: a source reload that removes the selected clip's sequence returns the preview to the free chains, so
/// they still play (the selector is gone with the last sequence).
#[test]
fn losing_the_selected_clip_returns_to_the_free_chains() {
    let plain = with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif"));
    let (nif, seq) = with_clip(&plain);
    let (_d, mut m, _cmds) = session_on(&nif);
    m.edit_with(|e| e.set_playing(Playing::Clip(seq)));
    m.edit_with(|e| e.reload_source(plain.clone()).unwrap());
    let e = m.edit.as_ref().unwrap();
    assert!(e.model.sequences.is_empty());
    assert_eq!(e.playing, Playing::Free);
    assert_eq!(
        e.anim_range(),
        Some((0.0, 1.0)),
        "the free U offset chain plays"
    );
    m.tick_anim(0.0);
    assert!(m.v3.clock.is_some());
}

/// Review I3: Add key on a string-bound clip with an empty key group starts at its CB interpolator's value (5).
#[test]
fn add_key_on_a_string_bound_empty_clip_starts_at_its_interpolator_value() {
    let plain = with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif"));
    let (nif, seq) = with_clip_at(&plain, false, 5.0, None, [1.0, 0.0, 1.0], 0);
    let mut m = direct(nif);
    m.edit_with(|e| e.set_playing(Playing::Clip(seq)));
    let e = m.edit.as_ref().unwrap();
    let ctrl = clip_ctrl(e);
    assert!(
        matches!(&e.keys[&(ctrl, Some(seq))], Ok(KeyData::Float(g)) if g.keys.is_empty()),
        "{:?}",
        e.keys.get(&(ctrl, Some(seq)))
    );
    let (shape, _) = lit_shape(e);
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_role_and_label(AkRole::Button, "Add key to Emissive multiple in Glow")
        .click();
    h.run_steps(3);
    let last = ops(h.state()).pop();
    let Some(Op::SetKeys {
        clip: Some(s),
        clip_name,
        keys: KeyData::Float(g),
        ..
    }) = &last
    else {
        panic!("{last:?}")
    };
    assert_eq!(*s, seq);
    assert_eq!(
        clip_name.as_deref(),
        Some("Glow"),
        "C-P35 I1: the edit names its clip"
    );
    assert_eq!(g.keys.len(), 1);
    assert_eq!((g.keys[0].time, g.keys[0].value), (0.0, 5.0));
}

/// Review I4: every combo of the Controllers tab (Preview, the Variable combos, Add controller) ends inside the edit
/// panel at 1100 px.
#[test]
fn controllers_tab_combos_fit_the_edit_panel() {
    let (nif, _) = with_clip(&with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif")));
    let (_d, mut m, _cmds) = session_on(&nif);
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    // A colour controller: its key rows (with the picker swatch) must fit too.
    add_colour_ctrl(&mut m, shape, [0.2, 0.4, 0.6], [0.8, 0.6, 0.4]);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1100.0, 1600.0))
        .build_ui_state(
            |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            m,
        );
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.run_steps(3);
    let panel = support::panel(&h.ctx, "meshes-edit");
    let combos: Vec<_> = h
        .query_all(egui_kittest::kittest::by().role(AkRole::ComboBox))
        .filter(|n| n.rect().min.x >= panel.min.x)
        .collect();
    let names: Vec<String> = combos
        .iter()
        .map(|n| n.accesskit_node().label().unwrap_or_default())
        .collect();
    for want in [
        "Preview animation",
        "Emissive multiple variable",
        "U offset variable",
        "Add controller variable",
    ] {
        assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
    }
    for n in &combos {
        let r = n.rect();
        assert!(
            r.max.x <= panel.max.x + 0.5,
            "{:?}: {r:?} past the edit panel's right edge {}",
            n.accesskit_node().label(),
            panel.max.x
        );
    }
    // The colour key rows: swatch and Remove end inside the panel (AccessKit rects are not clipped).
    for (role, name) in [
        (AkRole::ColorWell, "Emissive colour key 2 colour"),
        (AkRole::Button, "Remove Emissive colour key 2"),
    ] {
        let r = h.get_by_role_and_label(role, name).rect();
        assert!(
            r.max.x <= panel.max.x + 0.5,
            "{name}: {r:?} past the edit panel's right edge {}",
            panel.max.x
        );
    }
}

/// Review minor: a clip whose timing differs from the free chain (0 to 3 s) sets the clock's range when picked;
/// Free sets it back.
#[test]
fn picking_a_clip_sets_the_clock_range_to_its_timing() {
    let plain = with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif"));
    let key = |time: f32, value: f32| Key {
        time,
        value,
        forward: None,
        backward: None,
        tbc: None,
    };
    let keys = KeyData::Float(KeyGroup {
        key_type: Some(1),
        keys: vec![key(0.0, 0.0), key(3.0, 3.0)],
    });
    let (nif, seq) = with_clip_at(&plain, true, 0.0, Some(keys), [1.0, 0.0, 3.0], 0);
    let (_d, mut m, _cmds) = session_on(&nif);
    assert_eq!(m.v3.clock.unwrap().range, (0.0, 1.0), "Free");
    m.edit_with(|e| e.set_playing(Playing::Clip(seq)));
    m.tick_anim(0.0);
    assert_eq!(m.v3.clock.unwrap().range, (0.0, 3.0), "the clip");
    m.edit_with(|e| e.set_playing(Playing::Free));
    m.tick_anim(0.0);
    assert_eq!(m.v3.clock.unwrap().range, (0.0, 1.0), "Free again");
}

/// Kept by Note GR1 (it was `clip_timing_moves_the_time_slider`): the Time slider spans a picked clip's
/// `(stop - start) / |frequency|`, and a Reverse clip counts both legs.
#[test]
fn a_clips_cycle_and_frequency_set_the_time_slider_span() {
    let plain = with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif"));
    let key = |time: f32, value: f32| Key {
        time,
        value,
        forward: None,
        backward: None,
        tbc: None,
    };
    for (cycle, span) in [(0, 0.75), (1, 1.5)] {
        let keys = KeyData::Float(KeyGroup {
            key_type: Some(1),
            keys: vec![key(0.0, 0.0), key(3.0, 3.0)],
        });
        let (nif, seq) = with_clip_at(&plain, true, 0.0, Some(keys), [4.0, 0.0, 3.0], cycle);
        let (_d, mut m, _cmds) = session_on(&nif);
        m.edit_with(|e| e.set_playing(Playing::Clip(seq)));
        assert_eq!(
            m.edit.as_ref().unwrap().anim_range(),
            Some((0.0, span)),
            "cycle {cycle}"
        );
        m.tick_anim(0.0);
        assert_eq!(m.v3.clock.unwrap().range, (0.0, span), "cycle {cycle}");
    }
}

/// Kept by Note CU1 and GR1 (it was `preview_never_switches_clips_after_a_revert`, `preview_tells_non_ascii_clip_names_apart`):
/// the picked clip stays picked only while a sequence at its block keeps its name; a source reload that puts another
/// name there returns the Preview to Free chains. Names are Windows-1252 bytes, so "Café" and "Cafè" differ.
#[test]
fn a_picked_clip_stays_picked_only_while_its_block_keeps_its_name() {
    for (a, b) in [
        (&b"Glow"[..], &b"Dim"[..]),
        (&b"Caf\xe9"[..], &b"Caf\xe8"[..]),
    ] {
        let (_d, mut m, _cmds) = session_on(&with_idle_clip(a));
        let seq = m.edit.as_ref().unwrap().model.sequences[0].block;
        m.edit_with(|e| e.set_playing(Playing::Clip(seq)));
        m.edit_with(|e| e.reload_source(with_idle_clip(a)).unwrap());
        assert_eq!(
            m.edit.as_ref().unwrap().playing,
            Playing::Clip(seq),
            "same name"
        );
        m.edit_with(|e| e.reload_source(with_idle_clip(b)).unwrap());
        let e = m.edit.as_ref().unwrap();
        assert_eq!(
            e.model.sequences[0].block, seq,
            "the other name is on the same block"
        );
        assert_eq!(e.playing, Playing::Free, "{a:?} then {b:?}");
    }
}

// ---- v2 B8: In game (simulated) through pgpsim ----

use sdc_gui::model::meshes::pg_entries::*;
use sdc_gui::model::meshes::ScanTarget;

/// Mods (highest first) PGP, A, Low. A: x.nif, the PBR textures of `white`, PBRNIFPatcher\x.json (object form, BOM,
/// roughness 0.5 from `default`, a `smooth_angle` the preview does not show) and bad.json (no `default`: PGPatcher
/// skips the file). Low: a lower copy of the same path (hidden by A's) and a.json (sorts first, but Low is below A).
fn pg_files() -> tempfile::TempDir {
    let d = files_with(false, "+PGP\n+A\n+Low\n");
    for t in ["white", "white_n", "white_rmaos"] {
        put(
            d.path(),
            &format!("mods/A/textures/pbr/{t}.dds"),
            Some(b"dds"),
        );
    }
    put_x_json(d.path(), 0.5);
    put(
        d.path(),
        "mods/A/PBRNIFPatcher/bad.json",
        Some(br#"{"entries": [{"match_diffuse": "white", "roughness_scale": 0.7}]}"#),
    );
    put(
        d.path(),
        "mods/Low/PBRNifPatcher/x.json",
        Some(br#"[{"match_diffuse": "white", "roughness_scale": 0.1}]"#),
    );
    put(
        d.path(),
        "mods/Low/PBRNifPatcher/a.json",
        Some(br#"[{"match_diffuse": "white", "roughness_scale": 0.9}]"#),
    );
    d
}

/// A's x.json with `roughness` as its default roughness_scale.
fn put_x_json(root: &Path, roughness: f32) {
    let x = format!(
        "\u{feff}{{\"$schema\": \"x\", \"default\": {{\"roughness_scale\": {roughness}}}, \"entries\": [{{\"match_diffuse\": \"white\", \"smooth_angle\": 60}}]}}"
    );
    put(root, "mods/A/PBRNIFPatcher/x.json", Some(x.as_bytes()));
}

fn pg_session() -> (tempfile::TempDir, MeshesModel) {
    let d = pg_files();
    let m = pg_session_in(d.path());
    (d, m)
}

/// Scans `root`, selects A's x.nif and opens an edit session on it.
fn pg_session_in(root: &Path) -> MeshesModel {
    let mut m = MeshesModel::new(Some(root.join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, root);
    m.open_edit();
    assert_eq!(m.error, None);
    m
}

/// Polls until the PGPatcher JSON read lands (fix F2: it runs on a worker thread).
fn wait_pg(m: &mut MeshesModel) {
    let t = Instant::now();
    m.poll();
    while m.pg_reading() {
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "the JSON read did not end"
        );
        std::thread::sleep(Duration::from_millis(5));
        m.poll();
    }
}

/// In game for `m`: switch, then wait for the JSON.
fn in_game(m: &mut MeshesModel) {
    m.set_view_source(false);
    wait_pg(m);
}

/// The Parsed content's material of shape block `b`.
fn shown(m: &MeshesModel, b: u32) -> nif::material::MaterialState {
    let Some(Content::Parsed { nif, .. }) = m.v3.content() else {
        panic!("the edit preview shows")
    };
    nif.shapes
        .iter()
        .find(|s| s.id.0 == b)
        .expect("the shape")
        .material
        .clone()
}

/// The In game lines of shape block `b`.
fn notes(m: &MeshesModel, b: u32) -> Vec<String> {
    let rows = m.edit.as_ref().unwrap().in_game.clone().expect("In game");
    rows.into_iter().find(|(id, _, _)| id.0 == b).unwrap().2
}

/// Note IO1: a loose mod JSON that still has 2.4's `cubemap` and `lock_cubemap` in its `default` is read as it is
/// (the reader keeps the keys and the file never changes), and the simulation applies the supported default, ignores
/// the cubemap and clears slot 5.
#[test]
fn a_loose_json_with_the_removed_keys_in_its_default_is_simulated_without_them() {
    let d = pg_files();
    let text = br#"{"default": {"roughness_scale": 0.5, "cubemap": "textures\\cubemaps\\legacy_e.dds", "lock_cubemap": false},
        "entries": [{"match_diffuse": "white"}]}"#;
    let rel = "mods/A/PBRNifPatcher/legacy_cube.json";
    put(d.path(), rel, Some(text));
    let before = std::fs::read(d.path().join(rel)).unwrap();
    let inst = modscan::mo2::Instance::load(d.path(), Some("Default")).unwrap();
    let file = pg_entries(&inst)
        .unwrap()
        .into_iter()
        .find(|f| f.file.ends_with("legacy_cube.json"))
        .expect("the reader keeps the file");
    let mut source = nif::material::MaterialState::builtin_default();
    for (i, s) in [
        r"textures\white.dds",
        r"textures\white_n.dds",
        "",
        "",
        r"textures\cubemaps\shiny_e.dds",
    ]
    .into_iter()
    .enumerate()
    {
        source.set_slot_raw(i, s);
    }
    let pgpsim::SimResult::Patched { material, .. } = pgpsim::simulate_file(
        &file.entries,
        &serde_json::Value::Null,
        r"meshes\x.nif",
        &source,
        &|_| true,
    ) else {
        panic!("patched");
    };
    assert_eq!(
        material.params.specular_strength, 0.5,
        "the default applies"
    );
    assert_eq!(material.slots[4].raw, "", "the cubemap is ignored");
    assert_eq!(std::fs::read(d.path().join(rel)).unwrap(), before);
}

#[test]
fn in_game_mode_applies_pgpatcher_json_from_mods() {
    let d = pg_files();
    let inst = modscan::mo2::Instance::load(d.path(), Some("Default")).unwrap();
    let files: Vec<String> = pg_entries(&inst)
        .unwrap()
        .into_iter()
        .map(|f| f.file)
        .collect();
    assert_eq!(files, [r"PBRNIFPatcher\x.json", r"PBRNifPatcher\a.json"]);
    drop(d);

    let (_d, mut m) = pg_session();
    assert!(m.view_source, "the edit opens on Edited source");
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    assert_eq!(shown(&m, shape).slots[0].raw, r"textures\white.dds");
    let cur = e.model.lighting[&shader].lighting.params.uv_offset[0];
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetField {
            at,
            field: Field::UvOffset(0),
            value: Value::F32(0.25f32.to_bits()),
            base: Value::F32(cur.to_bits()),
        }],
        None,
    );
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label("In game").click();
    h.run_steps(4);
    wait_pg(h.state_mut());
    h.run_steps(4);
    h.get_by_label(r"In game: PGPatcher applies PBRNIFPatcher\x.json.");
    h.get_by_label("Not previewed: smooth_angle.");
    h.get_by_label(IN_GAME_SCOPE);
    let m = h.state();
    assert!(!m.view_source);
    assert!(m.v3.nif_view);
    assert!(m.edit.as_ref().unwrap().in_game.is_some());
    let g = shown(m, shape);
    assert_eq!(g.slots[0].raw, r"textures\pbr\white.dds");
    assert_ne!(g.slsf2 & nif::material::SLSF2_TRUE_PBR, 0);
    assert_eq!(
        g.params.specular_strength, 0.5,
        "A's x.json, through its default"
    );
    assert_eq!(g.params.uv_offset[0], 0.25, "the edit survives the sim");

    h.get_by_label("Source").click();
    h.run_steps(4);
    let m = h.state();
    assert!(m.view_source);
    assert!(m.edit.as_ref().unwrap().in_game.is_none());
    let s = shown(m, shape);
    assert_eq!(s.slots[0].raw, r"textures\white.dds");
    assert_eq!(s.params.uv_offset[0], 0.25);
}

/// Fix F2: the JSON is read on a worker ("Reading PGPatcher JSON…" until it lands) and kept across switches.
#[test]
fn a_second_switch_to_in_game_does_not_read_the_json_again() {
    let (_d, mut m) = pg_session();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    m.set_view_source(false);
    assert!(m.pg_reading(), "the read runs on a worker");
    assert!(notes(&m, shape).is_empty(), "no line before the JSON lands");
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_label(READING_JSON);
    wait_pg(h.state_mut());
    h.run_steps(3);
    assert!(h.query_by_label(READING_JSON).is_none());
    h.get_by_label(r"In game: PGPatcher applies PBRNIFPatcher\x.json.");
    let m = h.state_mut();
    let reads = m.pg_reads;
    m.set_view_source(true);
    m.set_view_source(false);
    assert!(!m.pg_reading());
    assert_eq!(m.pg_reads, reads, "a second switch does not read again");
    assert_eq!(
        notes(m, shape)[0],
        r"In game: PGPatcher applies PBRNIFPatcher\x.json."
    );
}

/// Note GH1 (review D5): two lit shapes, S0 naming `textures\white.dds` (A's x.json matches it; only the PBR copy
/// exists) and S1 naming `textures\nowhere.dds` (no file, no JSON entry).
fn supplied_and_missing() -> Vec<u8> {
    let mut b = builder::Nif::new(100);
    let names = [b.string("S0"), b.string("S1")];
    for (i, name) in names.iter().enumerate() {
        b.block("BSTriShape", one_tri(*name, 2 + i as i32));
    }
    for i in 0..2 {
        b.block("BSLightingShaderProperty", scenes::lsp(0, 4 + i));
    }
    for t in ["textures\\white.dds", "textures\\nowhere.dds"] {
        b.block("BSShaderTextureSet", scenes::texset(&[t]));
    }
    b.bytes()
}

const PG_SUPPLIED: &str =
    "1 texture path is replaced by PGPatcher at run time: switch to In game to see them";

/// Note GH1 (A26): the toggle reads `In game` / `Source` in and out of Edit.
#[test]
fn the_in_game_toggle_has_one_label_pair_in_and_out_of_edit() {
    let d = pg_files();
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    assert!(m.pair.is_some(), "PGP's copy makes the pair");
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label("In game");
    h.get_by_label("Source");
    h.state_mut().open_edit();
    h.run_steps(4);
    assert!(h.state().edit.is_some());
    h.get_by_label("In game");
    h.get_by_label("Source");
    for old in ["In game (simulated)", "Edited source"] {
        assert!(h.query_by_label(old).is_none(), "{old}");
    }
}

/// Note GH1 (review D5, brief Review Focus 1): on the source side a path PGPatcher's JSON replaces is one grey line
/// naming the toggle's In game label, with the path on hover; a path nothing supplies stays a `Missing texture:` line.
#[test]
fn source_lists_paths_pgpatcher_supplies_on_one_line_and_keeps_missing_ones() {
    let d = pg_files();
    put(
        d.path(),
        "mods/A/meshes/x.nif",
        Some(&supplied_and_missing()),
    );
    let mut m = pg_session_in(d.path());
    assert!(m.view_source);
    // The source side reads the JSON too.
    wait_pg(&mut m);
    // What render3d lists for this content: neither source path is in the scan.
    m.v3.report = Some(render3d::LoadReport {
        missing_textures: vec!["textures/white.dds".into(), "textures/nowhere.dds".into()],
        ..Default::default()
    });
    m.poll();
    assert_eq!(m.edit.as_ref().unwrap().pg_supplied, ["textures/white.dds"]);
    assert_eq!(
        m.v3.report.as_ref().unwrap().missing_textures,
        ["textures/nowhere.dds"]
    );
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label("Missing texture: textures/nowhere.dds");
    assert!(h
        .query_by_label("Missing texture: textures/white.dds")
        .is_none());
    let paths = |h: &Harness<'_, MeshesModel>| h.query_all_by_label("textures/white.dds").count();
    let before = paths(&h);
    h.get_by_label(PG_SUPPLIED).hover();
    h.run_steps(30);
    assert_eq!(paths(&h), before + 1, "the path on hover");
    // In game shows PGPatcher's paths: no grey line there.
    h.state_mut().set_view_source(false);
    h.state_mut().poll();
    h.run_steps(4);
    assert!(h.query_by_label(PG_SUPPLIED).is_none());
}

/// `n` BSTriShapes, each with its own BSLSP and a texture set naming `textures\white.dds`.
fn lit_shapes(n: u32) -> Vec<u8> {
    let mut b = builder::Nif::new(100);
    let names: Vec<i32> = (0..n).map(|i| b.string(&format!("S{i}"))).collect();
    for (i, name) in names.iter().enumerate() {
        b.block("BSTriShape", one_tri(*name, (n as usize + i) as i32));
    }
    for i in 0..n {
        b.block(
            "BSLightingShaderProperty",
            scenes::lsp(0, (2 * n + i) as i32),
        );
    }
    for _ in 0..n {
        b.block(
            "BSShaderTextureSet",
            scenes::texset(&["textures\\white.dds"]),
        );
    }
    b.bytes()
}

/// Fix F1: rows are cached on the source material, the JSON generation and the scan. A drag tick In game on a
/// 20-shape mesh re-simulates the edited shape only; selection and switching back simulate nothing.
#[test]
fn a_drag_tick_in_game_resimulates_only_the_edited_shape() {
    let d = pg_files();
    put(d.path(), "mods/A/meshes/x.nif", Some(&lit_shapes(20)));
    let mut m = pg_session_in(d.path());
    in_game(&mut m);
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.sim_runs, 20, "one simulation per lit shape");
    let shape = e.model.shapes[3].block;
    let shader = e.model.shapes[3].shader.unwrap();
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    for (i, v) in [0.1f32, 0.2].into_iter().enumerate() {
        m.edit_push(
            vec![Op::SetField {
                at: at.clone(),
                field: Field::UvOffset(0),
                value: Value::F32(v.to_bits()),
                base: Value::F32(0f32.to_bits()),
            }],
            Some(format!("uv-{shader}")),
        );
        assert_eq!(m.error, None);
        assert_eq!(m.edit.as_ref().unwrap().sim_runs, 21 + i, "tick {i}");
    }
    assert_eq!(shown(&m, shape).params.uv_offset[0], 0.2);
    assert_eq!(shown(&m, shape).slots[0].raw, r"textures\pbr\white.dds");
    m.select_edit(Selection::Shape(shape));
    m.set_view_source(true);
    m.set_view_source(false);
    assert_eq!(m.edit.as_ref().unwrap().sim_runs, 22, "nothing else");
}

/// H4 (fix F6): a file PGPatcher rejects for a shape (a missing texture) lets the next file win; when every file
/// is rejected, the first skip line shows.
#[test]
fn a_skipped_file_lets_the_next_one_win() {
    for renamed in [true, false] {
        let d = pg_files();
        std::fs::remove_file(d.path().join("mods/A/textures/pbr/white_rmaos.dds")).unwrap();
        if renamed {
            for t in ["other", "other_n", "other_rmaos"] {
                put(
                    d.path(),
                    &format!("mods/Low/textures/pbr/{t}.dds"),
                    Some(b"dds"),
                );
            }
            put(
                d.path(),
                "mods/Low/PBRNifPatcher/a.json",
                Some(br#"[{"match_diffuse": "white", "rename": "other", "roughness_scale": 0.9}]"#),
            );
        }
        let mut m = pg_session_in(d.path());
        let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
        in_game(&mut m);
        let s = shown(&m, shape);
        if renamed {
            assert_eq!(
                notes(&m, shape),
                [r"In game: PGPatcher applies PBRNifPatcher\a.json."]
            );
            assert_eq!(s.slots[0].raw, r"textures\pbr\other.dds");
            assert_eq!(s.params.specular_strength, 0.9);
        } else {
            let n = notes(&m, shape);
            assert_eq!(n.len(), 1);
            assert!(
                n[0].starts_with(r"In game: PBRNIFPatcher\x.json is not applied ("),
                "{n:?}"
            );
            assert!(is_warning(&n[0]), "the skip line is amber");
            assert_eq!(s.slots[0].raw, r"textures\white.dds");
        }
    }
}

/// GE5: a wrong-typed match key stops PGPatcher 2.3's whole run, so no lower file wins: the shape stays as edited and
/// the line is red (`is_error`), not amber.
#[test]
fn wrong_typed_match_key_is_a_red_line() {
    let d = pg_files();
    put(
        d.path(),
        "mods/PGP/PBRNifPatcher/z.json",
        Some(br#"[{"match_diffuse": "white", "nif_filter": 5}]"#),
    );
    let mut m = pg_session_in(d.path());
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    in_game(&mut m);
    let line = r"In game: PGPatcher 2.3 crashes on this JSON: nif_filter is not a string (PBRNifPatcher\z.json).";
    assert_eq!(notes(&m, shape), [line]);
    assert!(is_error(line));
    assert!(!is_warning(line));
    assert_eq!(shown(&m, shape).slots[0].raw, r"textures\white.dds");
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label(line);
}

/// GE11: a crashing JSON anywhere in the load order stops the whole run (T1a, T1b), so every lit shape is red and
/// unpatched even when the file matches nothing or sits below the file that would patch it. One line per file.
#[test]
fn a_crashing_json_anywhere_makes_every_shape_red() {
    for (file, json, key) in [
        (
            "mods/PGP/PBRNifPatcher/z.json",
            &br#"[{"match_diffuse": 5}]"#[..],
            "match_diffuse",
        ),
        (
            "mods/Low/PBRNifPatcher/z.json",
            &br#"[{"match_diffuse": "other", "path_contains": 5}]"#[..],
            "path_contains",
        ),
    ] {
        let d = pg_files();
        put(d.path(), file, Some(json));
        let mut m = pg_session_in(d.path());
        let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
        in_game(&mut m);
        let line = format!(
            r"In game: PGPatcher 2.3 crashes on this JSON: {key} is not a string (PBRNifPatcher\z.json)."
        );
        assert_eq!(notes(&m, shape), std::slice::from_ref(&line), "{file}");
        assert!(is_error(&line));
        assert_eq!(
            shown(&m, shape).slots[0].raw,
            r"textures\white.dds",
            "{file}"
        );
    }
}

/// One BSTriShape (0) whose BSLSP (1) has no texture set.
fn shape_without_texture_set() -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", one_tri(s, 1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.bytes()
}

/// GE15: the crash lines come before the eligibility exits, so a shape with no texture set and a PG_IGNORE shape
/// get them too (PG_IGNORE keeps its own line after them).
#[test]
fn a_crashing_json_reaches_shapes_pgpatcher_would_not_patch() {
    let line = r"In game: PGPatcher 2.3 crashes on this JSON: match_diffuse is not a string (PBRNifPatcher\z.json).";
    for (nif, want) in [
        (shape_without_texture_set(), vec![line]),
        (shader_pg_ignore(1), vec![line, PG_IGNORED]),
    ] {
        let d = pg_files();
        put(d.path(), "mods/A/meshes/x.nif", Some(&nif));
        put(
            d.path(),
            "mods/PGP/PBRNifPatcher/z.json",
            Some(br#"[{"match_diffuse": 5}]"#),
        );
        let mut m = pg_session_in(d.path());
        let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
        in_game(&mut m);
        assert_eq!(notes(&m, shape), want);
    }
}

/// GE14: the set preview reads the same whole-run crash lines: `pg_crashes` starts the JSON read and, once it
/// lands, returns one line per crashing file (an unrelated `[{"match_diffuse": 5}]` included).
#[test]
fn pg_crashes_are_the_meshes_views_crash_lines() {
    let d = pg_files();
    let mut m = pg_session_in(d.path());
    m.pg_crashes();
    wait_pg(&mut m);
    assert!(m.pg_crashes().is_empty(), "no crashing file");
    put(
        d.path(),
        "mods/PGP/PBRNifPatcher/z.json",
        Some(br#"[{"match_diffuse": 5}]"#),
    );
    let mut m = pg_session_in(d.path());
    m.pg_crashes();
    wait_pg(&mut m);
    assert_eq!(
        m.pg_crashes(),
        [
            r"In game: PGPatcher 2.3 crashes on this JSON: match_diffuse is not a string (PBRNifPatcher\z.json)."
        ]
    );
}

/// PG_IGNORE (value true) on the shape or its shader: In game keeps the edited material and says why; value 0
/// does not count.
#[test]
fn pg_ignore_shape_is_not_simulated() {
    for (role, v, ignored) in [(Role::Shape, 1u8, true), (Role::Shape, 0, false)] {
        let (_d, mut m) = pg_session();
        let e = m.edit.as_ref().unwrap();
        let (shape, _) = lit_shape(e);
        let at = nif::edit::anchor_role(&e.model, Some(shape), role.clone()).unwrap();
        m.edit_push(
            vec![Op::AddExtra {
                at,
                kind: "NiBooleanExtraData".into(),
                name: "PG_IGNORE".into(),
                value: ExtraValue::Bool(v),
            }],
            None,
        );
        assert_eq!(m.error, None);
        let edited = m.edit.as_ref().unwrap().materials();
        in_game(&mut m);
        let s = shown(&m, shape);
        if ignored {
            let rows = m.edit.as_ref().unwrap().in_game.clone().unwrap();
            let (_, mat, notes) = rows.iter().find(|(id, _, _)| id.0 == shape).unwrap();
            let before = &edited.iter().find(|(id, _)| id.0 == shape).unwrap().1;
            assert_eq!(mat, before, "{role:?}");
            assert_eq!(notes, &vec![PG_IGNORED.to_string()]);
            assert_eq!(s.slots[0].raw, r"textures\white.dds");
            assert_eq!(s.slsf2 & nif::material::SLSF2_TRUE_PBR, 0);
        } else {
            assert_eq!(
                s.slots[0].raw, r"textures\pbr\white.dds",
                "value 0 is simulated"
            );
        }
    }
}

/// One BSTriShape (0) whose BSLSP (1, texture set 2 naming `textures\white.dds`) carries NiBooleanExtraData
/// PG_IGNORE = `v` (3). The editor adds extra data to shapes and the root only, so the shader's is built in.
fn shader_pg_ignore(v: u8) -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let (s, pg) = (n.string("S"), n.string("PG_IGNORE"));
    n.block("BSTriShape", one_tri(s, 1));
    let lsp = scenes::lsp(0, 2);
    // shader type, name | extra count 1, the extra | controller and the rest
    let mut body = lsp[..8].to_vec();
    body.extend(W::default().u32(1).i32(3).0);
    body.extend(&lsp[12..]);
    n.block("BSLightingShaderProperty", body);
    n.block(
        "BSShaderTextureSet",
        scenes::texset(&["textures\\white.dds"]),
    );
    n.block("NiBooleanExtraData", W::default().i32(pg).u8(v).0);
    n.bytes()
}

/// One BSTriShape (0) carrying NiStringExtraData PG_STOCK (3), its BSLSP (1) and texture set (2) naming
/// `textures\white.dds`.
fn shape_pg_stock() -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let (s, pg, val) = (n.string("S"), n.string("PG_STOCK"), n.string("{}"));
    let tri = one_tri(s, 1);
    // name | extra count 1, the extra | the rest
    let mut body = tri[..4].to_vec();
    body.extend(W::default().u32(1).i32(3).0);
    body.extend(&tri[8..]);
    n.block("BSTriShape", body);
    n.block("BSLightingShaderProperty", scenes::lsp(0, 2));
    n.block(
        "BSShaderTextureSet",
        scenes::texset(&["textures\\white.dds"]),
    );
    n.block("NiStringExtraData", W::default().i32(pg).i32(val).0);
    n.bytes()
}

/// GE6 (R3): a shape with a PG_STOCK block gets the amber revert line; the simulation still runs on it as loaded.
#[test]
fn pg_stock_shape_gets_the_revert_line() {
    let d = pg_files();
    put(d.path(), "mods/A/meshes/x.nif", Some(&shape_pg_stock()));
    let mut m = pg_session_in(d.path());
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    in_game(&mut m);
    let n = notes(&m, shape);
    assert_eq!(
        n,
        [
            PG_STOCK_REVERT,
            r"In game: PGPatcher applies PBRNIFPatcher\x.json.",
            "Not previewed: smooth_angle."
        ]
    );
    assert!(is_warning(PG_STOCK_REVERT), "the revert line is amber");
    assert_eq!(shown(&m, shape).slots[0].raw, r"textures\pbr\white.dds");
}

/// GE16 (final review M2): a crashing run never reverts, so a PG_STOCK shape shows the crash line and no revert line.
#[test]
fn a_crashing_json_drops_the_pg_stock_revert_line() {
    let d = pg_files();
    put(d.path(), "mods/A/meshes/x.nif", Some(&shape_pg_stock()));
    put(
        d.path(),
        "mods/PGP/PBRNifPatcher/z.json",
        Some(br#"[{"match_diffuse": 5}]"#),
    );
    let mut m = pg_session_in(d.path());
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    in_game(&mut m);
    assert_eq!(
        notes(&m, shape),
        [
            r"In game: PGPatcher 2.3 crashes on this JSON: match_diffuse is not a string (PBRNifPatcher\z.json)."
        ]
    );
}

/// PG_IGNORE on the shader counts as on the shape (fix F6); value 0 does not.
#[test]
fn pg_ignore_on_the_shader_is_not_simulated() {
    for (v, ignored) in [(1u8, true), (0, false)] {
        let d = pg_files();
        put(d.path(), "mods/A/meshes/x.nif", Some(&shader_pg_ignore(v)));
        let mut m = pg_session_in(d.path());
        let e = m.edit.as_ref().unwrap();
        let (shape, shader) = lit_shape(e);
        assert_eq!(
            e.model.extras_of(&e.model.lighting[&shader].prop.net).len(),
            1,
            "the fixture's shader extra"
        );
        in_game(&mut m);
        let s = shown(&m, shape);
        if ignored {
            assert_eq!(notes(&m, shape), [PG_IGNORED]);
            assert_eq!(s.slots[0].raw, r"textures\white.dds");
        } else {
            assert_eq!(s.slots[0].raw, r"textures\pbr\white.dds");
        }
    }
}

/// A PG_IGNORE pushed while In game shows takes effect at once (the cache keeps the check outside).
#[test]
fn pg_ignore_pushed_in_game_takes_effect() {
    let (_d, mut m) = pg_session();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    in_game(&mut m);
    assert_eq!(shown(&m, shape).slots[0].raw, r"textures\pbr\white.dds");
    let e = m.edit.as_ref().unwrap();
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shape).unwrap();
    m.edit_push(
        vec![Op::AddExtra {
            at,
            kind: "NiBooleanExtraData".into(),
            name: "PG_IGNORE".into(),
            value: ExtraValue::Bool(1),
        }],
        None,
    );
    assert_eq!(notes(&m, shape), [PG_IGNORED]);
    assert_eq!(shown(&m, shape).slots[0].raw, r"textures\white.dds");
}

/// A folder scan reads no JSON and says so (fix F6).
#[test]
fn a_folder_scan_says_in_game_needs_an_instance() {
    let (d, mut m) = pg_session();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.target = Some(ScanTarget::Folder(d.path().into()));
    m.select_edit(Selection::Shape(shape));
    in_game(&mut m);
    assert_eq!(notes(&m, shape), [NO_MATCH]);
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label(NO_INSTANCE);
    h.get_by_label(NO_MATCH);
    assert!(h.query_by_label(IN_GAME_SCOPE).is_none());
}

/// Fix F3: an instance that cannot be read says so, in place of the scope line; no shape claims "no match".
#[test]
fn an_unreadable_instance_has_its_own_line() {
    let d = pg_files();
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    // Before Edit: the JSON read starts when the edit opens (Note GH1).
    std::fs::remove_file(d.path().join("ModOrganizer.ini")).unwrap();
    m.open_edit();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    in_game(&mut m);
    assert!(notes(&m, shape).is_empty());
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains(INSTANCE_UNREADABLE);
    assert!(h.query_by_label(IN_GAME_SCOPE).is_none());
    assert!(h.query_by_label(NO_MATCH).is_none());
}

/// Fix F5: a rescan re-reads the JSON (a session reopened after it sees the new file).
#[test]
fn a_rescan_reads_the_json_again() {
    let (d, mut m) = pg_session();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    in_game(&mut m);
    assert_eq!(shown(&m, shape).params.specular_strength, 0.5);
    put_x_json(d.path(), 0.3);
    m.set_view_source(true);
    in_game(&mut m);
    assert_eq!(
        shown(&m, shape).params.specular_strength,
        0.5,
        "not watched"
    );
    scan_and_select(&mut m, d.path());
    m.open_edit();
    in_game(&mut m);
    assert_eq!(shown(&m, shape).params.specular_strength, 0.3);
}

/// Fix F9: a mesh PGPatcher already made PBR (no entry matches, slot 5 is an existing `_rmaos`) says so.
#[test]
fn an_already_pbr_shape_says_so() {
    let (_d, mut m) = pg_session();
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let set = e.model.lighting[&shader].texture_set.unwrap();
    let raw = |i: usize| {
        e.model.texsets[&set]
            .raw
            .slots
            .get(i)
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .unwrap_or_default()
    };
    let at = nif::edit::anchor_shape(&e.model, shape);
    let ops = vec![
        Op::SetTexturePath {
            at: at.clone(),
            slot: 0,
            path: r"textures\stone.dds".into(),
            base: raw(0),
        },
        Op::SetTexturePath {
            at,
            slot: 5,
            path: r"textures\pbr\white_rmaos.dds".into(),
            base: raw(5),
        },
    ];
    m.edit_push(ops, None);
    assert!(
        m.edit
            .as_ref()
            .unwrap()
            .doc
            .ops
            .iter()
            .all(|o| o.status == OpStatus::Applied),
        "{:?}",
        m.edit.as_ref().unwrap().outcomes
    );
    in_game(&mut m);
    assert_eq!(notes(&m, shape), [ALREADY_PBR]);
}

/// Fix round 2 (B-P38): the first In game build of a 20-shape mesh against a 5000-entry JSON tests only each
/// shape's indexed candidates, never every entry, on the UI thread.
#[test]
fn the_first_in_game_build_tests_only_indexed_entries() {
    let d = pg_files();
    put(d.path(), "mods/A/meshes/x.nif", Some(&lit_shapes(20)));
    let mut big: Vec<String> = (0..5000)
        .map(|i| format!("{{\"match_diffuse\": \"set{i}\\\\tex{i}\"}}"))
        .collect();
    big.push("{\"match_diffuse\": \"white\", \"roughness_scale\": 0.2}".into());
    let json = format!("[{}]", big.join(","));
    put(
        d.path(),
        "mods/A/PBRNIFPatcher/big.json",
        Some(json.as_bytes()),
    );
    let mut m = pg_session_in(d.path());
    in_game(&mut m);
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.sim_runs, 20);
    // per shape: one candidate in each of big.json, x.json and Low's a.json (4 files read, bad.json dropped)
    assert_eq!(e.match_tests, 20 * 3, "a full scan would test 20 x 5003");
    let shape = e.model.shapes[0].block;
    assert_eq!(
        notes(&m, shape)[0],
        r"In game: PGPatcher applies PBRNIFPatcher\big.json."
    );
}

#[test]
fn controllers_tab_names_pbr_variables_as_the_shader_tab_does() {
    let mut m = direct(ctrl_scene_vars(0x82, [9, 10]));
    let s = select(&mut m, "S");
    // Tall, so the Add controller row is on screen.
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 1800.0))
        .build_ui_state(
            |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            m,
        );
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_role_and_label(AkRole::ComboBox, "Glossiness variable");
    h.get_by_role_and_label(AkRole::ComboBox, "Specular strength variable");
    set_slsf2(&mut h, s, 1 << 23);
    assert!(h.query_by_label("Glossiness").is_none());
    h.get_by_role_and_label(AkRole::ComboBox, "Specular level variable");
    h.get_by_role_and_label(AkRole::ComboBox, "Roughness scale variable");
    // The Add controller list offers the PBR names too.
    h.get_by_role_and_label(AkRole::ComboBox, "Add controller variable")
        .click();
    h.run_steps(3);
    h.get_by_role_and_label(AkRole::Button, "Specular level (9)");
    h.get_by_role_and_label(AkRole::Button, "Roughness scale (10)");
}

#[test]
fn controllers_tab_names_lscc_specular_colour_by_pbr_material() {
    let cases = [
        (1u32 << 23, "Specular colour (no effect on PBR)"),
        ((1 << 23) | (1 << 24), "Coat colour"),
        ((1 << 23) | (1 << 26), "Subsurface colour"),
        (1 << 24, "Specular colour"), // not PBR: bits 24 and 26 mean nothing
    ];
    for (bits, want) in cases {
        let mut m = direct(ctrl_scene(0x82));
        let s = select(&mut m, "S");
        let e = m.edit.as_ref().unwrap();
        let at = nif::edit::anchor_role(&e.model, Some(s), Role::Shader).unwrap();
        let key = |time: f32, value: [f32; 3]| Key {
            time,
            value,
            forward: None,
            backward: None,
            tbc: None,
        };
        m.edit_push(
            vec![Op::AddController {
                at,
                class: "BSLightingShaderPropertyColorController".into(),
                var: Some(0),
                keys: KeyData::Pos(KeyGroup {
                    key_type: Some(1),
                    keys: vec![key(0.0, [0.2, 0.4, 0.6]), key(1.0, [0.8, 0.6, 0.4])],
                }),
                flags: 0x48,
                freq: 1.0,
                start: 0.0,
                stop: 1.0,
            }],
            None,
        );
        let mut h = view(m);
        h.run_steps(2);
        set_slsf2(&mut h, s, bits);
        tab(&mut h, "Controllers");
        h.get_by_role_and_label(AkRole::ComboBox, &format!("{want} variable"));
    }
}

// ---- B-P39: guards from the B9 in-game controller check ----

const ENV_PBR: &str = "Env map scale crashes the game on PBR materials.";

/// An exportable session on `b` (temp edit mod).
fn exportable(b: Vec<u8>) -> (tempfile::TempDir, NifEdit) {
    let d = tempfile::tempdir().unwrap();
    let edit_mod = d.path().join("mods").join(EDIT_MOD);
    let e = NifEdit::open(
        b,
        copy("A", 1, false),
        "meshes/x.nif",
        None,
        Some(&edit_mod),
        None,
    )
    .unwrap();
    (d, e)
}

fn pbr_on(e: &NifEdit) -> Op {
    let at = nif::edit::anchor_role(&e.model, Some(0), Role::Shader).unwrap();
    let base = e.model.lighting[&1].lighting.slsf2;
    Op::SetBits {
        at,
        field: Field::Slsf2,
        mask: 1 << 23,
        value: 1 << 23,
        base,
    }
}

#[test]
fn env_map_scale_on_pbr_blocks_export_after_a_switch_and_in_the_source() {
    // The shape turns PBR after the var-8 controller exists.
    let (_d, mut e) = exportable(ctrl_scene_vars(0x82, [8, 20]));
    assert!(e.warnings.iter().all(|w| w.text != ENV_PBR));
    let op = pbr_on(&e);
    e.push(vec![op], None);
    assert_eq!(e.export_block().as_deref(), Some(ENV_PBR));
    // A file that already has it: an unrelated edit still cannot export.
    let (_d2, mut e2) = exportable(e.patched.to_vec());
    let at = nif::edit::anchor_role(&e2.model, Some(0), Role::Shader).unwrap();
    e2.push(
        vec![Op::SetField {
            at,
            field: Field::Glossiness,
            value: Value::F32(50f32.to_bits()),
            base: Value::F32(80f32.to_bits()),
        }],
        None,
    );
    assert_eq!(e2.export_block().as_deref(), Some(ENV_PBR));
}

#[test]
fn controllers_tab_shows_the_b9_guards() {
    // Var 0 (refraction) and var 10 on a shape whose Specular flag is off.
    let mut m = direct(ctrl_scene_vars(0x82, [0, 10]));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_label("Refraction strength has no visible effect in game.");
    h.get_by_label("This controller has no effect: Specular is off when the mesh loads.");
    // Two controllers on one variable.
    let mut m = direct(ctrl_scene_vars(0x82, [11, 11]));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_label("Two controllers drive Emissive multiple: only the last one plays.");
    // Var 8 on PBR: the red error under the controller.
    let mut m = direct(ctrl_scene_vars(0x82, [8, 20]));
    let s = select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    set_slsf2(&mut h, s, 1 << 23);
    tab(&mut h, "Controllers");
    h.get_by_label(ENV_PBR);
}

#[test]
fn add_controller_offers_no_env_map_scale_on_pbr() {
    let mut m = direct(ctrl_scene(0x82));
    let s = select(&mut m, "S");
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 1800.0))
        .build_ui_state(
            |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            m,
        );
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_role_and_label(AkRole::ComboBox, "Add controller variable")
        .click();
    h.run_steps(3);
    let env = h.get_by_label("Env map scale (8)");
    assert!(!env.accesskit_node().is_disabled());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    set_slsf2(&mut h, s, 1 << 23);
    h.get_by_role_and_label(AkRole::ComboBox, "Add controller variable")
        .click();
    h.run_steps(3);
    let env = h.get_by_label("Env map scale (8)");
    assert!(env.accesskit_node().is_disabled());
    env.hover();
    h.run_steps(30);
    h.get_by_label(ENV_PBR);
}

/// B-P40: the Variable combo of an existing controller offers no env map scale on PBR either.
#[test]
fn variable_combo_offers_no_env_map_scale_on_pbr() {
    let mut m = direct(ctrl_scene(0x82));
    let s = select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_role_and_label(AkRole::ComboBox, "Emissive multiple variable")
        .click();
    h.run_steps(3);
    assert!(!h
        .get_by_label("Env map scale (8)")
        .accesskit_node()
        .is_disabled());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    set_slsf2(&mut h, s, 1 << 23);
    h.get_by_role_and_label(AkRole::ComboBox, "Emissive multiple variable")
        .click();
    h.run_steps(3);
    let env = h.get_by_label("Env map scale (8)");
    assert!(env.accesskit_node().is_disabled());
    env.hover();
    h.run_steps(30);
    h.get_by_label(ENV_PBR);
    // A controller that already has var 8 still shows it, with its error.
    let mut m = direct(ctrl_scene_vars(0x82, [8, 20]));
    let s = select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    set_slsf2(&mut h, s, 1 << 23);
    tab(&mut h, "Controllers");
    h.get_by_role_and_label(AkRole::ComboBox, "Env map scale variable");
    h.get_by_label(ENV_PBR);
}

// ---- B-P41: the var-8 crash through PGPatcher (final review I1) ----

const PG_ENV: &str =
    "PGPatcher makes this shape PBR: its Env map scale controller will crash the game.";

/// x.nif is not PBR, so the editor adds var 8; A's x.json makes the shape PBR in game. In game shows a red line, the
/// edit view a Warning from the cached simulation, and export stays open (PGPatcher's output depends on play-time JSON).
#[test]
fn env_map_scale_warns_when_pgpatcher_makes_the_shape_pbr() {
    let (_d, mut m) = pg_session();
    let e = m.edit.as_ref().unwrap();
    let (shape, _) = lit_shape(e);
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::AddController {
            at,
            class: "BSLightingShaderPropertyFloatController".into(),
            var: Some(8),
            keys: KeyData::Float(KeyGroup {
                key_type: Some(1),
                keys: vec![fkey(0.0, 1.0, None), fkey(1.0, 0.5, None)],
            }),
            flags: 0x48,
            freq: 1.0,
            start: 0.0,
            stop: 1.0,
        }],
        None,
    );
    m.select_edit(Selection::Shape(shape));
    let e = m.edit.as_ref().unwrap();
    assert!(e.doc.ops.iter().all(|d| d.status == OpStatus::Applied));
    assert!(
        notes_or_none(&m, shape).is_none(),
        "Edited source: no In game rows"
    );
    in_game(&mut m);
    let n = notes(&m, shape);
    assert!(n.iter().any(|l| l == PG_ENV), "{n:?}");
    // Back on Edited source: the Warning under the controller comes from the cached simulation.
    let runs = m.edit.as_ref().unwrap().sim_runs;
    m.set_view_source(true);
    let e = m.edit.as_ref().unwrap();
    assert_eq!(e.sim_runs, runs, "no new simulation");
    assert_eq!(e.blocked, None, "export is not blocked");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_label(PG_ENV);
    // Without the controller, the Warning goes.
    let m = h.state_mut();
    let role = Role::Ctrl {
        owner: nif::edit::Owner::Shader,
        class: "BSLightingShaderPropertyFloatController".into(),
        var: Some(8),
        nth: 0,
    };
    let at = nif::edit::anchor_role(&m.edit.as_ref().unwrap().model, Some(shape), role).unwrap();
    m.edit_push(vec![Op::RemoveController { at }], None);
    h.run_steps(3);
    assert!(h.query_by_label(PG_ENV).is_none());
}

/// Note CU7 (Phase B parked): a var-8 controller added after the In game simulation was cached still gets the In
/// game red line and the Edited source Warning, from the cache.
#[test]
fn env_map_scale_added_after_the_simulation_is_cached_still_warns() {
    let (_d, mut m) = pg_session();
    in_game(&mut m);
    m.set_view_source(true);
    let e = m.edit.as_ref().unwrap();
    assert!(e.sim_runs > 0, "the simulation is cached");
    let (shape, _) = lit_shape(e);
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::AddController {
            at,
            class: "BSLightingShaderPropertyFloatController".into(),
            var: Some(8),
            keys: KeyData::Float(KeyGroup {
                key_type: Some(1),
                keys: vec![fkey(0.0, 1.0, None), fkey(1.0, 0.5, None)],
            }),
            flags: 0x48,
            freq: 1.0,
            start: 0.0,
            stop: 1.0,
        }],
        None,
    );
    let e = m.edit.as_ref().unwrap();
    assert!(
        e.pg_warnings.iter().any(|w| w.text == PG_ENV),
        "{:?}",
        e.pg_warnings
    );
    in_game(&mut m);
    let n = notes(&m, shape);
    assert!(n.iter().any(|l| l == PG_ENV), "{n:?}");
}

fn notes_or_none(m: &MeshesModel, b: u32) -> Option<Vec<String>> {
    let rows = m.edit.as_ref().unwrap().in_game.clone()?;
    rows.into_iter().find(|(id, _, _)| id.0 == b).map(|r| r.2)
}

// ---- B-P41: key-drag cost on a many-controller owner NIF (final review minor 5) ----

// ---- Key fixes: stale key errors (Note CM33), Add key after the last key (B-P43), stop follows keys (B-P44) ----

fn ctrl_times(m: &MeshesModel, ctrl: u32) -> (f32, f32) {
    let c = &m.edit.as_ref().unwrap().model.ctrls[&ctrl];
    (c.start, c.stop)
}

/// keyed_pair's ctrl 2 (Emissive multiple: LINEAR (0, 0) (1, 1), start 0, stop 1) in the Controllers tab.
fn keyed_view() -> Harness<'static, MeshesModel> {
    let mut m = direct(scenes::keyed_pair(scenes::Share::No, [1, 2]));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h
}

/// A scanned session (export folder, real shapes, the clock) on `with_uv_ctrl`, in the Controllers tab of the
/// shape whose chain starts with the U offset controller (LINEAR (0, 0) (1, 1), start 0, stop 1).
fn uv_view() -> (tempfile::TempDir, Harness<'static, MeshesModel>) {
    let (d, mut m, _cmds) = session_on(&with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif")));
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    (d, h)
}

fn click_add_key(h: &mut Harness<'static, MeshesModel>) {
    h.get_by_role_and_label(AkRole::Button, "Add key to Emissive multiple")
        .click();
    h.run_steps(3);
}

/// A SetKeys that a later SetKeys replaced is not validated: fixing the times clears the error everywhere.
#[test]
fn stale_key_order_error_clears_when_keys_are_fixed() {
    const ERR: &str = "Key times must not decrease";
    let (_d, mut h) = uv_view();
    edit_number(&mut h, "U offset key 2 time", "-1");
    assert!(h.query_all_by_label(ERR).count() > 0);
    assert_eq!(
        h.state().edit.as_ref().unwrap().export_block().as_deref(),
        Some(ERR)
    );
    edit_number(&mut h, "U offset key 2 time", "2");
    h.run_steps(2);
    assert_eq!(h.query_all_by_label(ERR).count(), 0);
    let e = h.state().edit.as_ref().unwrap();
    assert!(e.op_warnings.is_empty(), "{:?}", e.op_warnings);
    assert_ne!(e.export_block().as_deref(), Some(ERR));
}

/// B-P43: Add key appends at the last time plus the average spacing, with the last key's value.
#[test]
fn add_key_appends_after_the_last_key() {
    let mut h = keyed_view();
    for _ in 0..3 {
        click_add_key(&mut h);
    }
    let g = float_keys(h.state(), 2);
    let got: Vec<(f32, f32)> = g.keys.iter().map(|k| (k.time, k.value)).collect();
    assert_eq!(
        got,
        [(0.0, 0.0), (1.0, 1.0), (2.0, 1.0), (3.0, 1.0), (4.0, 1.0)]
    );
}

/// B-P43/B-P44: past the stop, the same undo step moves the stop to the new key.
#[test]
fn add_key_past_stop_raises_stop_in_one_step() {
    let mut h = keyed_view();
    click_add_key(&mut h);
    assert_eq!(ctrl_times(h.state(), 2), (0.0, 2.0));
    let got = ops(h.state());
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(
        matches!(&got[1], Op::SetField { field: Field::StopTime, value: Value::F32(v), .. } if f32::from_bits(*v) == 2.0),
        "{got:?}"
    );
    assert!(h.state_mut().undo_edit());
    assert!(ops(h.state()).is_empty());
    assert_eq!(ctrl_times(h.state(), 2), (0.0, 1.0));
    assert_eq!(float_keys(h.state(), 2).keys.len(), 2);
}

/// B-P43: the old rule (the cursor, or half-way between the last two keys) gave 1 on (0, 1, 1) and disabled Add
/// key with "A key is already at this time."; now the key lands after the last one.
#[test]
fn add_key_never_duplicates_a_time() {
    let mut h = keyed_view();
    {
        let m = h.state_mut();
        let e = m.edit.as_ref().unwrap();
        let mut g = float_keys(m, 2);
        let base = KeyData::Float(g.clone());
        g.keys.push(g.keys[1].clone());
        let role = Role::Ctrl {
            owner: nif::edit::Owner::Shader,
            class: "BSLightingShaderPropertyFloatController".into(),
            var: Some(11),
            nth: 0,
        };
        let at = nif::edit::anchor_role(&e.model, Some(0), role).unwrap();
        let op = Op::SetKeys {
            at,
            clip: None,
            clip_name: None,
            keys: KeyData::Float(g),
            base,
        };
        m.edit_push(vec![op], None);
    }
    h.run_steps(2);
    assert!(h.query_by_label("A key is already at this time.").is_none());
    click_add_key(&mut h);
    let t: Vec<f32> = float_keys(h.state(), 2)
        .keys
        .iter()
        .map(|k| k.time)
        .collect();
    assert_eq!(t.len(), 4, "{t:?}");
    assert!(t[3] > t[2], "{t:?}");
    assert!(t[..3].iter().all(|&x| x != t[3]), "{t:?}");
}

/// B-P44: dragging the last key moves the stop with it; one undo reverts both.
#[test]
fn stop_follows_the_last_key_on_drag() {
    let mut h = keyed_view();
    // The key 2 handle (t 1, the right end) dragged left: a time drag of several ticks, one merged step.
    let c = h.get_by_label("Emissive multiple key 2").rect().center();
    h.hover_at(c);
    h.run_steps(1);
    h.drag_at(c);
    h.run_steps(1);
    for k in 1..=3 {
        h.hover_at(c - egui::vec2(40.0 * k as f32 / 3.0, 0.0));
        h.run_steps(1);
    }
    h.drop_at(c - egui::vec2(40.0, 0.0));
    h.run_steps(3);
    let last = float_keys(h.state(), 2).keys[1].time;
    assert!(last < 1.0, "{last} {:?}", ops(h.state()));
    assert_eq!(ctrl_times(h.state(), 2), (0.0, last));
    assert_eq!(ops(h.state()).len(), 2, "{:?}", ops(h.state()));
    assert!(h.state_mut().undo_edit());
    assert!(ops(h.state()).is_empty());
    assert_eq!(ctrl_times(h.state(), 2), (0.0, 1.0));
}

/// B-P44: removing the last key brings the stop back to the new last key; a first key moved before the start
/// pulls the start with it.
#[test]
fn remove_last_key_shrinks_stop() {
    let mut h = keyed_view();
    click_add_key(&mut h);
    assert_eq!(ctrl_times(h.state(), 2).1, 2.0);
    h.get_by_label("Remove Emissive multiple key 3").click();
    h.run_steps(3);
    assert_eq!(ctrl_times(h.state(), 2), (0.0, 1.0));
    edit_number(&mut h, "Emissive multiple key 1 time", "-0.5");
    assert_eq!(ctrl_times(h.state(), 2), (-0.5, 1.0));
}

/// Note IW: a key's value edited and another key removed in one frame both reach the keys.
#[test]
fn a_key_value_edit_and_a_key_removal_in_one_frame_both_apply() {
    let mut h = keyed_view();
    click_add_key(&mut h);
    let cell = "Emissive multiple key 1 value";
    h.get_by_label(cell).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    let (target_node, target_tree) = h
        .get_by_role_and_label(AkRole::Button, "Remove Emissive multiple key 3")
        .accesskit_node()
        .locate();
    // one frame: the typed value commits on Enter as the Remove is pressed
    h.input_mut().events.extend([
        egui::Event::Text("0.3".into()),
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_node,
            target_tree,
            data: None,
        }),
    ]);
    h.step();
    h.run_steps(3);
    let got: Vec<(f32, f32)> = float_keys(h.state(), 2)
        .keys
        .iter()
        .map(|k| (k.time, k.value))
        .collect();
    assert_eq!(got, [(0.0, 0.3), (1.0, 1.0)], "{:?}", ops(h.state()));
}

/// B-P44: a clip's keys never move its sequence's start and stop.
#[test]
fn clip_stop_is_not_changed() {
    let plain = with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif"));
    let (nif, seq) = with_clip(&plain);
    let mut m = direct(nif);
    m.edit_with(|e| e.set_playing(Playing::Clip(seq)));
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.get_by_role_and_label(AkRole::Button, "Add key to Emissive multiple in Glow")
        .click();
    h.run_steps(3);
    let got = ops(h.state());
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(matches!(&got[0], Op::SetKeys { clip: Some(_), .. }));
    let e = h.state().edit.as_ref().unwrap();
    let s = e.model.sequences.iter().find(|s| s.block == seq).unwrap();
    assert_eq!((s.start, s.stop), (0.0, 1.0));
}

/// The owner's "end time stayed at 1": a typed Stop is stored, and the clock's range follows it without a reopen.
#[test]
fn typed_stop_is_stored_and_moves_the_clock_range() {
    let (_d, mut h) = uv_view();
    edit_number(&mut h, "U offset stop", "3");
    let e = h.state().edit.as_ref().unwrap();
    let stops: Vec<f32> = e.model.ctrls.values().map(|c| c.stop).collect();
    assert!(stops.contains(&3.0), "{stops:?}");
    assert_eq!(e.anim_range(), Some((0.0, 3.0)));
    h.state_mut().tick_anim(0.0);
    assert_eq!(h.state().v3.clock.map(|c| c.range), Some((0.0, 3.0)));
}

/// B-P44: the stop op comes and goes during one drag (the last key passes the stop and comes back); the drag stays
/// one undo step, the stop op keeps the stop from before the drag as its base and leaves when it is not needed.
#[test]
fn a_drag_whose_stop_op_comes_and_goes_is_one_step() {
    let mut m = direct(scenes::keyed_pair(scenes::Share::No, [1, 2]));
    let base = KeyData::Float(float_keys(&m, 2));
    let e = m.edit.as_mut().unwrap();
    let role = Role::Ctrl {
        owner: nif::edit::Owner::Shader,
        class: "BSLightingShaderPropertyFloatController".into(),
        var: Some(11),
        nth: 0,
    };
    let at = nif::edit::anchor_role(&e.model, Some(0), role).unwrap();
    let keys = |t: f32| {
        let KeyData::Float(mut g) = base.clone() else {
            unreachable!()
        };
        g.keys[1].time = t;
        Op::SetKeys {
            at: at.clone(),
            clip: None,
            clip_name: None,
            keys: KeyData::Float(g),
            base: base.clone(),
        }
    };
    let stop = |to: f32, from: f32| Op::SetField {
        at: at.clone(),
        field: Field::StopTime,
        value: Value::F32(to.to_bits()),
        base: Value::F32(from.to_bits()),
    };
    let merge = Some(nif::edit::merge_key(&keys(1.0)));
    e.push(vec![keys(1.0)], merge.clone());
    e.push(vec![keys(1.5), stop(1.5, 1.0)], merge.clone());
    // The UI reads the base from the drag's op: here a later tick names the current stop, which push replaces.
    e.push(vec![keys(2.0), stop(2.0, 1.5)], merge.clone());
    let got: Vec<Op> = e.doc.ops().to_vec();
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[1], stop(2.0, 1.0), "the base from before the drag");
    assert_eq!(e.model.ctrls[&2].stop, 2.0);
    e.push(vec![keys(1.0)], merge.clone());
    assert_eq!(e.doc.ops().len(), 1, "{:?}", e.doc.ops());
    assert_eq!(e.model.ctrls[&2].stop, 1.0);
    e.flush();
    assert!(e.undo());
    assert!(e.doc.ops().is_empty());
    assert!(!e.history.can_undo());
}

/// keyed_view with ctrl 2's keys replaced by LINEAR keys at `times` (value 1), as one pushed SetKeys.
fn keyed_view_at(times: &[f32]) -> Harness<'static, MeshesModel> {
    let mut h = keyed_view();
    let m = h.state_mut();
    let e = m.edit.as_ref().unwrap();
    let g = float_keys(m, 2);
    let base = KeyData::Float(g.clone());
    let keys = times
        .iter()
        .map(|&time| Key {
            time,
            value: 1.0,
            forward: None,
            backward: None,
            tbc: None,
        })
        .collect();
    let role = Role::Ctrl {
        owner: nif::edit::Owner::Shader,
        class: "BSLightingShaderPropertyFloatController".into(),
        var: Some(11),
        nth: 0,
    };
    let op = Op::SetKeys {
        at: nif::edit::anchor_role(&e.model, Some(0), role).unwrap(),
        clip: None,
        clip_name: None,
        keys: KeyData::Float(KeyGroup {
            key_type: g.key_type,
            keys,
        }),
        base,
    };
    m.edit_push(vec![op], None);
    h.run_steps(2);
    h
}

/// B-P45: at 2^21 a 0.1 step rounds back to the last time; Add key takes the next f32 above it instead.
#[test]
fn add_key_past_a_large_time_still_increases() {
    let mut h = keyed_view_at(&[2097152.0]);
    click_add_key(&mut h);
    click_add_key(&mut h);
    let t: Vec<f32> = float_keys(h.state(), 2)
        .keys
        .iter()
        .map(|k| k.time)
        .collect();
    assert_eq!(t.len(), 3, "{t:?}");
    assert!(t.windows(2).all(|w| w[1] > w[0]), "{t:?}");
    assert!(t.iter().all(|x| x.is_finite()), "{t:?}");
}

/// B-P45: no finite time is above f32::MAX: Add key is off and says why on hover.
#[test]
fn add_key_is_off_when_no_later_time_exists() {
    let mut h = keyed_view_at(&[0.0, f32::MAX]);
    let b = h.get_by_role_and_label(AkRole::Button, "Add key to Emissive multiple");
    assert!(b.accesskit_node().is_disabled());
    b.hover();
    h.run();
    h.get_by_label("No later time is possible for a new key.");
    assert_eq!(float_keys(h.state(), 2).keys.len(), 2);
}

// ---- v2 C5: clips in the Controllers tab ----

/// `animated(Some(1), 2)` with "S" selected: free LSCF var 11 "Emissive multiple" (4) and var 20 "U offset" (5).
fn clip_scene() -> MeshesModel {
    let mut m = direct(scenes::animated(Some(1), 2));
    select(&mut m, "S");
    m
}

/// `scroll_to_me` animates: step until the node has not moved for three frames (at most 60).
fn reveal(h: &mut Harness<'static, MeshesModel>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    let (mut last, mut still) = (h.get_by_label(label).rect(), 0);
    for _ in 0..60 {
        h.run_steps(1);
        let r = h.get_by_label(label).rect();
        still = if r == last { still + 1 } else { 0 };
        if still == 3 {
            break;
        }
        last = r;
    }
}

/// Note CU2: every change of the edited bytes gives a new revision. `rev` keys the pending cache (Note GD23) and the
/// stale-block checks (Note GP8), so a state that reused an earlier `rev` would show that state's answers.
#[test]
fn every_apply_gives_a_new_revision() {
    let mut m = clip_scene();
    let mut seen = vec![m.edit.as_ref().unwrap().rev];
    let mut note = |m: &MeshesModel| {
        let r = m.edit.as_ref().unwrap().rev;
        assert!(!seen.contains(&r), "{r} seen before: {seen:?}");
        seen.push(r);
    };
    let s = shape_named(m.edit.as_ref().unwrap(), "S");
    add_colour_ctrl(&mut m, s, [0.0; 3], [1.0; 3]);
    note(&m);
    m.undo_edit();
    note(&m);
    m.redo_edit();
    note(&m);
    m.edit_with(|e| e.revert(0));
    note(&m);
    m.undo_edit();
    note(&m);
}

// ---- Note CS: SLSF1 bits that need a shader type (owner) ----

const SKIN_TINT: &str =
    "Skin tint flag needs the Skin Tint shader type: the game crashes otherwise.";
const FACEGEN_DETAIL: &str =
    "FaceGen detail flag needs the Face Tint or Skin Tint shader type: the mesh renders black otherwise.";

/// Shape "S" (0) on a BSLSP (1) of `shader_type` with SLSF1 = Zbuffer_Test | `bits`.
fn typed(shader_type: u32, bits: u32) -> Vec<u8> {
    let trailer: &[f32] = if shader_type == 5 { &[1.0; 3] } else { &[] };
    let mut b = scenes::lsp_shape(shader_type, trailer);
    let h = nif::header::Header::parse(&b).unwrap();
    let (rel, _) = nif::fields::locate(&h, &b, 1, Field::Slsf1).unwrap();
    let at = h.offsets()[1] + rel;
    b[at..at + 4].copy_from_slice(&((1u32 << 31) | bits).to_le_bytes());
    b
}

fn slsf1(m: &MeshesModel) -> u32 {
    m.edit.as_ref().unwrap().model.lighting[&1].lighting.slsf1
}

#[test]
fn a_type_bound_flag_shows_its_error_and_clears_in_one_undo_step() {
    let mut m = direct(typed(0, 1 << 21));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    // Meshes UI T6: a flag list with a warning starts open (its Fix in sight).
    h.get_by_label(SKIN_TINT);
    h.get(
        egui_kittest::kittest::By::new()
            .role(AkRole::Button)
            .label_contains("Clear the flag: "),
    )
    .scroll_to_me();
    h.run();
    h.get(
        egui_kittest::kittest::By::new()
            .role(AkRole::Button)
            .label_contains("Clear the flag: "),
    )
    .click();
    h.run_steps(2);
    assert!(h.query_by_label(SKIN_TINT).is_none());
    let m = h.state_mut();
    assert_eq!(ops(m).len(), 1);
    assert_eq!(slsf1(m), 1 << 31);
    assert!(m.undo_edit());
    assert!(ops(m).is_empty(), "the fix is one undo step");
    // Face Tint without the detail flag offers "Set the flag".
    let mut m = direct(typed(4, 0));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    h.get(
        egui_kittest::kittest::By::new()
            .role(AkRole::Button)
            .label_contains("Set the flag: "),
    )
    .scroll_to_me();
    h.run();
    h.get(
        egui_kittest::kittest::By::new()
            .role(AkRole::Button)
            .label_contains("Set the flag: "),
    )
    .click();
    h.run_steps(2);
    assert_eq!(slsf1(h.state()), (1 << 31) | (1 << 10));
}

#[test]
fn a_shader_type_change_clears_the_flag_in_the_same_undo_step() {
    let mut m = direct(typed(5, 1 << 21));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::ComboBox, "Shader type")
        .click();
    h.run_steps(3);
    h.get_by_label("Default").click();
    h.run_steps(3);
    h.get_by_label("Skin tint flag cleared: it needs the Skin Tint shader type.");
    assert!(h.query_by_label(SKIN_TINT).is_none());
    let m = h.state_mut();
    let got = ops(m);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(slsf1(m), 1 << 31);
    assert_eq!(
        m.edit.as_ref().unwrap().model.lighting[&1]
            .lighting
            .shader_type,
        0
    );
    assert!(m.undo_edit());
    assert!(ops(m).is_empty(), "type and flag are one undo step");
    assert!(m.edit.as_ref().unwrap().notice.is_none());
}

#[test]
fn a_type_change_off_11_clears_the_mlp_flag_in_the_same_undo_step() {
    // Note DJ: type 11 with SLSF2 24, changed to Environment Map
    let mut b = scenes::lsp_shape(11, &[5.0, 1.0, 1.0, 1.0, 1.0]);
    let hd = nif::header::Header::parse(&b).unwrap();
    let (rel, _) = nif::fields::locate(&hd, &b, 1, Field::Slsf2).unwrap();
    let at = hd.offsets()[1] + rel;
    b[at..at + 4].copy_from_slice(&((1u32 << 24) | 1).to_le_bytes());
    let mut m = direct(b);
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::ComboBox, "Shader type")
        .click();
    h.run_steps(3);
    h.get_by_label("Environment Map").click();
    h.run_steps(3);
    h.get_by_label("Multi-layer parallax flag cleared: it needs shader type 11.");
    let m = h.state_mut();
    let got = ops(m);
    assert_eq!(got.len(), 2, "{got:?}");
    let l = &m.edit.as_ref().unwrap().model.lighting[&1].lighting;
    assert_eq!((l.shader_type, l.slsf2), (1, 1));
    assert!(m.undo_edit());
    assert!(ops(m).is_empty(), "type and flag are one undo step");
}
/// A worklist fix selects the shape its warning is on, also from Root, and leaves no focus request behind.
#[test]
fn a_worklist_fix_selects_the_warned_shape() {
    let mut m = direct(scenes::reversed_owners("textures\\a.dds"));
    let shape = select(&mut m, "A");
    let e = m.edit.as_ref().unwrap();
    let shader = e.model.shape(shape).unwrap().shader.unwrap();
    let base = e.model.lighting[&shader].lighting.slsf1;
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetBits {
            at,
            field: Field::Slsf1,
            mask: 1 << 21,
            value: 1 << 21,
            base,
        }],
        None,
    );
    m.select_edit(Selection::Root);
    let rows = m.nif_problems();
    let row = rows.iter().find(|p| p.field == Some(Field::Slsf1)).unwrap();
    m.show_nif_tab("meshes/x.nif", row.tab, row.field, row.target.as_ref());
    assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Shape(shape));
}

/// The line a shader type change shows stands under that shader only.
#[test]
fn a_shader_type_notice_does_not_follow_the_selection() {
    let mut m = direct(scenes::reversed_owners("textures\\a.dds"));
    select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::ComboBox, "Shader type")
        .click();
    h.run_steps(3);
    h.get_by_label("Face Tint").click();
    h.run_steps(3);
    let notice = "FaceGen detail flag set: the Face Tint shader type needs it.";
    h.get_by_label(notice);
    select(h.state_mut(), "B");
    h.run_steps(3);
    assert!(h.query_by_label(notice).is_none(), "nothing of B changed");
}

#[test]
fn flags_that_need_another_type_are_greyed_with_the_reason() {
    let mut m = direct(typed(0, 0));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    open_flags(&mut h); // Meshes UI T6: the flag lists start closed
    let skin = h.get_by_label("FaceGen_RGB_Tint");
    assert!(skin.accesskit_node().is_disabled());
    // Note DK
    assert!(h
        .get_by_label("Hair_Soft_Lighting")
        .accesskit_node()
        .is_disabled());
    assert!(h
        .get_by_label("Facegen_Detail_Map")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("FaceGen_RGB_Tint").scroll_to_me();
    h.run();
    h.get_by_label("FaceGen_RGB_Tint").hover();
    h.run_steps(30);
    h.get_by_label("Needs the Skin Tint shader type.");
    // On its own type the flag is editable.
    let mut m = direct(typed(5, 1 << 21));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    open_flags(&mut h);
    assert!(!h
        .get_by_label("FaceGen_RGB_Tint")
        .accesskit_node()
        .is_disabled());
    // CS3: Skin Tint may carry the detail flag too.
    assert!(!h
        .get_by_label("Facegen_Detail_Map")
        .accesskit_node()
        .is_disabled());
}

#[test]
fn a_type_bound_flag_blocks_export_even_in_an_untouched_source() {
    let (_d, mut e) = exportable(typed(0, 1 << 10));
    let at = nif::edit::anchor_role(&e.model, Some(0), Role::Shader).unwrap();
    e.push(
        vec![Op::SetField {
            at,
            field: Field::Glossiness,
            value: Value::F32(50f32.to_bits()),
            base: Value::F32(80f32.to_bits()),
        }],
        None,
    );
    assert_eq!(e.export_block().as_deref(), Some(FACEGEN_DETAIL));
}

// ---- Meshes UI T5b: heel height (Note CZ19) ----

/// The heel scene on the Extra data tab with shape `name` selected and the heel entry picked.
fn heel_view(name: &str, sibling: Option<&str>) -> Harness<'static, MeshesModel> {
    let mut m = direct(scenes::heel_scene());
    select(&mut m, name);
    m.edit.as_mut().unwrap().weight_sibling = sibling.map(String::from);
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    pick_known(&mut h, false, "Heel height (RaceMenu)");
    h
}

/// The extra-data ops of the last push, as (kind or "edit", name, value).
fn heel_ops(h: &Harness<'static, MeshesModel>) -> Vec<Op> {
    ops(h.state())
}

/// A shape with an SDTA and no HH_OFFSET: Set adds HH_OFFSET and moves the SDTA's NPC Z with it (one undo step); an
/// earlier shape (A) already has heel data, so the row says it wins.
#[test]
fn heel_height_adds_hh_offset_and_moves_the_sdta() {
    let mut h = heel_view("B", None);
    h.get_by_label("An earlier shape's heel height wins.");
    let v = h.get_by_role_and_label(AkRole::SpinButton, "Heel height (shape)");
    assert_eq!(
        v.accesskit_node().numeric_value(),
        Some(5.0),
        "starts at the SDTA's Z"
    );
    edit_number(&mut h, "Heel height (shape)", "8.5");
    h.get_by_role_and_label(AkRole::Button, "Set heel height")
        .click();
    h.run_steps(4);
    let got = heel_ops(&h);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(
        matches!(&got[0], Op::AddExtra { kind, name, value: ExtraValue::Float(b), .. }
            if kind == "NiFloatExtraData" && name == "HH_OFFSET" && f32::from_bits(*b) == 8.5),
        "{got:?}"
    );
    let Op::EditExtra {
        value: ExtraValue::Str(s),
        ..
    } = &got[1]
    else {
        panic!("{got:?}")
    };
    assert_eq!(sdta_npc_z(s), Some(8.5));
    // Final review Minor 3: both ops apply, and the patched bytes carry HH_OFFSET = 8.5 and the SDTA's 8.5 on B.
    let e = h.state().edit.as_ref().unwrap();
    assert!(
        e.doc.ops.iter().all(|d| d.status == OpStatus::Applied),
        "{:?}",
        e.outcomes
    );
    let pm = nif::model::read_model(&e.patched).unwrap();
    let b = pm
        .shapes
        .iter()
        .find(|s| s.name.as_deref() == Some("B"))
        .unwrap();
    let extras = pm.extras_of(&b.net);
    let hh = extras
        .iter()
        .find(|x| x.name.as_deref() == Some(&b"HH_OFFSET"[..]))
        .unwrap();
    assert_eq!(hh.value, Some(ExtraValue::Float(8.5f32.to_bits())));
    let sdta = extras
        .iter()
        .find(|x| x.name.as_deref() == Some(&b"SDTA"[..]))
        .unwrap();
    let Some(ExtraValue::Str(written)) = &sdta.value else {
        panic!("{sdta:?}")
    };
    assert_eq!(sdta_npc_z(written), Some(8.5));
    let m = h.state_mut();
    assert!(m.undo_edit());
    assert!(ops(m).is_empty(), "one undo step");
}

/// A shape with HH_OFFSET: Set edits it in place (a second one is ignored by the game) and adds no SDTA.
#[test]
fn heel_height_edits_an_existing_hh_offset() {
    let mut h = heel_view("A", None);
    assert!(h
        .query_by_label("An earlier shape's heel height wins.")
        .is_none());
    edit_number(&mut h, "Heel height (shape)", "9");
    h.get_by_role_and_label(AkRole::Button, "Set heel height")
        .click();
    h.run_steps(4);
    let got = heel_ops(&h);
    assert!(
        matches!(&got[..], [Op::EditExtra { value: ExtraValue::Float(b), base: ExtraValue::Float(was), .. }]
            if f32::from_bits(*b) == 9.0 && f32::from_bits(*was) == 7.0),
        "{got:?}"
    );
}

/// A shape with no heel data: HH_OFFSET only, or HH_OFFSET and a new SDTA when the box is ticked; the weight-file
/// sibling is named.
#[test]
fn heel_height_on_a_bare_shape_adds_hh_and_an_optional_sdta() {
    let mut h = heel_view("C", Some("meshes/x_1.nif"));
    h.get_by_label("An earlier shape's heel height wins.");
    h.get_by_label("Apply the same value to the other weight file (meshes\\x_1.nif).");
    h.get_by_label("Also write SDTA (OStim and others read it)")
        .click();
    h.run_steps(2);
    edit_number(&mut h, "Heel height (shape)", "6");
    h.get_by_role_and_label(AkRole::Button, "Set heel height")
        .click();
    h.run_steps(4);
    let got = heel_ops(&h);
    assert_eq!(got.len(), 2, "{got:?}");
    let Op::AddExtra {
        kind,
        name,
        value: ExtraValue::Str(s),
        ..
    } = &got[1]
    else {
        panic!("{got:?}")
    };
    assert_eq!(
        (kind.as_str(), name.as_str()),
        ("NiStringExtraData", "SDTA")
    );
    assert_eq!(sdta_npc_z(s), Some(6.0));
}

/// On the root the entry is off, and the root's own SDTA row says the game ignores it there.
#[test]
fn heel_height_is_off_on_the_root_and_root_heel_data_warns() {
    let mut m = direct(scenes::heel_scene());
    select(&mut m, "C");
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    assert!(known_entry_disabled(&mut h, true, "Heel height (RaceMenu)"));
    h.get_by_label("The game ignores heel height here. Put it on a shape.");
}

/// Calculate fills the field from the lowest bind-pose vertex (`heel_z_of`); on a shape with no geometry it says so.
#[test]
fn heel_height_calculate_fills_the_field() {
    let bytes = fixture("TestNifFile_Skinned_SE.nif");
    let mut m = direct(bytes.clone());
    let e = m.edit.as_ref().unwrap();
    let (shape, _) = lit_shape(e);
    let want = heel_z_of(&bytes, shape).expect("a measurable shape");
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    pick_known(&mut h, false, "Heel height (RaceMenu)");
    h.get_by_role_and_label(AkRole::Button, "Calculate").click();
    h.run_steps(3);
    let v = h.get_by_role_and_label(AkRole::SpinButton, "Heel height (shape)");
    assert_eq!(v.accesskit_node().numeric_value(), Some(want as f64));
    let mut h = heel_view("C", None);
    h.get_by_role_and_label(AkRole::Button, "Calculate").click();
    h.run_steps(3);
    h.get_by_label("This shape has no geometry to measure: type the height.");
}

/// The weight-file sibling of a data path: `_0` ↔ `_1` before `.nif`, any case; None for other names.
#[test]
fn weight_sibling_names_the_other_weight_file() {
    assert_eq!(
        weight_sibling_of("meshes/armor/boots_0.nif").as_deref(),
        Some("meshes/armor/boots_1.nif")
    );
    assert_eq!(
        weight_sibling_of("meshes/armor/Boots_1.NIF").as_deref(),
        Some("meshes/armor/Boots_0.NIF")
    );
    assert_eq!(weight_sibling_of("meshes/armor/boots.nif"), None);
    assert_eq!(weight_sibling_of("meshes/armor/boots_10.nif"), None);
}

// ---- T5b review fix round 1 ----

fn heel_field(h: &Harness<'static, MeshesModel>) -> Option<f64> {
    h.get_by_role_and_label(AkRole::SpinButton, "Heel height (shape)")
        .accesskit_node()
        .numeric_value()
}

/// Important 1: after Set and an undo the field shows the restored value, and a typed value or a heel pick never
/// carries to the same block of another session.
#[test]
fn heel_field_follows_undo_and_stays_in_its_session() {
    let mut h = heel_view("A", None);
    edit_number(&mut h, "Heel height (shape)", "9");
    h.get_by_role_and_label(AkRole::Button, "Set heel height")
        .click();
    h.run_steps(4);
    assert_eq!(heel_field(&h), Some(9.0));
    assert!(h.state_mut().undo_edit());
    h.run_steps(4);
    assert_eq!(heel_field(&h), Some(7.0), "the restored HH_OFFSET");
    edit_number(&mut h, "Heel height (shape)", "4");
    // Another session on a file with the same block numbers: no heel pick, no typed 4.
    let m = h.state_mut();
    m.edit = Some(
        NifEdit::open(
            scenes::heel_scene(),
            copy("A", 1, false),
            "meshes/y.nif",
            None,
            None,
            None,
        )
        .unwrap(),
    );
    let a = shape_named(m.edit.as_ref().unwrap(), "A");
    m.select_edit(Selection::Shape(a));
    h.run_steps(4);
    assert_eq!(
        h.get_by_role_and_label(AkRole::ComboBox, "Known extra data (shape)")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("Custom…")
    );
    pick_known(&mut h, false, "Heel height (RaceMenu)");
    assert_eq!(heel_field(&h), Some(7.0));
}

/// Important 2: HH_OFFSET and the SDTA's NPC Z get the same number (2.25, not 2.25 and 2.3).
#[test]
fn heel_hh_and_sdta_get_the_same_value() {
    let mut h = heel_view("B", None);
    edit_number(&mut h, "Heel height (shape)", "2.25");
    h.get_by_role_and_label(AkRole::Button, "Set heel height")
        .click();
    h.run_steps(4);
    let got = heel_ops(&h);
    let (
        Op::AddExtra {
            value: ExtraValue::Float(b),
            ..
        },
        Op::EditExtra {
            value: ExtraValue::Str(s),
            ..
        },
    ) = (&got[0], &got[1])
    else {
        panic!("{got:?}")
    };
    assert_eq!(f32::from_bits(*b), 2.25);
    assert_eq!(sdta_npc_z(s), Some(2.25));
}

/// Minor 5: an SDTA whose NPC Z already equals the height is left alone (no reformatting edit).
#[test]
fn heel_leaves_an_sdta_that_already_has_the_height() {
    let mut h = heel_view("B", None);
    assert_eq!(heel_field(&h), Some(5.0));
    h.get_by_role_and_label(AkRole::Button, "Set heel height")
        .click();
    h.run_steps(4);
    let got = heel_ops(&h);
    assert!(matches!(&got[..], [Op::AddExtra { .. }]), "{got:?}");
}

/// Minors 1 and 6: the "no geometry" note stays in its session; a negative height says it lowers the actor.
#[test]
fn heel_notes_for_no_geometry_and_a_negative_height() {
    let mut h = heel_view("C", None);
    h.get_by_role_and_label(AkRole::Button, "Calculate").click();
    h.run_steps(3);
    h.get_by_label("This shape has no geometry to measure: type the height.");
    edit_number(&mut h, "Heel height (shape)", "-1");
    h.get_by_label("A negative height lowers the actor.");
    let m = h.state_mut();
    m.edit = Some(
        NifEdit::open(
            scenes::heel_scene(),
            copy("A", 1, false),
            "meshes/y.nif",
            None,
            None,
            None,
        )
        .unwrap(),
    );
    let c = shape_named(m.edit.as_ref().unwrap(), "C");
    m.select_edit(Selection::Shape(c));
    h.run_steps(4);
    pick_known(&mut h, false, "Heel height (RaceMenu)");
    assert!(h
        .query_by_label("This shape has no geometry to measure: type the height.")
        .is_none());
}

/// Minor 3: an HH_OFFSET the editor cannot set (another type) blocks Set with a note instead of adding a second one.
#[test]
fn heel_refuses_an_hh_offset_of_another_type() {
    let mut m = direct(scenes::heel_scene());
    let c = select(&mut m, "C");
    let at = nif::edit::anchor_shape(&m.edit.as_ref().unwrap().model, c);
    m.edit_push(
        vec![Op::AddExtra {
            at,
            kind: "NiStringExtraData".into(),
            name: "HH_OFFSET".into(),
            value: ExtraValue::Str("7".into()),
        }],
        None,
    );
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    pick_known(&mut h, false, "Heel height (RaceMenu)");
    h.get_by_label(HEEL_HH_UNSET_TEXT);
    assert!(h
        .get_by_role_and_label(AkRole::Button, "Set heel height")
        .accesskit_node()
        .is_disabled());
}

/// The note for an HH_OFFSET that is not a readable float.
const HEEL_HH_UNSET_TEXT: &str =
    "This shape's HH_OFFSET is not a number the editor can set: remove that row first.";

/// T5b re-review gap: the heel row's "earlier shape" note counts only shapes the root reaches. Worn's own HH_OFFSET
/// is removed first; the only earlier heel data is then on the unlinked "Orphan" shape, so no note.
#[test]
fn heel_row_ignores_an_earlier_orphan_shape() {
    let mut m = direct(scenes::heel_orphan_scene());
    let worn = select(&mut m, "Worn");
    let at = Anchor {
        block: 4,
        kind: "NiFloatExtraData".into(),
        shape: Some("Worn".into()),
        role: Role::Extra {
            on_root: false,
            name: "HH_OFFSET".into(),
            kind: "NiFloatExtraData".into(),
            nth: 0,
        },
    };
    m.edit_push(vec![Op::RemoveExtra { at }], None);
    let e = m.edit.as_ref().unwrap();
    assert!(
        e.model
            .extras_of(&e.model.shape(worn).unwrap().net)
            .is_empty(),
        "{:?}",
        e.outcomes
    );
    let mut h = view(m);
    h.run_steps(2);
    tab(&mut h, "Extra data");
    pick_known(&mut h, false, "Heel height (RaceMenu)");
    assert!(h
        .query_by_label("An earlier shape's heel height wins.")
        .is_none());
}

// ---- Meshes UI T6: panel orientation (Note CZ21) ----

/// The panel names what the tabs act on, under the tab strip: the selected shape and its type, or the root.
#[test]
fn the_panel_says_which_shape_it_edits() {
    let mut m = direct(ctrl_scene(0x82));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    let line = h.get_by_label("Editing: S").rect();
    let tabs = h.get_by_label("Extra data tab").rect();
    assert!(
        line.min.y >= tabs.max.y,
        "under the tab strip: {line:?} {tabs:?}"
    );
    h.state_mut().select_edit(Selection::Root);
    h.run_steps(2);
    h.get_by_label("Editing: Root");
}

/// The Shader tab puts the texture slots first, and the two shader-flag lists start closed.
#[test]
fn shader_tab_shows_slots_first_and_flags_closed() {
    let mut m = direct(scenes::shared_alpha_and_set());
    select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    let slot = h
        .get_by_role_and_label(AkRole::TextInput, "Diffuse path (slot 1)")
        .rect();
    let ty = h
        .get_by_role_and_label(AkRole::ComboBox, "Shader type")
        .rect();
    assert!(slot.max.y <= ty.min.y, "slots first: {slot:?} {ty:?}");
    assert!(
        h.query_by_label("Specular").is_none(),
        "the first flag list starts closed"
    );
    h.get_by_label_contains("Shader flags 1 (0x").click();
    h.run_steps(3);
    h.get_by_label("Specular");
}

/// Meshes UI T6: opens the Shader tab's two shader-flag lists (closed by default). T6 review Minor 4: a list
/// already open (its first flag is drawn) is left open.
fn open_flags(h: &mut Harness<'static, MeshesModel>) {
    use nif::material::{SLSF1_NAMES, SLSF2_NAMES};
    for (flags, first) in [
        ("Shader flags 1 (0x", SLSF1_NAMES[0]),
        ("Shader flags 2 (0x", SLSF2_NAMES[0]),
    ] {
        if h.query_by_role_and_label(AkRole::CheckBox, first).is_some() {
            continue;
        }
        h.get_by_label_contains(flags).scroll_to_me();
        h.run_steps(12);
        h.get_by_label_contains(flags).click();
        h.run_steps(3);
    }
}

// ---- Meshes UI T7: rule fixes (Note CZ22) ----

/// The app in the Meshes view at `w` × `hgt` with x.nif's edit open on its first lit shape; `gpu` renders with wgpu.
fn app_edit(w: f32, hgt: f32, gpu: bool) -> (tempfile::TempDir, AppH) {
    use sdc_gui::app::SdcApp;
    app_data();
    let d = files(false);
    let model = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        support::session(),
    );
    let mut model = model;
    // Note GD5: the app hands the chosen export folder to the meshes each frame
    model.set_export_folder(d.path().join("mods").join(EDIT_MOD));
    let mut app = SdcApp::new(model);
    app.meshes.procs = sdc_gui::model::meshes::no_procs;
    app.meshes.store_path = Some(d.path().join("scan.db"));
    scan_and_select(&mut app.meshes, d.path());
    app.meshes.open_edit();
    let (shape, _) = lit_shape(app.meshes.edit.as_ref().unwrap());
    app.meshes.select_edit(Selection::Shape(shape));
    let mut frame = eframe::Frame::_new_kittest();
    let b = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(w, hgt));
    let b = if gpu { b.wgpu() } else { b };
    let mut h = b.build_ui_state(
        move |ui, app: &mut SdcApp| eframe::App::ui(app, ui, &mut frame),
        app,
    );
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(6);
    (d, h)
}

fn panel_rect(h: &AppH, id: &str) -> egui::Rect {
    support::panel(&h.ctx, id)
}

/// T7: at 1100 px with an edit open the left column gives way, so the 3D view keeps its 240 px minimum.
#[test]
fn the_3d_view_keeps_its_minimum_at_1100_with_an_edit_open() {
    let (_d, h) = app_edit(1100.0, 800.0, false);
    let (tree, edit) = (panel_rect(&h, "meshes-tree"), panel_rect(&h, "meshes-edit"));
    let frame3d = h
        .get_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
        .rect();
    assert!(
        frame3d.min.x >= tree.max.x && frame3d.max.x <= edit.min.x,
        "{tree:?} {frame3d:?} {edit:?}"
    );
    assert!(
        frame3d.width() >= 240.0 - 1.0,
        "3D view {frame3d:?} at 1100 px"
    );
    // T7 review Minor 1 (controller ruling): the column defaults to ~420 px and is capped near 40% of the width, so
    // the 3D view sits above its minimum at 1100 and gets the slack at 1280.
    assert!(frame3d.width() > 260.0, "3D view {frame3d:?} at 1100 px");
    assert!(tree.width() <= 0.4 * 1100.0 + 1.0, "tree {tree:?}");
    let (_d, h) = app_edit(1280.0, 800.0, false);
    let frame3d = h
        .get_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
        .rect();
    assert!(frame3d.width() > 380.0, "3D view {frame3d:?} at 1280 px");
}

/// T5 open item, checked in T7: the Known combo with the longest entry picked stays inside the edit panel at 1100 px.
#[test]
fn the_known_combo_fits_the_edit_panel_at_1100() {
    let (_d, mut h) = app_edit(1100.0, 800.0, false);
    h.get_by_label("Extra data tab").click();
    h.run_steps(4);
    h.get_by_role_and_label(AkRole::ComboBox, "Known extra data")
        .scroll_to_me();
    h.run_steps(12);
    h.get_by_role_and_label(AkRole::ComboBox, "Known extra data")
        .click();
    h.run_steps(4);
    h.get_by_role_and_label(AkRole::Button, "HDT Skinned Mesh Physics Object")
        .click();
    h.run_steps(4);
    let edit = panel_rect(&h, "meshes-edit");
    let combo = h
        .get_by_role_and_label(AkRole::ComboBox, "Known extra data")
        .rect();
    assert!(
        combo.max.x <= edit.max.x + 0.5,
        "combo {combo:?} past the panel {edit:?}"
    );
}

/// T7: the edit tabs are named as tabs, distinct from the fields and headings with the same words.
#[test]
fn the_edit_tabs_are_named_as_tabs() {
    let mut h = view(direct(ctrl_scene(0x82)));
    h.run_steps(2);
    for t in [
        "Shader tab",
        "Alpha tab",
        "Controllers tab",
        "Extra data tab",
    ] {
        h.get_by_label(t);
    }
}

/// T7: a repeated fix button is named after its warning; Take source / Keep mine after their edit.
#[test]
fn repeated_fix_and_conflict_buttons_have_unique_names() {
    let mut m = direct(typed(0, 1 << 21));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_role_and_label(
        AkRole::Button,
        &format!("Clear the flag: {SKIN_TINT} (Shader flags 1)"),
    );
    // T7 review Minor 5: two fix buttons on one tab have two different names.
    let mut m = direct(typed(0, (1 << 21) | (1 << 10)));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    let names: Vec<String> = h
        .query_all_by_role(AkRole::Button)
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| l.starts_with("Clear the flag: "))
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_ne!(names[0], names[1]);
    // A slot path outside Data: its "Not relative to Data" warning carries a fix.
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let e = m.edit.as_ref().unwrap();
    let set = e.model.lighting[&e.model.shape(a).unwrap().shader.unwrap()]
        .texture_set
        .unwrap();
    let base = String::from_utf8_lossy(&e.model.texsets[&set].raw.slots[0]).into_owned();
    let at = nif::edit::anchor_shape(&e.model, a);
    m.edit_push(
        vec![Op::SetTexturePath {
            at,
            slot: 0,
            path: r"C:\Game\Data\textures\a.dds".into(),
            base,
        }],
        None,
    );
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::Button, "Fix slot 1: Not relative to Data");
    // A conflict: the source's own glossiness changes on disk under the edit.
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let cur = nif::model::read_model(&e.source).unwrap().lighting[&shader]
        .lighting
        .params
        .glossiness;
    let theirs = nif::edit::apply(
        &e.source,
        &[Op::SetField {
            at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
            field: Field::Glossiness,
            value: Value::F32(7.0f32.to_bits()),
            base: Value::F32(cur.to_bits()),
        }],
    )
    .unwrap()
    .bytes;
    std::fs::write(d.path().join("mods/A/meshes/x.nif"), &theirs).unwrap();
    let _ = export(&mut m);
    assert!(m.edit.as_ref().unwrap().doc.has_conflicts());
    let mut h = view(m);
    h.run_steps(3);
    h.get(
        egui_kittest::kittest::By::new()
            .role(AkRole::Button)
            .label_contains("Take source 1: "),
    );
    h.get(
        egui_kittest::kittest::By::new()
            .role(AkRole::Button)
            .label_contains("Keep mine 1: "),
    );
}

/// T6 review Minor 3: the Editing line for an unnamed shape and for a selection that is not in the file.
#[test]
fn the_editing_line_names_unnamed_and_missing_shapes() {
    let mut m = direct(scenes::managed_clip_and_bare_shape());
    m.select_edit(Selection::Shape(12));
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_label("Editing: (unnamed)");
    h.state_mut().select_edit(Selection::Shape(999));
    h.run_steps(2);
    h.get_by_label("Editing: block 999 (not in this NIF)");
}

/// T7 screenshots (GPU, run with the render_ gate): the Meshes page with an edit open at 1100, 1280 and 1600 px, saved
/// to %TEMP% (never the repo) for the report.
#[test]
#[ignore = "manual: writes screenshots to %TEMP% for a person to look at (needs a GPU)"]
fn render_meshes_page_with_an_edit_at_three_widths() {
    for w in [1100.0f32, 1280.0, 1600.0] {
        let (_d, mut h) = app_edit(w, 900.0, true);
        h.run_steps(6);
        let img = h.render().expect("render");
        let out = std::env::temp_dir().join(format!("tessalith-meshes-edit-{w}.png"));
        img.save(&out).expect("save png");
        println!("screenshot: {}", out.display());
    }
}

// ---- Meshes UI T8: the Controllers line outside Edit (Note CZ25) ----

/// Steps the view until `label` shows (the controller summary is read off the UI thread), at most ~5 s.
fn wait_for_label(h: &mut Harness<'static, MeshesModel>, label: &str) -> bool {
    for _ in 0..100 {
        h.run_steps(1);
        if h.query_by_label(label).is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// T8: a selected NIF's cards show their Controllers line without Edit, read from the file once.
#[test]
fn cards_show_controllers_without_edit() {
    let bytes = ctrl_scene(0x82);
    let d = files_pair(&bytes, &bytes);
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    m.shapes_col = true;
    let mut h = view(m);
    assert!(
        wait_for_label(&mut h, "2: Emissive multiple, U offset"),
        "no Controllers line outside Edit"
    );
    assert!(h.state().edit.is_none());
}

/// T8: a NIF whose file cannot be read any more (gone since the scan) still shows its cards, with no Controllers line
/// and no error.
#[test]
fn cards_stay_when_the_controller_read_fails() {
    let bytes = ctrl_scene(0x82);
    let d = files_pair(&bytes, &bytes);
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    // The scan reads the good bytes; both copies then turn into junk before the NIF is selected (and read again).
    m.activate_with(None);
    m.use_instance(d.path().to_path_buf(), "Default".into());
    m.request_scan();
    assert!(m.take_request());
    m.start();
    let t = Instant::now();
    m.poll();
    while m.scanning() {
        assert!(t.elapsed() < Duration::from_secs(60), "scan did not end");
        std::thread::sleep(Duration::from_millis(10));
        m.poll();
    }
    for rel in ["mods/A/meshes/x.nif", "mods/PGP/meshes/x.nif"] {
        std::fs::write(d.path().join(rel), b"not a nif").unwrap();
    }
    let a = m.mods.iter().find(|r| r.name == "A").unwrap().id;
    m.select_mod(a);
    let c = m.nifs[0].copy_id;
    m.select_nif(c);
    assert!(!m.shapes.is_empty(), "the cards come from the scan");
    m.shapes_col = true;
    let mut h = view(m);
    for _ in 0..20 {
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(25));
    }
    h.get_by_label_contains("Select shape");
    assert!(h.query_by_label("Controllers:").is_none());
    assert_eq!(h.state().error, None);
}

// ---- Meshes UI final-review fixes (Note CZ24) ----

/// Final review Minor 1: the flag lists' open state belongs to one session, so a second NIF whose shader has the
/// same block number still opens a list with a warning.
#[test]
fn a_flag_warning_opens_its_list_in_the_next_session() {
    let mut m = direct(typed(0, 0));
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(2);
    assert!(h.query_by_label("Specular").is_none(), "closed, no warning");
    let m = h.state_mut();
    m.edit = Some(
        NifEdit::open(
            typed(0, 1 << 21),
            copy("A", 1, false),
            "meshes/y.nif",
            None,
            None,
            None,
        )
        .unwrap(),
    );
    let s = shape_named(m.edit.as_ref().unwrap(), "S");
    m.select_edit(Selection::Shape(s));
    h.run_steps(3);
    h.get(
        egui_kittest::kittest::By::new()
            .role(AkRole::Button)
            .label_contains("Clear the flag: "),
    );
}

/// Final review Minor 2: a Root pick inside Edit is where the next Edit opens.
#[test]
fn a_root_pick_inside_edit_carries_to_the_next_edit() {
    let (_d, mut m) = session(false);
    m.open_edit();
    let shape = lit_shape(m.edit.as_ref().unwrap()).0;
    m.select_edit(Selection::Shape(shape));
    m.shapes_col = true;
    let mut h = view(m);
    h.run_steps(4);
    let name = h
        .state()
        .edit
        .as_ref()
        .unwrap()
        .model
        .shape(shape)
        .unwrap()
        .name
        .clone();
    let tail = format!(" {}", name.unwrap());
    h.query_all_by_role(AkRole::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Select shape") && l.ends_with(&tail))
        })
        .unwrap()
        .click();
    h.run_steps(3);
    h.get_by_label("Root").click();
    h.run_steps(3);
    let m = h.state_mut();
    m.close_edit();
    m.open_edit();
    assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Root);
}

/// Final review Minor 8: closing Edit puts the column back where it was (Mods and meshes).
#[test]
fn closing_edit_restores_the_mods_and_meshes_column() {
    let (_d, mut m) = session(false);
    m.shapes_col = false;
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label("Edit").click();
    h.run_steps(4);
    assert!(h.state().shapes_col, "Shapes while editing");
    h.get_by_label("Edit").click();
    h.run_steps(4);
    assert!(h.state().edit.is_none());
    assert!(!h.state().shapes_col, "back on Mods and meshes");
}

/// Note GB3: `ExtraValue::Str` holds an `Arc<str>`, which is written to the edit document as the plain string it
/// was when it held a `String`, and read back as one.
#[test]
fn string_extra_value_keeps_its_document_shape() {
    use nif::extra::ExtraValue;
    let mut d = doc();
    d.ops.push(DocOp {
        op: Op::EditExtra {
            at: Anchor {
                block: 4,
                kind: "NiStringExtraData".into(),
                shape: None,
                role: Role::Extra {
                    on_root: true,
                    name: "SDTA".into(),
                    kind: "NiStringExtraData".into(),
                    nth: 0,
                },
            },
            value: ExtraValue::Str("[1, 2]".into()),
            base: ExtraValue::Str("".into()),
        },
        status: OpStatus::Applied,
    });
    let t = d.to_text();
    assert!(t.contains("\nStr = \"[1, 2]\"\n"), "{t}");
    assert!(t.contains("\nStr = \"\"\n"), "{t}");
    assert_eq!(EditDoc::from_text(&t).unwrap(), d);
}

// ---- Note GD (DECISIONS review fixes, NIF team) ----

/// GD7: "In game (simulated)" says what it simulates, from the one const: on hover and as the first line under it.
#[test]
fn in_game_label_reads_simulated_as() {
    assert_eq!(
        pgpsim::SIMULATED_AS,
        "Simulated as PGPatcher 2.3.1, slot 5 as 2.5.0: loose JSON only, no modrules priority, read at the last scan"
    );
    let (_d, mut m) = pg_session();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label("In game").click();
    h.run_steps(4);
    wait_pg(h.state_mut());
    h.run_steps(4);
    h.get_by_label(pgpsim::SIMULATED_AS);
    h.get_by_label("In game").hover();
    h.run_steps(30);
    assert_eq!(
        h.query_all_by_label(pgpsim::SIMULATED_AS).count(),
        2,
        "the line and the hover"
    );
}

/// GD4: the shared Undo / Redo name the NIF step they act on (CI23's target, now visible).
#[test]
fn undo_target_carries_the_label() {
    let (_d, mut m) = session(false);
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let t = e.model.lighting[&shader].lighting.shader_type;
    let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetField {
            at,
            field: Field::ShaderType,
            value: Value::U32(if t == 1 { 0 } else { 1 }),
            base: Value::U32(t),
        }],
        None,
    );
    let mut h = view(m);
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(4);
    let u = sdc_gui::ui::meshes::undo_target(&h.ctx).expect("the NIF history");
    assert!(u.can_undo && !u.can_redo);
    assert_eq!(u.undo_label.as_deref(), Some("Set shader type"));
    assert_eq!(u.redo_label, None);
    h.state_mut().undo_edit();
    h.run_steps(4);
    let u = sdc_gui::ui::meshes::undo_target(&h.ctx).unwrap();
    assert!(!u.can_undo && u.can_redo);
    assert_eq!(u.undo_label, None);
    assert_eq!(u.redo_label.as_deref(), Some("Set shader type"));
}

/// GD6 (CM27): a PBR material whose slot 5 (RMAOS) is empty renders fully metallic in game: an amber slot warning
/// (an item-1 row), never blocking.
#[test]
fn empty_rmaos_slot_is_a_row() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let a = select(&mut m, "A");
    let rmaos = |m: &MeshesModel| {
        m.edit
            .as_ref()
            .unwrap()
            .warnings
            .iter()
            .filter(|w| w.text == nif::edit::validate::EMPTY_RMAOS)
            .map(|w| (w.level, w.target.clone()))
            .collect::<Vec<_>>()
    };
    assert!(rmaos(&m).is_empty(), "not PBR: no warning");
    let mut h = view(m);
    h.run_steps(2);
    set_slsf2(&mut h, a, 1 << 23);
    // The set has one slot: the warning shows under the Shader tab's slot rows.
    h.get_by_label(nif::edit::validate::EMPTY_RMAOS);
    let e = h.state().edit.as_ref().unwrap();
    let set = e.model.lighting[&e.model.shape(a).unwrap().shader.unwrap()]
        .texture_set
        .unwrap();
    assert_eq!(
        rmaos(h.state()),
        [(
            nif::edit::validate::Level::Warn,
            Target::Slot { set, slot: 5 }
        )]
    );
    assert_eq!(
        nif::edit::validate::EMPTY_RMAOS,
        "Slot 6 (RMAOS) is empty: in game the mesh renders fully metallic"
    );
    // GD1: the worklist row; the slot is not a `Field`, so the row names it and has no field.
    use sdc_gui::model::meshes::{NifLevel, NifTab};
    let rows: Vec<_> = h
        .state()
        .nif_problems()
        .iter()
        .filter(|p| p.text == nif::edit::validate::EMPTY_RMAOS)
        .map(|p| (p.level, p.tab, p.field))
        .collect();
    assert_eq!(rows, [(NifLevel::Warning, NifTab::Shader, None)]);
}

/// Note GD16: a trailer op's row names the field of the shader type in effect when it applied: edit Env map scale,
/// then change the type to Skin Tint, and the earlier op still reads "Env map scale".
#[test]
fn a_trailer_op_keeps_its_type_name_after_a_type_change() {
    let mut t = direct(scenes::lsp_shape(1, &[1.0]));
    let sh = select(&mut t, "S");
    let at =
        nif::edit::anchor_role(&t.edit.as_ref().unwrap().model, Some(sh), Role::Shader).unwrap();
    t.edit_push(
        vec![Op::SetField {
            at: at.clone(),
            field: Field::Trailer(0),
            value: Value::F32(2f32.to_bits()),
            base: Value::F32(1f32.to_bits()),
        }],
        None,
    );
    t.edit_push(
        vec![Op::SetField {
            at,
            field: Field::ShaderType,
            value: Value::U32(5),
            base: Value::U32(1),
        }],
        None,
    );
    let mut h = view(t);
    h.run_steps(3);
    h.get_by_label("Pending edits (2)").click();
    h.run_steps(3);
    h.get(row("S: Env map scale"));
    assert!(h.query(row("S: Skin tint R")).is_none());
}

/// Note GD22: after a source update a type change can conflict and leave the type as it is; a later trailer op is
/// named by the type really in effect, not by the failed change's.
#[test]
fn a_trailer_op_after_a_conflicting_type_change_is_named_by_the_real_type() {
    let mut t = direct(scenes::lsp_shape(1, &[1.0]));
    let sh = select(&mut t, "S");
    let at =
        nif::edit::anchor_role(&t.edit.as_ref().unwrap().model, Some(sh), Role::Shader).unwrap();
    t.edit_push(
        vec![Op::SetField {
            at: at.clone(),
            field: Field::ShaderType,
            value: Value::U32(5),
            base: Value::U32(1),
        }],
        None,
    );
    t.edit_push(
        vec![Op::SetField {
            at,
            field: Field::Trailer(0),
            value: Value::F32(0.5f32.to_bits()),
            base: Value::F32(0f32.to_bits()),
        }],
        None,
    );
    assert_eq!(t.edit.as_ref().unwrap().op_label_at(1), "S: Skin tint R");
    // the source is now Hair tint: the change from Env map (base 1) conflicts and the type stays 6
    t.edit_with(|e| {
        e.reload_source(scenes::lsp_shape(6, &[0.1, 0.2, 0.3]))
            .unwrap()
    });
    let e = t.edit.as_ref().unwrap();
    assert!(
        matches!(e.outcomes[0], nif::edit::Outcome::Conflict(_)),
        "{:?}",
        e.outcomes
    );
    assert_eq!(e.op_label_at(1), "S: Hair tint R");
}

/// Note GD15: two texture sets with an empty RMAOS are two worklist rows; only repeats of one target merge.
#[test]
fn two_sets_with_empty_rmaos_are_two_rows() {
    let mut m = direct(scenes::shared_alpha_and_set());
    let (a, b) = (select(&mut m, "A"), select(&mut m, "B"));
    let set_of = |m: &MeshesModel, s: u32| {
        let e = m.edit.as_ref().unwrap();
        e.model.lighting[&e.model.shape(s).unwrap().shader.unwrap()]
            .texture_set
            .unwrap()
    };
    for s in [a, b] {
        let e = m.edit.as_ref().unwrap();
        let at = nif::edit::anchor_role(&e.model, Some(s), Role::Shader).unwrap();
        let shader = e.model.shape(s).unwrap().shader.unwrap();
        let base = e.model.lighting[&shader].lighting.slsf2;
        let op = Op::SetBits {
            at,
            field: Field::Slsf2,
            mask: 1 << 23,
            value: 1 << 23,
            base,
        };
        m.edit_push(vec![op], None);
    }
    let rows = |m: &MeshesModel| {
        m.nif_problems()
            .iter()
            .filter(|p| p.text == nif::edit::validate::EMPTY_RMAOS)
            .count()
    };
    assert_eq!(rows(&m), 1, "one shared set: one row");
    // A path edit on B copies the shared set for B: two sets, each with its own empty slot 5.
    let e = m.edit.as_ref().unwrap();
    let base = String::from_utf8_lossy(&e.model.texsets[&set_of(&m, b)].raw.slots[0]).into_owned();
    let at = nif::edit::anchor_shape(&e.model, b);
    m.edit_push(
        vec![Op::SetTexturePath {
            at,
            slot: 0,
            path: "textures\\b.dds".into(),
            base,
        }],
        None,
    );
    assert_ne!(set_of(&m, a), set_of(&m, b), "B has its own set");
    assert_eq!(rows(&m), 2);
}

/// GD1: every warning and blocker of the open NIF edit is one worklist entry; the idle and no-folder reasons are not.
#[test]
fn nif_warnings_are_problems() {
    use nif::edit::Owner;
    use sdc_gui::model::meshes::{NifLevel, NifProblem, NifTab};
    // A read-only session (NO_EXPORT_FOLDER) and an untouched one (NO_EDITS) list nothing.
    let mut m = direct(scenes::shader_ctrl(false));
    assert!(m.nif_problems().is_empty(), "{:?}", m.nif_problems());
    let (_d, mut s) = session(false);
    s.open_edit();
    assert_eq!(s.edit.as_ref().unwrap().blocked.as_deref(), Some(NO_EDITS));
    assert!(s.nif_problems().iter().all(|p| p.level != NifLevel::Blocks));
    let idle = s.nif_problems();
    assert!(
        std::sync::Arc::ptr_eq(&idle, &s.nif_problems()),
        "cached on the edit's state (rule 9.1)"
    );

    // One controller warning (Warn) and one validation error that is also a blocker (Error, ALWAYS_BLOCK).
    let sh = select(&mut m, "S");
    let e = m.edit.as_ref().unwrap();
    let shader = e.model.shape(sh).unwrap().shader.unwrap();
    let lt = e.model.lighting[&shader].lighting.clone();
    let ctrl_at = nif::edit::anchor_role(
        &e.model,
        Some(sh),
        Role::Ctrl {
            owner: Owner::Shader,
            class: "BSLightingShaderPropertyFloatController".into(),
            var: Some(11),
            nth: 0,
        },
    )
    .unwrap();
    let ctrl = ctrl_at.block;
    let freq = e.model.ctrls[&ctrl].frequency;
    let shader_at = nif::edit::anchor_role(&e.model, Some(sh), Role::Shader).unwrap();
    m.edit_push(
        vec![
            Op::SetField {
                at: ctrl_at,
                field: Field::Frequency,
                value: Value::F32(0f32.to_bits()),
                base: Value::F32(freq.to_bits()),
            },
            Op::SetBits {
                at: shader_at,
                field: Field::Slsf1,
                mask: 1 << 21,
                value: 1 << 21,
                base: lt.slsf1,
            },
        ],
        None,
    );
    let p = m.nif_problems();
    let path = "meshes/x.nif".to_string();
    assert_eq!(
        *p,
        [
            NifProblem {
                level: NifLevel::Blocks,
                path: path.clone(),
                text: nif::edit::validate::SKIN_TINT_TYPE.into(),
                tab: NifTab::Shader,
                field: Some(Field::Slsf1),
                shape: None,
                target: Some(Target::Field {
                    block: shader,
                    field: Field::Slsf1
                }),
                several: false,
            },
            NifProblem {
                level: NifLevel::Warning,
                path,
                text: "Frequency ≤ 0 freezes the controller".into(),
                tab: NifTab::Controllers,
                field: Some(Field::Frequency),
                shape: None,
                target: Some(Target::Field {
                    block: ctrl,
                    field: Field::Frequency
                }),
                several: false,
            },
        ],
        "one row each, the blocker once"
    );

    // A trailer op's row names the field from the shader type it applies to.
    let mut t = direct(scenes::lsp_shape(1, &[1.0]));
    let sh = select(&mut t, "S");
    let at =
        nif::edit::anchor_role(&t.edit.as_ref().unwrap().model, Some(sh), Role::Shader).unwrap();
    t.edit_push(
        vec![Op::SetField {
            at,
            field: Field::Trailer(0),
            value: Value::F32(2f32.to_bits()),
            base: Value::F32(5f32.to_bits()), // not the file's 1.0: a conflict
        }],
        None,
    );
    let p = t.nif_problems();
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].level, NifLevel::Blocks);
    assert!(
        p[0].text
            .starts_with("S: Env map scale: changed in the source"),
        "{}",
        p[0].text
    );
    assert_eq!(
        (p[0].tab, p[0].field),
        (NifTab::Shader, Some(Field::Trailer(0)))
    );

    // The worklist's fix: the row's tab and field. A lit shape is selected, so the Shader tab would show "Shader type".
    let (shape, _) = lit_shape(s.edit.as_ref().unwrap());
    s.select_edit(Selection::Shape(shape));
    s.show_nif_tab(
        "meshes/x.nif",
        NifTab::Alpha,
        Some(Field::AlphaThreshold),
        None,
    );
    assert_eq!(
        s.nif_tab,
        Some((NifTab::Alpha, Some(Field::AlphaThreshold)))
    );
    let mut h = view(s);
    h.run_steps(4);
    assert!(h.state().nif_tab.is_none(), "the panel took the request");
    assert!(
        h.query_by_label("Texture slots").is_none() && h.query_by_label("Shader type").is_none(),
        "the Alpha tab shows, not the Shader tab"
    );
}

/// Note GD14: a worklist fix focuses its field whatever widget draws it: the Alpha threshold slider, the shader type
/// combo, a flag list (opened for it) and a colour's first channel.
#[test]
fn show_nif_tab_focuses_each_field_kind() {
    use sdc_gui::model::meshes::NifTab;
    let mut s = direct(scenes::shared_alpha_and_set());
    let (shape, _) = lit_shape(s.edit.as_ref().unwrap());
    s.select_edit(Selection::Shape(shape));
    let mut h = view(s);
    h.run_steps(3);
    for (tab, field, role, label) in [
        (
            NifTab::Alpha,
            Field::AlphaThreshold,
            AkRole::Slider,
            "Threshold",
        ),
        (
            NifTab::Shader,
            Field::ShaderType,
            AkRole::ComboBox,
            "Shader type",
        ),
        (NifTab::Shader, Field::Slsf1, AkRole::CheckBox, "Specular"),
        (
            NifTab::Shader,
            Field::EmissiveColor(0),
            AkRole::SpinButton,
            "Emissive colour R",
        ),
    ] {
        h.state_mut()
            .show_nif_tab("meshes/x.nif", tab, Some(field), None);
        h.run_steps(4);
        let n = h.get_by_role_and_label(role, label);
        assert!(
            n.accesskit_node().is_focused(),
            "{field:?}: {label} has the focus"
        );
    }
}

/// GD1: the Problems list's fix sets `AppModel::nif_tab_request`; the app switches to the Meshes view and opens the tab.
#[test]
fn nif_tab_request_switches_to_the_meshes_view() {
    use sdc_gui::model::meshes::NifTab;
    let (_d, mut h) = app_edit(1400.0, 900.0, false);
    sdc_gui::ui::header::set_meshes_view(&h.ctx, false);
    h.run_steps(4);
    h.state_mut().model.nif_tab_request = Some(("meshes/x.nif".into(), NifTab::Alpha, None, None));
    h.run_steps(6);
    assert!(sdc_gui::ui::header::meshes_view_active(&h.ctx));
    assert!(h.state().model.nif_tab_request.is_none());
    assert!(h.state().meshes.nif_tab.is_none(), "the panel took it");
    assert!(
        h.query_by_label("Texture slots").is_none() && h.query_by_label("Shader type").is_none()
    );
}

// ---- Note GD2: Export NIF is a Review row ----

/// The one Review row (today only the open edit has one).
fn review_row(m: &MeshesModel) -> sdc_gui::model::meshes::NifReviewRow {
    let rows = m.nif_review_rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows.into_iter().next().unwrap()
}

fn sha(b: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(b).into()
}

/// Note GD17: SHA-256 of `meshes\x.nif` as the footer's Export NIF wrote it at c42c2454, for
/// `export_session` plus `add_then_remove_ctrl(.., true)` (log: `r1-golden-capture-c42c2454.txt` in the ledger).
const EXPORT_GOLDEN_SHA256: &str =
    "30da078ae7184525c8427204a3e0bd133f86409533e1645329680a91032b89ac";

#[test]
fn nif_review_rows_list_the_pending_edit() {
    use sdc_gui::model::meshes::NifReviewRow;
    let (d, mut m) = export_session();
    m.open_edit();
    assert!(m.nif_review_rows().is_empty(), "no edits, no row");
    add_then_remove_ctrl(&mut m, true);
    let e = m.edit.as_ref().unwrap();
    let n = nif::header::Header::parse(&e.source).unwrap().sizes.len() as u32;
    let blocks = |b: &[u8]| nif::header::Header::parse(b).unwrap().sizes.len();
    let out = nif::edit::compact(&e.patched, n).unwrap();
    let dropped = blocks(&e.patched) - blocks(&out);
    assert!(dropped >= 2, "{dropped}");
    assert_eq!(
        review_row(&m),
        NifReviewRow {
            draft: autosave(&d),
            draft_unsaved: false,
            kept_backup: None,
            record: nif_doc(&export_root(&d)),
            record_move_aside: None,
            draft_backup: None,
            export_note: None,
            draft_removals: vec![],
            nif_matches: false,
            path: "meshes/x.nif".into(),
            mod_name: EDIT_MOD.into(),
            blocked: None,
            foreign: None,
            answer: None,
            compaction: Some(dropped),
        }
    );
    assert_eq!(m.export_nif_edits(), Ok(1));
    assert_eq!(std::fs::read(exported(&d)).unwrap(), out);
    // Note GD17: the fixed baseline, captured from the footer's export at c42c2454; a change in the shared writer or
    // the compaction changes it
    assert_eq!(
        sha256_hex(&std::fs::read(exported(&d)).unwrap()),
        EXPORT_GOLDEN_SHA256,
        "the Review export writes the footer's bytes"
    );
    assert!(m.nif_review_rows().is_empty(), "exported: nothing pending");
    // after the write: Re-run PGPatcher is a worklist row
    use sdc_gui::model::meshes::NifLevel;
    assert!(m
        .nif_problems()
        .iter()
        .any(|p| p.level == NifLevel::Warning && p.text == RERUN_PGPATCHER));
}

/// Note GD30 (final review M2): a malformed edit document's error names its file, as a read error does.
#[test]
fn a_malformed_edit_document_names_its_file() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("bad.toml");
    std::fs::write(&p, b"not = [toml").unwrap();
    let e = load(&p).unwrap_err();
    assert!(e.starts_with(&format!("{}: ", p.display())), "{e}");
}

/// Note GD30 (final review M3): a block reason no row covers gets its row even when another row already blocks: a
/// refused op and a failed folder change are two rows.
#[test]
fn a_failed_folder_change_is_a_row_beside_a_refused_op() {
    let (d, mut m) = export_session();
    m.open_edit();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    let at =
        nif::edit::anchor_role(&m.edit.as_ref().unwrap().model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetBits {
            at,
            field: Field::ShaderType,
            mask: 1,
            value: 1,
            base: 0,
        }],
        None,
    );
    use sdc_gui::model::meshes::NifLevel;
    // Note GD33: the refused op's own row, never export_block's "1 edit cannot be applied." summary beside it
    let refused = |rows: &[sdc_gui::model::meshes::NifProblem]| {
        rows.iter()
            .filter(|p| p.level == NifLevel::Blocks && p.text.contains("not a bit field"))
            .count()
    };
    let rows = m.nif_problems();
    assert_eq!((rows.len(), refused(&rows)), (1, 1), "{rows:?}");
    let old = d.path().join("mods").join(EDIT_MOD);
    let bad = d.path().join(r"mods\Bad");
    std::fs::create_dir_all(nif_doc(&bad).parent().unwrap()).unwrap();
    std::fs::write(nif_doc(&bad), b"not = [toml").unwrap();
    m.set_nif_export_root(Some(bad.clone()));
    let rows = m.nif_problems();
    let head = format!("could not open the edit document in {}: ", bad.display());
    assert_eq!((rows.len(), refused(&rows)), (2, 1), "{rows:?}");
    assert!(
        rows.iter()
            .any(|p| p.level == NifLevel::Blocks && p.text.starts_with(&head)),
        "{rows:?}"
    );
    m.set_nif_export_root(Some(old));
    let rows = m.nif_problems();
    assert_eq!((rows.len(), refused(&rows)), (1, 1), "{rows:?}");
}

/// Note GD29: a Review answer does not outlive its Review: a folder change, closing the edit or `clear_nif_answers`
/// (Review closed, project changed) drops it, and the row asks again, even for the same bytes.
#[test]
fn a_review_answer_is_dropped_by_a_folder_change_or_a_close() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let junk = |p: &Path| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"junk").unwrap();
    };
    junk(&exported(&d));
    m.set_nif_answer("meshes/x.nif", GuardChoice::Overwrite, sha(b"junk"));
    assert_eq!(review_row(&m).answer, Some(GuardChoice::Overwrite));
    let good = d.path().join(r"mods\Good");
    junk(&good.join(r"meshes\x.nif"));
    m.set_nif_export_root(Some(good.clone()));
    assert_eq!(m.nif_export_root.as_deref(), Some(good.as_path()));
    assert_eq!(review_row(&m).answer, None, "a folder change asks again");
    m.set_nif_answer("meshes/x.nif", GuardChoice::Overwrite, sha(b"junk"));
    m.close_edit();
    m.open_edit();
    assert_eq!(review_row(&m).answer, None, "closing the edit asks again");
    m.set_nif_answer("meshes/x.nif", GuardChoice::Overwrite, sha(b"junk"));
    m.clear_nif_answers();
    assert_eq!(review_row(&m).answer, None);
}

#[test]
fn a_foreign_nif_waits_for_an_answer_on_its_row() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let p = exported(&d);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"junk").unwrap();
    let r = review_row(&m);
    assert_eq!(
        (r.foreign, r.answer, r.blocked),
        (Some(sha(b"junk")), None, None)
    );
    let skipped = |why: &str| Err(format!("NIF edits skipped: meshes/x.nif: {why}"));
    assert_eq!(m.export_nif_edits(), skipped(NIF_UNANSWERED));
    assert_eq!(std::fs::read(&p).unwrap(), b"junk");
    m.set_nif_answer("meshes/x.nif", GuardChoice::KeepTheirs, sha(b"junk"));
    assert_eq!(review_row(&m).answer, Some(GuardChoice::KeepTheirs));
    assert_eq!(m.export_nif_edits(), skipped(NIF_KEPT));
    assert_eq!(std::fs::read(&p).unwrap(), b"junk");
    assert_eq!(review_row(&m).answer, None, "an answer is used once");
    // an Overwrite given for bytes that changed since is not applied
    m.set_nif_answer("meshes/x.nif", GuardChoice::Overwrite, sha(b"junk"));
    std::fs::write(&p, b"junk2").unwrap();
    let r = review_row(&m);
    assert_eq!(r.blocked.as_deref(), Some(NIF_CHANGED_SINCE));
    assert_eq!(r.answer, None);
    assert_eq!(m.export_nif_edits(), skipped(NIF_CHANGED_SINCE));
    assert_eq!(std::fs::read(&p).unwrap(), b"junk2");
    m.set_nif_answer("meshes/x.nif", GuardChoice::Overwrite, sha(b"junk2"));
    assert_eq!(m.export_nif_edits(), Ok(1));
    let e = m.edit.as_ref().unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), *e.patched);
}

/// Note GD2: the block diff the guard dialog showed is the model's `nif_diff`, for the Review row's Diff…; only a row
/// with a foreign file has one.
#[test]
fn a_foreign_nif_row_has_the_block_diff() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(m.nif_diff("meshes/x.nif"), None, "nothing on disk");
    let p = exported(&d);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let source = m.edit.as_ref().unwrap().source.to_vec();
    std::fs::write(&p, &source).unwrap();
    let diff = m
        .nif_diff("meshes/x.nif")
        .expect("a foreign file has a diff");
    assert!(!diff.is_empty(), "the unedited file differs in the edit");
    assert!(!diff[0].contains("does not read as a NIF"), "{diff:?}");
    std::fs::write(&p, b"junk").unwrap();
    let diff = m.nif_diff("meshes/x.nif").unwrap();
    assert!(diff[0].contains("does not read as a NIF"), "{diff:?}");
    assert_eq!(m.nif_diff("meshes/other.nif"), None);
}

/// Note GD18: `show_nif_diff` (Review's Diff…, FC5) opens the edit panel's Diff view with `nif_diff`'s lines; Close
/// shuts it, and the footer's own Diff… opens it again.
#[test]
fn show_nif_diff_opens_the_diff_view() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let p = exported(&d);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, m.edit.as_ref().unwrap().source.to_vec()).unwrap();
    let want = m
        .nif_diff("meshes/x.nif")
        .expect("a foreign file has a diff");
    m.show_nif_diff("meshes/x.nif");
    assert_eq!(m.nif_diff_view, Some(("meshes/x.nif".into(), want.clone())));
    let mut h = view(m);
    h.run_steps(3);
    let shown = |h: &Harness<'static, MeshesModel>| {
        want.iter().all(|l| {
            h.query_all_by_label(&format!("Diff line: {l}"))
                .next()
                .is_some()
        })
    };
    assert!(shown(&h), "every line of nif_diff is in the view");
    h.get_by_role_and_label(AkRole::Button, "Close the diff")
        .click();
    h.run_steps(3);
    assert!(!shown(&h));
    assert_eq!(h.state().nif_diff_view, None);
    h.get_by_role_and_label(AkRole::Button, "Diff…").click();
    h.run_steps(3);
    assert!(shown(&h), "the footer's Diff… opens the same view");
}

#[test]
fn a_blocked_nif_row_is_skipped_by_the_export() {
    let (_d, mut m) = export_session();
    m.set_nif_export_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    let r = review_row(&m);
    assert_eq!(r.blocked.as_deref(), Some(NO_EXPORT_FOLDER));
    assert_eq!(r.mod_name, "");
    assert_eq!(
        m.export_nif_edits(),
        Err(format!(
            "NIF edits skipped: meshes/x.nif: {NO_EXPORT_FOLDER}"
        ))
    );
}

// ---- Note GF: the app wires the NIF edit to Review (app.rs): rows, answers, Export, Diff… and the footer's Review… ----

/// The app in the Meshes view with one pending NIF edit, its export folder the Textures one (`support::opened`).
fn review_app() -> (tempfile::TempDir, tempfile::TempDir, AppH) {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let (d, h) = in_the_meshes_view(model, 1);
    (t, d, h)
}

fn nif_out(h: &AppH) -> (String, std::path::PathBuf, Vec<u8>) {
    let e = h.state().meshes.edit.as_ref().unwrap();
    (e.data_path.clone(), e.export_path.clone(), e.out.to_vec())
}

/// Review's Export as the user does it (its model call), then frames until the run and the NIF export after it end.
fn export_from_review(h: &mut AppH) {
    h.state_mut().model.export_clicked();
    assert!(h.state().model.review.is_some(), "NIF edits open Review");
    h.state_mut().model.export_from_review();
    let start = Instant::now();
    while !(h.state().model.export.summary.is_some() && h.state().model.review.is_none()) {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "{}",
            h.state().model.status_line
        );
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// Whether the window may close: the harness draws only, so eframe's own pass is run here.
fn closes(h: &mut AppH) -> bool {
    use egui::{ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
    let info = ViewportInfo {
        events: vec![ViewportEvent::Close],
        ..Default::default()
    };
    let mut raw = egui::RawInput::default();
    raw.viewports.insert(ViewportId::ROOT, info);
    let (ctx, mut frame) = (h.ctx.clone(), eframe::Frame::_new_kittest());
    let out = ctx.run_logic(&raw, |ctx| {
        eframe::App::logic(h.state_mut(), ctx, &mut frame)
    });
    let sent = out.viewport_commands.get(&ViewportId::ROOT);
    !sent.is_some_and(|c| c.contains(&ViewportCommand::CancelClose))
}

/// Makes both the project's draft and the autosave unwritable; returns the draft's path.
fn block_nif_saves(h: &AppH, app: &std::path::Path) -> std::path::PathBuf {
    let at = draft(h.state().model.root.as_deref().unwrap());
    std::fs::remove_file(&at).unwrap();
    std::fs::create_dir_all(&at).unwrap();
    let autosaves = app.join("nif-edits");
    if autosaves.is_dir() {
        std::fs::remove_dir_all(&autosaves).unwrap();
    }
    std::fs::write(&autosaves, b"a file where the autosave folder goes").unwrap();
    at
}

/// Note RN3: an unsaved preset is asked about after the NIF edit, so it is not dropped for a window that stays.
#[test]
fn the_preset_question_comes_after_the_nif_question() {
    use sdc_gui::model::Dialog;
    let (_t, d, mut h) = review_app();
    assert!(closes(&mut h), "it is saved: nothing to ask");
    block_nif_saves(&h, d.path());
    gloss(&mut h.state_mut().meshes, 33.5);
    let pm = h.state_mut().model.presets_model();
    pm.new_preset(engine::config::Target::Vanilla);
    assert!(!closes(&mut h));
    let asked = h.state().model.dialog.clone();
    assert!(
        matches!(asked, Some(Dialog::NifUnsaved { .. })),
        "{asked:?}"
    );
    h.run_steps(2);
    h.get_by_label("Close without saving").click();
    h.run_steps(2);
    assert!(!closes(&mut h), "now the preset holds it");
    h.run_steps(2);
    h.get_by_label("Preset not saved");
}

/// Note KO: the window's close saves the open NIF edit once more. When no save works it asks, and only
/// "Close without saving" loses the edit.
#[test]
fn closing_the_window_asks_when_a_nif_edit_cannot_be_saved() {
    use sdc_gui::model::Dialog;
    let (_t, d, mut h) = review_app();
    assert!(closes(&mut h), "it is saved: nothing to ask");
    assert_eq!(h.state().model.dialog, None);
    let at = block_nif_saves(&h, d.path());
    gloss(&mut h.state_mut().meshes, 33.5);
    assert!(!closes(&mut h), "the close is held");
    let asked = h.state().model.dialog.clone();
    let Some(Dialog::NifUnsaved { why, .. }) = asked else {
        panic!("{asked:?}");
    };
    assert!(
        why.starts_with("Could not save the edits of meshes\\x.nif: "),
        "{why}"
    );
    assert!(!why.contains("still open"), "{why}");
    // Enter keeps the window.
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().model.dialog, None);
    assert!(h.state().meshes.edit.is_some());
    // The answer is for this edit as it is, whatever else holds the close in between.
    assert!(!closes(&mut h));
    h.run_steps(2);
    h.get_by_label("Close without saving").click();
    h.run_steps(2);
    assert_eq!(h.state().model.dialog, None);
    assert!(closes(&mut h) && closes(&mut h), "it closes now");
    gloss(&mut h.state_mut().meshes, 34.5);
    assert!(!closes(&mut h), "a later edit is asked about again");
    // Writable again: the retry saves it.
    h.state_mut().model.dialog = None;
    std::fs::remove_dir(&at).unwrap();
    assert!(closes(&mut h));
    assert_eq!(h.state().model.dialog, None);
    assert_eq!(doc_values(&at).last(), Some(&34.5));
}

/// Ruling C11 (Note IQ4): a close from the taskbar while minimized, once Review's export has ended but before any frame
/// took that end, waits for the NIF write that only a drawn frame does. The window comes back, the edit is written,
/// then the app closes once by itself.
#[test]
fn a_minimized_close_after_reviews_export_writes_the_nif_edit_first() {
    use egui::{ViewportCommand, ViewportId};
    let (_t, _d, mut h) = review_app();
    let (_, out_path, out) = nif_out(&h);
    h.state_mut().model.export_clicked();
    assert!(h.state().model.review.is_some(), "NIF edits open Review");
    h.state_mut().model.export_from_review();
    assert!(
        h.state_mut()
            .model
            .wait_export_done_queued(Duration::from_secs(120)),
        "the export did not end within 120 s"
    );
    let ctx = h.ctx.clone();
    let mut raw = egui::RawInput::default();
    raw.viewports.insert(
        ViewportId::ROOT,
        egui::ViewportInfo {
            minimized: Some(true),
            events: vec![egui::ViewportEvent::Close],
            ..Default::default()
        },
    );
    let mut frame = eframe::Frame::_new_kittest();
    // eframe's minimized pass: `App::logic` alone.
    let logic = ctx.run_logic(&raw, |ctx| {
        eframe::App::logic(h.state_mut(), ctx, &mut frame)
    });
    let cmds = logic
        .viewport_commands
        .get(&ViewportId::ROOT)
        .cloned()
        .unwrap_or_default();
    let count =
        |cmds: &[ViewportCommand], c: &ViewportCommand| cmds.iter().filter(|x| *x == c).count();
    assert_eq!(
        count(&cmds, &ViewportCommand::CancelClose),
        1,
        "the close waits for the NIF write: {cmds:?}"
    );
    assert!(
        cmds.contains(&ViewportCommand::Minimized(false)),
        "{cmds:?}"
    );
    assert_ne!(
        std::fs::read(&out_path).ok(),
        Some(out.clone()),
        "premise: not written yet"
    );
    // The restored window's drawn frames (eframe's next input replaces the viewport info: no close event in them).
    let mut closes = 0;
    for _ in 0..4 {
        h.run_steps(1);
        let now = count(
            &h.output().viewport_output[&ViewportId::ROOT].commands,
            &ViewportCommand::Close,
        );
        if now > 0 {
            assert_eq!(
                std::fs::read(&out_path).ok(),
                Some(out.clone()),
                "the NIF edit is written by the frame that closes"
            );
        }
        closes += now;
    }
    assert_eq!(closes, 1, "the app closes once by itself");
}

#[test]
fn reviews_export_writes_the_nif_edit() {
    let (_t, _d, mut h) = review_app();
    let (path, out_path, out) = nif_out(&h);
    assert!(
        !out_path.as_os_str().is_empty(),
        "the edit has an export path"
    );
    let rows = h.state().model.nif_review_rows().to_vec();
    assert_eq!(
        rows.len(),
        1,
        "the app hands the NIF rows to Review: {rows:?}"
    );
    assert_eq!(rows[0].path, path);
    export_from_review(&mut h);
    assert_eq!(
        std::fs::read(&out_path).ok(),
        Some(out),
        "Review's Export wrote the edit"
    );
    assert!(!h.state().meshes.edit.as_ref().unwrap().doc.pending());
    assert!(h
        .state()
        .model
        .messages
        .entries()
        .any(|e| e.text == "NIF edits written: 1 file"));
}

#[test]
fn queued_review_export_stops_when_a_kept_nif_disappears() {
    let (_t, _d, mut h) = review_app();
    let (path, out, _) = nif_out(&h);
    let p = draft(h.state().model.root.as_deref().unwrap());
    let record = nif_doc(&h.state().model.nif_export_root().unwrap());
    h.state_mut().meshes.close_edit();
    let mut legacy = load(&p).unwrap().unwrap();
    legacy.id = None;
    save(&p, &legacy).unwrap();
    let before = std::fs::read(&p).unwrap();
    h.state_mut().meshes.open_edit();
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::write(&out, b"theirs").unwrap();
    h.run_steps(4);
    h.state_mut().model.open_review();
    h.state_mut()
        .model
        .answer_review_nif(&path, false, sha(b"theirs"));
    h.run_steps(4);
    let m = &mut h.state_mut().model;
    assert_eq!(m.nif_review_rows()[0].answer, Some(GuardChoice::KeepTheirs));
    assert!(m.nif_review_rows()[0].draft_unsaved);
    assert!(!m
        .review_writes()
        .also_updated
        .iter()
        .any(|w| [&out, &record, &p].contains(&&w.path)));
    m.export_from_review();
    assert!(
        m.export.running.is_some(),
        "texture export queued the NIF phase"
    );
    std::fs::remove_file(&out).unwrap();
    let start = Instant::now();
    while h.state().model.export.summary.is_none() {
        assert!(start.elapsed() < Duration::from_secs(120));
        h.run_steps(1);
    }
    h.run_steps(4);
    assert!(
        !out.exists(),
        "queued export wrote a NIF that Review skipped"
    );
    assert!(!record.exists());
    assert_eq!(std::fs::read(p).unwrap(), before);
    assert!(h
        .state()
        .model
        .export
        .notes
        .iter()
        .any(|s| s.contains("Open Review again.")));
}

#[test]
fn review_export_creates_no_unlisted_backup_of_the_winning_kept_edit() {
    let (_t, d, mut h) = review_app();
    let p = draft(h.state().model.root.as_deref().unwrap());
    h.state_mut().meshes.close_edit();
    let doc = load(&p).unwrap().unwrap();
    let k = kept(&d, doc.id.as_ref().unwrap());
    save(&k, &with_value(doc, 9.5)).unwrap();
    ahead(&k, 3600);
    h.state_mut().meshes.open_edit();
    assert_eq!(vals(&h.state().meshes), [9.5]);
    h.run_steps(4);
    let (_, out, bytes) = nif_out(&h);
    export_from_review(&mut h);
    assert_eq!(std::fs::read(out).unwrap(), bytes);
    assert_eq!(doc_values(&p), [9.5]);
    let writes = h.state().model.review_writes_at_open();
    let listed = support::listed(&writes);
    for backup in moved_aside_from(&k) {
        assert!(
            listed.iter().any(|w| w.path == backup),
            "unlisted kept backup {}",
            backup.display()
        );
    }
}

#[test]
fn review_export_lists_the_backup_of_a_losing_kept_edit() {
    let (_t, d, mut h) = review_app();
    let p = draft(h.state().model.root.as_deref().unwrap());
    h.state_mut().meshes.close_edit();
    let doc = load(&p).unwrap().unwrap();
    let k = kept(&d, doc.id.as_ref().unwrap());
    save(&k, &with_value(doc.clone(), 8.5)).unwrap();
    ahead(&k, 3600);
    let plain = autosave(&d);
    save(&plain, &with_value(doc, 9.5)).unwrap();
    ahead(&plain, 7200);
    h.state_mut().meshes.open_edit();
    assert_eq!(vals(&h.state().meshes), [9.5]);
    h.run_steps(4);
    // A second process takes the offered name before the write. The next Review can offer another one.
    let offered = h.state().model.nif_review_rows()[0]
        .kept_backup
        .as_ref()
        .unwrap()
        .path
        .clone();
    std::fs::write(&offered, b"already taken").unwrap();
    assert!(
        export(&mut h.state_mut().meshes).is_err(),
        "a taken backup name needs a new Review"
    );
    assert_eq!(std::fs::read(&offered).unwrap(), b"already taken");
    assert_eq!(doc_values(&k), [8.5]);
    assert_eq!(doc_values(&plain), [9.5]);
    h.run_steps(4);
    export_from_review(&mut h);
    let mut backups = moved_aside_from(&k);
    backups.retain(|p| p != &offered);
    assert_eq!(backups.len(), 1);
    assert_eq!(doc_values(&backups[0]), [8.5]);
    assert_eq!(doc_values(&p), [9.5]);
    let writes = h.state().model.review_writes_at_open();
    assert!(
        support::listed(&writes)
            .iter()
            .any(|w| w.path == backups[0]),
        "Review omitted the losing kept edit's backup"
    );
}

#[test]
fn a_foreign_nifs_overwrite_answer_reaches_the_export() {
    let (_t, _d, mut h) = review_app();
    let (path, out_path, out) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    let theirs = h.state().meshes.edit.as_ref().unwrap().source.to_vec();
    std::fs::write(&out_path, &theirs).unwrap();
    h.run_steps(4);
    // Unanswered, Review's gate waits and nothing is written.
    h.state_mut().model.export_clicked();
    h.run_steps(4);
    assert!(h.state().model.review_gate().is_err());
    h.state_mut().model.export_from_review();
    h.run_steps(8);
    assert_eq!(
        std::fs::read(&out_path).unwrap(),
        theirs,
        "skipped without an answer"
    );
    h.get_by_label(&format!("{path} was not written by Tessalith"));
    h.get_by_label("Overwrite it").click();
    h.run_steps(4);
    let rows = h.state().model.nif_review_rows().to_vec();
    assert_eq!(rows[0].answer, Some(GuardChoice::Overwrite), "{rows:?}");
    export_from_review(&mut h);
    assert_eq!(
        std::fs::read(&out_path).unwrap(),
        out,
        "the answer overwrote it"
    );
}

#[test]
fn reviews_diff_opens_the_edit_panels_diff_view() {
    let (_t, _d, mut h) = review_app();
    let (path, out_path, _) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    let theirs = h.state().meshes.edit.as_ref().unwrap().source.to_vec();
    std::fs::write(&out_path, &theirs).unwrap();
    h.run_steps(4);
    h.state_mut().model.open_review();
    h.run_steps(4);
    assert_eq!(h.state().meshes.nif_diff_view, None);
    h.get_by_role_and_label(AkRole::Button, &format!("Diff… {path}"))
        .click();
    h.run_steps(4);
    let want = h
        .state()
        .meshes
        .nif_diff(&path)
        .expect("a foreign file has a diff");
    assert_eq!(h.state().meshes.nif_diff_view, Some((path, want.clone())));
    assert!(sdc_gui::ui::header::meshes_view_active(&h.ctx));
    assert!(h
        .query_all_by_label(&format!("Diff line: {}", want[0]))
        .next()
        .is_some());
}

#[test]
fn the_footers_review_opens_review() {
    let (_t, _d, mut h) = review_app();
    assert!(h.state().model.review.is_none());
    h.get(review_button()).click();
    h.run_steps(4);
    assert!(
        h.state().model.review.is_some(),
        "the footer's Review… opens Review"
    );
}

/// Review open under the NIF editor with `typed` in slot 1's field, not committed; `None` leaves the path as it is, with
/// the field focused. The window is tall enough to draw the field above the open Review.
fn review_over_a_slot_field(
    project: bool,
    typed: Option<&str>,
) -> ([tempfile::TempDir; 2], AppH, std::path::PathBuf) {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = if project {
        support::opened(&t.path().join("mod"))
    } else {
        let mut m = sdc_gui::model::AppModel::new(
            sdc_gui::settings::GuiSettings::default(),
            None,
            support::session(),
        );
        m.set_export_folder(t.path().join("out"));
        m
    };
    let (d, mut h) = in_the_meshes_view_sized(model, 1, egui::vec2(1400.0, 1800.0));
    let (_, out_path, _) = nif_out(&h);
    let (shape, _) = lit_shape(h.state().meshes.edit.as_ref().unwrap());
    h.state_mut().meshes.select_edit(Selection::Shape(shape));
    h.state_mut().model.open_review();
    h.run_steps(4);
    let field = "Diffuse path (slot 1)";
    h.get_by_role_and_label(AkRole::TextInput, field).focus();
    h.run_steps(1);
    if let Some(typed) = typed {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.get_by_role_and_label(AkRole::TextInput, field)
            .type_text(typed);
        h.run_steps(1);
        assert!(
            !has_path(&h.state().meshes, typed),
            "guard: not committed before the press"
        );
    }
    ([t, d], h, out_path)
}

/// A pointer press and release on Review's Export, in one frame or two, then frames until an export it started ended.
fn click_reviews_export(h: &mut AppH, one_frame: bool) {
    let text = h.state().model.review_button_text();
    let pos = h
        .get_by_role_and_label(AkRole::Button, &text)
        .rect()
        .center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(2);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        if !one_frame {
            h.step();
        }
    }
    h.run_steps(4);
    let start = Instant::now();
    while h.state().model.export.running.is_some() {
        assert!(start.elapsed() < Duration::from_secs(120));
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// Note NW8: the press on Review's Export commits the slot path being typed. Review never showed that edit, so the press
/// writes nothing and says so; the next press exports it.
#[test]
fn a_press_that_commits_a_slot_path_never_exports_it() {
    for (project, one_frame) in [(true, false), (true, true), (false, false), (false, true)] {
        let what = format!("project {project}, one frame {one_frame}");
        let typed = "textures\\typed.dds";
        let (_d, mut h, out) = review_over_a_slot_field(project, Some(typed));
        click_reviews_export(&mut h, one_frame);
        assert!(
            has_path(&h.state().meshes, typed),
            "{what}: the press committed the path"
        );
        assert!(
            !out.exists(),
            "{what}: a path Review never showed was written"
        );
        let m = &h.state().model;
        assert!(
            m.review.is_some() && m.export.summary.is_none(),
            "{what}: nothing ran"
        );
        assert!(
            m.status_line.contains("press Export again"),
            "{what}: {}",
            m.status_line
        );
        click_reviews_export(&mut h, one_frame);
        let bytes = std::fs::read(&out).expect("the second press exports");
        assert!(bytes.windows(typed.len()).any(|w| w == typed.as_bytes()));
    }
}

/// Note NW8 (control): a focused slot path left as it was costs no extra press.
#[test]
fn a_press_over_an_unchanged_slot_path_exports() {
    for (project, one_frame) in [(true, false), (true, true), (false, false), (false, true)] {
        let (_d, mut h, out) = review_over_a_slot_field(project, None);
        click_reviews_export(&mut h, one_frame);
        assert!(
            out.is_file(),
            "project {project}, one frame {one_frame}: {}",
            h.state().model.status_line
        );
    }
}

/// Note IV: a press waiting for a scan-finished read is checked against the NIF edit as it is when the read lands, also
/// one changed since the last frame handed it over.
#[test]
fn a_press_waiting_for_a_scan_read_sees_a_nif_edit_made_meanwhile() {
    let (_t, _d, mut h) = review_app();
    let (_, out_path, _) = nif_out(&h);
    h.state_mut().model.open_review();
    h.run_steps(4);
    let m = &mut h.state_mut().model;
    let _read = support::scan_read_pending(m);
    m.export_from_review();
    assert!(m.export_queued(), "guard: the press waits for the read");
    // The read's answer is in the channel before the next frame polls.
    std::thread::sleep(Duration::from_millis(500));
    tick(&mut h.state_mut().meshes, 77.5);
    h.state_mut().meshes.edit.as_mut().unwrap().flush();
    let start = Instant::now();
    while h.state().model.votes_pending() || h.state().model.export.running.is_some() {
        assert!(start.elapsed() < Duration::from_secs(120));
        h.run_steps(1);
    }
    h.run_steps(4);
    assert!(
        !out_path.exists(),
        "an edit Review never showed was written"
    );
    let m = &h.state().model;
    assert!(m.review.is_some() && m.export.summary.is_none());
    assert!(m.status_line.contains("press Export again"));
}

/// Frames until Review's Export, its run and the NIF export after it have ended.
fn finish_reviews_export(h: &mut AppH) {
    frames_until(h, |h| {
        let m = &h.state().model;
        m.review.is_none() && m.export.running.is_none() && !m.export_queued()
    });
}

/// The one "NIF edits skipped" line, in Messages and in the export's notes.
fn nif_skip_line(h: &AppH) -> String {
    let m = &h.state().model;
    let starts = |t: &str| t.starts_with("NIF edits skipped: ");
    let lines: Vec<_> = m.messages.entries().filter(|e| starts(&e.text)).collect();
    assert_eq!(lines.len(), 1, "one line says the NIF was skipped");
    assert!(m.export.notes.contains(&lines[0].text), "in the notes too");
    lines[0].text.clone()
}

/// Note IV2: a NIF edit changed while the texture run goes is not written at its end: Review never showed it. The
/// textures stand, a line says to review the NIF again, and the next Review exports it.
#[test]
fn a_nif_edit_made_during_the_texture_run_is_not_written() {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let (_d, mut h) = in_the_meshes_view(support::opened_chosen_decided(t.path()), 1);
    let (path, out_path, reviewed) = nif_out(&h);
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut().model.export_from_review();
    assert!(
        h.state().model.export.running.is_some(),
        "guard: the run is going"
    );
    tick(&mut h.state_mut().meshes, 77.5);
    h.state_mut().meshes.edit.as_mut().unwrap().flush();
    finish_reviews_export(&mut h);
    assert!(
        !out_path.exists(),
        "an edit Review never showed was written"
    );
    let summary = h.state().model.export.summary.as_ref();
    assert_eq!(summary.map(|s| s.converted), Some(4), "the textures stand");
    let line = nif_skip_line(&h);
    assert!(
        line.contains(&path) && line.contains("changed after you pressed Export"),
        "{line}"
    );
    let (_, _, out) = nif_out(&h);
    assert_ne!(out, reviewed, "guard: the edit changed");
    export_from_review(&mut h);
    assert!(holds(&out_path, &out), "the next Review exports it");
}

/// Note IV2: with no project there is no run, and the write waits one frame: an Undo made before it is not written.
#[test]
fn an_undo_before_the_no_project_write_is_not_written() {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let mut model = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        support::session(),
    );
    model.set_export_folder(t.path().join("out"));
    let (_d, mut h) = in_the_meshes_view(model, 1);
    tick(&mut h.state_mut().meshes, 77.5);
    h.state_mut().meshes.edit.as_mut().unwrap().flush();
    let out_path = nif_out(&h).1;
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut().model.export_from_review();
    assert!(h.state_mut().meshes.edit.as_mut().unwrap().undo());
    assert!(
        h.state().meshes.edit.as_ref().unwrap().pending(),
        "guard: an edit is left"
    );
    h.run_steps(4);
    assert!(
        !out_path.exists(),
        "an undone edit Review never showed was written"
    );
    let line = nif_skip_line(&h);
    assert!(line.contains("changed after you pressed Export"), "{line}");
}

/// Notes IV2, KG: the NIF Review listed is written though it was closed while the texture run went; one undone and closed
/// has nothing to write any more, and a line says it.
#[test]
fn a_nif_closed_during_the_texture_run_is_written_and_an_undone_one_is_said_to_be_skipped() {
    for undone in [false, true] {
        let (_t, _d, mut h) = review_app();
        let out_path = nif_out(&h).1;
        h.state_mut().model.open_review();
        h.run_steps(4);
        h.state_mut().model.export_from_review();
        assert!(
            h.state().model.export.running.is_some(),
            "guard: the run is going"
        );
        if undone {
            while h.state_mut().meshes.undo_edit() {}
        }
        h.state_mut().meshes.close_edit();
        finish_reviews_export(&mut h);
        assert_eq!(out_path.exists(), !undone);
        if undone {
            let line = nif_skip_line(&h);
            assert!(line.contains("undone after you pressed Export"), "{line}");
        }
    }
}

/// Note IV1: the NIF's file on disk went away while Export was held down, which makes its "Keep" row one that would be
/// written. Review showed it as kept at the press, so the release writes nothing.
#[test]
fn a_kept_nif_removed_while_export_is_held_is_not_written() {
    let (_t, _d, mut h) = review_app();
    let (_, out_path, _) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.get_by_label("Keep the edited file").click();
    h.run_steps(4);
    assert_eq!(
        h.state().model.nif_review_rows()[0].answer,
        Some(GuardChoice::KeepTheirs)
    );
    let text = h.state().model.review_button_text();
    let pos = h
        .get_by_role_and_label(AkRole::Button, &text)
        .rect()
        .center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(2);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // One frame each: egui takes no click from a button held longer than 0.8 s.
    h.event(button(true));
    h.step();
    std::fs::remove_file(&out_path).unwrap();
    h.step();
    assert_eq!(
        h.state().model.nif_review_rows()[0].foreign,
        None,
        "guard: the row would be written now"
    );
    h.event(button(false));
    h.run_steps(4);
    frames_until(&mut h, |h| h.state().model.export.running.is_none());
    assert!(
        !out_path.exists(),
        "a NIF Review showed as kept was written"
    );
    let m = &h.state().model;
    assert!(
        m.review.is_some() && m.status_line.contains("press Export again"),
        "{}",
        m.status_line
    );
}

/// Note QG2: a file replaced again under a row that is blocked already shows nothing new, so the press goes through.
#[test]
fn a_blocked_nif_whose_file_changes_under_the_press_needs_no_second_press() {
    let (_t, _d, mut h) = review_app();
    let (_, out_path, _) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.get_by_label("Keep the edited file").click();
    h.run_steps(4);
    std::fs::write(&out_path, b"theirs, changed").unwrap();
    h.run_steps(4);
    let row = h.state().model.nif_review_rows()[0].clone();
    assert!(
        row.blocked.is_some(),
        "guard: the answer is for other bytes"
    );
    let text = h.state().model.review_button_text();
    let pos = h
        .get_by_role_and_label(AkRole::Button, &text)
        .rect()
        .center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(2);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(button(true));
    h.step();
    std::fs::write(&out_path, b"theirs, changed once more").unwrap();
    h.step();
    let now = h.state().model.nif_review_rows()[0].clone();
    assert_ne!(now.foreign, row.foreign, "guard: the row changed");
    assert_eq!(now.blocked, row.blocked, "guard: it shows the same");
    h.event(button(false));
    h.run_steps(4);
    finish_reviews_export(&mut h);
    let summary = h.state().model.export.summary.as_ref();
    assert!(
        summary.is_some_and(|s| s.converted > 0),
        "the textures are written"
    );
    assert!(holds(&out_path, b"theirs, changed once more"));
}

/// Note IV2: the NIF Review would repair was put back while the texture run went. The edit is open and unchanged, so
/// nothing says it was closed or undone.
#[test]
fn a_nif_repaired_during_the_texture_run_is_not_called_closed() {
    let (_t, _d, mut h) = review_app();
    let (_, out_path, out) = nif_out(&h);
    export_from_review(&mut h);
    assert!(holds(&out_path, &out), "guard: exported");
    std::fs::write(&out_path, b"theirs").unwrap();
    h.state_mut().meshes.refresh_export_record();
    h.run_steps(4);
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.get_by_label("Overwrite it").click();
    h.run_steps(4);
    h.state_mut().model.export_from_review();
    assert!(
        h.state().model.export.running.is_some(),
        "guard: the run is going"
    );
    std::fs::write(&out_path, &out).unwrap();
    finish_reviews_export(&mut h);
    assert!(holds(&out_path, &out));
    let m = &h.state().model;
    assert!(
        !m.messages
            .entries()
            .any(|e| e.text.contains("closed or undone")),
        "an open, unchanged edit was called closed or undone"
    );
}

/// Note GF9: a cancelled run takes its Overwrite answer with it: the reopened Review asks again, and an Export
/// without a new answer leaves the foreign file as it is.
#[test]
fn a_cancelled_export_drops_the_overwrite_answer() {
    let (_t, _d, mut h) = review_app();
    let (path, out_path, _) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    let theirs = h.state().meshes.edit.as_ref().unwrap().source.to_vec();
    std::fs::write(&out_path, &theirs).unwrap();
    h.run_steps(4);
    h.state_mut().model.export_clicked();
    h.run_steps(4);
    h.get_by_label("Overwrite it").click();
    h.run_steps(4);
    assert_eq!(
        h.state().model.nif_review_rows()[0].answer,
        Some(GuardChoice::Overwrite)
    );
    h.state_mut().model.export_from_review();
    h.state_mut().model.cancel_export();
    let start = Instant::now();
    while h.state().model.export.running.is_some() {
        assert!(start.elapsed() < Duration::from_secs(120));
        h.run_steps(1);
    }
    h.run_steps(4);
    assert_eq!(
        std::fs::read(&out_path).unwrap(),
        theirs,
        "the cancel wrote nothing"
    );
    // Reopened, the row asks again.
    h.state_mut().model.export_clicked();
    h.run_steps(4);
    let rows = h.state().model.nif_review_rows().to_vec();
    assert_eq!(rows[0].answer, None, "{rows:?}");
    assert!(h.state().model.review_gate().is_err());
    h.get_by_label(&format!("{path} was not written by Tessalith"));
    h.state_mut().model.export_from_review();
    h.run_steps(8);
    assert_eq!(
        std::fs::read(&out_path).unwrap(),
        theirs,
        "no Export without a new answer"
    );
}

/// Plan 3c Task 4, ruling 3c-51 (b): pending edits recovered from a newer scan-store autosave, and Review's Export is
/// their first save. With dirty texture settings, the export removes both the NIF autosave and the settings recovery.
/// Each removal counts under its own listed document.
#[test]
fn reviews_export_of_a_recovered_autosave_lists_what_it_changes() {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let d = files(false);
    let mut app = sdc_gui::app::SdcApp::new(model);
    app.meshes.procs = sdc_gui::model::meshes::no_procs;
    app.meshes.store_path = Some(d.path().join("scan.db"));
    scan_and_select(&mut app.meshes, d.path());
    // An edit made with no export folder autosaves beside the scan store (Note GD5)…
    app.meshes.set_nif_export_root(None);
    app.meshes.open_edit();
    tick(&mut app.meshes, 40.5);
    app.meshes.edit.as_mut().unwrap().flush();
    app.meshes.close_edit();
    assert!(autosave(&d).is_file());
    // …and the next session, in the Textures export folder, recovers it unsaved (Note GD11).
    let root = app.model.nif_export_root();
    app.meshes.set_nif_export_root(root);
    app.meshes.set_project_root(app.model.root.as_deref());
    app.meshes.open_edit();
    assert_eq!(op_values(&app.meshes).len(), 1, "recovered");
    let mut frame = eframe::Frame::_new_kittest();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            move |ui, app: &mut sdc_gui::app::SdcApp| eframe::App::ui(app, ui, &mut frame),
            app,
        );
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(4);
    assert!(autosave(&d).is_file(), "guard: nothing saved before Export");
    let m = &mut h.state_mut().model;
    m.decide(
        "landscape/leaf.png",
        sdc_gui::model::Answer::Alpha(engine::config::AlphaPolicy::Blend),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    let settings = m.project.as_ref().unwrap();
    assert!(settings.is_dirty());
    let (recovery, sha256) =
        sdc_gui::crash_log::write_recovery_one(settings.path(), "pending texture settings")
            .unwrap();
    // Shown to the user, so the save removes it (Note SH3).
    m.offer_recovery(&recovery, &sha256);
    let (store, mods) = (d.path().join("nif-edits"), d.path().join("mods"));
    let roots = [t.path(), store.as_path(), mods.as_path()];
    let before = support::tree_hashes(&roots);
    let pending = support::PendingRemovals::before_export(&h.state().model);
    export_from_review(&mut h);
    let after = support::tree_hashes(&roots);
    assert!(!autosave(&d).exists(), "the export's save removed it");
    assert!(before.contains_key(&recovery) && !after.contains_key(&recovery));
    let model = &h.state().model;
    let w = model.review_writes_at_open();
    let removals = pending.after_export(model);
    let bad = support::compare_listing(&w, &before, &after, Some(d.path()), &removals).violations;
    assert!(bad.is_empty(), "{bad:#?}");
}

// ---- Note GH5, GH8: the footer before any edit, and Review's NIF export with no project ----

/// Note GH5: nothing edited is the idle state with no export folder too (the folder check used to come first and
/// showed a red `Blocked: No export folder chosen` over an untouched edit).
#[test]
fn an_untouched_edit_with_no_folder_is_idle_not_blocked() {
    let (_d, mut m) = export_session();
    m.set_nif_export_root(None);
    m.open_edit();
    assert_eq!(
        m.edit.as_ref().unwrap().blocked.as_deref(),
        Some(NO_EDITS),
        "NO_EDITS comes before NO_EXPORT_FOLDER"
    );
    let mut h = view(m);
    h.run_steps(3);
    h.get_by_label(NO_EDITS);
    h.get_by_label("idle");
    assert!(h.query_by_label_contains("Blocked").is_none());
}

/// Note GH5: one edit and no folder is Review's own case (a weak `skipped` line, not a block): the footer says the
/// same, and the Review row still carries `NO_EXPORT_FOLDER`.
#[test]
fn an_edit_with_no_folder_reads_skipped_until_a_folder_is_chosen() {
    let (_d, mut m) = export_session();
    m.set_nif_export_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(
        m.edit.as_ref().unwrap().blocked.as_deref(),
        Some(NO_EXPORT_FOLDER)
    );
    assert_eq!(review_row(&m).blocked.as_deref(), Some(NO_EXPORT_FOLDER));
    let mut h = view(m);
    h.run_steps(3);
    h.get_by_label("Skipped until an export folder is chosen");
    h.get_by_label("idle");
    assert!(h.query_by_label_contains("Blocked").is_none());
}

/// The app in the Meshes view with no project open, gui.toml naming `export` (or nothing), and `ops` pending edits.
fn no_project_app(export: Option<&Path>, ops: usize) -> (tempfile::TempDir, AppH) {
    app_data();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: export.map(Path::to_path_buf),
        ..Default::default()
    };
    let model = sdc_gui::model::AppModel::new(settings, None, support::session());
    assert!(model.root.is_none());
    in_the_meshes_view(model, ops)
}

/// Every file under `p` except the scan store, which sqlite may touch when only read.
fn tree(p: &Path) -> Vec<std::path::PathBuf> {
    let mut v = vec![];
    let mut todo = vec![p.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let q = e.path();
            if q.is_dir() {
                todo.push(q);
            } else if !e.file_name().to_string_lossy().starts_with("scan.db") {
                v.push(q);
            }
        }
    }
    v.sort();
    v
}

/// Note GH8: with no project and gui.toml's folder, Review's Export is on, reads `Export 1 NIF edit`, and writes the
/// NIF alone under that folder: no texture run, no `sdc-out`.
#[test]
fn meshes_only_review_exports_the_nif_edit() {
    let out = tempfile::tempdir().unwrap();
    let (_d, mut h) = no_project_app(Some(out.path()), 0);
    assert!(h.state().meshes.selected_nif.is_some());
    assert!(h.state().model.nif_review_rows().is_empty());
    assert_eq!(support::header_export_action(&h), None);
    assert!(h.query_by_label("Files").is_none());
    tick(&mut h.state_mut().meshes, 40.5);
    h.state_mut().meshes.edit.as_mut().unwrap().flush();
    h.run_steps(4);
    assert_eq!(h.state().model.nif_review_rows().len(), 1);
    support::header_undo(&h, "Undo");
    support::header_undo(&h, "Redo");
    assert_eq!(support::header_export_label(&h), "Review 1 NIF edit…");
    let review = h.get_by_role_and_label(AkRole::Button, "Review 1 NIF edit…");
    assert!(!review.accesskit_node().is_disabled());
    review.hover();
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.run_steps(4);
    h.get_by_label("Opens Review, where the NIF edits export");
    h.get_by_label("Files");
    h.get_by_label_contains("Problems");
    h.get_by_label_contains("Messages");
    assert!(h.query_by_label("Save").is_none(), "texture Save is hidden");
    let (_path, out_path, bytes) = nif_out(&h);
    assert!(out_path.starts_with(out.path()), "{out_path:?}");
    h.state_mut().model.open_review();
    h.run_steps(4);
    assert_eq!(h.state().model.review_gate(), Ok((0, 0)));
    let b = h.get_by_role_and_label(AkRole::Button, "Export 1 NIF edit");
    assert!(!b.accesskit_node().is_disabled());
    // Ruling 3c-43: no project, nothing to set the key for: the opt-out box is not drawn (Review is, as the button shows).
    assert!(h
        .query_by_label("Export without review next time")
        .is_none());
    h.get_by_role_and_label(AkRole::Button, "Export 1 NIF edit")
        .click();
    h.run_steps(6);
    assert_eq!(std::fs::read(&out_path).ok(), Some(bytes));
    assert!(out_path.starts_with(out.path().join("meshes")));
    assert!(h.state().model.review.is_none(), "Review closes");
    assert!(h.state().model.export.running.is_none(), "no texture run");
    assert!(h
        .state()
        .model
        .messages
        .entries()
        .any(|e| e.text == "NIF edits written: 1 file"));
    assert!(!out.path().join("sdc-out").exists());
    assert!(!Path::new("sdc-out").exists());
}

/// Note GH8 / Review Focus 2: no project and no folder chosen: the gate says so, Export is off, nothing is written.
#[test]
fn meshes_only_without_a_folder_writes_nothing() {
    let (d, mut h) = no_project_app(None, 1);
    h.state_mut().model.open_review();
    h.run_steps(4);
    assert_eq!(
        h.state().model.review_gate(),
        Err("No export folder chosen".to_string())
    );
    assert!(h.query_all_by_label("No export folder chosen").count() >= 1);
    let before = tree(d.path());
    assert!(h
        .get_by_role_and_label(AkRole::Button, "Export 0 NIF edits (skip 1 NIF edit)")
        .accesskit_node()
        .is_disabled());
    h.state_mut().model.export_from_review();
    h.run_steps(6);
    assert!(h.state().model.review.is_some(), "Review stays open");
    assert!(!h
        .state()
        .model
        .messages
        .entries()
        .any(|e| e.text.starts_with("NIF edits")));
    assert_eq!(tree(d.path()), before);
    assert!(!d.path().join("sdc-out").exists());
    assert!(!Path::new("sdc-out").exists());
}

/// Note GH8: a file Tessalith did not write at the export path is never overwritten without the row's answer.
#[test]
fn meshes_only_waits_for_a_foreign_answer() {
    let out = tempfile::tempdir().unwrap();
    let (_d, mut h) = no_project_app(Some(out.path()), 1);
    let (_path, out_path, bytes) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    h.run_steps(4);
    h.state_mut().model.open_review();
    h.run_steps(4);
    assert_eq!(
        h.state().model.review_gate(),
        Err("Answer Keep or Overwrite for x.nif".to_string())
    );
    h.state_mut().model.export_from_review();
    h.run_steps(6);
    assert_eq!(std::fs::read(&out_path).unwrap(), b"theirs");
    h.get_by_label("Overwrite it").click();
    h.run_steps(4);
    assert_eq!(h.state().model.review_gate(), Ok((0, 0)));
    h.get_by_role_and_label(AkRole::Button, "Export 1 NIF edit")
        .click();
    h.run_steps(6);
    assert_eq!(std::fs::read(&out_path).unwrap(), bytes);
}

// ---- Note GH9: right-click `Export this NIF` on the Edit-mode 3D view ----

const EXPORT_THIS_NIF: &str = "Export this NIF";

/// Steps from `hover_at` until a hover text is in the AccessKit tree, with kittest's 0.25 s step and egui's 0.5 s
/// tooltip delay. The delay ends on step 3, where the tooltip's area runs its first frame as an invisible sizing
/// pass (`egui-0.37.0\src\containers\area.rs:691-692`, as in 0.36.2); it is painted on step 4 in both versions.
/// egui 0.36.2 put that invisible frame's text in the tree on step 3; 0.37 leaves an invisible widget out of it
/// (`egui-0.37.0\src\context.rs:655` through `is_accesskit_visible`, `:4957`). Measured: 3 steps fail, 4 pass
/// (0.36.2's tests used 3).
const TOOLTIP_STEPS: usize = 4;

/// Right-click the Meshes view's 3D image (the click lands on the image centre) and let the menu open.
fn right_click_3d<S>(h: &mut Harness<'static, S>) {
    h.get_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
        .click_secondary();
    h.run_steps(4);
}

fn is_disabled<S>(h: &Harness<'static, S>, label: &str) -> bool {
    h.get_by_role_and_label(AkRole::Button, label)
        .accesskit_node()
        .is_disabled()
}

/// Q1, Q2, Q5: a plain right-click offers `Export this NIF`; it writes the open NIF alone and reports as Review does.
#[test]
fn right_click_on_the_3d_view_offers_export_this_nif() {
    let (_t, _d, mut h) = review_app();
    let (_path, out_path, out) = nif_out(&h);
    assert!(h.query_by_label(EXPORT_THIS_NIF).is_none());
    right_click_3d(&mut h);
    assert!(!is_disabled(&h, EXPORT_THIS_NIF));
    h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
        .click();
    h.run_steps(6);
    assert_eq!(
        std::fs::read(&out_path).ok(),
        Some(out),
        "the NIF is written"
    );
    assert!(h.state().model.review.is_none(), "no Review");
    assert!(h.state().model.export.running.is_none(), "no texture run");
    assert!(
        h.query_by_label(EXPORT_THIS_NIF).is_none(),
        "the menu closes"
    );
    assert!(
        h.state()
            .model
            .messages
            .entries()
            .any(|e| e.text == "NIF edits written: 1 file"),
        "the result goes through nif_export_result"
    );
    assert!(!h.state().meshes.edit.as_ref().unwrap().doc.pending());
}

#[test]
fn exporting_the_last_nif_keeps_its_unseen_message_unread() {
    let out = tempfile::tempdir().unwrap();
    let (_d, mut h) = no_project_app(Some(out.path()), 1);
    let (_, path, bytes) = nif_out(&h);
    assert_eq!(h.state().model.nif_review_rows().len(), 1);
    h.get_by_label_contains("Messages").click();
    h.run_steps(4);
    h.get_by_label("Clear");
    assert_eq!(h.state().model.messages.unread(), 0);

    right_click_3d(&mut h);
    let read = h.state().model.messages.len();
    h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
        .click();
    h.run_steps(6);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    let model = &h.state().model;
    assert!(model.nif_review_rows().is_empty());
    assert!(h.query_by_label_contains("Messages").is_none());
    assert_eq!(
        model.messages.entries().next_back().unwrap().text,
        "NIF edits written: 1 file"
    );
    let unread = model.messages.unread();
    assert_eq!(
        unread,
        model.messages.len() - read,
        "the tab never drew these entries"
    );
    assert_eq!(
        model
            .messages
            .entries()
            .rev()
            .take(unread)
            .filter(|e| e.text == "NIF edits written: 1 file")
            .count(),
        1,
        "the export result is unread"
    );
}

// ---- Note PV: a setting that needs a choice holds back both NIF routes ----

const PICK_TARGET: &str = "Pick a mode first";

/// `review_app` with a user config that holds `text`, planned; `foreign`: another program's file is at the NIF's export
/// path and Review's Overwrite is given for it.
fn user_config_app(text: &str, foreign: bool) -> (tempfile::TempDir, tempfile::TempDir, AppH) {
    let (t, d, mut h) = review_app();
    std::fs::write(t.path().join("user.toml"), text).unwrap();
    let m = &mut h.state_mut().model;
    m.user_config = Some(t.path().join("user.toml"));
    m.replan();
    support::idle(m);
    if foreign {
        let (path, out_path, _) = nif_out(&h);
        std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
        std::fs::write(&out_path, b"theirs").unwrap();
        h.run_steps(4);
        h.state_mut()
            .meshes
            .set_nif_answer(&path, GuardChoice::Overwrite, sha(b"theirs"));
    }
    h.run_steps(4);
    (t, d, h)
}

fn nif_answer(h: &AppH) -> Option<GuardChoice> {
    h.state().meshes.nif_review_rows()[0].answer
}

/// Catches a held plan whose NIF routes only look at the export folder.
#[test]
fn an_open_choice_blocks_both_nif_routes() {
    let (_t, _d, mut h) = user_config_app("target = \"vanila\"\n", false);
    let (_, out_path, _) = nif_out(&h);
    assert_eq!(
        h.state().meshes.quick_export_block().as_deref(),
        Some(PICK_TARGET)
    );
    right_click_3d(&mut h);
    assert!(is_disabled(&h, EXPORT_THIS_NIF));
    h.state_mut().model.export_clicked();
    h.state_mut().model.export_from_review();
    support::idle(&mut h.state_mut().model);
    h.run_steps(6);
    assert!(!out_path.exists());
    assert_eq!(h.state().model.review_gate(), Err(PICK_TARGET.into()));
}

/// The project file may name the export folder, so no NIF goes anywhere else while it can't be read.
#[test]
fn a_broken_project_file_holds_back_the_nif() {
    let (_t, _d, mut h) = user_config_app("", false);
    let (_, out_path, _) = nif_out(&h);
    let file = h
        .state()
        .model
        .sets_doc
        .as_ref()
        .unwrap()
        .path()
        .to_path_buf();
    let good = std::fs::read(&file).ok();
    let reload = |h: &mut AppH| {
        h.state_mut().model.reload_documents();
        support::idle(&mut h.state_mut().model);
        h.run_steps(4);
    };
    std::fs::write(&file, "[[sets]\nbroken").unwrap();
    reload(&mut h);
    let why = h.state().meshes.quick_export_block().expect("held");
    assert!(
        why.starts_with("sdc-project.toml can't be used:") && why.contains("at line 1"),
        "{why}"
    );
    h.state_mut().meshes.request_quick_export();
    h.run_steps(6);
    assert!(!out_path.exists());

    match good {
        Some(b) => std::fs::write(&file, b).unwrap(),
        None => std::fs::remove_file(&file).unwrap(),
    }
    reload(&mut h);
    assert_eq!(h.state().meshes.quick_export_block(), None);
    h.state_mut().meshes.request_quick_export();
    h.run_steps(6);
    support::idle(&mut h.state_mut().model);
    assert!(out_path.exists());
}

/// The file changed after the plan, so nothing on screen knows. Catches a NIF written because the last plan was clean,
/// and an Overwrite answer that outlives the refusal.
#[test]
fn a_user_config_that_went_bad_refuses_the_nif() {
    for reviewed in [false, true] {
        let (t, _d, mut h) = user_config_app("", true);
        let (_, out_path, _) = nif_out(&h);
        assert_eq!(nif_answer(&h), Some(GuardChoice::Overwrite), "guard");
        assert_eq!(h.state().meshes.quick_export_block(), None, "guard");
        if reviewed {
            // The texture run ends well, so only the NIF's own check is left to refuse.
            h.state_mut().model.export_clicked();
            assert!(h.state().model.review.is_some());
            h.state_mut().model.export_from_review();
            let m = &mut h.state_mut().model;
            assert!(m.wait_export_done_queued(Duration::from_secs(120)));
        } else {
            right_click_3d(&mut h);
        }
        std::fs::write(t.path().join("user.toml"), "target = \"vanila\"\n").unwrap();
        if !reviewed {
            h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
                .click();
        }
        h.run_steps(6);
        support::idle(&mut h.state_mut().model);
        h.run_steps(6);
        support::idle(&mut h.state_mut().model);
        h.run_steps(2);
        let made = h.state().model.export.summary.is_some();
        assert_eq!(made, reviewed, "guard: the texture run was accepted");
        assert_eq!(std::fs::read(&out_path).unwrap(), b"theirs", "{reviewed}");
        assert_eq!(nif_answer(&h), None, "the approval is gone: {reviewed}");
        let rows = sdc_gui::model::bottom::problems(&h.state().model);
        assert!(
            rows.iter().any(|p| p.text.contains("\"target = vanila\"")),
            "{reviewed}: {rows:#?}"
        );
    }
}

/// Catches a check of the whole configuration on the window's thread, and a complaint about NIF edits, for an export that
/// has none.
#[test]
fn a_texture_export_from_review_asks_nothing_for_a_nif() {
    let (t, _d, mut h) = user_config_app("", false);
    while h.state_mut().meshes.undo_edit() {}
    h.state_mut().meshes.close_edit();
    h.run_steps(4);
    let m = &mut h.state_mut().model;
    assert!(m.nif_review_rows().is_empty(), "guard");
    m.open_review();
    support::idle(m);
    m.export_from_review();
    assert!(m.wait_export_done_queued(Duration::from_secs(120)));
    std::fs::write(t.path().join("user.toml"), "target = \"vanila\"\n").unwrap();
    let checks = engine::api::up_front_checks();
    h.run_steps(4);
    let m = &h.state().model;
    assert!(m.export.summary.is_some(), "guard: the run ended");
    let said = |t: &str| m.messages.entries().any(|e| e.text.contains(t));
    assert!(said("Export finished:"), "its result is final");
    assert_eq!(engine::api::up_front_checks(), checks);
    assert!(!said("NIF edits") && !said("vanila"));
}

/// What a quick export says and writes after a file took the backup name that an open Review showed, the user config
/// having gone bad and good again before; `refuse`: a quick export met the bad one.
fn review_backup_after(refuse: bool) -> (bool, bool, usize) {
    let (t, _d, mut h) = user_config_app("", false);
    let e = h.state().meshes.edit.as_ref().unwrap();
    let rec = e.record_path.clone().unwrap();
    let doc = with_value(e.doc.clone(), 17.5);
    save(&rec, &doc).unwrap();
    h.state_mut().model.open_review();
    h.run_steps(4);
    let aside = record_move_aside(&rec).unwrap();
    let listed = |h: &AppH| {
        let w = h.state().model.review_writes();
        w.also_updated.iter().any(|w| w.path == aside)
    };
    assert!(listed(&h), "guard");
    std::fs::write(t.path().join("user.toml"), "target = \"vanila\"\n").unwrap();
    if refuse {
        right_click_3d(&mut h);
        h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
            .click();
    } else {
        h.state_mut().model.replan();
    }
    h.run_steps(6);
    support::idle(&mut h.state_mut().model);
    h.run_steps(4);
    std::fs::write(t.path().join("user.toml"), "").unwrap();
    h.state_mut().model.replan();
    support::idle(&mut h.state_mut().model);
    h.run_steps(6);
    assert!(h.state().model.review.is_some(), "guard: Review is open");
    assert_eq!(h.state().meshes.quick_export_block(), None, "guard");
    let still = listed(&h);
    std::fs::write(&aside, b"occupied").unwrap();
    let count = || std::fs::read_dir(rec.parent().unwrap()).unwrap().count();
    let before = count();
    right_click_3d(&mut h);
    h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
        .click();
    h.run_steps(6);
    let said = (h.state().model.messages.entries())
        .any(|e| e.text.contains("changed since Review opened"));
    (still, said, count() - before)
}

/// Catches a new plan that drops the backup names an open Review shows.
#[test]
fn a_new_plan_keeps_the_backup_names_review_shows() {
    assert_eq!(review_backup_after(false), (true, true, 0));
}

/// Catches a refusal that drops them with the answers, so that the next export backs up under a name nobody saw.
#[test]
fn a_refused_quick_export_keeps_the_backup_names_review_shows() {
    assert_eq!(review_backup_after(true), (true, true, 0));
}

/// The folder an absolute `names.pbr` names is outside the export folder.
#[test]
fn a_bad_folder_name_holds_a_nif_export() {
    let (t, _d, mut h) = review_app();
    let elsewhere = t.path().join("elsewhere");
    let name = elsewhere.display().to_string().replace('\\', "/");
    std::fs::write(
        t.path().join("mod/textures/sdc.toml"),
        format!("[export]\nalso = [\"vanilla\"]\nnames.pbr = \"{name}\"\n"),
    )
    .unwrap();
    let m = &mut h.state_mut().model;
    m.reload_documents();
    support::idle(m);
    h.run_steps(4);
    let why = h.state().meshes.quick_export_block().unwrap_or_default();
    assert!(why.starts_with("export.names.pbr = "), "{why}");
    h.state_mut().model.export_clicked();
    h.state_mut().model.export_from_review();
    support::idle(&mut h.state_mut().model);
    h.run_steps(6);
    assert!(!elsewhere.exists());
}

/// Catches a click that is carried out on another NIF than the one it was made on, or after the edit closed.
#[test]
fn a_waiting_quick_export_ends_with_its_edit() {
    let (_t, _d, mut h) = review_app();
    let (_, out_path, _) = nif_out(&h);
    right_click_3d(&mut h);
    h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
        .click();
    h.run_steps(1);
    assert!(!out_path.exists(), "the click itself writes nothing");
    h.state_mut().meshes.close_edit();
    h.state_mut().meshes.open_edit();
    h.run_steps(6);
    assert!(!out_path.exists());
}
/// Q5: the model keeps the result for the app to hand over.
#[test]
fn quick_export_keeps_its_result_for_the_app() {
    let (d, mut m) = export_session();
    m.open_edit();
    assert_eq!(m.quick_export_block().as_deref(), Some(NO_EDITS));
    gloss(&mut m, 12.5);
    assert_eq!(m.quick_export_block(), None);
    m.quick_export();
    assert_eq!(m.quick_export_result, Some(Ok(1)));
    assert!(exported(&d).exists());
    assert_eq!(m.quick_export_block().as_deref(), Some(NO_EDITS));
}

/// Review Focus 3: a right-drag orbits and opens no menu.
#[test]
fn a_right_drag_orbits_and_opens_no_menu() {
    let (_t, _d, mut h) = review_app();
    let yaw = h.state().meshes.v3.orbit.yaw;
    let c = h
        .get_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
        .rect()
        .center();
    let btn = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: Default::default(),
    };
    h.hover_at(c);
    h.run_steps(1);
    h.event(btn(c, true));
    h.run_steps(1);
    for k in 1..=4 {
        h.hover_at(c + egui::vec2(10.0 * k as f32, 0.0));
        h.run_steps(1);
    }
    h.event(btn(c + egui::vec2(40.0, 0.0), false));
    h.run_steps(4);
    assert_ne!(h.state().meshes.v3.orbit.yaw, yaw, "the drag orbited");
    assert!(h.query_by_label(EXPORT_THIS_NIF).is_none(), "no menu");
}

/// Review Focus 1 (Q3): a file Tessalith did not write is never overwritten by the one-click export: it opens
/// Review on that row; after Overwrite there, the next one-click writes.
#[test]
fn quick_export_never_overwrites_a_foreign_file() {
    let (_t, _d, mut h) = review_app();
    let (path, out_path, out) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    h.run_steps(4);
    right_click_3d(&mut h);
    assert!(
        !is_disabled(&h, EXPORT_THIS_NIF),
        "a foreign file is Review's question"
    );
    h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
        .click();
    h.run_steps(6);
    assert_eq!(
        std::fs::read(&out_path).unwrap(),
        b"theirs",
        "nothing written"
    );
    assert!(h.state().model.review.is_some(), "Review opens on the row");
    h.get_by_label(&format!("{path} was not written by Tessalith"));
    assert!(h
        .state()
        .model
        .messages
        .entries()
        .all(|e| !e.text.starts_with("NIF edits")));
    h.state_mut()
        .meshes
        .set_nif_answer(&path, GuardChoice::Overwrite, sha(b"theirs"));
    h.run_steps(2);
    right_click_3d(&mut h);
    h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
        .click();
    h.run_steps(6);
    assert_eq!(
        std::fs::read(&out_path).unwrap(),
        out,
        "the answer let it write"
    );
}

/// Final review Minor 2: with a foreign file at the path the enabled item's hover says the click opens Review.
#[test]
fn quick_export_hover_says_a_foreign_file_opens_review() {
    let (_t, _d, mut h) = review_app();
    let (_path, out_path, _out) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    h.run_steps(4);
    assert!(h.state().meshes.quick_export_asks());
    right_click_3d(&mut h);
    let c = h
        .get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
        .rect()
        .center();
    h.hover_at(c);
    h.run_steps(TOOLTIP_STEPS);
    h.get_by_label(
        "The file on disk was not written by Tessalith: opens Review to answer Keep or Overwrite",
    );
    assert!(h
        .query_by_label("Write this NIF to the export folder now, without Review")
        .is_none());
}

/// Q4: with no export folder the item is off with the reason, and `Choose export folder…` asks for the picker.
#[test]
fn quick_export_is_off_without_a_folder_and_offers_the_picker() {
    let (_d, mut m) = export_session();
    m.set_nif_export_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(m.quick_export_block().as_deref(), Some(NO_EXPORT_FOLDER));
    let mut h = view(m);
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("No export folder chosen").count(), 0);
    right_click_3d(&mut h);
    assert!(is_disabled(&h, EXPORT_THIS_NIF));
    let c = h
        .get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
        .rect()
        .center();
    h.hover_at(c);
    h.run_steps(TOOLTIP_STEPS);
    assert!(
        h.query_all_by_label("No export folder chosen").count() >= 1,
        "the hover says why"
    );
    assert!(!h.state().pick_export_folder_request);
    h.get_by_role_and_label(AkRole::Button, "Choose export folder…")
        .click();
    h.run_steps(2);
    assert!(h.state().pick_export_folder_request);
}

/// Q2: while a texture export runs the item is off, with the reason on hover.
#[test]
fn quick_export_is_off_while_an_export_runs() {
    let (_d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    m.export_running = true;
    assert_eq!(
        m.quick_export_block().as_deref(),
        Some("An export is running")
    );
    let mut h = view(m);
    h.run_steps(3);
    right_click_3d(&mut h);
    assert!(is_disabled(&h, EXPORT_THIS_NIF));
    let c = h
        .get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
        .rect()
        .center();
    h.hover_at(c);
    h.run_steps(TOOLTIP_STEPS);
    h.get_by_label("An export is running");
    h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
        .click();
    h.run_steps(3);
    assert_eq!(
        h.state().quick_export_result,
        None,
        "a disabled item writes nothing"
    );
}

/// Q1: the set preview's 3D view (the same `image()`) gets no menu.
#[test]
fn the_set_preview_has_no_export_menu() {
    use sdc_gui::model::set_preview::{SetPreview, DEFAULT_CAP};
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened_plain(d.path());
    let key = sdc_gui::model::pbr_export::json_entries(&m)
        .into_iter()
        .find(|(v, _)| v.id == "landscape/rock01")
        .unwrap()
        .0
        .key;
    m.select_set(&key);
    m.settings.set_view_3d = true;
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(520.0, 1000.0))
        .build_ui_state(
            |ui, (m, s): &mut (sdc_gui::model::AppModel, SetPreview)| {
                sdc_gui::ui::set_preview::draw(ui, m, s)
            },
            (m, SetPreview::new(None, DEFAULT_CAP)),
        );
    for _ in 0..3 {
        h.run_steps(4);
        let (m, s) = h.state_mut();
        s.poll(&*m);
    }
    h.run_steps(4);
    right_click_3d(&mut h); // finds the 3D image, so the view is drawn
    assert!(h.query_by_label(EXPORT_THIS_NIF).is_none());
}

// ---- Note GH2, GH6, GH7: one Undo pair, the preview's minimum height, 1-based slot numbers ----

/// GH2 (N2): the panel has no Undo / Redo of its own; the header's pair and Ctrl+Z step the NIF history.
#[test]
fn the_edit_panel_has_no_undo_redo_of_its_own() {
    let (_t, _d, mut h) = both_histories(1);
    let edit = support::panel(&h.ctx, "meshes-edit");
    for l in ["Undo NIF edit", "Redo NIF edit"] {
        assert!(h.query_by_label(l).is_none(), "{l} is in the panel");
    }
    let in_panel = h
        .query_all_by_role(AkRole::Button)
        .filter(|n| edit.contains(n.rect().center()))
        .filter(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Undo") || l.starts_with("Redo"))
        })
        .count();
    assert_eq!(in_panel, 0, "an Undo or Redo button inside the edit panel");
    assert!(!support::header_undo(&h, "Undo")
        .accesskit_node()
        .is_disabled());
    let target = sdc_gui::ui::meshes::undo_target(&h.ctx).unwrap();
    let step = target.undo_label.as_ref().unwrap();
    let hdr = sdc_gui::ui::header::undo_button(Some(&target), true, None);
    assert_eq!(hdr.text, "Undo NIF edit");
    assert_eq!(hdr.name, format!("Undo (NIF edit history): {step}"));
    assert!(hdr.hover.contains(&format!("Undo NIF edit: {step}")));
    press(&mut h, egui::Modifiers::COMMAND, egui::Key::Z);
    assert_eq!(nif(&h), (0, true), "Ctrl+Z undid the NIF step");
}

/// GH6 (N6): the lines above the 3D frame give way, so the frame keeps 160 px, fully on screen, while the window has
/// the room (Review dragged up to 400 px at 1536x864). Taller than that the room is gone: the bottom panel's own cap is
/// in a main-team file, so past it the frame shrinks (the report's hand-off), but the lines above are already at their
/// least.
#[test]
fn the_preview_keeps_160_px_with_review_open() {
    let (w, hgt) = (1536.0, 864.0);
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let (_d, mut h) = in_the_meshes_view_sized(model, 1, egui::vec2(w, hgt));
    // A tall head: the open Plugin overrides list gives the lines above the frame something to give up (Note GJ5; the
    // Meshes bar's button row used to).
    h.state_mut().meshes.plugin_uses = (0..8)
        .map(|i| modscan::plugin_store::MeshUse {
            formid: i,
            edid: Some(format!("Rock{i}")),
            sig: "STAT".into(),
            plugin: "Skyrim.esm".into(),
            model_slot: 0,
            n_overrides: 0,
            swaps: vec![],
        })
        .collect();
    // The fixture's store has no plugin, so it reads as a scan that did not reach them; these uses say it did.
    h.state_mut().meshes.plugins_unread = false;
    h.run_steps(2);
    h.get_by_label("Plugin overrides (8)").click();
    h.run_steps(2);
    h.state_mut().model.open_review();
    h.run_steps(8);
    let mut tops = vec![];
    for review_h in [345.0, 380.0, 400.0, 440.0, 480.0] {
        let r = set_review_rect(&h, (w, hgt), review_h);
        h.run_steps(8);
        let frame = h
            .get_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
            .rect();
        if review_h <= 400.0 {
            assert!(
                frame.height() >= 159.5,
                "Review {review_h}: preview {frame:?}"
            );
            assert!(frame.max.y <= r.min.y, "{frame:?} under Review {r:?}");
        }
        tops.push(frame.min.y);
    }
    // The lines above give way first: the frame's top stops at the head's least once the room runs short.
    assert!(
        tops[0] > tops[4] + 20.0,
        "the head did not give way: {tops:?}"
    );
    assert_eq!(tops[3], tops[4], "the head is at its least: {tops:?}");
}

/// Note FI18 (1; HANDOFF 2026-11-01 owed item 1, GH3): the app hands the opened folder's output game paths to the
/// Meshes side each frame. Idle frames build nothing (the rev is unchanged); a newly added output reaches it on the
/// next frame.
#[test]
fn the_meshes_side_gets_a_new_output_path_on_the_next_frame() {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let png = |p: &Path| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::RgbImage::from_pixel(64, 64, image::Rgb([90, 120, 30]))
            .save(p)
            .unwrap();
    };
    let root = t.path().join("mod");
    png(&root.join("textures/xmead/ale.png"));
    let model = support::opened_as_the_app(root.clone(), t.path().join("export"));
    let mut app = sdc_gui::app::SdcApp::new(model);
    app.meshes.procs = sdc_gui::model::meshes::no_procs;
    let mut frame = eframe::Frame::_new_kittest();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            move |ui, app: &mut sdc_gui::app::SdcApp| eframe::App::ui(app, ui, &mut frame),
            app,
        );
    h.run_steps(4);
    let rev = h.state().model.output_game_paths().0;
    let builds = h.state().meshes.project_builds;
    h.run_steps(5);
    assert_eq!(h.state().model.output_game_paths().0, rev, "idle: same rev");
    assert_eq!(
        h.state().meshes.project_builds,
        builds,
        "idle frames build nothing"
    );
    png(&root.join("textures/xmead/mead.png"));
    h.state_mut().model.replan();
    assert!(h
        .state_mut()
        .model
        .wait_idle(std::time::Duration::from_secs(60)));
    let (rev2, paths) = h.state().model.output_game_paths();
    assert!(rev2 > rev);
    assert!(
        paths.iter().any(|p| p == "textures/xmead/mead.dds"),
        "{paths:?}"
    );
    h.step();
    assert!(
        h.state().meshes.project_builds > builds,
        "the Meshes side did not get the new paths"
    );
}

/// Note FI18 (2; HANDOFF owed item 2, GH6/N6; ruling R3): in the Meshes view with a NIF selected, the bottom panel
/// stops where the 3D frame keeps its 160 px (GH6). A Review dragged to 500 px at 1536x864 is cut down so the frame
/// keeps 160 px, fully above the panel; in the Textures view (NIF still selected) it stays 500, and 600 px stop at the
/// limit every view has (Note RB7), 240 px under the header.
#[test]
fn the_meshes_view_with_a_nif_has_the_tighter_limit_for_the_bottom_panel() {
    let (w, hgt) = (1536.0, 864.0);
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let (_d, mut h) = in_the_meshes_view_sized(model, 1, egui::vec2(w, hgt));
    assert!(h.state().meshes.selected_nif.is_some());
    h.state_mut().model.open_review();
    h.run_steps(8);
    let frame = h
        .get_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
        .rect();
    assert!(frame.height() >= 159.5, "default height: preview {frame:?}");
    let tall = |h: &mut AppH, height: f32| {
        set_review_rect(h, (w, hgt), height);
        h.run_steps(8);
    };
    tall(&mut h, 500.0);
    let capped = review_height(&h);
    assert!(capped < 500.0, "Meshes view: Review {capped}");
    let frame = h
        .get_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
        .rect();
    let top = hgt - capped;
    assert!(frame.height() >= 159.5, "500 px Review: preview {frame:?}");
    assert!(frame.max.y <= top + 0.5, "{frame:?} under Review at {top}");
    // The Textures view, the NIF still selected: only the general limit holds.
    sdc_gui::ui::header::set_meshes_view(&h.ctx, false);
    tall(&mut h, 500.0);
    assert!(h.state().meshes.selected_nif.is_some());
    assert_eq!(review_height(&h), 500.0, "Textures view: under its limit");
    tall(&mut h, 600.0);
    let above = support::panel(&h.ctx, "textures").height();
    assert!((above - 240.0).abs() <= 1.0, "Textures view: {above} left");
}

/// UI-D final review Minor 7: `NIF_ROOM`'s 211 px was measured at 1536x864; at 1280x720 a capped Review still leaves
/// the 3D frame its 160 px, fully above the panel.
#[test]
fn the_meshes_cap_keeps_160_px_at_1280x720() {
    let (w, hgt) = (1280.0, 720.0);
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let (_d, mut h) = in_the_meshes_view_sized(model, 1, egui::vec2(w, hgt));
    h.state_mut().model.open_review();
    h.run_steps(8);
    set_review_rect(&h, (w, hgt), 600.0);
    h.run_steps(8);
    let capped = review_height(&h);
    assert!(capped < 600.0, "Review {capped}");
    let frame = h
        .get_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
        .rect();
    assert!(frame.height() >= 159.5, "preview {frame:?}");
    assert!(frame.max.y <= hgt - capped + 0.5, "{frame:?} under Review");
}

/// The app in the Meshes view at `size`, the lit shape selected, five pending edits and the pending list open, and the
/// bottom panel on `tab` (Review opens at its default height).
fn slot_list_session(
    size: egui::Vec2,
    tab: sdc_gui::model::bottom::BottomTab,
) -> ((tempfile::TempDir, tempfile::TempDir), AppH) {
    use sdc_gui::model::bottom::BottomTab;
    app_data();
    // The mod folder lives as long as the session: a re-plan after it is gone reports input not found in a modal
    // Error dialog that lands over the footer and takes clicks meant for it.
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    // Built tall, so the head has room for the click on its header; the window shrinks to `size` after it.
    let (d, mut h) = in_the_meshes_view_sized(model, 5, egui::vec2(size.x, size.y.max(900.0)));
    let (shape, _) = lit_shape(h.state().meshes.edit.as_ref().unwrap());
    h.state_mut().meshes.select_edit(Selection::Shape(shape));
    h.run_steps(4);
    // The pending list is opened while the head still has room (no bottom panel yet): once Review is open the head is
    // cut to 48 px and its clipped header lies under the tab strip, where a click would hit a tab.
    let head = sdc_gui::ui::meshes::layout_rects(&h.ctx).unwrap().top;
    let header = h.get_by_label("Pending edits (5)").rect();
    assert!(
        head.contains_rect(header),
        "the pending header {header:?} is not reachable in the head {head:?}: the replay cannot open it"
    );
    h.get_by_label("Pending edits (5)").click();
    h.run_steps(8);
    assert!(
        h.query_by_label_contains("Revert 1:").is_some(),
        "no pending row is shown after the click on the header"
    );
    h.set_size(size);
    if tab == BottomTab::Review {
        h.state_mut().model.open_review();
    } else {
        h.state_mut().model.show_tab(tab);
    }
    h.run_steps(8);
    let header = h.get_by_label("Pending edits (5)");
    assert_eq!(
        header.accesskit_node().data().is_expanded(),
        Some(true),
        "the pending list is not expanded in the replay"
    );
    assert!(
        h.query_by_label_contains("Revert 1:").is_some(),
        "no pending row after the window shrank"
    );
    ((d, t), h)
}

/// Every slot field whose rect reaches below `limit` is clipped there (its `interact_rect` ends at `limit`, or is
/// empty); the replay must really have such a field.
/// The list is scrolled in 9 px steps until a field straddles the boundary (a field wholly under it has no node).
fn assert_slot_fields_clipped_below(h: &mut AppH, limit: f32) {
    let list = sdc_gui::ui::meshes::layout_rects(&h.ctx).unwrap().tab_area;
    let crossing_fields = |h: &AppH| -> Vec<_> {
        h.query_all_by_label_contains("path (slot ")
            .filter(|n| n.accesskit_node().role() == AkRole::TextInput)
            .map(|n| (n.accesskit_node().id(), n.rect()))
            .filter(|(_, r)| r.max.y > limit)
            .collect()
    };
    let mut crossing = crossing_fields(h);
    h.event(egui::Event::PointerMoved(list.center()));
    for _ in 0..30 {
        if !crossing.is_empty() {
            break;
        }
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -9.0),
            source: egui::MouseWheelSource::Wheel,
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(2);
        crossing = crossing_fields(h);
    }
    assert!(
        !crossing.is_empty(),
        "no slot field crosses or lies below the footer's top at {limit}"
    );
    for (node, rect) in crossing {
        let clipped = h.ctx.viewport(|v| {
            v.this_pass
                .widgets
                .layers()
                .flat_map(|(_, ws)| ws)
                .find(|w| w.id.accesskit_id().0 == (u128::from(node) >> 64) as u64)
                .map(|w| w.interact_rect)
        });
        let clipped = clipped.unwrap_or_else(|| panic!("no widget for the field at {rect:?}"));
        // Partly hidden: cut at the area's edge; wholly hidden: an empty (even negative) intersection.
        assert!(
            clipped.max.y <= limit + 0.5 || clipped.height() <= 0.0,
            "a slot field {rect:?} reaches below the footer at {limit} unclipped: {clipped:?}"
        );
    }
}

/// Review replay 109: with Review open at its default height at 1280x720 the slot list scrolls in its own area, which
/// ends above the footer; it no longer runs under it.
#[test]
fn with_review_open_the_slot_list_ends_above_the_footer_at_1280x720() {
    use sdc_gui::model::bottom::BottomTab;
    let (_d, mut h) = slot_list_session(egui::vec2(1280.0, 720.0), BottomTab::Review);
    let r = sdc_gui::ui::meshes::layout_rects(&h.ctx).unwrap();
    assert!(r.tab_area.max.y <= r.footer.min.y + 0.5, "{r:?}");
    assert_slot_fields_clipped_below(&mut h, r.footer.min.y);
}

/// Review replay 109: with the Problems panel open at 1536x864 the slot list keeps the 200 px of `TAB_MIN_H`.
#[test]
fn with_problems_open_the_slot_list_keeps_200_px_at_1536x864() {
    use sdc_gui::model::bottom::BottomTab;
    let (_d, mut h) = slot_list_session(egui::vec2(1536.0, 864.0), BottomTab::Problems);
    let r = sdc_gui::ui::meshes::layout_rects(&h.ctx).unwrap();
    assert!(r.tab_area.height() >= 200.0 - 0.5, "{r:?}");
    assert!(r.tab_area.max.y <= r.footer.min.y + 0.5, "{r:?}");
    assert_slot_fields_clipped_below(&mut h, r.footer.min.y);
}

/// Fix round 1, Important 1: egui applies a scroll area's scrolled minimum (64 by default) after its maximum, so the
/// head's floor is `TOP_MIN_H` = 48 only when it is set. At 1280x720 with Review open the head is at its floor, and
/// the slot list gets what the 48 leaves (the default 64 would take 16 px more).
#[test]
fn the_head_keeps_its_own_48_px_floor_at_1280x720() {
    use sdc_gui::model::bottom::BottomTab;
    let (_d, h) = slot_list_session(egui::vec2(1280.0, 720.0), BottomTab::Review);
    let r = sdc_gui::ui::meshes::layout_rects(&h.ctx).unwrap();
    assert!(r.top.height() <= 48.0 + 0.5, "head consumed {r:?}");
    assert!(r.top.max.y <= r.tab_area.min.y, "head over the tabs: {r:?}");
    // 254 above the footer's top: the 48 head, its spacing, the strip, separators and editing line (about 60 and 3),
    // leaves the rest to the slot list.
    let room = r.footer.min.y - r.top.min.y;
    let below_head = r.tab_area.height() + (r.tab_area.min.y - r.top.max.y);
    assert!(
        (room - r.top.height() - below_head).abs() <= 0.5,
        "{r:?}: the panel's room {room} is not head + tabs + slot list"
    );
    assert!(r.tab_area.height() >= 138.0, "slot list {r:?}");
}

/// Fix round 1, Important 2: a slot list wide enough for a horizontal bar (the edit panel dragged to 300 px) keeps
/// its whole OUTER rect, the bar included, above the footer. The inner viewport alone would end 6 px lower.
#[test]
fn a_horizontal_bar_stays_above_the_footer_at_1280x720() {
    use sdc_gui::model::bottom::BottomTab;
    let (_d, mut h) = slot_list_session(egui::vec2(1280.0, 720.0), BottomTab::Review);
    drag_edit_panel_to(&h.ctx, 300.0);
    h.run_steps(6);
    let r = sdc_gui::ui::meshes::layout_rects(&h.ctx).unwrap();
    let bars: Vec<_> = h
        .query_all_by_role(AkRole::ScrollBar)
        .map(|n| n.rect())
        .filter(|b| b.width() > b.height() && r.tab_area.contains_rect(b.shrink(0.5)))
        .collect();
    assert_eq!(bars.len(), 1, "the slot list shows a horizontal bar: {r:?}");
    assert!(
        bars[0].max.y <= r.footer.min.y + 0.5,
        "bar {:?} under {r:?}",
        bars[0]
    );
    assert!(r.tab_area.max.y <= r.footer.min.y + 0.5, "outer rect {r:?}");
    // Task 10 (E6-Y4): both footer buttons stay whole inside the footer at this width
    for name in ["Review…", "Show in Explorer: the draft"] {
        let b = h.get_by_label(name).rect();
        assert!(r.footer.contains_rect(b), "{name} {b:?} outside {r:?}");
    }
}

/// Fix round 1, Important 3: an open Diff (a 160 px list) at 1280x720 with Review open would push the tab strip and
/// the slot list into the footer; its list gives way instead, down to 40 px, and the editor keeps its floors.
#[test]
fn an_open_diff_gives_way_before_the_editor_loses_its_floors_at_1280x720() {
    use sdc_gui::model::bottom::BottomTab;
    let (_d, mut h) = slot_list_session(egui::vec2(1280.0, 720.0), BottomTab::Review);
    let path = h.state().meshes.edit.as_ref().unwrap().data_path.clone();
    let lines: Vec<String> = (0..20).map(|i| format!("block {i}: changed")).collect();
    h.state_mut().meshes.nif_diff_view = Some((path, lines));
    h.run_steps(8);
    let r = sdc_gui::ui::meshes::layout_rects(&h.ctx).unwrap();
    assert!(
        r.top.max.y <= r.tab_area.min.y + 0.5,
        "head over the slot list: {r:?}"
    );
    assert!(
        r.tab_area.max.y <= r.footer.min.y + 0.5,
        "slot list under the footer: {r:?}"
    );
    assert!(r.tab_area.height() >= 48.0 - 0.5, "slot list {r:?}");
    for tab in [
        "Shader tab",
        "Alpha tab",
        "Controllers tab",
        "Extra data tab",
    ] {
        let b = h.get_by_label(tab).rect();
        assert!(b.max.y <= r.footer.min.y + 0.5, "{tab} {b:?} under {r:?}");
        assert!(
            b.min.y >= r.top.max.y - 0.5,
            "{tab} {b:?} inside the head {r:?}"
        );
    }
    // The Diff list scrolls in its own bar: 40 to 160 px, strictly under its 160 px cap here.
    let bars: Vec<_> = h
        .query_all_by_role(AkRole::ScrollBar)
        .map(|n| n.rect())
        .filter(|b| b.height() > b.width() && r.footer.contains_rect(b.shrink(0.5)))
        .collect();
    assert_eq!(bars.len(), 1, "the Diff list's bar: {bars:?} in {r:?}");
    let list = bars[0].height();
    assert!(
        (40.0 - 0.5..160.0 - 0.5).contains(&list),
        "Diff list {list} px"
    );
}

/// The interact rect (clipped) of the widget behind an AccessKit node, from the last drawn pass.
fn interact_rect_of(h: &AppH, node: egui::accesskit::NodeId) -> Option<egui::Rect> {
    h.ctx.viewport(|v| {
        v.this_pass
            .widgets
            .layers()
            .flat_map(|(_, ws)| ws)
            .find(|w| w.id.accesskit_id() == node)
            .map(|w| w.interact_rect)
    })
}

/// Fix round 2, Important (new): below the height where the editor's floors fit above the footer, the footer stays
/// whole and clickable and nothing of the editor (head, tab strip) interacts inside it. Reserving a bottom panel only
/// moves the parent's cursor boundary; the editor above is clipped to the rect over the footer.
#[test]
fn under_the_limit_no_editor_widget_interacts_inside_the_footer() {
    use sdc_gui::model::bottom::BottomTab;
    let mut crossed = 0;
    for hgt in [480.0, 440.0, 400.0, 360.0] {
        let (_d, mut h) = slot_list_session(egui::vec2(1280.0, hgt), BottomTab::Review);
        let path = h.state().meshes.edit.as_ref().unwrap().data_path.clone();
        let lines: Vec<String> = (0..20).map(|i| format!("block {i}: changed")).collect();
        h.state_mut().meshes.nif_diff_view = Some((path, lines));
        h.run_steps(8);
        let r = sdc_gui::ui::meshes::layout_rects(&h.ctx).unwrap();
        // The panel is too short for the floors: the strip (about 24 px) does not fit above the footer.
        if r.footer.min.y > r.top.max.y + 24.0 {
            continue;
        }
        // Every expected widget must be found (a missing node fails, naming it). A widget that is clipped has an
        // interact rect that ends at the footer's top or is empty; one with none counts as contained only when its
        // layout rect lies wholly under the footer's top.
        for name in [
            "Shader tab",
            "Alpha tab",
            "Controllers tab",
            "Extra data tab",
            "Show only this shape",
            "Pending edits (5)",
            "Revert 1:",
        ] {
            let n = h
                .query_all_by_label_contains(name)
                .next()
                .unwrap_or_else(|| panic!("{hgt}: no node for {name}: {r:?}"));
            let layout = n.rect();
            let id = n.accesskit_node().id();
            let id = egui::accesskit::NodeId((u128::from(id) >> 64) as u64);
            match interact_rect_of(&h, id) {
                Some(i) => assert!(
                    i.max.y <= r.footer.min.y + 0.5 || i.height() <= 0.0,
                    "{hgt}: {name} interacts under the footer: {i:?}, {r:?}"
                ),
                None => assert!(
                    layout.min.y >= r.footer.min.y - 0.5,
                    "{hgt}: {name} at {layout:?} has no interact rect and is not under the footer: {r:?}"
                ),
            }
        }
        crossed += 1;
        // The footer is whole: its Close button still takes the click.
        // The accessibility bounds include clipped space. Hit the visible part after the resize settles.
        let close = h.get_by_label("Close the diff");
        let node = egui::accesskit::NodeId((u128::from(close.accesskit_node().id()) >> 64) as u64);
        let hit = interact_rect_of(&h, node)
            .expect("Close interaction")
            .intersect(r.footer);
        assert!(hit.is_positive(), "{hgt}: Close is clipped: {hit:?}");
        let point = hit.center();
        h.hover_at(point);
        h.step();
        h.event(egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        });
        h.step();
        h.event(egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        });
        h.run_steps(4);
        assert!(
            h.state().meshes.nif_diff_view.is_none(),
            "{hgt}: the footer's Close took no click"
        );
    }
    assert!(crossed >= 1, "no window height reached the limit");
}

/// Fix round 2, Important 3: egui's 64 px scrolled minimum applies to the Diff list too, so a cap between 40 and 64
/// px was not obeyed (a cap of 60 gave 64 and the slot list fell to 44). At 1280x560 with Review open the panel leaves
/// 312 px of room (323 at 720 and above): the list is its cap, under 64, and the slot list keeps its 48.
#[test]
fn a_diff_cap_under_64_px_is_obeyed_at_1280x560() {
    use sdc_gui::model::bottom::BottomTab;
    let (_d, mut h) = slot_list_session(egui::vec2(1280.0, 560.0), BottomTab::Review);
    let path = h.state().meshes.edit.as_ref().unwrap().data_path.clone();
    let lines: Vec<String> = (0..20).map(|i| format!("block {i}: changed")).collect();
    h.state_mut().meshes.nif_diff_view = Some((path, lines));
    h.run_steps(8);
    let r = sdc_gui::ui::meshes::layout_rects(&h.ctx).unwrap();
    assert!(r.tab_area.height() >= 48.0 - 0.5, "slot list {r:?}");
    assert!(
        r.tab_area.max.y <= r.footer.min.y + 0.5,
        "slot list under the footer: {r:?}"
    );
    let bars: Vec<_> = h
        .query_all_by_role(AkRole::ScrollBar)
        .map(|n| n.rect())
        .filter(|b| b.height() > b.width() && r.footer.contains_rect(b.shrink(0.5)))
        .collect();
    assert_eq!(bars.len(), 1, "the Diff list's bar: {bars:?} in {r:?}");
    // The list is its cap: the panel's room is 312 px here (footer bottom 430 - head top 118), less the editor's floors
    // (48 head + 3 spacing + 60 strip + 48 slot list) and the 93 px the footer takes besides its list: 60 px.
    let list = bars[0].height();
    assert!(
        (list - 60.0).abs() <= 0.5,
        "Diff list {list} px, its cap is 60 here: {r:?}"
    );
}

/// Fix round 1: after one pass of a first frame (the cached tab height still its first-frame 28 px) no part of the
/// editor reaches below the footer's top, and the head is over the slot list, not on it.
#[test]
fn the_first_pass_puts_no_part_of_the_editor_under_the_footer() {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let (_d, mut h) = in_the_meshes_view_steps(model, 5, egui::vec2(1280.0, 720.0));
    let (shape, _) = lit_shape(h.state().meshes.edit.as_ref().unwrap());
    h.state_mut().meshes.select_edit(Selection::Shape(shape));
    h.state_mut().model.open_review();
    // A frame can run more than one pass, and a later pass would have measured the strip: allow one.
    h.ctx
        .options_mut(|o| o.max_passes = std::num::NonZeroUsize::new(1).unwrap());
    h.step();
    let r =
        sdc_gui::ui::meshes::layout_rects(&h.ctx).expect("the edit panel drew in the first pass");
    // The rects are those of a pass that split the room with the 28 px estimate.
    assert_eq!(r.tabs_h, 28.0, "not the first pass of the panel: {r:?}");
    assert!(
        r.top.max.y <= r.tab_area.min.y + 0.5,
        "head over the slot list: {r:?}"
    );
    assert!(
        r.tab_area.max.y <= r.footer.min.y + 0.5,
        "slot list under the footer: {r:?}"
    );
    assert!(r.tab_area.height() > 0.0, "{r:?}");
}

fn review_height(h: &AppH) -> f32 {
    support::panel(&h.ctx, "bottom").height()
}

/// Gives the panel the user's height `review_h` in a `w` x `hgt` window, as a drag of its edge would; returns its rect.
fn set_review_rect(h: &AppH, (w, hgt): (f32, f32), review_h: f32) -> egui::Rect {
    sdc_gui::ui::bottom::restore_height(&h.ctx, review_h);
    egui::Rect::from_min_size(
        egui::pos2(8.0, hgt - review_h),
        egui::vec2(w - 16.0, review_h),
    )
}

/// Note RB: with a NIF open in Meshes the panel's top edge is the same on every tab, at the default height, after a drag
/// and at the cap, and a height under the cap is the same in Textures.
#[test]
fn every_tab_has_one_height_in_the_meshes_view_too() {
    use sdc_gui::model::bottom::BottomTab;
    let (w, hgt) = (1536.0, 864.0);
    app_data();
    let t = tempfile::tempdir().unwrap();
    let mut model = support::opened(&t.path().join("mod"));
    model.messages.clear();
    let (_d, mut h) = in_the_meshes_view_sized(model, 1, egui::vec2(w, hgt));
    h.state_mut().model.open_review();
    let edges = |h: &mut AppH| {
        [
            BottomTab::Problems,
            BottomTab::Review,
            BottomTab::Messages,
            BottomTab::Files,
        ]
        .map(|tab| {
            h.state_mut().model.messages.clear();
            h.state_mut().model.show_tab(tab);
            h.run_steps(4);
            h.get_by_label("▼").rect().top()
        })
    };
    let same = |e: [f32; 4]| e.iter().all(|x| (x - e[0]).abs() <= 1.0);
    let fresh = edges(&mut h);
    assert!(same(fresh), "at the default height: {fresh:?}");
    for height in [200.0, 500.0] {
        set_review_rect(&h, (w, hgt), height);
        let meshes = edges(&mut h);
        assert!(same(meshes), "{height} px in Meshes: {meshes:?}");
        sdc_gui::ui::header::set_meshes_view(&h.ctx, false);
        let textures = edges(&mut h);
        assert!(same(textures), "{height} px in Textures: {textures:?}");
        assert_eq!(review_height(&h), height, "in Textures");
        if height == 200.0 {
            assert!(same([meshes[0], textures[0], meshes[0], meshes[0]]));
        }
        sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
        h.run_steps(4);
    }
}

/// Note FI18 (2): the default height obeys the cap too. At 1536x600 the default (240) is over it.
#[test]
fn reviews_default_height_obeys_the_meshes_cap() {
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let (_d, mut h) = in_the_meshes_view_sized(model, 1, egui::vec2(1536.0, 600.0));
    h.state_mut().model.open_review();
    h.run_steps(8);
    let r = review_height(&h);
    assert!((120.0..239.0).contains(&r), "Review opened at {r}");
}

/// Note FI18 (2; review minor 1): the cap is the Meshes view's limit, not the user's height. A Review set to 500 px in
/// the Textures view is capped for frames in the Meshes view and is 500 px again back in the Textures view (the
/// panel state is written once, as a drag would, and not re-injected).
#[test]
fn the_meshes_cap_keeps_the_users_review_height() {
    let (w, hgt) = (1536.0, 864.0);
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let (_d, mut h) = in_the_meshes_view_sized(model, 1, egui::vec2(w, hgt));
    h.state_mut().model.open_review();
    sdc_gui::ui::header::set_meshes_view(&h.ctx, false);
    h.run_steps(4);
    set_review_rect(&h, (w, hgt), 500.0);
    h.run_steps(4);
    assert_eq!(review_height(&h), 500.0, "Textures view: Review");
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(4);
    assert!(review_height(&h) < 500.0, "Meshes view: capped");
    h.get_by_label("Settings…").click();
    h.run_steps(4);
    h.get_by_label("Back to meshes");
    assert_eq!(review_height(&h), 500.0, "Settings covers the NIF preview");
    h.get_by_label("Back to meshes").click();
    h.run_steps(4);
    assert!(
        review_height(&h) < 500.0,
        "Back restores the NIF preview cap"
    );
    sdc_gui::ui::header::set_meshes_view(&h.ctx, false);
    h.run_steps(4);
    assert_eq!(review_height(&h), 500.0, "back in the Textures view");
}

/// Note RB1: two caps in a row, the second tighter, leave the user's height as it was, and so does a window too low for
/// it. Catches a cap that is stored as the height the next one starts from.
#[test]
fn caps_in_a_row_keep_the_users_height() {
    let size = egui::vec2(1536.0, 864.0);
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let (_d, mut h) = in_the_meshes_view_sized(model, 1, size);
    h.state_mut().model.open_review();
    sdc_gui::ui::header::set_meshes_view(&h.ctx, false);
    h.run_steps(4);
    set_review_rect(&h, (size.x, size.y), 500.0);
    h.run_steps(4);
    assert_eq!(review_height(&h), 500.0, "guard: the user's height");
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(4);
    let first = review_height(&h);
    h.set_size(egui::vec2(size.x, 720.0));
    h.run_steps(4);
    let second = review_height(&h);
    assert!(second < first && first < 500.0, "{second} {first}");
    h.set_size(size);
    h.run_steps(4);
    assert_eq!(review_height(&h), first, "the first cap again");
    sdc_gui::ui::header::set_meshes_view(&h.ctx, false);
    h.run_steps(4);
    assert_eq!(review_height(&h), 500.0, "back in the Textures view");
    h.set_size(egui::vec2(size.x, 500.0));
    h.run_steps(4);
    assert!(review_height(&h) < 500.0, "guard: the window is lower");
    h.set_size(size);
    h.run_steps(4);
    assert_eq!(review_height(&h), 500.0, "after the low window");
}

/// Note RB2: under the lowest Meshes cap, 120 px, every tab's list ends inside the panel, Review's above its footer, and
/// Review's sections and lists can be scrolled to.
#[test]
fn every_tab_stays_usable_under_the_lowest_meshes_cap() {
    use sdc_gui::model::bottom::BottomTab;
    app_data();
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("mod");
    support::write_undecided_pngs(&root, 12);
    let model = support::opened(&root);
    let (_d, mut h) = in_the_meshes_view_sized(model, 1, egui::vec2(1536.0, 480.0));
    for i in 0..30 {
        let note = format!("note {i}");
        (h.state_mut().model.messages).notify(sdc_gui::model::messages::Severity::Info, note);
    }
    h.state_mut().model.reencode_all = true;
    h.state_mut().model.open_review();
    for tab in [
        BottomTab::Problems,
        BottomTab::Messages,
        BottomTab::Files,
        BottomTab::Review,
    ] {
        h.state_mut().model.show_tab(tab);
        h.run_steps(6);
        let panel = support::panel(&h.ctx, "bottom");
        assert!((panel.height() - 120.0).abs() <= 1.0, "{tab:?}: {panel:?}");
        let floor = if tab == BottomTab::Review {
            support::panel(&h.ctx, "review-footer").top()
        } else {
            panel.bottom()
        };
        let top = h.get_by_label("▼").rect().bottom();
        let bars: Vec<_> = h
            .query_all_by_role(AkRole::ScrollBar)
            .map(|n| n.rect())
            .filter(|r| r.top() >= top && r.top() < floor)
            .collect();
        assert!(tab == BottomTab::Files || !bars.is_empty(), "{tab:?}");
        for r in bars {
            assert!(r.bottom() <= floor + 1.0, "{tab:?}: {r:?} past {floor}");
        }
        if tab == BottomTab::Review {
            let over = egui::pos2(60.0, (top + floor) / 2.0);
            for name in ["Accept all suggestions", "What will be written"] {
                support::wheel_to(&mut h, over, (top, floor), name, |h| {
                    h.query_all_by_label(name).next().map(|n| n.rect())
                });
            }
        }
    }
}

/// UI-D final review Minor 8: a drag of Review's edge in the Meshes view that ends at the cap is the user's height
/// too; the Textures view keeps it and does not restore the older 600 px.
#[test]
fn a_drag_to_the_cap_is_the_users_height() {
    let (w, hgt) = (1536.0, 864.0);
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let (_d, mut h) = in_the_meshes_view_sized(model, 1, egui::vec2(w, hgt));
    h.state_mut().model.open_review();
    sdc_gui::ui::header::set_meshes_view(&h.ctx, false);
    h.run_steps(4);
    set_review_rect(&h, (w, hgt), 600.0);
    h.run_steps(4);
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(4);
    let capped = review_height(&h);
    assert!(capped < 600.0, "Meshes view: capped");
    // Drag the top edge up: the panel stays at the cap.
    let edge = egui::pos2(w / 2.0, hgt - capped);
    h.event(egui::Event::PointerMoved(edge));
    h.run_steps(2);
    h.event(egui::Event::PointerButton {
        pos: edge,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    for dy in [10.0, 20.0, 30.0] {
        h.event(egui::Event::PointerMoved(edge - egui::vec2(0.0, dy)));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton {
        pos: edge - egui::vec2(0.0, 30.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(4);
    assert!((review_height(&h) - capped).abs() < 1.0, "still at the cap");
    sdc_gui::ui::header::set_meshes_view(&h.ctx, false);
    h.run_steps(4);
    assert!(
        (review_height(&h) - capped).abs() < 1.0,
        "the Textures view restored {} over the user's {capped}",
        review_height(&h)
    );
}

/// GH7 (N7): the shader form numbers slots from 1, and the NIF's own index is on hover.
#[test]
fn texture_slots_are_numbered_from_one_with_the_nif_index_on_hover() {
    let mut m = direct(scenes::shared_alpha_and_set());
    select(&mut m, "A");
    let mut h = view(m);
    h.run_steps(2);
    h.get_by_role_and_label(AkRole::TextInput, "Diffuse path (slot 1)");
    h.get_by_role_and_label(AkRole::Button, "Browse for Diffuse (slot 1)");
    assert!(h.query_by_label_contains("(slot 0)").is_none());
    let edit = support::panel(&h.ctx, "meshes-edit");
    let name = h
        .query_all_by_label("Diffuse")
        .find(|n| edit.contains(n.rect().center()))
        .expect("the slot's name in the form");
    name.hover();
    h.run_steps(30);
    h.get_by_label_contains("NIF texture index 0");
}

/// Note IW6: the edit Browse list follows the scan, not only the filter text: a texture a completed rescan found is
/// listed when the popup is opened again with the same (empty) filter.
#[test]
fn the_edit_browse_shows_a_texture_a_rescan_added() {
    let (d, mut m) = session(false);
    m.open_edit();
    let shape = lit_shape(m.edit.as_ref().unwrap()).0;
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(2);
    let browse = "Browse for Diffuse (slot 1)";
    h.get_by_role_and_label(AkRole::Button, browse).click();
    h.run_steps(4);
    h.get_by_label_contains("new.dds");
    h.get_by_role_and_label(AkRole::Button, browse).click(); // closed
    h.run_steps(4);
    std::fs::write(d.path().join("mods/A/textures/added.dds"), b"dds").unwrap();
    let before = h.state().scan_rev();
    let m = h.state_mut();
    m.request_scan();
    assert!(m.take_request());
    m.start();
    let t = Instant::now();
    m.poll();
    while m.scanning() || m.rows_loading() {
        assert!(t.elapsed() < Duration::from_secs(60), "scan did not end");
        std::thread::sleep(Duration::from_millis(10));
        m.poll();
    }
    assert_eq!(m.error, None);
    assert_eq!(m.scan_rev(), before + 1, "a completed scan");
    // The reload ended the clean session; the next one reaches the same popup state.
    assert!(m.edit.is_none());
    let c = m.nifs[0].copy_id;
    m.select_nif(c);
    m.open_edit();
    let shape = lit_shape(m.edit.as_ref().unwrap()).0;
    m.select_edit(Selection::Shape(shape));
    h.run_steps(4);
    h.get_by_role_and_label(AkRole::Button, browse).click();
    h.run_steps(4);
    h.get_by_label_contains("added.dds");
}

/// An open texture Browse stops at 200 names, filters them, and a click picks the path.
#[test]
fn the_edit_browse_stops_at_200_names_and_picks_one() {
    let d = files(false);
    for i in 0..200 {
        put(
            d.path(),
            &format!("mods/A/textures/t/{i:03}.dds"),
            Some(b"dds"),
        );
    }
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    assert_eq!(m.texture_paths("", 1000).len(), 201);
    m.open_edit();
    let shape = lit_shape(m.edit.as_ref().unwrap()).0;
    m.select_edit(Selection::Shape(shape));
    let mut h = view(m);
    h.run_steps(2);
    let browse = "Browse for Diffuse (slot 1)";
    h.get_by_role_and_label(AkRole::Button, browse).click();
    h.run_steps(4);
    h.get_by_label_contains("t/000.dds");
    // The popup holds the 200-name limit: new.dds and t/000..t/198, not t/199.
    h.get_by_label_contains("t/198.dds");
    assert!(h.query_by_label_contains("t/199.dds").is_none());
    h.get_by_role_and_label(AkRole::TextInput, "Filter textures")
        .focus();
    h.run_steps(1);
    h.get_by_role_and_label(AkRole::TextInput, "Filter textures")
        .type_text("t/19");
    h.run_steps(4);
    h.get_by_label_contains("t/199.dds");
    assert!(h.query_by_label_contains("t/000.dds").is_none(), "filtered");
    h.get_by_label_contains("t/190.dds").click();
    h.run_steps(4);
    let field = h.get_by_role_and_label(AkRole::TextInput, "Diffuse path (slot 1)");
    assert_eq!(field.value().as_deref(), Some("textures\\t\\190.dds"));
}

/// GH7: the form shows the set editor's name for a True PBR slot, and keeps its own where the set editor has none.
#[test]
fn true_pbr_slots_use_the_set_editors_names() {
    const PBR: u32 = 1 << 23;
    assert_eq!(edit_slot_shown(0, 0, PBR, 2), "Emissive");
    assert_eq!(edit_slot_shown(0, 0, PBR, 7), "Subsurface / Coat diffuse");
    assert_eq!(edit_slot_shown(0, 0, PBR, 6), "Coat normal / Fuzz");
    assert_eq!(edit_slot_shown(0, 0, PBR, 5), "RMAOS");
    // No set editor label outside True PBR: the form's own names stay.
    assert_eq!(edit_slot_shown(0, 0, 0, 2), "Rim / back-light");
    assert_eq!(edit_slot_shown(1, 0, 0, 4), "Env cube");
}

/// GH2 (N2, the brief's test): Ctrl+Z after Add alpha takes the alpha op back out (the header's step is named for it).
#[test]
fn ctrl_z_undoes_add_alpha() {
    let (_t, _d, mut h) = both_histories(0);
    let m = &mut h.state_mut().meshes;
    let e = m.edit.as_ref().unwrap();
    let (shape, _) = lit_shape(e);
    assert!(
        e.model.shape(shape).unwrap().alpha.is_none(),
        "the fixture's lit shape has no alpha"
    );
    let at = nif::edit::anchor_shape(&e.model, shape);
    m.edit_push(
        vec![Op::AddAlpha {
            at,
            flags: 0x00ED,
            threshold: 128,
        }],
        None,
    );
    m.edit.as_mut().unwrap().flush();
    h.run_steps(4);
    let add_alpha = |h: &AppH| {
        let e = h.state().meshes.edit.as_ref().unwrap();
        e.doc
            .ops
            .iter()
            .filter(|d| matches!(d.op, Op::AddAlpha { .. }))
            .count()
    };
    assert_eq!(add_alpha(&h), 1);
    assert_eq!(
        h.state().meshes.edit.as_ref().unwrap().history.undo_label(),
        Some("Add alpha")
    );
    press(&mut h, egui::Modifiers::COMMAND, egui::Key::Z);
    assert_eq!(add_alpha(&h), 0, "Ctrl+Z took the Add alpha back");
}

/// GH7: a pending texture row ("Texture slot 2") gives the NIF's own index on hover.
#[test]
fn a_pending_texture_row_gives_the_nif_index_on_hover() {
    let (_d, mut m) = export_session();
    m.open_edit();
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let set = e.model.lighting[&shader].texture_set.unwrap();
    let base = String::from_utf8_lossy(&e.model.texsets[&set].raw.slots[1]).into_owned();
    let on_shape = nif::edit::anchor_shape(&e.model, shape);
    // A path outside Windows-1252 is refused: a red row, so the pending list is open.
    m.edit_push(
        vec![Op::SetTexturePath {
            at: on_shape,
            slot: 1,
            path: "textures\\\u{4e2d}.dds".into(),
            base,
        }],
        None,
    );
    let mut h = view(m);
    h.run_steps(3);
    h.get_by_label_contains(": Texture slot 2: ").hover();
    h.run_steps(30);
    h.get_by_label("NIF texture index 1");
}

// ---- Review E6: the footer names the draft, with Show in Explorer ----

#[test]
fn the_footer_names_the_draft_with_show_in_explorer() {
    app_data();
    let t = tempfile::tempdir().unwrap();
    // the project is the opened folder's textures folder
    let p = t.path().join("mod").join("textures");
    let model = support::opened(&t.path().join("mod"));
    let (_d, mut h) = in_the_meshes_view(model, 1);
    h.get_by_label_contains(&format!("Draft saved in {}", draft(&p).display()));
    h.state_mut().shell_log = Some(vec![]);
    h.get_by_label("Show in Explorer: the draft").click();
    h.run_steps(4);
    assert_eq!(
        h.state().shell_log,
        Some(vec![sdc_gui::model::shell::ShellRequest::Reveal(draft(&p))])
    );
}

/// The app with no project open and one NIF edit open (a plain autosave holds it).
fn app_with_no_project() -> (tempfile::TempDir, AppH) {
    app_data();
    let d = files(false);
    let mut model = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        support::session(),
    );
    model.set_export_folder(d.path().join("mods").join(EDIT_MOD));
    let mut app = sdc_gui::app::SdcApp::new(model);
    app.meshes.procs = sdc_gui::model::meshes::no_procs;
    app.meshes.store_path = Some(d.path().join("scan.db"));
    scan_and_select(&mut app.meshes, d.path());
    app.meshes.open_edit();
    gloss(&mut app.meshes, 12.5);
    assert_eq!(app.meshes.error, None);
    let mut frame = eframe::Frame::_new_kittest();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            move |ui, app: &mut sdc_gui::app::SdcApp| eframe::App::ui(app, ui, &mut frame),
            app,
        );
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(4);
    (d, h)
}

#[test]
fn with_no_project_the_footer_names_the_autosave() {
    let (d, mut h) = app_with_no_project();
    assert!(autosave(&d).is_file(), "the plain autosave is written");
    h.get_by_label_contains(&format!("Draft saved in {}", autosave(&d).display()));
    h.state_mut().shell_log = Some(vec![]);
    h.get_by_label("Show in Explorer: the draft").click();
    h.run_steps(4);
    assert_eq!(
        h.state().shell_log,
        Some(vec![sdc_gui::model::shell::ShellRequest::Reveal(autosave(
            &d
        ))])
    );
}

/// Ruling E6-Y2: the saved line's text is built once for one path, width and font, not on every frame; another path
/// builds it again.
#[test]
fn the_saved_line_builds_its_text_once_for_one_path_and_width() {
    let (_d, mut h) = app_with_no_project();
    let first = sdc_gui::ui::meshes::draft_text_builds();
    assert!(first >= 1, "the line was built");
    h.run_steps(10);
    assert_eq!(
        sdc_gui::ui::meshes::draft_text_builds(),
        first,
        "no rebuild"
    );
    // another width cuts the line again, the same path does not rebuild its full text
    drag_edit_panel_to(&h.ctx, 300.0);
    h.run_steps(6);
    assert!(
        sdc_gui::ui::meshes::draft_text_builds() > first,
        "a new width"
    );
}

/// Ruling E6-Y9: A is saved, its draft cannot be replaced (read only), and an edit to B fails to save: the line does not
/// name the draft, which holds A, not B; undoing back to A names it again with no write.
#[test]
fn an_unsaved_edit_hides_the_draft_and_an_undo_to_the_written_ops_names_it() {
    let (_d, mut m, p) = session_in_project("p", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    let before = std::fs::read(draft(&p)).unwrap();
    read_only(&draft(&p), true);
    gloss(&mut m, 13.5);
    assert_eq!(
        std::fs::read(draft(&p)).unwrap(),
        before,
        "the draft still holds A"
    );
    assert_eq!(
        m.edit.as_ref().unwrap().draft_off_reason(),
        Some("The last save failed. Make another edit to try again.")
    );
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains("Draft not saved yet");
    assert!(h
        .get_by_label("Show in Explorer: the draft")
        .accesskit_node()
        .is_disabled());
    assert!(h.state_mut().edit.as_mut().unwrap().undo());
    h.run_steps(4);
    read_only(&draft(&p), false);
    h.get_by_label_contains(&format!("Draft saved in {}", draft(&p).display()));
    assert!(!h
        .get_by_label("Show in Explorer: the draft")
        .accesskit_node()
        .is_disabled());
    assert_eq!(h.state().edit.as_ref().unwrap().draft_off_reason(), None);
}

/// Ruling E6-Y8: the disabled button's hover follows the state.
#[test]
fn the_disabled_draft_button_says_why() {
    // a fresh session
    let (_d, mut m) = export_session();
    m.open_edit();
    assert_eq!(
        m.edit.as_ref().unwrap().draft_off_reason(),
        Some("The draft is saved with your first edit.")
    );
    // a drag that waits for its save
    tick(&mut m, 40.5);
    assert_eq!(
        m.edit.as_ref().unwrap().draft_off_reason(),
        Some("Finish the edit to save the draft.")
    );
    // no draft location
    let m = direct(fixture("TestNifFile_Animated_LE.nif"));
    assert_eq!(
        m.edit.as_ref().unwrap().draft_off_reason(),
        Some("This edit has no draft location.")
    );
}

/// Ruling E6-Y8: the sentence is the button's hover on screen.
#[test]
fn the_disabled_draft_button_shows_its_reason_on_hover() {
    let (_d, mut m) = export_session();
    m.open_edit();
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label("Show in Explorer: the draft").hover();
    h.run_steps(30);
    h.get_by_label("The draft is saved with your first edit.");
}

/// A session in project `p` whose draft cannot be written (`_sdc` is a file), with one edit that failed to save.
fn session_with_a_failed_first_save() -> (tempfile::TempDir, MeshesModel) {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    std::fs::write(p.join("_sdc"), b"a file where the folder goes").unwrap();
    m.set_project_root(Some(&p));
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(
        m.edit.as_ref().unwrap().draft_off_reason(),
        Some("The last save failed. Make another edit to try again.")
    );
    (d, m)
}

/// The footer's hover text of the disabled Show in Explorer, on screen.
fn hover_reason(h: &mut Harness<'static, MeshesModel>, text: &str) {
    h.run_steps(4);
    h.get_by_label("Show in Explorer: the draft").hover();
    h.run_steps(30);
    h.get_by_label(text);
}

/// Ruling E6-Y8, on screen: a failed save.
#[test]
fn the_failed_save_hover_is_on_screen() {
    let (_d, m) = session_with_a_failed_first_save();
    hover_reason(
        &mut view(m),
        "The last save failed. Make another edit to try again.",
    );
}

/// Ruling E6-Y10: after a failed save the next drag has made the edit the hover asked for.
#[test]
fn a_drag_after_a_failed_save_says_finish_the_edit() {
    let (_d, mut m) = session_with_a_failed_first_save();
    tick(&mut m, 40.5);
    hover_reason(&mut view(m), "Finish the edit to save the draft.");
}

/// Ruling E6-Y8, on screen: a session with no draft location.
#[test]
fn the_no_location_hover_is_on_screen() {
    let m = direct(fixture("TestNifFile_Animated_LE.nif"));
    hover_reason(&mut view(m), "This edit has no draft location.");
}

/// Ruling E6-Y10: A is saved, the save of B fails, and a drag to C is a pending save that has not failed: the line
/// keeps naming the draft, which holds A.
#[test]
fn a_drag_after_a_failed_save_keeps_naming_the_draft() {
    let (_d, mut m, p) = session_in_project("p", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    read_only(&draft(&p), true);
    gloss(&mut m, 13.5);
    assert_eq!(m.edit.as_ref().unwrap().draft_on_disk(), None, "B failed");
    tick(&mut m, 40.5); // a drag to C, its save waits for the release
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains(&format!("Draft saved in {}", draft(&p).display()));
    assert!(!h
        .get_by_label("Show in Explorer: the draft")
        .accesskit_node()
        .is_disabled());
    read_only(&draft(&p), false);
}

/// Ruling E6-Y10: A saved, the replacement denied, undo to no ops (that save fails), then a drag back to A: between
/// that drag's tick and its release the line names the draft.
#[test]
fn a_drag_back_to_the_written_ops_names_the_draft_before_the_release() {
    let (_d, mut m, p) = session_in_project("p", None);
    m.open_edit();
    tick(&mut m, 40.5);
    m.edit.as_mut().unwrap().flush();
    assert_eq!(op_values(&m).len(), 1);
    read_only(&draft(&p), true);
    assert!(m.edit.as_mut().unwrap().undo());
    assert_eq!(
        m.edit.as_ref().unwrap().draft_on_disk(),
        None,
        "no ops differ from A"
    );
    tick(&mut m, 40.5); // the same op again, not released yet
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains(&format!("Draft saved in {}", draft(&p).display()));
    read_only(&draft(&p), false);
}

/// Ruling E6-Y1: an edit whose save failed is not on disk, so the line does not name the older draft.
#[test]
fn an_edit_whose_save_fails_does_not_name_the_older_draft() {
    let (d, mut m) = export_session();
    let a = project_folder(&d, "a");
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(draft(&a).is_file());
    std::fs::remove_dir_all(&a).unwrap();
    gloss(&mut m, 13.5);
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains("Draft not saved yet");
    assert!(h.query_by_label_contains("Draft saved in").is_none());
    assert!(h
        .get_by_label("Show in Explorer: the draft")
        .accesskit_node()
        .is_disabled());
}

/// Ruling E6-Y1: a session opened from a winning kept autosave names that file, and Show in Explorer reveals it.
#[test]
fn a_session_opened_from_a_kept_autosave_names_it() {
    let (d, mut m, p) = session_in_project("p", None);
    m.open_edit();
    gloss(&mut m, 12.5);
    make_old(&draft(&p));
    tick(&mut m, 40.5); // a drag, not flushed
    let id = id_of(&p);
    let p2 = d.path().join("p2");
    std::fs::rename(&p, &p2).unwrap();
    m.set_project_root(Some(&p2));
    assert!(kept(&d, &id).exists(), "the drag was kept at the switch");
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [12.5, 40.5],
        "the kept autosave won"
    );
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains(&format!("Draft saved in {}", kept(&d, &id).display()));
    h.get_by_label("Show in Explorer: the draft").click();
    h.run_steps(4);
    assert_eq!(h.state().reveal_request, Some(kept(&d, &id)));
}

/// Ruling E6-Y1: a carry that failed leaves the edit in the plain autosave, which the line names.
#[test]
fn a_failed_carry_names_the_autosave_that_holds_the_edit() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(autosave(&d).is_file());
    let p = project_folder(&d, "p");
    std::fs::write(p.join("_sdc"), b"a file where the folder goes").unwrap();
    m.set_project_root(Some(&p));
    let e = m.edit.as_ref().unwrap();
    assert!(
        e.export_block().is_some(),
        "the switch waits: {:?}",
        e.draft_path
    );
    assert!(autosave(&d).is_file(), "the autosave stays");
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains(&format!("Draft saved in {}", autosave(&d).display()));
    assert!(!h
        .get_by_label("Show in Explorer: the draft")
        .accesskit_node()
        .is_disabled());
}

#[test]
fn before_the_first_edit_the_draft_button_is_off() {
    let (_d, mut m) = export_session();
    m.open_edit();
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains("Draft not saved yet");
    assert!(h
        .get_by_label("Show in Explorer: the draft")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Show in Explorer: the draft").click();
    h.run_steps(4);
    assert_eq!(h.state().reveal_request, None);
}

/// A switch that waits on a failed save: the footer does not name the project the edit has not reached, nor a draft
/// that may be gone with its folder.
#[test]
fn a_failed_switch_does_not_name_a_draft() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    assert!(draft(&a).is_file());
    std::fs::write(
        d.path().join("nif-edits"),
        b"a file where the autosave folder goes",
    )
    .unwrap();
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    assert!(
        m.edit.as_ref().unwrap().export_block().is_some(),
        "the switch waits"
    );
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains("Draft not saved yet");
    assert!(h.query_by_label_contains("Draft saved in").is_none());
    assert!(h
        .get_by_label("Show in Explorer: the draft")
        .accesskit_node()
        .is_disabled());
}

#[test]
fn final_wave_drag_reads_the_installed_file_once() {
    use sdc_gui::model::meshes::nif_edit::installed_reads;
    let (_d, mut m, p) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    tick(&mut m, 30.5);
    m.nif_review_rows();
    let before = installed_reads();
    let reads = load_count();
    for value in 31..41 {
        tick(&mut m, value as f32);
        m.set_project_root(Some(&p));
        m.nif_review_rows();
        m.quick_export_block();
    }
    assert_eq!(
        reads,
        load_count(),
        "drag or idle project switch read edit documents"
    );
    assert_eq!(
        installed_reads(),
        before,
        "an edit revision reread the installed NIF"
    );
}

#[test]
fn final_wave_plain_autosave_removal_is_listed() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    m.close_edit();
    let p = project_folder(&d, "p");
    m.set_project_root(Some(&p));
    m.open_edit();
    tick(&mut m, 20.5);
    assert!(
        review_row(&m).draft_removals.contains(&autosave(&d)),
        "missing plain autosave from Review"
    );
    assert_eq!(export(&mut m), Ok(1));
    assert!(!autosave(&d).exists());
}

#[test]
fn final_wave_live_and_disk_badges_share_the_game_path_key() {
    let (_d, mut m, _p) = saved_in_p();
    m.edit.as_mut().unwrap().data_path = r"Meshes\X.nif".into();
    tick(&mut m, 33.0);
    assert_eq!(
        m.doc_badges,
        m.pending_docs(),
        "live and disk keys diverged"
    );
}

#[test]
fn final_wave_another_owners_record_does_not_mark_an_empty_draft_pending() {
    let (d, mut m, p) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let mut doc = load(&draft(&p)).unwrap().unwrap();
    doc.id = Some("1234567890123456".into());
    doc.ops.clear();
    save(&draft(&p), &doc).unwrap();
    assert_eq!(
        badge_of(&m, "x.nif"),
        None,
        "another owner supplied the badge"
    );
    assert!(exported(&d).exists());
}

#[test]
fn final_wave_partial_export_is_explained_in_the_edit_footer() {
    let (_d, mut m, _p) = saved_in_p();
    m.fail_record_write_after_nif_for_test();
    export_fails(&mut m, "is in place, but its record");
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label_contains("is in place, but its record");
}

#[test]
fn follow_up_undo_after_a_first_partial_export_explains_redo_in_the_footer() {
    let (d, mut m, _p) = saved_in_p();
    m.fail_record_write_after_nif_for_test();
    export_fails(&mut m, "is in place, but its record");
    assert!(exported(&d).is_file());
    assert!(m.undo_edit());
    assert_eq!(m.quick_export_block().as_deref(), Some(NIF_UNDONE));
    let mut h = view(m);
    h.run_steps(4);
    h.get_by_label("Redo the NIF edit, then export again to save its record.");
    assert!(h
        .query_by_label_contains("Export again to finish.")
        .is_none());
    assert!(h.state_mut().redo_edit());
    h.run_steps(2);
    h.get_by_label_contains("Export again to finish.");
}

#[test]
fn follow_up_quick_export_rechecks_the_installed_nif_after_drag_release() {
    let (d, mut m, _p) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let path = exported(&d);
    let recorded = std::fs::read(&path).unwrap();
    let foreign = vec![0xff; recorded.len()];
    std::fs::write(&path, &foreign).unwrap();
    let stamp = path.metadata().unwrap().modified().unwrap();
    tick(&mut m, 33.5);
    assert_eq!(review_row(&m).foreign, Some(sha(&foreign)));
    std::fs::write(&path, recorded).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    m.edit.as_mut().unwrap().flush();
    m.quick_export();
    assert_eq!(
        m.quick_export_result,
        Some(Ok(1)),
        "the recorded file needs no answer"
    );
    assert!(!m.open_review_request);
}

#[cfg(windows)]
#[test]
fn follow_up_close_retries_the_held_edit_after_its_row_disappears() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let lock = hold(&autosave(&d), 1);
    tick(&mut m, 33.5);
    rusqlite::Connection::open(d.path().join("scan.db"))
        .unwrap()
        .execute(
            "DELETE FROM nif_copy WHERE id = ?1",
            [m.selected_nif.unwrap()],
        )
        .unwrap();
    m.reload();
    let start = std::time::Instant::now();
    while m.poll_rows() {
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::yield_now();
    }
    assert!(m.selected_row().is_none());
    assert!(m.edit.is_some());
    let mut h = view(m);
    h.run_steps(3);
    drop(lock);
    h.get_by_role_and_label(AkRole::Button, "Edit").click();
    h.run_steps(3);
    assert!(h.state().edit.is_none(), "Close must retry the save");
    assert!(doc_values(&autosave(&d)).contains(&33.5));
}

#[test]
fn final_wave_idle_footer_reuses_its_fitted_writes_line() {
    use sdc_gui::ui::meshes::writes_builds;
    let (_d, m, _p) = saved_in_p();
    let mut h = view(m);
    h.run_steps(4);
    let before = writes_builds();
    assert!(before > 0);
    h.run_steps(5);
    assert_eq!(
        before,
        writes_builds(),
        "the footer fitted unchanged paths again"
    );
}

#[cfg(windows)]
#[test]
fn final_wave_an_inaccessible_sibling_is_not_offered_as_a_backup() {
    use sdc_gui::model::meshes::nif_edit::record_move_aside;
    let d = tempfile::tempdir().unwrap();
    assert!(
        record_move_aside(&d.path().join("invalid\u{1}record.toml")).is_err(),
        "metadata error treated as a free backup name"
    );
}

#[cfg(windows)]
#[test]
fn final_wave_a_retained_edit_shows_the_reloaded_scan_details() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let lock = hold(&autosave(&d), 1);
    tick(&mut m, 33.5);
    let copy = m.selected_nif.unwrap();
    rusqlite::Connection::open(d.path().join("scan.db"))
        .unwrap()
        .execute(
            "UPDATE nif_copy SET problem = 'new scan problem' WHERE id = ?1",
            [copy],
        )
        .unwrap();
    m.reload();
    let start = std::time::Instant::now();
    while m.poll_rows() {
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::yield_now();
    }
    assert!(m.edit.is_some(), "fixture must retain the unsaved session");
    assert_eq!(
        m.selected_row().unwrap().problem.as_deref(),
        Some("new scan problem")
    );
    drop(lock);
}

#[test]
fn final_wave_quick_export_reads_the_record_twice() {
    let (_d, mut m, _p) = saved_in_p();
    let before = load_count();
    m.quick_export();
    assert_eq!(m.quick_export_result, Some(Ok(1)));
    assert_eq!(
        load_count() - before,
        2,
        "one refresh, then one write-time load"
    );
}

#[cfg(windows)]
#[test]
fn final_wave_reveal_checks_the_draft_after_the_typed_path_is_saved() {
    let (d, mut m) = export_session();
    m.open_edit();
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    m.select_edit(Selection::Shape(shape));
    gloss(&mut m, 12.5);
    let mut h = view(m);
    h.run_steps(3);
    let field = "Diffuse path (slot 1)";
    h.get_by_role_and_label(AkRole::TextInput, field).focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_role_and_label(AkRole::TextInput, field)
        .type_text("textures\\typed.dds");
    h.run_steps(1);
    let lock = hold(&autosave(&d), 1);
    h.get_by_label("Show in Explorer: the draft").click();
    h.run_steps(4);
    assert!(
        h.state().edit.as_ref().unwrap().draft_on_disk().is_none(),
        "the field lost focus and its save failed"
    );
    assert!(
        h.state().reveal_request.is_none(),
        "queued a stale draft before the save"
    );
    drop(lock);
}

#[test]
fn final_wave_export_consumes_a_saved_waiting_project_switch() {
    let (d, mut m, p) = saved_in_p();
    let q = project_folder(&d, "q");
    let moved = d.path().join("moved");
    std::fs::rename(&p, &moved).unwrap();
    let blocker = d.path().join("nif-edits");
    std::fs::write(&blocker, b"no fallback here").unwrap();
    tick(&mut m, 34.5);
    m.set_project_root(Some(&q));
    assert!(review_row(&m).blocked.is_some());
    std::fs::rename(moved, &p).unwrap();
    std::fs::remove_file(blocker).unwrap();
    m.edit.as_mut().unwrap().flush();
    assert_eq!(m.edit.as_ref().unwrap().draft_path, draft(&p));
    assert_eq!(export(&mut m), Ok(1));
    assert_eq!(
        m.edit.as_ref().unwrap().draft_path,
        draft(&q),
        "export left a completed switch pending"
    );
}

#[test]
fn final_wave_carrying_an_export_to_a_different_draft_id_requires_its_answer() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    project_with_a_draft(&mut m, &p);
    make_old(&draft(&p));
    let target_id = id_of(&p);
    m.set_project_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let path = nif_doc(&export_root(&d));
    let before = std::fs::read(&path).unwrap();
    let owner = load(&path).unwrap().unwrap().export.owner.unwrap();
    assert_ne!(owner, target_id);
    m.set_project_root(Some(&p));
    assert_eq!(m.edit.as_ref().unwrap().doc.id.as_ref(), Some(&target_id));
    tick(&mut m, 14.5);
    assert!(review_row(&m).foreign.is_some());
    export_fails(&mut m, NIF_UNANSWERED);
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn final_wave_a_carry_reads_the_current_record_owner_when_adopting_an_id() {
    let (d, mut m) = export_session();
    let p = project_folder(&d, "p");
    project_with_a_draft(&mut m, &p);
    make_old(&draft(&p));
    let target_id = id_of(&p);
    m.set_project_root(None);
    m.open_edit();
    gloss(&mut m, 12.5);
    assert_eq!(export(&mut m), Ok(1));
    let path = nif_doc(&export_root(&d));
    let mut record = load(&path).unwrap().unwrap();
    assert_ne!(record.export.owner.as_ref(), Some(&target_id));
    record.id = Some(target_id.clone());
    record.export.owner = Some(target_id);
    save(&path, &record).unwrap();
    let before = std::fs::read(&path).unwrap();
    m.set_project_root(Some(&p));
    tick(&mut m, 15.5);
    assert_eq!(
        review_row(&m).foreign,
        None,
        "the carry used the owner cached for the previous ID"
    );
    assert_eq!(
        std::fs::read(path).unwrap(),
        before,
        "a carry must only read the export record"
    );
}

#[test]
fn final_wave_each_nif_recovery_path_invalidates_the_review_inventory() {
    use sdc_gui::model::meshes::nif_edit::KeptBackup;
    let (d, mut meshes, _) = saved_in_p();
    tick(&mut meshes, 33.5);
    let row = review_row(&meshes);
    let mut model = export_review(&d);
    let path = d.path().join("changed review path");
    for field in [
        "record",
        "draft",
        "removal",
        "draft backup",
        "kept backup",
        "record backup",
    ] {
        model.set_nif_review_rows(vec![row.clone()]);
        assert!(!model
            .review_writes()
            .also_updated
            .iter()
            .any(|w| w.path == path));
        let mut changed = row.clone();
        match field {
            "record" => changed.record = path.clone(),
            "draft" => changed.draft = path.clone(),
            "removal" => changed.draft_removals.push(path.clone()),
            "draft backup" => changed.draft_backup = Some(path.clone()),
            "kept backup" => {
                changed.kept_backup = Some(KeptBackup {
                    path: path.clone(),
                    last_error: None,
                })
            }
            "record backup" => changed.record_move_aside = Some(path.clone()),
            _ => unreachable!(),
        }
        model.set_nif_review_rows(vec![changed]);
        assert!(
            model
                .review_writes()
                .also_updated
                .iter()
                .any(|w| w.path == path && w.kind == sdc_gui::model::review::WriteKind::Nif),
            "{field}"
        );
    }
}

// ---- Review E (Task 17): a Used-by shape link opens Meshes on that copy and shape ----

use sdc_gui::model::meshes::NifFilter;

/// Waits for the row read a scan or a reload started, then checks every copy in `ids` is in the installed rows.
fn wait_shape_rows(m: &mut MeshesModel, ids: &[i64]) {
    let end = Instant::now() + Duration::from_secs(60);
    while m.poll_rows() {
        assert!(Instant::now() < end, "timed out reading the mesh rows");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(m.store_settled() && !m.rows_loading());
    assert_eq!(m.error, None);
    for &id in ids {
        assert!(
            m.winners
                .iter()
                .chain(m.losers.iter())
                .any(|(row, _)| row.copy_id == id),
            "copy {id} missing from installed rows"
        );
    }
}

/// The scan's block of the shape named `name` in copy `id`.
fn scan_block(db: &Path, id: i64, name: &str) -> u32 {
    let store = modscan::store::Store::open_read_only(db).unwrap();
    store
        .shapes_of(id)
        .unwrap()
        .into_iter()
        .find(|s| s.name.as_deref() == Some(name))
        .unwrap()
        .block
}

/// The 3D view shows the plain mesh of copy `id`.
fn shows_mesh_of(m: &MeshesModel, id: i64) -> bool {
    matches!(m.v3.content(), Some(Content::Mesh(spec)) if spec.key == id)
}

/// BSTriShapes named `first` and `second` (0, 1), each with its own BSLSP (2, 3).
fn shapes_named(first: &str, second: &str) -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let (a, b) = (n.string(first), n.string(second));
    n.block("BSTriShape", one_tri(a, 2));
    n.block("BSTriShape", one_tri(b, 3));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.bytes()
}

/// A's x.nif and PGPatcher's copy of it (`pgp`), plus A's y.nif when `y`, scanned (x.nif's source row selected on
/// its game side) and the rows read.
fn scanned_pair_of(
    pgp: &[u8],
    y: bool,
) -> (
    tempfile::TempDir,
    MeshesModel,
    sdc_gui::model::meshes::CopyPair,
) {
    let d = files_pair(&two_named(false), pgp);
    if y {
        put(d.path(), "mods/A/meshes/y.nif", None);
    }
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let pair = m.pair.expect("x.nif has a PGPatcher copy");
    wait_shape_rows(&mut m, &[pair.source, pair.game]);
    (d, m, pair)
}

/// `scanned_pair_of` with PGPatcher's copy numbering A and B the other way round.
fn scanned_pair(
    y: bool,
) -> (
    tempfile::TempDir,
    MeshesModel,
    sdc_gui::model::meshes::CopyPair,
) {
    scanned_pair_of(&two_named(true), y)
}

/// The winning copy whose path ends with `name`.
fn winner(m: &MeshesModel, name: &str) -> i64 {
    m.winners
        .iter()
        .find(|(r, _)| r.path.ends_with(name))
        .unwrap()
        .0
        .copy_id
}

/// The list shows copy `id`: its row passes the mod picker, the chips and the search.
fn listed(m: &mut MeshesModel, id: i64) -> bool {
    let v = m.visible_nifs();
    v.iter().any(|&i| m.nif_at(i).0.copy_id == id)
}

/// A shape link opened copy `id` on its shape at `block` named `name`: the row, the side, the cards and the list.
fn opened_on(m: &mut MeshesModel, id: i64, block: u32, name: Option<&str>) {
    assert_eq!(m.selected_nif, Some(id), "the row");
    assert_eq!(m.shown_copy(), Some(id), "the side");
    assert!(
        m.shapes
            .iter()
            .any(|s| s.block == block && s.name.as_deref() == name),
        "the cards are copy {id}'s"
    );
    assert_eq!(m.card_sel, Some((block, name.map(str::to_owned))));
    assert!(m.shapes_col, "the shapes column");
    assert!(listed(m, id), "copy {id} is in the list");
}

/// Review E (Task 17): a link to either side of a PGPatcher pair shows that side, from the other side of the same
/// row (named explicitly, not the row's default) and from another row; what hides the row is cleared.
#[test]
fn a_shape_link_shows_the_requested_side_of_a_patched_pair() {
    let (d, mut m, pair) = scanned_pair(true);
    let db = d.path().join("scan.db");
    let (source_a, game_a) = (
        scan_block(&db, pair.source, "A"),
        scan_block(&db, pair.game, "A"),
    );
    assert_ne!(source_a, game_a, "the copies number A differently");
    assert_eq!(
        (m.selected_nif, m.shown_copy()),
        (Some(pair.source), Some(pair.game)),
        "premise: the source row, on its game side"
    );
    m.search = "nothing like it".into();
    m.set_tex_filter(Some("textures/none.dds".into()));
    m.show_shape(pair.source, source_a, Some("A".into()));
    opened_on(&mut m, pair.source, source_a, Some("A"));
    assert!(shows_mesh_of(&m, pair.source));
    assert_eq!(
        (m.selected_mod, m.filter),
        (None, NifFilter::Overridden),
        "a losing copy"
    );
    assert!(
        m.search.is_empty() && m.tex_filter.is_none(),
        "what hid the row is cleared"
    );
    m.search = "x.nif".into();
    m.show_shape(pair.game, game_a, Some("A".into()));
    opened_on(&mut m, pair.game, game_a, Some("A"));
    assert!(shows_mesh_of(&m, pair.game));
    assert_eq!(
        (m.selected_mod, m.filter),
        (None, NifFilter::All),
        "the winner"
    );
    assert_eq!(m.search, "x.nif", "a search that shows the row stays");
    let y = winner(&m, "y.nif");
    m.select_nif(y);
    m.show_shape(pair.source, source_a, Some("A".into()));
    opened_on(&mut m, pair.source, source_a, Some("A"));
    assert!(shows_mesh_of(&m, pair.source));
}

/// `gloss` as a drag tick: a merged push is unsaved until the drag ends (nif_edit.rs `push`).
fn gloss_drag(m: &mut MeshesModel, v: f32) {
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = lit_shape(e);
    let cur = e.model.lighting[&shader].lighting.params.glossiness;
    let op = Op::SetField {
        at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
        field: Field::Glossiness,
        value: Value::F32(v.to_bits()),
        base: Value::F32(cur.to_bits()),
    };
    m.edit_push(vec![op], Some("gloss".into()));
}

/// The 3D view shows the open edit's preview, with the edit's shape `block` named `name` in it (ruling 3d-R7: not the
/// plain mesh of the shown copy).
fn shows_edit_preview(m: &MeshesModel, block: u32, name: &str) -> bool {
    matches!(m.v3.content(), Some(Content::Parsed { nif, .. })
        if nif.shapes.iter().any(|s| s.id == ShapeId(block) && &*s.name == name))
}

/// A live draft of this NIF stays open, with its preview, when a link reveals either row of its pair; the edit card
/// is the shape's counterpart in the edit, the scan card is in the shown copy's numbering.
#[test]
fn a_shape_link_selects_the_edit_card_on_the_paired_source() {
    let (d, mut m, pair) = scanned_pair(false);
    let db = d.path().join("scan.db");
    let (source_a, game_a) = (
        scan_block(&db, pair.source, "A"),
        scan_block(&db, pair.game, "A"),
    );
    assert_ne!(source_a, game_a);
    m.set_project_root(Some(d.path()));
    m.open_edit();
    m.set_view_source(false);
    assert_eq!(m.shown_copy(), Some(pair.game));
    let b = select(&mut m, "B");
    gloss_drag(&mut m, 30.5);
    let session = m.edit.as_ref().unwrap().session;
    let before = ops(&m);
    assert_eq!(before.len(), 1);
    assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Shape(b));
    let edit_a = shape_named(m.edit.as_ref().unwrap(), "A");
    for (copy, block) in [(pair.source, source_a), (pair.game, game_a)] {
        m.show_shape(copy, block, Some("A".into()));
        assert_eq!(m.selected_nif, Some(copy));
        assert_eq!(m.shown_copy(), Some(copy));
        assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Shape(edit_a));
        assert_eq!(m.card_sel, Some((block, Some("A".into()))));
        assert!(m
            .shapes
            .iter()
            .any(|s| s.block == block && s.name.as_deref() == Some("A")));
        assert!(m.shapes_col && m.v3.nif_view);
        assert!(
            shows_edit_preview(&m, edit_a, "A"),
            "the edit's preview stays"
        );
        assert_eq!(m.edit.as_ref().unwrap().session, session);
        assert_eq!(ops(&m), before);
        assert!(listed(&mut m, copy));
    }
}

/// An edit of this NIF with no counterpart of the asked shape (PGPatcher's copy has a shape the source lacks) is
/// left as ruling E6-C allows, never matched to Root or the only shape; its ops come back on the next open.
#[test]
fn a_shape_link_without_a_counterpart_in_the_edit_leaves_it() {
    let (d, mut m, pair) = scanned_pair_of(&shapes_named("A", "C"), false);
    let c = scan_block(&d.path().join("scan.db"), pair.game, "C");
    m.set_project_root(Some(d.path()));
    m.open_edit();
    gloss_drag(&mut m, 30.5);
    m.show_shape(pair.game, c, Some("C".into()));
    assert!(m.edit.is_none(), "the session ended");
    opened_on(&mut m, pair.game, c, Some("C"));
    assert!(shows_mesh_of(&m, pair.game));
    m.select_nif(pair.source);
    m.open_edit();
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [30.5]
    );
}

/// The app's route: a request for the store Meshes reads opens that copy on that shape; a block or name the scan no
/// longer has says so in Meshes' status line and changes nothing.
#[test]
fn a_shape_link_selects_that_shape() {
    use sdc_gui::model::used_by::MeshPick;
    app_data();
    let (d, mut meshes) = export_session();
    let x = meshes.selected_nif.expect("export_session selects x");
    let y = y_nif(&meshes);
    wait_shape_rows(&mut meshes, &[x, y]);
    meshes.select_nif(y);
    let block = meshes.shapes[0].block;
    let shape = meshes.shapes[0].name.as_deref().map(str::to_owned);
    meshes.select_nif(x);
    let texture_dir = tempfile::tempdir().unwrap();
    let mut app = sdc_gui::app::SdcApp::new(support::opened(texture_dir.path()));
    let store = d.path().join("scan.db");
    app.model.scan_db = Some(store.clone());
    app.meshes = meshes;
    app.model.centre_over_meshes = true;
    app.model.show_mesh = Some(MeshPick {
        store: store.clone(),
        copy_id: y,
        block,
        shape: shape.clone(),
    });
    let ctx = eframe::egui::Context::default();
    app.route_3d(&ctx);
    assert!(sdc_gui::ui::header::meshes_view_active(&ctx));
    assert!(!app.model.centre_over_meshes);
    assert!(app.model.show_mesh.is_none());
    opened_on(&mut app.meshes, y, block, shape.as_deref());

    let gone = u32::MAX;
    assert!(app.meshes.shapes.iter().all(|s| s.block != gone));
    app.meshes.select_nif(x);
    let card = app.meshes.card_sel.clone();
    app.model.show_mesh = Some(MeshPick {
        store: store.clone(),
        copy_id: y,
        block: gone,
        shape: None,
    });
    app.route_3d(&ctx);
    assert_eq!(app.meshes.selected_nif, Some(x));
    assert_eq!(app.meshes.card_sel, card);
    assert_eq!(app.meshes.status, "That shape is no longer in the scan");
    // The block is there but holds another shape now.
    app.meshes.status.clear();
    app.model.show_mesh = Some(MeshPick {
        store: store.clone(),
        copy_id: y,
        block,
        shape: Some("not this shape".into()),
    });
    app.route_3d(&ctx);
    assert_eq!(app.meshes.selected_nif, Some(x));
    assert_eq!(app.meshes.card_sel, card);
    assert_eq!(app.meshes.status, "That shape is no longer in the scan");
    // A copy the rows no longer hold.
    app.meshes.status.clear();
    app.model.show_mesh = Some(MeshPick {
        store: store.clone(),
        copy_id: i64::MAX,
        block,
        shape: shape.clone(),
    });
    app.route_3d(&ctx);
    assert_eq!(app.meshes.selected_nif, Some(x));
    assert_eq!(app.meshes.card_sel, card);
    assert_eq!(app.meshes.status, "That shape is no longer in the scan");
    // A link that opens clears that line; a scan's own status line stays.
    app.model.show_mesh = Some(MeshPick {
        store: store.clone(),
        copy_id: y,
        block,
        shape: shape.clone(),
    });
    app.route_3d(&ctx);
    opened_on(&mut app.meshes, y, block, shape.as_deref());
    assert_eq!(app.meshes.status, "");
    app.meshes.select_nif(x);
    app.meshes.status = "Scanned 3 NIFs".into();
    app.model.show_mesh = Some(MeshPick {
        store,
        copy_id: y,
        block,
        shape,
    });
    app.route_3d(&ctx);
    assert_eq!(app.meshes.selected_nif, Some(y));
    assert_eq!(app.meshes.status, "Scanned 3 NIFs");
}

/// A link to another NIF saves the open draft (a drag tick included) before the session ends.
#[test]
fn a_shape_link_saves_the_open_draft_before_switching() {
    let (d, mut m) = export_session();
    m.set_project_root(Some(d.path()));
    let id =
        |m: &MeshesModel, n: &str| m.nifs.iter().find(|r| r.path.ends_with(n)).unwrap().copy_id;
    let (x, y) = (id(&m, "x.nif"), id(&m, "y.nif"));
    wait_shape_rows(&mut m, &[x, y]);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(y);
    m.open_edit();
    gloss_drag(&mut m, 30.5);
    m.show_shape(x, block, name.clone());
    assert!(m.edit.is_none(), "the session ended");
    assert_eq!(m.selected_nif, Some(x));
    assert_eq!(m.card_sel, Some((block, name)));
    // The draft is on disk: a session that reads it fresh, with nothing in memory, gets the drag.
    let draft = draft_path(d.path(), "meshes/y.nif").unwrap();
    let doc = EditDoc::from_text(&std::fs::read_to_string(&draft).unwrap()).unwrap();
    let saved: Vec<f32> = doc
        .ops
        .iter()
        .map(|o| match &o.op {
            Op::SetField {
                value: Value::F32(v),
                ..
            } => f32::from_bits(*v),
            o => panic!("{o:?}"),
        })
        .collect();
    assert_eq!(saved, [30.5], "the draft file holds the drag");
    m.select_nif(y);
    m.open_edit();
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [30.5]
    );
}

/// A link while a scan runs waits: through the scan's end and the row read it starts, opening once, after the rows.
#[test]
fn a_shape_link_clicked_during_a_scan_opens_once_it_settles() {
    let (_d, mut m) = export_session();
    let y = y_nif(&m);
    let x = m.selected_nif.expect("export_session selects x");
    wait_shape_rows(&mut m, &[x, y]);
    m.select_nif(y);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(x);
    m.set_scanning_for_test(true);
    m.show_shape(y, block, name.clone());
    assert_eq!(m.selected_nif, Some(x));
    m.set_scanning_for_test(false);
    let rows = m.hold_rows_read();
    assert!(m.poll_rows(), "the read is still out");
    assert_eq!(
        m.selected_nif,
        Some(x),
        "even a settled scan still waits for rows"
    );
    rows.send(Ok((m.winners.as_ref().clone(), m.losers.as_ref().clone())))
        .unwrap();
    m.poll_rows();
    assert_eq!(m.selected_nif, Some(y));
    assert_eq!(m.card_sel, Some((block, name)));
    m.select_nif(x);
    let rows = m.hold_rows_read();
    rows.send(Ok((m.winners.as_ref().clone(), m.losers.as_ref().clone())))
        .unwrap();
    m.poll_rows();
    assert_eq!(
        m.selected_nif,
        Some(x),
        "the consumed request did not replay"
    );
}

/// A real rescan: a link waits through the scan and its row read, and a later link replaces an earlier one (the
/// earlier one, opened first, would have cleared the search that hides its row).
#[test]
fn a_later_shape_link_during_a_rescan_replaces_the_first() {
    let (_d, mut m) = export_session();
    let y = y_nif(&m);
    let x = m.selected_nif.expect("export_session selects x");
    wait_shape_rows(&mut m, &[x, y]);
    let shape0 = |m: &MeshesModel| {
        (
            m.shapes[0].block,
            m.shapes[0].name.as_deref().map(str::to_owned),
        )
    };
    let (xb, xn) = shape0(&m);
    m.select_nif(y);
    let (yb, yn) = shape0(&m);
    m.select_nif(x);
    m.search = "y.nif".into();
    m.request_scan();
    assert!(m.take_request());
    m.start();
    assert!(m.scanning());
    m.show_shape(x, xb, xn);
    m.show_shape(y, yb, yn.clone());
    let t = Instant::now();
    while m.scanning() {
        assert!(t.elapsed() < Duration::from_secs(60), "scan did not end");
        std::thread::sleep(Duration::from_millis(10));
        m.poll();
    }
    assert!(
        m.rows_loading(),
        "the completed scan's reload reads the rows"
    );
    assert_eq!(m.selected_nif, Some(x), "not on the scan's end alone");
    assert_eq!(m.search, "y.nif", "no link opened yet");
    wait_shape_rows(&mut m, &[x, y]);
    assert_eq!(m.selected_nif, Some(y));
    assert_eq!(m.card_sel, Some((yb, yn)));
    assert_eq!(m.search, "y.nif", "the replaced link never opened");
}

/// Ruling E6-C: a link to another NIF keeps an edit that can be saved nowhere (ops, row, card and the refusal's
/// error); a link to the selected copy keeps it too and opens on the card.
#[test]
fn a_shape_link_keeps_an_edit_that_cannot_be_saved() {
    let (d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    m.select_nif(y);
    let (yb, yn) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(x);
    let (xb, xn) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    unsaveable_edit(&d, &mut m);
    let session = m.edit.as_ref().unwrap().session;
    let (selected, card) = (m.selected_nif, m.card_sel.clone());
    m.show_shape(y, yb, yn);
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [12.5]
    );
    assert_eq!(m.edit.as_ref().unwrap().session, session);
    assert_eq!((m.selected_nif, m.card_sel.clone()), (selected, card));
    let why = m.edit.as_ref().unwrap().export_block().unwrap();
    assert_eq!(m.error.as_deref(), Some(why.as_str()));
    m.show_shape(x, xb, xn.clone());
    assert_eq!(m.edit.as_ref().unwrap().session, session, "the same NIF");
    assert_eq!(m.selected_nif, Some(x));
    assert_eq!(m.card_sel, Some((xb, xn)));
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [12.5]
    );
}

/// The refusal with a PGPatcher pair: an edit of y.nif that can be saved nowhere keeps everything when a link asks
/// for x.nif's game side: the ops, the side, the cards, the filters, the edit card and the scan card.
#[test]
fn a_shape_link_to_a_pair_keeps_an_edit_of_another_nif_that_cannot_be_saved() {
    let (d, mut m, pair) = scanned_pair(true);
    let game_a = scan_block(&d.path().join("scan.db"), pair.game, "A");
    let y = winner(&m, "y.nif");
    m.select_nif(y);
    unsaveable_edit(&d, &mut m);
    m.search = "y.nif".into();
    let snapshot = |m: &MeshesModel| {
        (
            op_values(m),
            m.shown_copy(),
            m.shapes
                .iter()
                .map(|s| (s.block, s.name.clone()))
                .collect::<Vec<_>>(),
            (
                m.selected_mod,
                m.filter,
                m.search.clone(),
                m.tex_filter.clone(),
            ),
            m.project_on,
            m.edit.as_ref().unwrap().selection,
            (m.card_sel.clone(), m.selected_nif),
        )
    };
    let before = snapshot(&m);
    assert!(before.3 .0.is_some(), "premise: a mod is picked");
    m.show_shape(pair.game, game_a, Some("A".into()));
    assert_eq!(snapshot(&m), before);
    let why = m.edit.as_ref().unwrap().export_block().unwrap();
    assert_eq!(m.error.as_deref(), Some(why.as_str()));
    // The visible losing row (the source, under Overridden once it opens) is refused the same way.
    let source_a = scan_block(&d.path().join("scan.db"), pair.source, "A");
    m.show_shape(pair.source, source_a, Some("A".into()));
    assert_eq!(snapshot(&m), before);
    assert_eq!(m.error.as_deref(), Some(why.as_str()));
}

/// Meshes' status line for a link the scan database could not serve (ruling 3d-T17-1).
const UNREAD_LINK: &str = "The scan database could not be read, so that mesh link opened nothing.";

/// A waiting link is dropped by a row read that fails or stops, and says so: the error and the selection stay, the
/// old rows are no fallback (a link after the failure is dropped too, never parked), and the next read that works
/// does not bring either back.
#[test]
fn a_failed_row_read_drops_a_waiting_shape_link() {
    let (_d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    let rows = (m.winners.as_ref().clone(), m.losers.as_ref().clone());
    m.select_nif(y);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(x);
    let card = m.card_sel.clone();
    for (fails, why) in [
        (true, "Scan database: locked"),
        (false, "Scan database: reading the mesh list stopped"),
    ] {
        m.set_scanning_for_test(true);
        m.show_shape(y, block, name.clone());
        m.set_scanning_for_test(false);
        let tx = m.hold_rows_read();
        if fails {
            tx.send(Err("Scan database: locked".into())).unwrap();
        } else {
            drop(tx);
        }
        m.poll_rows();
        assert_eq!(m.error.as_deref(), Some(why));
        assert_eq!(m.status, UNREAD_LINK);
        assert_eq!(
            (m.selected_nif, m.card_sel.clone()),
            (Some(x), card.clone())
        );
        m.hold_rows_read().send(Ok(rows.clone())).unwrap();
        m.poll_rows();
        assert_eq!(m.selected_nif, Some(x), "the dropped link stays dropped");
        m.error = None;
        m.status.clear();
    }
    // No fallback: after a failed read a link opens nothing on the old rows and is not parked either.
    m.hold_rows_read()
        .send(Err("Scan database: locked".into()))
        .unwrap();
    m.poll_rows();
    m.show_shape(y, block, name.clone());
    assert_eq!(m.selected_nif, Some(x), "the old rows are not used");
    assert_eq!(m.status, UNREAD_LINK);
    assert_eq!(
        m.error.as_deref(),
        Some("Scan database: locked"),
        "the error stays"
    );
    m.hold_rows_read().send(Ok(rows)).unwrap();
    m.poll_rows();
    assert_eq!(m.selected_nif, Some(x), "the dropped link stays dropped");
}

/// Ruling 3d-T17-1: a reload that stopped on the mod list reads no rows, so a link, waiting or new, is dropped with
/// the status line beside the database error.
#[test]
fn a_shape_link_after_a_reload_that_could_not_read_the_mods_is_dropped() {
    let (d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    m.select_nif(y);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(x);
    let other = modscan::store::Store::open(&d.path().join("scan.db")).unwrap();
    other
        .conn()
        .execute("ALTER TABLE origin RENAME TO origin_gone", [])
        .unwrap();
    m.set_scanning_for_test(true);
    m.show_shape(y, block, name.clone());
    m.set_scanning_for_test(false);
    m.reload();
    assert!(
        m.error.is_some() && !m.rows_loading(),
        "premise: the reload stopped"
    );
    assert_eq!(m.status, UNREAD_LINK, "the waiting link");
    assert_eq!(m.selected_nif, Some(x));
    m.status.clear();
    m.show_shape(y, block, name);
    assert_eq!(m.status, UNREAD_LINK, "a new link");
    assert_eq!(m.selected_nif, Some(x));
}

/// Ruling 3d-T17-1: a scan database that would not open: a link, waiting or new, is dropped with the status line.
#[test]
fn a_shape_link_with_a_database_that_would_not_open_is_dropped() {
    let d = tempfile::tempdir().unwrap();
    // A folder where the database file should be: the open fails.
    let mut m = MeshesModel::new(Some(d.path().to_path_buf()), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    m.activate_with(None);
    assert!(m.error.is_some(), "premise: the open failed");
    m.show_shape(1, 0, None);
    assert_eq!(m.status, UNREAD_LINK);
    assert_eq!(m.selected_nif, None);
}

/// Rows on hand with no store open (only the `hold_rows_read` test hook makes that state): the link says the scan
/// database could not be read.
#[test]
fn a_shape_link_on_rows_without_a_store_says_so() {
    let (_d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    let rows = (m.winners.as_ref().clone(), m.losers.as_ref().clone());
    let mut bare = MeshesModel::empty();
    bare.hold_rows_read().send(Ok(rows)).unwrap();
    bare.poll_rows();
    bare.show_shape(y, 0, None);
    assert_eq!(bare.status, UNREAD_LINK);
    assert_eq!(bare.selected_nif, None);
}

/// A manual pick after a link that still waits for its rows is the latest pick: the link does not take it back.
#[test]
fn a_manual_pick_drops_a_waiting_shape_link() {
    let (_d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    m.select_nif(y);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(x);
    m.reload();
    m.show_shape(y, block, name);
    m.select_nif(x);
    wait_shape_rows(&mut m, &[x, y]);
    assert_eq!(m.selected_nif, Some(x));
}

/// Ruling E6-C and review I2: an edit of x.nif stays only for its own row or its PGPatcher pair. Another mod's copy of
/// the same path is another row: the session ends as a leave allows, and its ops come back on the next open.
#[test]
fn a_shape_link_to_another_mods_copy_of_the_edited_nif_leaves_the_edit() {
    let d = instance("+B\n+A\n");
    put(d.path(), "mods/A/meshes/x.nif", Some(&two_named(false)));
    put(d.path(), "mods/B/meshes/x.nif", Some(&two_named(false)));
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let a = m.selected_nif.expect("A's x.nif");
    wait_shape_rows(&mut m, &[a]);
    let b = winner(&m, "x.nif");
    assert_ne!(a, b, "premise: B's copy wins");
    assert_eq!(m.pair, None, "premise: no PGPatcher pair");
    let block = scan_block(&d.path().join("scan.db"), b, "A");
    m.set_project_root(Some(d.path()));
    m.open_edit();
    gloss_drag(&mut m, 30.5);
    m.show_shape(b, block, Some("A".into()));
    assert!(m.edit.is_none(), "the session ended");
    opened_on(&mut m, b, block, Some("A"));
    assert!(shows_mesh_of(&m, b));
    m.select_nif(a);
    m.open_edit();
    assert_eq!(
        op_values(&m).iter().map(|v| v.1).collect::<Vec<_>>(),
        [30.5]
    );
}

/// Review M4: a switch to a second scanned database through the model's own read (`reload` after `store_path`
/// changes): the waiting link is dropped at once and says why, and the other database's same-numbered copy never
/// opens.
#[test]
fn a_waiting_shape_link_is_dropped_when_the_database_switches() {
    let (_d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    m.select_nif(y);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(x);
    // The second database numbers a copy `y` too (`wait_shape_rows` checks it).
    let (d2, mut other) = export_session();
    wait_shape_rows(&mut other, &[y]);
    drop(other);
    m.set_scanning_for_test(true);
    m.show_shape(y, block, name);
    m.set_scanning_for_test(false);
    m.store_path = Some(d2.path().join("scan.db"));
    m.reload();
    assert_eq!(
        m.status,
        "That mesh link came from another scan database than Meshes shows, so it opened nothing.",
        "dropped at the switch, before any rows land"
    );
    assert!(m.rows_loading());
    wait_shape_rows(&mut m, &[]);
    assert_ne!(m.selected_nif, Some(y));
}

/// A link clicked while a reload's row read is out (the panel's state is a frame old) waits for that read.
#[test]
fn a_shape_link_during_a_reload_waits_for_its_rows() {
    let (_d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    m.select_nif(y);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(x);
    // Any mod: the reload holds x and selects it again when the rows land, before the link opens.
    m.any_mod();
    m.reload();
    assert!(m.rows_loading());
    m.show_shape(y, block, name.clone());
    assert_ne!(
        m.selected_nif,
        Some(y),
        "not on the rows the reload replaces"
    );
    wait_shape_rows(&mut m, &[x, y]);
    assert_eq!(m.selected_nif, Some(y));
    assert_eq!(m.card_sel, Some((block, name)));
}

/// A scan PGPatcher pauses leaves the store as it was: a link clicked meanwhile opens on the rows from before.
#[test]
fn a_shape_link_during_a_paused_scan_opens_on_the_rows_from_before() {
    let (_d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    m.select_nif(y);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(x);
    m.procs = || vec!["pgpatcher.exe".to_string()];
    m.request_scan();
    assert!(m.take_request());
    m.start();
    m.show_shape(y, block, name.clone());
    assert_eq!(m.selected_nif, Some(x), "the scan runs");
    let t = Instant::now();
    while m.scanning() {
        assert!(t.elapsed() < Duration::from_secs(60), "scan did not end");
        std::thread::sleep(Duration::from_millis(10));
        m.poll();
    }
    assert!(
        m.store_untouched && !m.rows_loading(),
        "premise: paused, no read"
    );
    assert_eq!(m.selected_nif, Some(y));
    assert_eq!(m.card_sel, Some((block, name)));
}

/// An open edit of an unpaired NIF keeps its side (Edited source) when a link opens one of its shapes.
#[test]
fn a_shape_link_into_the_edited_unpaired_nif_keeps_its_side() {
    let (d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    m.set_project_root(Some(d.path()));
    m.select_nif(y);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.open_edit();
    assert!(m.view_source, "premise: the edit opens on Edited source");
    let session = m.edit.as_ref().unwrap().session;
    m.show_shape(y, block, name.clone());
    assert_eq!(m.edit.as_ref().unwrap().session, session);
    assert!(m.view_source, "the side stays");
    assert_eq!(m.card_sel, Some((block, name)));
}

/// A texture chip whose meshes include the asked row stays on.
#[test]
fn a_shape_link_keeps_a_texture_chip_that_shows_the_row() {
    let (_d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    let tex = m
        .shapes
        .iter()
        .flat_map(|s| s.textures.iter().flatten())
        .next()
        .expect("x.nif names a texture")
        .clone();
    m.set_tex_filter(Some(tex.clone()));
    m.show_shape(x, block, name);
    assert_eq!(m.tex_filter.as_ref().map(|(t, _)| t), Some(&tex));
    assert!(listed(&mut m, x));
}

/// A This project pill that hides the asked row is turned off; one that shows it stays on.
#[test]
fn a_shape_link_turns_off_a_project_pill_only_when_it_hides_the_row() {
    let (d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    let game = m.pair.expect("x.nif has a PGPatcher copy").game;
    m.select_nif(y);
    let (yb, yn) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(x);
    let (gb, gn) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    // The project is PGPatcher's mod: its pill lists x.nif, not y.nif.
    m.set_project_root(Some(&d.path().join("mods").join("PGP")));
    let t = Instant::now();
    while m.project_nifs().is_none() {
        assert!(t.elapsed() < Duration::from_secs(60), "the pill read");
        std::thread::sleep(Duration::from_millis(10));
        m.poll();
    }
    assert!(m.project_on);
    m.show_shape(game, gb, gn);
    assert!(m.project_on, "the pill shows PGPatcher's copy");
    assert!(listed(&mut m, game));
    m.show_shape(y, yb, yn);
    assert!(!m.project_on, "the pill hid y.nif");
    assert!(listed(&mut m, y));
}

/// A waiting link belongs to the store it was asked on: after a database switch it never opens the same-numbered
/// copy of the other store, and it is gone, not held, when the first store is back.
#[test]
fn a_waiting_shape_link_never_opens_in_another_database() {
    let (d, mut m) = export_session();
    let x = m.selected_nif.expect("export_session selects x");
    let y = y_nif(&m);
    wait_shape_rows(&mut m, &[x, y]);
    let rows = (m.winners.as_ref().clone(), m.losers.as_ref().clone());
    m.select_nif(y);
    let (block, name) = (
        m.shapes[0].block,
        m.shapes[0].name.as_deref().map(str::to_owned),
    );
    m.select_nif(x);
    m.set_scanning_for_test(true);
    m.show_shape(y, block, name);
    m.set_scanning_for_test(false);
    let first = m.store_path.replace(d.path().join("other.db"));
    m.hold_rows_read().send(Ok(rows.clone())).unwrap();
    m.poll_rows();
    assert_eq!(m.selected_nif, Some(x), "copy {y} of another database");
    m.store_path = first;
    m.hold_rows_read().send(Ok(rows)).unwrap();
    m.poll_rows();
    assert_eq!(m.selected_nif, Some(x), "dropped, not held");
}

// ---- Task 22 (Note LY): the NIF export, drafts, records and deletes go through the file-safety guard ----

/// `publish`'s seam right before the swap writes `bytes` to `path` once, as another program writing the file between
/// Tessalith's last check and its write would.
fn replaced_at_swap(path: &Path, bytes: &'static [u8]) -> engine::publish::Hook {
    let (p, done) = (
        path.to_path_buf(),
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    engine::publish::on_before_swap(path, move || {
        if !done.swap(true, std::sync::atomic::Ordering::SeqCst) {
            std::fs::write(&p, bytes).unwrap();
        }
    })
}

/// The `Nif` rows of the not-written list: each path and the hash it showed.
fn nif_rows_listed(h: &AppH) -> Vec<(std::path::PathBuf, Option<String>)> {
    h.state()
        .model
        .export
        .not_written
        .iter()
        .filter(|r| r.kind == sdc_gui::model::export::RowKind::Nif)
        .map(|r| (r.entry.path.clone(), r.entry.disk_sha256.clone()))
        .collect()
}

/// The file at `p` holds `want` (a bool, so a failure does not print a NIF byte by byte).
fn holds(p: &Path, want: &[u8]) -> bool {
    std::fs::read(p).is_ok_and(|b| b == want)
}

/// Ticks the list's `Nif` rows and presses its Overwrite.
fn overwrite_listed_nifs(h: &mut AppH) {
    let m = &mut h.state_mut().model;
    for r in &mut m.export.not_written {
        r.selected = r.kind == sdc_gui::model::export::RowKind::Nif;
    }
    m.overwrite_not_written().unwrap();
}

/// Frames until `done` holds (two minutes at most), then four more.
fn frames_until(h: &mut AppH, done: impl Fn(&AppH) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "{}",
            h.state().model.status_line
        );
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// FS audit Important 8: a NIF replaced after its Review, between the export's last check and its write, is kept and
/// listed with the hash seen there. The list's Overwrite opens Review (NIF edits are its rows) with that row answered
/// Overwrite for the hash, and Review's Export writes the NIF.
#[test]
fn a_nif_replaced_after_its_review_is_listed_not_overwritten() {
    let (_t, _d, mut h) = review_app();
    let (_path, out_path, out) = nif_out(&h);
    let hook = replaced_at_swap(&out_path, b"other");
    export_from_review(&mut h);
    drop(hook);
    assert!(holds(&out_path, b"other"), "the replacement stays");
    assert_eq!(
        nif_rows_listed(&h),
        [(out_path.clone(), Some(sha256_hex(b"other")))]
    );
    overwrite_listed_nifs(&mut h);
    frames_until(&mut h, |h| h.state().model.review.is_some());
    assert_eq!(
        h.state().model.nif_review_rows()[0].answer,
        Some(GuardChoice::Overwrite),
        "the approval is the row's answer"
    );
    h.state_mut().model.export_from_review();
    frames_until(&mut h, |h| {
        let m = &h.state().model;
        m.review.is_none() && m.export.running.is_none() && !m.export_queued()
    });
    assert!(
        holds(&out_path, &out),
        "the approved overwrite wrote the NIF"
    );
    assert!(nif_rows_listed(&h).is_empty());
}

/// Review r2 I4: with no project open there is no texture run, so the list's Overwrite goes straight to the NIF edits:
/// its approval answers the row for the hash it showed, the NIF is written, and its row leaves the list. A row of
/// another NIF ticked with it stays: nothing wrote that file.
#[test]
fn a_nif_only_export_takes_its_drawer_approval() {
    let out = tempfile::tempdir().unwrap();
    let (_d, mut h) = no_project_app(Some(out.path()), 1);
    assert!(h.state().model.root.is_none());
    let (_path, out_path, bytes) = nif_out(&h);
    let hook = replaced_at_swap(&out_path, b"other");
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.get_by_role_and_label(AkRole::Button, "Export 1 NIF edit")
        .click();
    h.run_steps(6);
    drop(hook);
    assert!(holds(&out_path, b"other"), "the replacement stays");
    assert_eq!(
        nif_rows_listed(&h),
        [(out_path.clone(), Some(sha256_hex(b"other")))]
    );
    let another = out_path.with_file_name("another.nif");
    let theirs = Some(sha256_hex(b"theirs"));
    h.state_mut()
        .model
        .export
        .not_written
        .push(sdc_gui::model::export::NotWrittenRow::nif(
            another.clone(),
            theirs.clone(),
        ));
    overwrite_listed_nifs(&mut h);
    h.run_steps(6);
    assert!(
        h.state().model.review.is_none(),
        "no Review: the approval is the answer"
    );
    assert!(
        holds(&out_path, &bytes),
        "the drawer's approval wrote the NIF"
    );
    assert!(!another.exists());
    assert_eq!(
        nif_rows_listed(&h),
        [(another, theirs)],
        "its row leaves the list; the row of a NIF not written stays"
    );
    assert!(h
        .state()
        .model
        .messages
        .entries()
        .any(|e| e.text == "NIF edits written: 1 file"));
}

/// FS-C18 with no project: the list's Overwrite runs the NIF export only when an approval names the open NIF edit's
/// export path exactly (another NIF, or the same name spelled in another case, is not it): otherwise nothing is
/// written, the rows stay, and Messages say why.
#[test]
fn a_nif_only_overwrite_of_another_nif_writes_nothing() {
    let out = tempfile::tempdir().unwrap();
    let (_d, mut h) = no_project_app(Some(out.path()), 1);
    let (_path, out_path, _bytes) = nif_out(&h);
    assert!(!out_path.exists(), "premise: nothing exported yet");
    let upper = out_path
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_uppercase();
    assert_ne!(out_path.file_name().unwrap().to_str(), Some(upper.as_str()));
    let mut rows = [
        out_path.with_file_name("other.nif"),
        out_path.with_file_name(upper),
    ];
    rows.sort();
    for p in &rows {
        let mut row =
            sdc_gui::model::export::NotWrittenRow::nif(p.clone(), Some(sha256_hex(b"theirs")));
        row.selected = true;
        h.state_mut().model.export.not_written.push(row);
    }
    h.state_mut().model.overwrite_not_written().unwrap();
    h.run_steps(6);
    assert!(
        std::fs::read_dir(out_path.parent().unwrap()).is_err()
            || std::fs::read_dir(out_path.parent().unwrap())
                .unwrap()
                .next()
                .is_none(),
        "the open edit is not exported under any spelling"
    );
    assert_eq!(
        nif_rows_listed(&h),
        rows.map(|p| (p, Some(sha256_hex(b"theirs")))),
        "the rows stay"
    );
    assert!(h
        .state()
        .model
        .messages
        .entries()
        .any(|e| e.text == sdc_gui::model::NIF_NOT_OPEN));
}

/// Review r2 I3: a texture export whose only refusal is its NIF ends once the NIF tail reports: one toast, which counts
/// the NIF as not written, and the list holds its `Nif` row.
#[test]
fn a_run_whose_only_refusal_is_a_nif_ends_with_it_listed() {
    let (_t, _d, mut h) = review_app();
    let (_path, out_path, _out) = nif_out(&h);
    let toasts = |h: &AppH| -> Vec<String> {
        h.state()
            .model
            .messages
            .entries()
            .filter(|e| e.text.starts_with("Export finished:"))
            .map(|e| e.text.clone())
            .collect()
    };
    let before = toasts(&h).len();
    let hook = replaced_at_swap(&out_path, b"other");
    export_from_review(&mut h);
    drop(hook);
    let after = toasts(&h);
    assert_eq!(after.len(), before + 1, "{after:?}");
    assert!(after.last().unwrap().contains("1 not written"), "{after:?}");
    let listed: Vec<_> = h
        .state()
        .model
        .export
        .not_written
        .iter()
        .map(|r| (r.kind.clone(), r.entry.path.clone()))
        .collect();
    assert_eq!(listed, [(sdc_gui::model::export::RowKind::Nif, out_path)]);
}

/// FS audit Important 8: the export's record saves (the pre-record before the NIF, the final record after it) replace
/// only the record the session knows: one replaced after the export's own check of it ("record checked"), before
/// `publish` looks, is kept (an owner-blind `Claim::any` would replace it), and the export says it failed.
#[test]
fn a_record_saved_over_a_replacement_is_refused() {
    for nth in [1, 2] {
        let (_d, mut m) = export_session();
        m.open_edit();
        gloss(&mut m, 12.5);
        let e = m.edit.as_ref().unwrap();
        let (record, nif) = (e.record_path.clone().unwrap(), e.export_path.clone());
        let (p, mut calls) = (record.clone(), 0);
        set_write_hook(Some(Box::new(move |stage| {
            if stage == "record checked" {
                calls += 1;
                if calls == nth {
                    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                    std::fs::write(&p, b"their record").unwrap();
                }
            }
        })));
        let r = export(&mut m);
        set_write_hook(None);
        assert!(r.is_err(), "save {nth}: {r:?}");
        assert!(
            holds(&record, b"their record"),
            "save {nth}: the replacement stays"
        );
        if nth == 1 {
            assert!(!nif.exists(), "a refused pre-record stops before the NIF");
        }
    }
}

/// FS audit Important 8: a draft save replaces only the draft the session knows: one replaced after the save's own
/// checks (at its "root checked" point, before `publish` looks) is kept, and the save says it failed.
#[test]
fn a_draft_saved_over_a_replacement_is_refused() {
    let (_d, mut m, p) = saved_in_p();
    let path = draft(&p);
    let target = path.clone();
    set_write_hook(Some(Box::new(move |stage| {
        if stage == "root checked" {
            std::fs::write(&target, b"their draft").unwrap();
        }
    })));
    gloss(&mut m, 13.5);
    set_write_hook(None);
    assert!(holds(&path, b"their draft"), "the replacement stays");
    assert!(m.error.is_some(), "the save says it failed");
}

/// `another_owners_record_with_unexported_ops_stays_protected` up to the export: the record holds another owner's
/// edits, so the export copies it to the backup Review listed. Returns the temp dir, the session, the record, its
/// bytes and the backup's name.
fn record_to_keep_aside() -> (
    tempfile::TempDir,
    MeshesModel,
    std::path::PathBuf,
    EditDoc,
    std::path::PathBuf,
) {
    let (d, mut m, _a) = saved_in_p();
    assert_eq!(export(&mut m), Ok(1));
    let path = nif_doc(&export_root(&d));
    let edited = with_value(load(&path).unwrap().unwrap(), 8.5);
    save(&path, &edited).unwrap();
    let nif = std::fs::read(exported(&d)).unwrap();
    let b = project_folder(&d, "b");
    m.set_project_root(Some(&b));
    gloss(&mut m, 13.5);
    m.freeze_move_asides();
    let backup = review_row(&m).record_move_aside.unwrap();
    m.set_nif_answer("meshes/x.nif", GuardChoice::Overwrite, sha(&nif));
    (d, m, path, edited, backup)
}

/// Review r3 minor: the backup's bytes go through the handle that reserved its name, so a name another program takes
/// right after the reservation is never written; the export stops and the record it was to keep is not replaced.
#[test]
fn keep_aside_never_writes_into_a_name_retaken_after_reservation() {
    let (d, mut m, record, edited, backup) = record_to_keep_aside();
    let nif = std::fs::read(exported(&d)).unwrap();
    after_reserve(Some(Box::new(|to: &Path| {
        std::fs::remove_file(to).unwrap();
        std::fs::write(to, b"another program's").unwrap();
    })));
    let r = export(&mut m);
    after_reserve(None);
    assert!(
        holds(&backup, b"another program's"),
        "the retaken name is not written"
    );
    assert!(r.is_err(), "{r:?}");
    assert_eq!(load(&record).unwrap().unwrap(), edited, "the record stays");
    assert!(holds(&exported(&d), &nif), "the NIF is not written");
}

/// A backup copy whose source cannot be read removes its own empty reservation (`remove_if` of the empty file's
/// hash), and nothing at the next name. A reservation another program took meanwhile (FS-C122 F5: its bytes at the
/// reserved name itself) is not removed.
#[cfg(windows)]
#[test]
fn a_failed_backup_copy_removes_only_its_empty_reservation() {
    use std::os::windows::fs::OpenOptionsExt as _;
    for retaken in [false, true] {
        let (_d, mut m, record, edited, backup) = record_to_keep_aside();
        let next = backup.with_file_name(format!(
            "{}-2.toml",
            backup.file_stem().unwrap().to_string_lossy()
        ));
        std::fs::write(&next, b"another program's").unwrap();
        let (source, mut held) = (record.clone(), vec![]);
        after_reserve(Some(Box::new(move |to: &Path| {
            if retaken {
                std::fs::remove_file(to).unwrap();
                std::fs::write(to, b"their backup").unwrap();
            }
            held.push(
                std::fs::File::options()
                    .read(true)
                    .share_mode(0)
                    .open(&source)
                    .unwrap(),
            );
        })));
        let r = export(&mut m);
        after_reserve(None); // drops the hold
        assert!(r.is_err(), "retaken {retaken}: {r:?}");
        match retaken {
            true => assert!(
                holds(&backup, b"their backup"),
                "a retaken reservation is kept"
            ),
            false => assert!(!backup.exists(), "the empty reservation is removed"),
        }
        assert!(
            holds(&next, b"another program's"),
            "retaken {retaken}: the next name is untouched"
        );
        assert_eq!(load(&record).unwrap().unwrap(), edited);
    }
}

/// Review r3 minor: the kept autosave (the save a failed project switch falls back to) is staged and published
/// no-clobber, so a write that fails halfway leaves no file at its name and no temporary.
#[test]
fn the_autosave_fallback_leaves_no_short_file() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    let id = id_of(&a);
    std::fs::remove_dir_all(&a).unwrap();
    fail_next_kept_write();
    m.set_project_root(Some(&b));
    let why = m.quick_export_block().unwrap_or_default();
    assert!(
        why.contains("simulated write failure"),
        "premise: the kept autosave's write failed halfway: {why}"
    );
    let k = kept(&d, &id);
    assert!(!k.exists(), "no short file at the kept autosave's name");
    let left: Vec<_> = std::fs::read_dir(k.parent().unwrap())
        .unwrap()
        .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(m.edit.is_some(), "no save worked: the session stays");
}

/// FS audit Important 8: a draft the session removes (here the plain autosave a project's draft makes redundant) is
/// deleted only through `remove_if`: bytes changed after it was moved aside go back to its name.
#[test]
fn a_draft_delete_keeps_a_replaced_draft() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let plain = autosave(&d);
    assert!(plain.exists(), "premise: the edit is in the autosave");
    let dir = plain.parent().unwrap().to_path_buf();
    let _hook = engine::publish::on_after_aside(&plain, move || {
        let aside = std::fs::read_dir(&dir)
            .unwrap()
            .map(|f| f.unwrap().path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".sdc-del-")
            })
            .expect("the autosave was moved aside");
        std::fs::write(aside, b"another program's").unwrap();
    });
    let p = project_folder(&d, "p");
    m.set_project_root(Some(&p));
    assert_eq!(doc_values(&draft(&p)), [12.5], "the carry saved the draft");
    assert!(
        holds(&plain, b"another program's"),
        "the replaced autosave is kept"
    );
}

// ---- Task 22 fix round 1 (FS-C122) ----

/// FS-C122 F1 (C8, FS-C30): another Export click discards the drawer's approval that Review holds as its NIF row's
/// answer: the row asks again, and Review's Export leaves the file as it is.
#[test]
fn a_header_export_discards_a_drawer_approval_in_review() {
    let (_t, _d, mut h) = review_app();
    let (_path, out_path, _out) = nif_out(&h);
    let hook = replaced_at_swap(&out_path, b"other");
    export_from_review(&mut h);
    drop(hook);
    overwrite_listed_nifs(&mut h);
    frames_until(&mut h, |h| h.state().model.review.is_some());
    assert_eq!(
        h.state().model.nif_review_rows()[0].answer,
        Some(GuardChoice::Overwrite),
        "premise: the approval is the row's answer"
    );
    h.state_mut().model.header_export_clicked();
    h.run_steps(4);
    assert!(h.state().model.review.is_some(), "premise: Review stays");
    assert_eq!(
        h.state().model.nif_review_rows()[0].answer,
        None,
        "the approval is discarded"
    );
    assert!(!h.state().model.unanswered_overwrites().is_empty());
    h.state_mut().model.export_from_review();
    h.run_steps(10);
    assert!(holds(&out_path, b"other"), "the file is not replaced");
}

/// FS-C122 F1, rule 7.4: an Export click while Review's export runs, before the NIF edits it owes, leaves that run's
/// approval in place: the run writes the NIF it was approved for.
#[test]
fn a_header_export_during_a_run_keeps_that_runs_nif_approval() {
    let (_t, _d, mut h) = review_app();
    let (_path, out_path, out) = nif_out(&h);
    let hook = replaced_at_swap(&out_path, b"other");
    export_from_review(&mut h);
    drop(hook);
    overwrite_listed_nifs(&mut h);
    frames_until(&mut h, |h| h.state().model.review.is_some());
    h.state_mut().model.export_from_review();
    assert!(
        h.state().model.export.running.is_some(),
        "premise: the run started at the press"
    );
    h.state_mut().model.header_export_clicked();
    // the click may open Review again; the run and its NIF edits end all the same
    frames_until(&mut h, |h| h.state().model.export.running.is_none());
    h.run_steps(6);
    assert!(holds(&out_path, &out), "the run wrote its approved NIF");
}

/// FS-C122 F2 at the swap: an approved NIF deleted between the export's read and its swap is not created either
/// (`publish`'s re-check), and it is listed with no hash.
#[test]
fn a_drawer_approved_nif_deleted_right_before_its_swap_is_listed() {
    let (_t, _d, mut h) = review_app();
    let (_path, out_path, _out) = nif_out(&h);
    let hook = replaced_at_swap(&out_path, b"other");
    export_from_review(&mut h);
    drop(hook);
    overwrite_listed_nifs(&mut h);
    frames_until(&mut h, |h| h.state().model.review.is_some());
    let p = out_path.clone();
    let hook = engine::publish::on_before_swap(&out_path, move || {
        let _ = std::fs::remove_file(&p);
    });
    h.state_mut().model.export_from_review();
    frames_until(&mut h, |h| {
        let m = &h.state().model;
        m.review.is_none() && m.export.running.is_none() && !m.export_queued()
    });
    drop(hook);
    assert!(!out_path.exists(), "nothing is created in its place");
    assert_eq!(nif_rows_listed(&h), [(out_path, None)]);
}

/// FS-C122 F1 control: an answer given in Review itself is the user's own, and another Export click keeps it.
#[test]
fn a_review_answer_survives_a_header_export() {
    let (_t, _d, mut h) = review_app();
    let (path, out_path, _out) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    h.state_mut().model.export_clicked();
    h.run_steps(4);
    assert!(h.state().model.review.is_some(), "premise: Review is open");
    h.state_mut()
        .model
        .answer_review_nif(&path, true, sha(b"theirs"));
    h.run_steps(4);
    assert_eq!(
        h.state().model.nif_review_rows()[0].answer,
        Some(GuardChoice::Overwrite),
        "premise: Review's own answer"
    );
    h.state_mut().model.header_export_clicked();
    h.run_steps(4);
    assert_eq!(
        h.state().model.nif_review_rows()[0].answer,
        Some(GuardChoice::Overwrite),
        "Review's own answer stays"
    );
}

/// FS-C122 F2 (FS-C79, FS-C82): an Overwrite answer is for the file that was shown. One gone by the write creates
/// nothing in its place; the next export, which has no answer, writes the NIF as new.
#[test]
fn an_overwrite_answer_for_a_deleted_nif_creates_nothing() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let p = exported(&d);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"junk").unwrap();
    answer(&mut m, GuardChoice::Overwrite);
    std::fs::remove_file(&p).unwrap();
    let r = export(&mut m);
    assert!(r.is_err() && !p.exists(), "nothing is created: {r:?}");
    assert_eq!(export(&mut m), Ok(1), "the next export writes it as new");
    assert!(holds(&p, &m.edit.as_ref().unwrap().out));
}

/// FS-C122 F2: the skip says the file is gone, not that a file there changed and wants an answer (there is none to
/// give: the next export writes it as new), in the export's error and in the edit's result line.
#[test]
fn a_gone_approved_nif_says_it_is_gone() {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let p = exported(&d);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"junk").unwrap();
    answer(&mut m, GuardChoice::Overwrite);
    std::fs::remove_file(&p).unwrap();
    let e = export(&mut m).unwrap_err();
    assert!(
        e.contains("is gone") && !e.contains("Keep or Overwrite"),
        "{e}"
    );
    let note = m.edit.as_ref().unwrap().export_note.clone().unwrap().0;
    assert!(
        note.contains("is gone") && !note.contains("Keep or Overwrite"),
        "{note}"
    );
}

/// With no project: an open NIF edit whose export was refused once (another program wrote `b"other"` right before
/// the swap), so the list holds its row with that hash. Returns the temp dirs, the app, the data path, the export
/// path and the bytes the export writes.
fn no_project_refusal() -> (
    tempfile::TempDir,
    tempfile::TempDir,
    AppH,
    String,
    std::path::PathBuf,
    Vec<u8>,
) {
    let out = tempfile::tempdir().unwrap();
    let (d, mut h) = no_project_app(Some(out.path()), 1);
    let (path, out_path, bytes) = nif_out(&h);
    let hook = replaced_at_swap(&out_path, b"other");
    review_export_nifs(&mut h);
    drop(hook);
    assert_eq!(
        nif_rows_listed(&h),
        [(out_path.clone(), Some(sha256_hex(b"other")))],
        "premise: the refusal is listed"
    );
    (out, d, h, path, out_path, bytes)
}

/// With no project: Review's `Export 1 NIF edit`, pressed as the user does, then frames for the NIF export.
fn review_export_nifs(h: &mut AppH) {
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.get_by_role_and_label(AkRole::Button, "Export 1 NIF edit")
        .click();
    h.run_steps(6);
}

/// FS-C122 F2 with no project: the drawer's Overwrite of a NIF moved away since it was listed creates nothing; the
/// row stays listed, now with no hash to approve (the file is gone), and the next export writes the NIF as new.
#[test]
fn with_no_project_a_drawer_approval_of_a_gone_nif_creates_nothing() {
    let (_o, _d, mut h, _path, out_path, bytes) = no_project_refusal();
    std::fs::remove_file(&out_path).unwrap();
    overwrite_listed_nifs(&mut h);
    h.run_steps(6);
    assert!(!out_path.exists(), "nothing is created in its place");
    assert_eq!(nif_rows_listed(&h), [(out_path.clone(), None)]);
    review_export_nifs(&mut h);
    assert!(holds(&out_path, &bytes), "the next export writes it as new");
    assert!(
        nif_rows_listed(&h).is_empty(),
        "and its row leaves the list"
    );
}

/// FS-C122 F2 with a project: the drawer's approval answers Review's NIF row; a file moved away before Review's
/// Export is not created again, and the export lists it.
#[test]
fn a_drawer_approved_nif_gone_before_reviews_export_is_listed_not_created() {
    let (_t, _d, mut h) = review_app();
    let (_path, out_path, _out) = nif_out(&h);
    let hook = replaced_at_swap(&out_path, b"other");
    export_from_review(&mut h);
    drop(hook);
    overwrite_listed_nifs(&mut h);
    frames_until(&mut h, |h| h.state().model.review.is_some());
    std::fs::remove_file(&out_path).unwrap();
    h.state_mut().model.export_from_review();
    frames_until(&mut h, |h| {
        let m = &h.state().model;
        m.review.is_none() && m.export.running.is_none() && !m.export_queued()
    });
    assert!(!out_path.exists(), "nothing is created in its place");
    assert_eq!(nif_rows_listed(&h), [(out_path, None)]);
}

/// FS-C122 F4: with no project the list is not rebuilt by a texture run, so a NIF Review's Export writes leaves it.
#[test]
fn with_no_project_a_review_export_clears_the_written_nifs_row() {
    let (_o, _d, mut h, path, out_path, bytes) = no_project_refusal();
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut()
        .model
        .answer_review_nif(&path, true, sha(b"other"));
    h.run_steps(4);
    h.get_by_role_and_label(AkRole::Button, "Export 1 NIF edit")
        .click();
    h.run_steps(6);
    assert!(
        holds(&out_path, &bytes),
        "premise: Review's Export wrote it"
    );
    assert!(nif_rows_listed(&h).is_empty(), "{:?}", nif_rows_listed(&h));
}

/// FS-C122 F4: with no project a NIF refused again replaces its own row (the hash seen now), never a second row.
#[test]
fn with_no_project_a_second_refusal_replaces_the_row() {
    let (_o, _d, mut h, path, out_path, _bytes) = no_project_refusal();
    let hook = replaced_at_swap(&out_path, b"third");
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut()
        .model
        .answer_review_nif(&path, true, sha(b"other"));
    h.run_steps(4);
    h.get_by_role_and_label(AkRole::Button, "Export 1 NIF edit")
        .click();
    h.run_steps(6);
    drop(hook);
    assert!(holds(&out_path, b"third"), "premise: refused again");
    assert_eq!(
        nif_rows_listed(&h),
        [(out_path, Some(sha256_hex(b"third")))]
    );
}

/// FS-C122 F4: the written NIF's row leaves the list by its exact path; a row of the same name in another case
/// (another file on a case-sensitive folder), not ticked, stays.
#[test]
fn a_drawer_overwrite_keeps_an_unticked_case_twin_row() {
    let out = tempfile::tempdir().unwrap();
    let (_d, mut h) = no_project_app(Some(out.path()), 1);
    let (_path, out_path, bytes) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    let upper = out_path.with_file_name(
        out_path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_uppercase(),
    );
    assert_ne!(upper, out_path);
    let mut ticked =
        sdc_gui::model::export::NotWrittenRow::nif(out_path.clone(), Some(sha256_hex(b"theirs")));
    ticked.selected = true;
    let twin = sdc_gui::model::export::NotWrittenRow::nif(upper.clone(), Some(sha256_hex(b"twin")));
    h.state_mut().model.export.not_written = vec![ticked, twin];
    h.state_mut().model.overwrite_not_written().unwrap();
    h.run_steps(6);
    assert!(holds(&out_path, &bytes), "premise: the approval wrote it");
    assert_eq!(nif_rows_listed(&h), [(upper, Some(sha256_hex(b"twin")))]);
}

/// FS-C122 F3: with no project, a NIF changed after the list showed it (hash `other`, now `B`) is not written by the
/// list's Overwrite, and its row comes back with the hash seen now, so it can be approved.
#[test]
fn with_no_project_a_nif_changed_since_listing_is_listed_with_its_new_hash() {
    let (_o, _d, mut h, _path, out_path, _bytes) = no_project_refusal();
    std::fs::write(&out_path, b"B").unwrap();
    overwrite_listed_nifs(&mut h);
    h.run_steps(6);
    assert!(holds(&out_path, b"B"), "the changed file is kept");
    assert_eq!(nif_rows_listed(&h), [(out_path, Some(sha256_hex(b"B")))]);
}

// ---- Note RD, fix round 2: a drawer approval belongs to its export press ----

/// `review_app` with its NIF refused once and chosen for Overwrite in the list: Review is open and shows the row
/// answered. `direct` is an answer given in Review itself before that. Returns the temp dirs, the app, the data path,
/// the export path and the bytes the export writes.
fn drawer_approved(
    direct: Option<bool>,
) -> (
    tempfile::TempDir,
    tempfile::TempDir,
    AppH,
    String,
    std::path::PathBuf,
    Vec<u8>,
) {
    let (t, d, mut h) = review_app();
    let (path, out_path, out) = nif_out(&h);
    let hook = replaced_at_swap(&out_path, b"other");
    export_from_review(&mut h);
    drop(hook);
    if let Some(overwrite) = direct {
        h.state_mut().model.export_clicked();
        h.run_steps(4);
        let m = &mut h.state_mut().model;
        m.answer_review_nif(&path, overwrite, sha(b"other"));
        h.run_steps(4);
        assert!(row_answer(&h).is_some(), "premise: Review's own answer");
    }
    overwrite_listed_nifs(&mut h);
    frames_until(&mut h, |h| h.state().model.review.is_some());
    assert_eq!(
        row_answer(&h),
        Some(GuardChoice::Overwrite),
        "premise: Review shows what the waiting approval writes"
    );
    (t, d, h, path, out_path, out)
}

fn row_answer(h: &AppH) -> Option<GuardChoice> {
    h.state().model.nif_review_rows()[0].answer
}

/// Frames until nothing runs or waits any more, the NIF edits after a run included.
fn exports_end(h: &mut AppH) {
    frames_until(h, |h| {
        let m = &h.state().model;
        m.export.running.is_none() && !m.export_queued()
    });
}

/// The row asks, and no export was started by a press that meant to write the NIF.
fn asks_again(h: &AppH, starts: u64) {
    let m = &h.state().model;
    assert!(m.review.is_some(), "Review stays or opens");
    assert_eq!(row_answer(h), None);
    assert!(!m.unanswered_overwrites().is_empty(), "the row asks");
    assert_eq!(m.drawer_epoch, starts, "no export started");
}

/// The project's revision voids a waiting approval (LY8), its NIF part included.
#[test]
fn a_project_change_ends_a_drawer_approval_of_a_nif() {
    let (_t, _d, mut h, _path, out_path, _out) = drawer_approved(None);
    let starts = h.state().model.drawer_epoch;
    h.state_mut().model.set_export_without_review(true);
    h.run_steps(4);
    h.state_mut().model.export_from_review();
    exports_end(&mut h);
    assert!(holds(&out_path, b"other"), "the file is not replaced");
    asks_again(&h, starts);
}

/// Review's Export pressed twice while a scan read is out: the second press replaces the first and carries nothing.
/// The rows drawn last still show the first press's approval when the read lands.
#[test]
fn a_second_review_press_carries_no_drawer_approval_of_a_nif() {
    let (_t, _d, mut h, _path, out_path, _out) = drawer_approved(None);
    let m = &mut h.state_mut().model;
    let starts = m.drawer_epoch;
    let _read = support::scan_read_pending(m);
    m.export_from_review();
    assert!(m.export_queued(), "guard: the first press waits");
    m.export_from_review();
    assert!(m.export_queued(), "guard: the second press waits");
    // The read lands before the app hands over new rows.
    let end = Instant::now() + Duration::from_secs(60);
    while m.votes_pending() {
        assert!(Instant::now() < end, "the scan read did not land");
        m.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    exports_end(&mut h);
    assert!(holds(&out_path, b"other"), "the file is not replaced");
    asks_again(&h, starts);
}

/// Export this NIF is another Export click: it takes no approval that waits in Review, and asks as usual.
#[test]
fn export_this_nif_takes_no_drawer_approval() {
    let (_t, _d, mut h, _path, out_path, _out) = drawer_approved(None);
    let starts = h.state().model.drawer_epoch;
    h.state_mut().meshes.request_quick_export();
    h.run_steps(6);
    assert!(holds(&out_path, b"other"), "the file is not replaced");
    asks_again(&h, starts);
}

/// Note RD: pressed while an approved Review Export waits for a scan read, Export this NIF ends that export too, before
/// the read that is already done can start it.
#[test]
fn export_this_nif_ends_a_waiting_review_export() {
    let (_t, _d, mut h, _path, out_path, _out) = drawer_approved(None);
    let m = &mut h.state_mut().model;
    let starts = m.drawer_epoch;
    let _read = support::scan_read_pending(m);
    m.export_from_review();
    assert!(m.export_queued(), "guard: the press waits");
    h.state_mut().meshes.request_quick_export();
    // The read ends on its worker meanwhile, so the next frame's poll delivers it.
    std::thread::sleep(Duration::from_millis(500));
    frames_until(&mut h, |h| !h.state().model.votes_pending());
    exports_end(&mut h);
    assert!(holds(&out_path, b"other"), "the file is not replaced");
    asks_again(&h, starts);
}

/// An answer given in Review outlives a drawer Overwrite that is taken back, by Keep or by another Export click.
#[test]
fn a_review_answer_is_back_when_the_drawer_approval_ends() {
    let ends: [fn(&mut sdc_gui::model::AppModel); 2] = [
        |m| m.keep_not_written(),
        sdc_gui::model::AppModel::header_export_clicked,
    ];
    for (i, end) in ends.into_iter().enumerate() {
        let (_t, _d, mut h, _path, _out_path, _out) = drawer_approved(Some(false));
        end(&mut h.state_mut().model);
        h.run_steps(4);
        assert_eq!(row_answer(&h), Some(GuardChoice::KeepTheirs), "{i}");
    }
}

/// The newer answer decides: a drawer Overwrite clicked after Review's Keep writes the NIF with its own press.
#[test]
fn a_drawer_overwrite_after_a_review_keep_writes_the_nif() {
    let (_t, _d, mut h, _path, out_path, out) = drawer_approved(Some(false));
    h.state_mut().model.export_from_review();
    exports_end(&mut h);
    assert!(holds(&out_path, &out), "the drawer's press wrote it");
}

/// The newer answer decides: Review's Keep after the drawer Overwrite, before the press and while the pressed export
/// still runs.
#[test]
fn a_review_keep_after_a_drawer_overwrite_keeps_the_nif() {
    for pressed in [false, true] {
        let (_t, _d, mut h, path, out_path, _out) = drawer_approved(None);
        if pressed {
            let m = &mut h.state_mut().model;
            m.export_from_review();
            assert!(m.export.running.is_some(), "guard: the export runs");
            m.open_review();
        }
        let m = &mut h.state_mut().model;
        m.answer_review_nif(&path, false, sha(b"other"));
        if !pressed {
            h.run_steps(4);
            assert_eq!(row_answer(&h), Some(GuardChoice::KeepTheirs));
            h.state_mut().model.export_from_review();
        }
        exports_end(&mut h);
        assert!(holds(&out_path, b"other"), "pressed {pressed}: kept");
    }
}
// ---- Hot-path parity (H13, C01): shape rows are found by id, shape links by block and name ----

/// `base` with its glossiness set to `g`, as a simulation row.
fn gloss_row(
    base: &[(ShapeId, nif::material::MaterialState)],
    id: ShapeId,
    g: f32,
) -> (ShapeId, nif::material::MaterialState, Vec<String>) {
    let mut m = base.iter().find(|(i, _)| *i == id).unwrap().1.clone();
    m.params.glossiness = g;
    (id, m, vec![])
}

/// H13 (preview_nif): In game rows reordered, or missing one shape, land on their own shapes; Solo hides the rest.
#[test]
fn the_preview_takes_each_in_game_row_by_shape_id() {
    let (_d, mut m, _cmds) = session_on(&supplied_and_missing());
    let e = m.edit.as_mut().unwrap();
    let base = e.materials();
    let (s0, s1) = (base[0].0, base[1].0);
    assert_ne!(s0, s1);
    let variants = [
        vec![gloss_row(&base, s1, 11.0), gloss_row(&base, s0, 22.0)],
        vec![gloss_row(&base, s1, 11.0)],
        vec![gloss_row(&base, s0, 22.0)],
    ];
    for rows in variants {
        for solo in [false, true] {
            e.solo = solo;
            e.selection = Selection::Shape(s0.0);
            e.in_game = Some(rows.clone());
            let want: Vec<_> = base
                .iter()
                .map(|(id, m)| {
                    let mut m = rows
                        .iter()
                        .find(|r| r.0 == *id)
                        .map_or(m.clone(), |r| r.1.clone());
                    m.hidden |= solo && *id != s0;
                    (*id, m)
                })
                .collect();
            assert_eq!(
                e.materials(),
                want,
                "solo {solo}, rows {:?}",
                rows.iter().map(|r| r.0).collect::<Vec<_>>()
            );
        }
    }
}

/// Note KU: a shape the file hides stays hidden while its clip clock runs. Shown alone, it is to be seen.
#[test]
fn a_shape_the_file_hides_shows_only_alone() {
    let mut b = with_uv_ctrl(&fixture("TestNifFile_Skinned_SE.nif"));
    let id = render3d::parse(&b).shapes[0].id;
    let h = nif::header::Header::parse(&b).unwrap();
    let at = h.offsets[id.0 as usize];
    let extra = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
    b[at + 12 + 4 * extra] |= 1;
    let (_d, mut m, _cmds) = session_on(&b);
    let e = m.edit.as_mut().unwrap();
    let hidden = |e: &NifEdit| {
        let frames = e.frame_materials(0.5);
        let of = |v: &[(ShapeId, nif::material::MaterialState)]| {
            v.iter().find(|m| m.0 == id).unwrap().1.hidden
        };
        (of(&e.materials()), of(&frames))
    };
    assert_eq!(hidden(e), (true, true));
    e.selection = Selection::Shape(id.0);
    e.solo = true;
    assert_eq!(hidden(e), (false, false));
    e.selection = Selection::Root;
    assert_eq!(hidden(e), (true, true));
}

/// H13 (supplied_by): the same rows, by shape id; a replaced path is listed unless another shape keeps it.
#[test]
fn supplied_paths_come_from_each_shapes_own_row() {
    let (_d, mut m, _cmds) = session_on(&supplied_and_missing());
    let e = m.edit.as_mut().unwrap();
    let base = e.materials();
    let (s0, s1) = (base[0].0, base[1].0);
    let own = |id| gloss_row(&base, id, 1.0);
    let mut replaced = own(s0);
    replaced.1.slots[0].norm = "textures/pbr/white.dds".into();
    assert_eq!(base[0].1.slots[0].norm, "textures/white.dds", "premise");
    let cases: [(Vec<_>, &[&str]); 5] = [
        (vec![replaced.clone(), own(s1)], &["textures/white.dds"]),
        (vec![own(s1), replaced.clone()], &["textures/white.dds"]),
        (vec![own(s1)], &[]),
        (vec![replaced.clone()], &["textures/white.dds"]),
        (vec![], &[]),
    ];
    for (rows, want) in cases {
        assert_eq!(
            e.supplied_by_for_test(&rows),
            want,
            "{:?}",
            rows.iter().map(|r| r.0).collect::<Vec<_>>()
        );
    }
}

/// H13 (edit_changed): the old material of each shape is found by id; only a shape whose material differs is sent,
/// and no reload follows, with Solo on and off and after a failed lookup.
#[test]
fn an_edit_sends_only_the_shapes_whose_material_differs_from_their_own_old_one() {
    let (_d, mut m, cmds) = session_on(&supplied_and_missing());
    // The failed lookup is armed again before each call (the first one consumes it), and the call's store lookups
    // are counted: the retry is one, no retry none.
    let sent =
        |m: &mut MeshesModel, before: Vec<(ShapeId, nif::material::MaterialState)>, retry: bool| {
            cmds.try_iter().for_each(drop);
            if retry {
                m.edit.as_mut().unwrap().fail_lookup_for_test();
            }
            let calls = sdc_gui::model::meshes::texture_source_calls();
            m.edit_changed_for_test(before);
            let lookups = sdc_gui::model::meshes::texture_source_calls() - calls;
            m.v3.request_frame(64, 64);
            let mut ids = vec![];
            for c in cmds.try_iter() {
                match c {
                    V3Cmd::SetMaterial { id, .. } => ids.push(id),
                    V3Cmd::LoadParsed { .. } => panic!("no reload"),
                    _ => {}
                }
            }
            (ids, lookups)
        };
    for solo in [false, true] {
        for retry in [false, true] {
            let e = m.edit.as_mut().unwrap();
            e.solo = solo;
            e.selection = Selection::Shape(e.materials()[0].0 .0);
            let now = e.materials();
            let (s0, s1) = (now[0].0, now[1].0);
            let mut old1 = now[1].clone();
            old1.1.params.glossiness += 5.0;
            let case = format!("solo {solo}, retry {retry}");
            let lookups = usize::from(retry);
            assert_eq!(
                sent(&mut m, now.clone(), retry),
                (vec![], lookups),
                "{case}: same"
            );
            assert_eq!(
                sent(&mut m, vec![old1.clone(), now[0].clone()], retry),
                (vec![s1], lookups),
                "{case}: reordered"
            );
            // a shape with no old row is looked up whether or not a retry is armed
            assert_eq!(
                sent(&mut m, vec![old1.clone()], retry),
                (vec![s0, s1], 1),
                "{case}: one missing"
            );
        }
    }
}

/// `names.len()` BSTriShapes named `names` (blocks 0..), each with its own BSLSP.
fn named_shapes(names: &[&str]) -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let ids: Vec<_> = names.iter().map(|s| n.string(s)).collect();
    for (i, id) in ids.iter().enumerate() {
        n.block("BSTriShape", one_tri(*id, (ids.len() + i) as i32));
    }
    for _ in &ids {
        n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    }
    n.bytes()
}

/// C01: a shape link (`show_shape`) and the Edit opening (`first_selection`) match a scan shape to the edit's the
/// same way: the same block and name, else the only shape of that name; two of that name match neither. Only
/// `first_selection` then falls back to the only shape or Root.
#[test]
fn shape_links_and_the_first_selection_match_shapes_alike() {
    // The edit: A, A, B (blocks 0, 1, 2). PGPatcher's copy numbers them B, A, A.
    let d = files_pair(
        &named_shapes(&["A", "A", "B"]),
        &named_shapes(&["B", "A", "A"]),
    );
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let pair = m.pair.expect("x.nif has a PGPatcher copy");
    wait_shape_rows(&mut m, &[pair.source, pair.game]);
    m.set_project_root(Some(d.path()));
    let selected = |m: &MeshesModel| m.edit.as_ref().map(|e| e.selection);
    let reopen = |m: &mut MeshesModel| {
        m.select_nif(pair.source);
        m.open_edit();
        m.set_view_source(false);
        gloss_drag(m, 30.5);
    };
    let f = |block, name: &str| (block, Some(name.to_string()));
    let model = {
        reopen(&mut m);
        m.edit.as_ref().unwrap().model.clone()
    };
    // (the scan's block, name, the edit's block the link keeps, `first_selection`'s answer)
    let cases = [
        (1, "A", Some(1), Selection::Shape(1)), // same block and name, though two shapes are named A
        (0, "B", Some(2), Selection::Shape(2)), // the only B
        (2, "A", None, Selection::Root), // block 2 is B in the edit, and two shapes are named A
    ];
    for (block, name, kept, first) in cases {
        if m.edit.is_none() {
            reopen(&mut m);
        }
        m.show_shape(pair.game, block, Some(name.into()));
        match kept {
            Some(b) => assert_eq!(selected(&m), Some(Selection::Shape(b)), "{block} {name}"),
            None => assert!(
                m.edit.is_none(),
                "{block} {name}: no counterpart leaves the edit"
            ),
        }
        assert_eq!(
            sdc_gui::model::meshes::nif_edit::first_selection(&model, Some(&f(block, name))),
            first,
            "{block} {name}"
        );
    }
    // the only shape is the fallback when nothing matches, and unnamed shapes never match by name
    let one = nif::model::read_model(&named_shapes(&["A"])).unwrap();
    let first = sdc_gui::model::meshes::nif_edit::first_selection;
    assert_eq!(first(&one, Some(&f(7, "Z"))), Selection::Shape(0));
    assert_eq!(first(&one, None), Selection::Shape(0));
    assert_eq!(first(&model, Some(&(9, None))), Selection::Root);
}

/// C01 (T1 review, minor 2): a single-shape edit whose only shape matches no scan shape keeps no link: `show_shape`
/// ends the edit, and the single-shape fallback stays in `first_selection` alone.
#[test]
fn a_shape_link_with_no_counterpart_ends_a_single_shape_edit() {
    let d = files_pair(&named_shapes(&["A"]), &named_shapes(&["Z"]));
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let pair = m.pair.expect("x.nif has a PGPatcher copy");
    wait_shape_rows(&mut m, &[pair.source, pair.game]);
    m.set_project_root(Some(d.path()));
    m.select_nif(pair.source);
    m.open_edit();
    let model = m.edit.as_ref().unwrap().model.clone();
    let z = (0, Some("Z".to_string()));
    m.show_shape(pair.game, 0, Some("Z".into()));
    assert!(m.edit.is_none(), "no shape of the edit is named Z");
    assert_eq!(
        sdc_gui::model::meshes::nif_edit::first_selection(&model, Some(&z)),
        Selection::Shape(0),
        "the opening still falls back to the only shape"
    );
}

// ---- H19, H23 (Note IX): the store's presence answers and the frame's review fact ----

use sdc_gui::model::meshes::presence_queries;

/// One merged UV-offset tick on `shape`'s shader, as a slider drag sends it.
fn uv_tick(m: &mut MeshesModel, shape: u32, shader: u32, v: f32) {
    let at =
        nif::edit::anchor_role(&m.edit.as_ref().unwrap().model, Some(shape), Role::Shader).unwrap();
    m.edit_push(
        vec![Op::SetField {
            at,
            field: Field::UvOffset(0),
            value: Value::F32(v.to_bits()),
            base: Value::F32(0f32.to_bits()),
        }],
        Some(format!("uv-{shader}")),
    );
}

/// The store's texture table out of reach (every presence lookup errs) and back, through a second connection.
fn store_errors(d: &tempfile::TempDir, on: bool) {
    let db = rusqlite::Connection::open(d.path().join("scan.db")).unwrap();
    let sql = match on {
        true => "ALTER TABLE tex_winner RENAME TO tex_winner_off",
        false => "ALTER TABLE tex_winner_off RENAME TO tex_winner",
    };
    db.execute_batch(sql).unwrap();
}

const NOT_FOUND: &str = "Not found in the scanned mods or BSAs";

/// How many slot warnings say a file is missing.
fn not_found(m: &MeshesModel) -> usize {
    let e = m.edit.as_ref().unwrap();
    e.warnings.iter().filter(|w| w.text == NOT_FOUND).count()
}

/// A session on `bytes` as x.nif (the PGPatcher fixture), scanned, the edit open.
fn pg_session_on(d: &tempfile::TempDir, bytes: &[u8]) -> MeshesModel {
    put(d.path(), "mods/A/meshes/x.nif", Some(bytes));
    pg_session_in(d.path())
}

/// H19 parity pin (green before the cache): a present path patches the shape, an absent one skips the file, and an
/// errored lookup counts as present in the simulation (never a false skip) but as missing in the missing-file check.
/// Each state has its own session, so an absent path cannot end the check before an unknown one is asked
/// (`pgpsim::slots::first_missing` stops at the first missing path).
#[test]
fn in_game_skip_decisions_are_unchanged() {
    let patched = r"textures\pbr\white.dds";
    // present
    let d = pg_files();
    let mut m = pg_session_in(d.path());
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    in_game(&mut m);
    assert_eq!(shown(&m, shape).slots[0].raw, patched, "present");
    // absent
    let d = pg_files();
    std::fs::remove_file(d.path().join("mods/A/textures/pbr/white_rmaos.dds")).unwrap();
    let mut m = pg_session_in(d.path());
    in_game(&mut m);
    assert_eq!(
        shown(&m, shape).slots[0].raw,
        r"textures\white.dds",
        "absent"
    );
    assert!(notes(&m, shape)[0].contains(" is not applied ("), "absent");
    // errored: the simulation patches (unknown is present) ...
    let d = pg_files();
    let mut m = pg_session_in(d.path());
    store_errors(&d, true);
    in_game(&mut m);
    // the preview waits for the store (its own lookup failed); the simulation's rows are the answer
    let rows = m.edit.as_ref().unwrap().in_game.clone().expect("In game");
    let row = rows.iter().find(|r| r.0 .0 == shape).unwrap();
    assert_eq!(row.1.slots[0].raw, patched, "errored");
    // ... and the missing-file check counts a path it could not ask about as missing
    let new = r"textures\new.dds"; // in A's scan
    let e = m.edit.as_ref().unwrap();
    let (_, shader) = lit_shape(e);
    let set = e.model.lighting[&shader].texture_set.unwrap();
    let base = e.model.texsets[&set]
        .raw
        .slots
        .get(1)
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .unwrap_or_default();
    let op = Op::SetTexturePath {
        at: nif::edit::anchor_shape(&e.model, shape),
        slot: 1,
        path: new.into(),
        base,
    };
    store_errors(&d, false);
    m.edit_push(vec![op], None);
    m.set_edit_check_exists(true);
    let found = not_found(&m);
    store_errors(&d, true);
    m.set_edit_check_exists(true);
    assert_eq!(not_found(&m), found + 1, "errored is missing: {new}");
    store_errors(&d, false);
    m.set_edit_check_exists(true);
    assert_eq!(not_found(&m), found, "and present again");
}

/// H19: after the setup's first simulation, 60 UV drag ticks that each simulate the edited shape again ask the store
/// nothing (the simulation's and the missing-file check's paths are answered already).
#[test]
fn a_uv_drag_in_game_asks_the_store_nothing_more() {
    let d = pg_files();
    let mut m = pg_session_on(&d, &lit_shapes(20));
    m.set_edit_check_exists(true);
    in_game(&mut m);
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = (e.model.shapes[3].block, e.model.shapes[3].shader.unwrap());
    let (runs, found) = (e.sim_runs, not_found(&m));
    assert!(found > 0, "the check lists white.dds, which no origin has");
    let asked = presence_queries();
    for i in 1..=60 {
        uv_tick(&mut m, shape, shader, i as f32 * 0.01);
        assert_eq!(m.edit.as_ref().unwrap().sim_runs, runs + i, "tick {i}");
    }
    assert_eq!(presence_queries() - asked, 0, "60 ticks, no store lookup");
    assert_eq!(not_found(&m), found, "the check still lists them");
    assert!((shown(&m, shape).params.uv_offset[0] - 0.6).abs() < 1e-6);
}

/// The Env map scale controller (variable 8) on the one lit shape: PGPatcher makes it PBR, which the warning names.
fn env_scale_nif() -> Vec<u8> {
    with_float_ctrl(&lit_shapes(1), 0x48, [1.0, 0.0, 0.0, 1.0], 8)
}

fn env_warning(m: &MeshesModel) -> bool {
    let e = m.edit.as_ref().unwrap();
    e.pg_warnings.iter().any(|w| w.text == PGP_ENV_SCALE)
}

/// H19: an errored lookup is never kept. The simulation that used it still shows (the var-8 warning reads it), but
/// the next request, though its material is unchanged, asks the store again; once the store answers, so does the cache.
#[test]
fn an_errored_presence_lookup_is_retried_and_keeps_the_warning() {
    let d = pg_files();
    let mut m = pg_session_on(&d, &env_scale_nif());
    store_errors(&d, true);
    in_game(&mut m);
    assert!(env_warning(&m), "the simulation that met the error shows");
    let runs = m.edit.as_ref().unwrap().sim_runs;
    let asked = presence_queries();
    for flip in 1..=2 {
        m.set_view_source(true);
        m.set_view_source(false);
        // each side of the toggle simulates (Edited source for the supplied paths)
        assert_eq!(
            m.edit.as_ref().unwrap().sim_runs,
            runs + 2 * flip,
            "retried"
        );
        assert!(env_warning(&m), "still shown while errored");
    }
    assert!(presence_queries() > asked, "the store is asked again");
    store_errors(&d, false);
    m.set_view_source(true);
    m.set_view_source(false);
    assert!(env_warning(&m));
    let (runs, asked) = (m.edit.as_ref().unwrap().sim_runs, presence_queries());
    m.set_view_source(true);
    m.set_view_source(false);
    assert_eq!(
        m.edit.as_ref().unwrap().sim_runs,
        runs,
        "answered now: reused"
    );
    assert_eq!(presence_queries(), asked);
    assert!(env_warning(&m));
}

/// H19: a path that becomes present, and one that becomes absent, across a rescan (the model's answers outlive a
/// session, so a stale one would show in the next).
#[test]
fn presence_follows_a_rescan() {
    let rmaos = "mods/A/textures/pbr/white_rmaos.dds";
    let d = pg_files();
    std::fs::remove_file(d.path().join(rmaos)).unwrap();
    let mut m = pg_session_in(d.path());
    let (shape, _) = lit_shape(m.edit.as_ref().unwrap());
    in_game(&mut m);
    assert_eq!(
        shown(&m, shape).slots[0].raw,
        r"textures\white.dds",
        "absent"
    );
    put(d.path(), rmaos, Some(b"dds"));
    scan_and_select(&mut m, d.path());
    m.open_edit();
    in_game(&mut m);
    assert_eq!(
        shown(&m, shape).slots[0].raw,
        r"textures\pbr\white.dds",
        "now present"
    );
    std::fs::remove_file(d.path().join(rmaos)).unwrap();
    scan_and_select(&mut m, d.path());
    m.open_edit();
    in_game(&mut m);
    assert_eq!(
        shown(&m, shape).slots[0].raw,
        r"textures\white.dds",
        "absent again"
    );
}

/// H19: an origin disabled through another connection with no `reload` (what a scan's start does to the store) is
/// seen by the next simulation: `data_version` moved.
#[test]
fn an_origin_disabled_behind_the_model_is_seen_by_the_next_simulation() {
    let d = pg_files();
    let mut m = pg_session_on(&d, &lit_shapes(2));
    in_game(&mut m);
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = (e.model.shapes[0].block, e.model.shapes[0].shader.unwrap());
    assert_eq!(shown(&m, shape).slots[0].raw, r"textures\pbr\white.dds");
    let db = rusqlite::Connection::open(d.path().join("scan.db")).unwrap();
    db.execute("UPDATE origin SET enabled = 0", []).unwrap();
    uv_tick(&mut m, shape, shader, 0.5);
    assert_eq!(
        shown(&m, shape).slots[0].raw,
        r"textures\white.dds",
        "no origin has the PBR set"
    );
    assert!(notes(&m, shape)[0].contains(" is not applied ("));
    // the shape that was not touched is simulated again too: its cached PBR patch is not served
    let other = m.edit.as_ref().unwrap().model.shapes[1].block;
    let rows = m.edit.as_ref().unwrap().in_game.clone().expect("In game");
    let row = rows.iter().find(|r| r.0 .0 == other).unwrap();
    assert_eq!(
        row.1.slots[0].raw, r"textures\white.dds",
        "the untouched shape"
    );
}

/// H19: while a scan runs (or left the store unsettled) nothing is reused; a settled store answers from the cache again.
#[test]
fn presence_is_not_reused_while_the_store_is_unsettled() {
    let d = pg_files();
    let mut m = pg_session_on(&d, &lit_shapes(2));
    in_game(&mut m);
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = (e.model.shapes[0].block, e.model.shapes[0].shader.unwrap());
    uv_tick(&mut m, shape, shader, 0.1);
    let asked = presence_queries();
    uv_tick(&mut m, shape, shader, 0.2);
    assert_eq!(presence_queries(), asked, "settled: from the cache");
    m.set_scanning_for_test(true);
    uv_tick(&mut m, shape, shader, 0.3);
    let unsettled = presence_queries();
    assert!(unsettled > asked, "a running scan: asked again");
    uv_tick(&mut m, shape, shader, 0.4);
    assert!(presence_queries() > unsettled, "and again");
    m.set_scanning_for_test(false);
    uv_tick(&mut m, shape, shader, 0.5);
    let settled = presence_queries();
    uv_tick(&mut m, shape, shader, 0.6);
    assert_eq!(presence_queries(), settled, "settled again: from the cache");
}

static SCAN_GATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A process lister that waits for the test, so a scan can be cancelled before it gets anywhere.
fn gated_procs() -> Vec<String> {
    while !SCAN_GATE.load(std::sync::atomic::Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(2));
    }
    vec![]
}

fn pgpatcher_runs() -> Vec<String> {
    vec!["pgpatcher.exe".to_string()]
}

fn lister_panics() -> Vec<String> {
    panic!("the process lister fails")
}

/// A session in game whose presence answers and unchanged-material simulations are warm.
fn warmed_session() -> (tempfile::TempDir, MeshesModel) {
    let d = pg_files();
    let mut m = pg_session_on(&d, &lit_shapes(2));
    in_game(&mut m);
    assert_eq!(flip_cost(&mut m), (0, 0), "premise: a warm flip is free");
    (d, m)
}

/// What a request with no change to the material (both sides of the toggle) costs: (simulations, store lookups).
fn flip_cost(m: &mut MeshesModel) -> (usize, usize) {
    let (runs, asked) = (m.edit.as_ref().unwrap().sim_runs, presence_queries());
    m.set_view_source(true);
    m.set_view_source(false);
    (
        m.edit.as_ref().unwrap().sim_runs - runs,
        presence_queries() - asked,
    )
}

/// Starts a scan with the lister `procs` and polls until it ends.
fn run_scan_with(m: &mut MeshesModel, procs: fn() -> Vec<String>, cancel: bool) {
    // Two cancellations must not open each other's gate.
    static CANCEL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = cancel.then(|| CANCEL.lock().unwrap());
    if cancel {
        SCAN_GATE.store(false, std::sync::atomic::Ordering::SeqCst);
    }
    m.procs = procs;
    m.request_scan();
    assert!(m.take_request());
    m.start();
    if cancel {
        m.cancel_scan();
        SCAN_GATE.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    let t = Instant::now();
    while m.scanning() {
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "the scan did not end"
        );
        std::thread::sleep(Duration::from_millis(10));
        m.poll();
    }
    m.procs = sdc_gui::model::meshes::no_procs;
}

/// After the event the warm answers and simulations are gone: the same request asks the store and simulates again.
fn assert_expired(m: &mut MeshesModel, what: &str) {
    let (sims, asked) = flip_cost(m);
    assert!(sims > 0 && asked > 0, "{what}: ({sims}, {asked})");
    if m.store_settled() {
        assert_eq!(flip_cost(m), (0, 0), "{what}: and warm again");
    }
}

/// H19 (D3): a settled reload drops the answers. It also ends the session, so the next one is the witness: with the
/// answers kept it would simulate without asking the store (the store did not change).
#[test]
fn a_reload_drops_the_presence_answers() {
    let (_d, mut m) = warmed_session();
    let asked = presence_queries();
    m.close_edit();
    m.reload();
    let t = Instant::now();
    while m.rows_loading() {
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "the rows did not load"
        );
        std::thread::sleep(Duration::from_millis(5));
        m.poll();
    }
    let a = m.mods.iter().find(|r| r.name == "A").unwrap().id;
    m.select_mod(a);
    let c = m.nifs[0].copy_id;
    m.select_nif(c);
    m.open_edit();
    in_game(&mut m);
    assert!(
        presence_queries() > asked,
        "the new session asked the store"
    );
}

/// H19 (D3): a scan cancelled before it parses anything (the lister waits for the cancel, and a new NIF gives the
/// parse loop its first chunk to refuse): the answers expire.
#[test]
fn a_cancelled_scan_drops_the_presence_answers() {
    let (d, mut m) = warmed_session();
    put(d.path(), "mods/A/meshes/z.nif", None);
    run_scan_with(&mut m, gated_procs, true);
    assert!(m.status.contains("cancelled"), "{}", m.status);
    assert!(m.edit.is_some(), "the session stays");
    assert_expired(&mut m, "cancelled scan");
}
/// H19 (D3): a scan that panics.
#[test]
fn a_panicked_scan_drops_the_presence_answers() {
    let (_d, mut m) = warmed_session();
    run_scan_with(&mut m, lister_panics, false);
    assert!(
        m.error
            .as_deref()
            .is_some_and(|e| e.contains("internal error in the scan")),
        "{:?}",
        m.error
    );
    assert!(m.edit.is_some(), "the session stays");
    assert_expired(&mut m, "panicked scan");
}

/// H19 (D3): a PGPatcher pause stops the scan before it touches the store (Note CW2): the store is settled again
/// with the same `data_version`, so only the scan's own clearing (not the unsettled-store guard, not a moved
/// `data_version`) expires the answers. No simulation runs while the scan does, so none re-warms them.
#[test]
fn a_pgpatcher_pause_drops_the_presence_answers() {
    let (_d, mut m) = warmed_session();
    run_scan_with(&mut m, pgpatcher_runs, false);
    assert_eq!(m.banner, Some(sdc_gui::model::meshes::Banner::PgpRunning));
    assert!(m.store_settled(), "premise: the store is as it was");
    assert!(m.edit.is_some(), "the session stays");
    assert_expired(&mut m, "pgpatcher pause");
}
// ---- H23 ----

/// A pending edit whose export path holds a NIF Tessalith did not write (foreign).
fn foreign_session() -> (tempfile::TempDir, MeshesModel) {
    let (d, mut m) = export_session();
    m.open_edit();
    gloss(&mut m, 12.5);
    let p = exported(&d);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, m.edit.as_ref().unwrap().source.to_vec()).unwrap();
    (d, m)
}

/// [`foreign_session`] with a pass marker the model publishes its row fact under.
fn pass_session() -> (tempfile::TempDir, MeshesModel, std::sync::Arc<PassMarker>) {
    let (d, mut m) = foreign_session();
    let marker = std::sync::Arc::new(PassMarker::default());
    m.set_review_pass(marker.clone());
    (d, m, marker)
}

/// The hex SHA-256 of the file at the edit's export path: what an expected hash names when the file is Tessalith's.
fn installed_hex(m: &MeshesModel) -> String {
    let bytes = std::fs::read(&m.edit.as_ref().unwrap().export_path).unwrap();
    sha(&bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// What `review_foreign` answers and how many times it read the export path's metadata to say so.
fn foreign_and_reads(m: &MeshesModel) -> (bool, usize) {
    let before = review_observations();
    let foreign = m.review_foreign();
    (foreign, review_observations() - before)
}

/// The pass `marker` begins and the app's `take_nif_review` builds the row, publishing the pass's fact.
fn publish(m: &MeshesModel, marker: &PassMarker) {
    marker.begin();
    assert_eq!(m.nif_review_rows().len(), 1);
}

/// The record's expected hash now names the installed file: it is Tessalith's, not foreign.
fn own_the_file(m: &mut MeshesModel) {
    let hex = installed_hex(m);
    m.edit_with(|e| e.set_expectation_for_test(Some(hex), None));
}

type Setup = fn(&mut MeshesModel);
type Event = fn(&mut MeshesModel, &PassMarker);

/// H23 (Note IX): the panel takes the fact its own pass published, with no second read; each event between the two
/// uses makes it read the row again (or, for a row that is gone, say so).
#[test]
fn the_panel_takes_the_passs_review_fact_and_drops_it_on_every_event() {
    // (name, before the pass, what the pass's fact says, the event, what the panel finds, metadata reads)
    let cases: [(&str, Setup, bool, Event, bool, usize); 8] = [
        ("no event", |_| {}, true, |_, _| {}, true, 0),
        (
            "drag released",
            |m| tick(m, 30.5),
            true,
            |m, _| m.edit_with(|e| e.flush()),
            true,
            1,
        ),
        (
            "a change between the uses",
            |_| {},
            true,
            |m, _| gloss(m, 13.5),
            true,
            1,
        ),
        (
            "the expected hash now names the file",
            |_| {},
            true,
            |m, _| own_the_file(m),
            false,
            1,
        ),
        (
            "another draft owns the record",
            own_the_file,
            false,
            |m, _| {
                let hex = installed_hex(m);
                m.edit_with(|e| e.set_expectation_for_test(Some(hex), Some("someone else".into())));
            },
            true,
            1,
        ),
        (
            "the pending row disappears",
            |_| {},
            true,
            |m, _| m.close_edit(),
            false,
            0,
        ),
        (
            "the pass's panel draw was skipped",
            |_| {},
            true,
            |_, k| {
                k.end();
                k.begin()
            },
            true,
            1,
        ),
        ("between passes", |_| {}, true, |_, k| k.end(), true, 1),
    ];
    for (name, setup, said, event, finds, reads) in cases {
        let (_d, mut m, marker) = pass_session();
        setup(&mut m);
        publish(&m, &marker);
        assert_eq!(foreign_and_reads(&m), (said, 0), "{name}: the fact stands");
        assert_eq!(
            foreign_and_reads(&m),
            (said, 0),
            "{name}: and is not used up"
        );
        event(&mut m, &marker);
        assert_eq!(foreign_and_reads(&m), (finds, reads), "{name}");
    }
    // no marker (a first or standalone draw): every call observes
    let (_d, m) = foreign_session();
    assert_eq!(foreign_and_reads(&m), (true, 1), "no marker");
    assert_eq!(foreign_and_reads(&m), (true, 1), "no marker, again");
}

/// H23 parity pin (green before the change, GD18, GD23, LY): a file that appears at the export path, or goes, is seen
/// by the footer's Diff… in the next frame.
#[test]
fn a_foreign_export_is_seen_at_the_next_frame() {
    let (_t, _d, mut h) = review_app();
    h.run_steps(4);
    let (_, out_path, _) = nif_out(&h);
    assert!(h.query_by_label("Diff…").is_none(), "no file there");
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    h.step();
    h.get_by_role_and_label(AkRole::Button, "Diff…");
    std::fs::remove_file(&out_path).unwrap();
    h.step();
    assert!(h.query_by_label("Diff…").is_none(), "gone again");
}

/// H23: one frame with one pending NIF that has an export path reads its row once: the app's `take_nif_review`
/// builds it and observes the file, and the edit panel uses that pass's fact (before: it built and observed again).
#[test]
fn a_frame_reads_the_review_row_once() {
    let (_t, _d, mut h) = review_app();
    h.run_steps(4); // the panel registers its pass marker on its first draw
    let (reads, rows) = (review_observations(), review_row_builds());
    h.step();
    assert_eq!(
        review_observations() - reads,
        1,
        "export-path metadata reads"
    );
    assert_eq!(review_row_builds() - rows, 1, "review rows built");
}

/// H23 (Note IX): a real pass of the panel's context publishes the row's fact without the panel being drawn in it;
/// the pass ends (`on_end_pass`), the export file changes, and the panel's next observation, outside any pass, reads
/// the file again: the new state and exactly one read. With the end-of-pass registration gone the stale fact stands.
#[test]
fn a_fact_from_a_pass_that_skipped_the_panel_is_not_used_later() {
    let (_t, _d, mut h) = review_app();
    h.run_steps(4); // the panel registers its pass marker on its first draw
    let (_, out_path, _) = nif_out(&h);
    assert!(
        !h.state().meshes.review_foreign(),
        "no file at the export path"
    );
    let ctx = h.ctx.clone();
    let rows = review_row_builds();
    // a pass that builds the row (the app's `take_nif_review`) and draws nothing
    let _ = ctx.run_logic(&egui::RawInput::default(), |_| {
        h.state().meshes.nif_review_rows();
    });
    assert_eq!(
        review_row_builds() - rows,
        1,
        "premise: the pass built the row"
    );
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    let reads = review_observations();
    assert!(h.state().meshes.review_foreign(), "the file is foreign now");
    assert_eq!(review_observations() - reads, 1, "one fresh observation");
}

// ---- Note KG: closed edits in Review and the export ----

/// Edits mod A's `name` (x.nif or y.nif): its glossiness becomes `v`. The edit stays open.
fn edit_nif(m: &mut MeshesModel, name: &str, v: f32) {
    let id = m.nifs.iter().find(|n| n.path.ends_with(name)).unwrap();
    m.select_nif(id.copy_id);
    m.open_edit();
    assert_eq!(m.error, None);
    gloss(m, v);
}

fn review_paths(m: &MeshesModel) -> Vec<String> {
    let mut v: Vec<_> = m.nif_review_rows().into_iter().map(|r| r.path).collect();
    v.sort();
    v
}

/// Where the session's export folder gets mod A's `name`.
fn exported_nif(d: &tempfile::TempDir, name: &str) -> std::path::PathBuf {
    export_root(d).join("meshes").join(name)
}

const BOTH: [&str; 2] = ["meshes/x.nif", "meshes/y.nif"];

/// Note KG: a closed edit keeps its Review row, and Review's Export writes it with the open one.
#[test]
fn closed_edits_are_listed_and_exported_with_the_open_one() {
    let (d, mut m) = export_session();
    edit_nif(&mut m, "x.nif", 12.5);
    edit_nif(&mut m, "y.nif", 21.5);
    assert_eq!(review_paths(&m), BOTH, "one closed, one open");
    assert_eq!(m.nif_review_rows()[0].path, BOTH[1], "the open one first");
    m.close_edit();
    assert_eq!(review_paths(&m), BOTH, "both closed");
    assert_eq!(m.export_nif_edits(), Ok(2));
    assert!(exported_nif(&d, "x.nif").exists() && exported_nif(&d, "y.nif").exists());
    assert!(m.nif_review_rows().is_empty(), "nothing is left to export");
    for name in ["x.nif", "y.nif"] {
        assert_eq!(chip_of(&m, name), Some(DocBadge::Exported), "{name}");
    }
    // Each file holds its own edit.
    for (name, v) in [("x.nif", 12.5), ("y.nif", 21.5)] {
        let id = m
            .nifs
            .iter()
            .find(|n| n.path.ends_with(name))
            .unwrap()
            .copy_id;
        m.select_nif(id);
        m.open_edit();
        assert_eq!(op_values(&m)[0].1, v, "{name}");
        let out = m.edit.as_ref().unwrap().out.clone();
        assert_eq!(
            std::fs::read(exported_nif(&d, name)).unwrap(),
            *out,
            "{name}"
        );
    }
}

/// Note KG: the edits of an earlier run are listed too, with a project or without one.
#[test]
fn edits_of_an_earlier_run_are_listed_and_exported() {
    for project in [true, false] {
        let (d, mut m) = export_session();
        let p = project_folder(&d, "P");
        let root = project.then_some(p.as_path());
        m.set_project_root(root);
        edit_nif(&mut m, "x.nif", 12.5);
        edit_nif(&mut m, "y.nif", 21.5);
        m.close_edit();
        drop(m);
        let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
        m.procs = sdc_gui::model::meshes::no_procs;
        scan_and_select(&mut m, d.path());
        m.set_project_root(root);
        m.freeze_move_asides(); // what Review's opening does
        assert_eq!(review_paths(&m), BOTH, "project {project}");
        for name in ["x.nif", "y.nif"] {
            assert_eq!(chip_of(&m, name), Some(DocBadge::Pending), "{name}");
        }
        assert_eq!(m.export_nif_edits(), Ok(2), "project {project}");
        assert!(m.nif_review_rows().is_empty());
    }
}

/// Note KG: a closed edit that can't be written is skipped with its reason; the others are written.
#[test]
fn one_closed_edit_that_waits_for_an_answer_stops_no_other() {
    let (d, mut m) = export_session();
    let theirs = exported_nif(&d, "x.nif");
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::write(&theirs, b"junk").unwrap();
    edit_nif(&mut m, "x.nif", 12.5);
    edit_nif(&mut m, "y.nif", 21.5);
    m.close_edit();
    let foreign = |m: &MeshesModel| -> Vec<(String, bool)> {
        let rows = m.nif_review_rows().into_iter();
        rows.map(|r| (r.path, r.foreign.is_some())).collect()
    };
    assert_eq!(
        foreign(&m),
        [(BOTH[0].to_string(), true), (BOTH[1].to_string(), false)]
    );
    let why = m.export_nif_edits().unwrap_err();
    assert_eq!(
        why,
        format!("NIF edits skipped: meshes/x.nif: {NIF_UNANSWERED}")
    );
    assert_eq!(std::fs::read(&theirs).unwrap(), b"junk");
    assert!(exported_nif(&d, "y.nif").exists());
    assert_eq!(review_paths(&m), [BOTH[0]]);
    // Its answer is its own, and closing another edit does not take it away.
    m.set_nif_answer(BOTH[0], GuardChoice::Overwrite, sha(b"junk"));
    edit_nif(&mut m, "y.nif", 33.5);
    m.close_edit();
    assert_eq!(m.export_nif_edits(), Ok(2));
    assert_ne!(std::fs::read(&theirs).unwrap(), b"junk");
}

/// Note KG: the 3D view's Export this NIF writes the open edit only.
#[test]
fn export_this_nif_leaves_the_closed_edits() {
    let (d, mut m) = export_session();
    edit_nif(&mut m, "x.nif", 12.5);
    edit_nif(&mut m, "y.nif", 21.5);
    m.quick_export();
    assert_eq!(m.quick_export_result.take(), Some(Ok(1)));
    assert!(exported_nif(&d, "y.nif").exists());
    assert!(!exported_nif(&d, "x.nif").exists());
    assert_eq!(review_paths(&m), [BOTH[0]], "x.nif still waits");
    assert_eq!(
        m.quick_export_block().as_deref(),
        Some("No edits to export."),
        "the open NIF has nothing left"
    );
}

/// Note KG: an edit undone before the close has no row; one opened again and undone loses it.
#[test]
fn a_closed_edit_with_nothing_to_export_has_no_row() {
    let (_d, mut m) = export_session();
    edit_nif(&mut m, "x.nif", 12.5);
    assert!(m.undo_edit());
    m.close_edit();
    assert!(m.nif_review_rows().is_empty());
    edit_nif(&mut m, "x.nif", 12.5);
    m.close_edit();
    assert_eq!(review_paths(&m), [BOTH[0]]);
    m.open_edit();
    assert_eq!(review_paths(&m), [BOTH[0]], "open again: one row, not two");
    m.edit.as_mut().unwrap().revert(0);
    m.close_edit();
    assert!(m.nif_review_rows().is_empty());
}

/// Note KG: another project lists its own edits only, and coming back lists the first one's again.
#[test]
fn closed_edits_belong_to_their_project() {
    let (d, mut m, a) = session_in_project("A1", None);
    edit_nif(&mut m, "x.nif", 12.5);
    m.close_edit();
    let b = project_folder(&d, "B1");
    m.set_project_root(Some(&b));
    m.freeze_move_asides();
    assert!(m.nif_review_rows().is_empty(), "{:?}", review_paths(&m));
    edit_nif(&mut m, "y.nif", 21.5);
    m.close_edit();
    m.set_project_root(Some(&a));
    m.freeze_move_asides();
    assert_eq!(review_paths(&m), [BOTH[0]]);
    assert_eq!(m.export_nif_edits(), Ok(1));
    assert!(!exported_nif(&d, "y.nif").exists());
}

/// Note KG: a draft whose mesh is not in the scan is a blocked row that says so.
#[test]
fn a_draft_with_no_mesh_in_the_scan_is_a_blocked_row() {
    let (d, mut m, p) = session_in_project("P", None);
    edit_nif(&mut m, "x.nif", 12.5);
    edit_nif(&mut m, "y.nif", 21.5);
    m.close_edit();
    drop(m);
    std::fs::remove_file(d.path().join("mods/A/meshes/y.nif")).unwrap();
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    m.set_project_root(Some(&p));
    m.freeze_move_asides();
    let rows = m.nif_review_rows();
    let y = rows.iter().find(|r| r.path == BOTH[1]).expect("y's row");
    assert_eq!(
        y.blocked.as_deref(),
        Some("No source copy of meshes/y.nif to edit.")
    );
    let why = m.export_nif_edits().unwrap_err();
    assert!(why.contains("No source copy of meshes/y.nif"), "{why}");
    assert!(exported_nif(&d, "x.nif").exists());
}

/// Note KG: the drafts of an earlier run are read a few per frame, without Review being opened.
#[test]
fn polling_reads_the_drafts_of_closed_edits() {
    let (d, mut m) = export_session();
    edit_nif(&mut m, "x.nif", 12.5);
    edit_nif(&mut m, "y.nif", 21.5);
    m.close_edit();
    drop(m);
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    m.activate_with(None);
    m.set_nif_export_root(Some(export_root(&d)));
    assert!(m.closed_loading());
    let t = Instant::now();
    while m.closed_loading() || m.rows_loading() {
        assert!(t.elapsed() < Duration::from_secs(60), "the drafts are read");
        m.poll();
    }
    let rows = m.nif_review_rows();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.blocked.is_none()), "{rows:?}");
    assert_eq!(m.export_nif_edits(), Ok(2));
    assert_eq!(doc_values(&nif_doc(&export_root(&d))), [12.5]);
}

/// Note KG: a draft that changed on disk while its edit was closed is exported as it is there.
#[test]
fn a_closed_edits_draft_is_read_again_before_the_export() {
    let (d, mut m, p) = session_in_project("P", None);
    edit_nif(&mut m, "x.nif", 12.5);
    m.close_edit();
    let doc = with_value(load(&draft(&p)).unwrap().unwrap(), 77.25);
    save(&draft(&p), &doc).unwrap();
    assert_eq!(m.export_nif_edits(), Ok(1));
    let record = nif_doc(&export_root(&d));
    assert_eq!(doc_values(&record), [77.25]);
}

/// Notes IV2, KG: that change after Review's Export was pressed is not what Review showed: it is not written.
#[test]
fn a_closed_edits_draft_changed_during_the_texture_run_is_not_exported() {
    let (_t, _d, mut h) = review_app();
    let out_path = nif_out(&h).1;
    let draft = h.state().meshes.edit.as_ref().unwrap().draft_path.clone();
    h.state_mut().meshes.close_edit();
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut().model.export_from_review();
    assert!(h.state().model.export.running.is_some(), "guard");
    let doc = with_value(load(&draft).unwrap().unwrap(), 77.25);
    save(&draft, &doc).unwrap();
    finish_reviews_export(&mut h);
    assert!(!out_path.exists());
    let line = nif_skip_line(&h);
    assert!(line.contains("changed after you pressed Export"), "{line}");
}

/// Note KG: Overwrite on the not-written list writes the NIF it names, though its edit is closed, and no other one.
#[test]
fn an_overwrite_writes_only_the_nif_it_names() {
    let (d, mut m) = export_session();
    for (name, v) in [("x.nif", 12.5), ("y.nif", 21.5)] {
        let theirs = exported_nif(&d, name);
        std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        std::fs::write(theirs, b"junk").unwrap();
        edit_nif(&mut m, name, v);
    }
    m.close_edit();
    std::fs::remove_file(exported_nif(&d, "y.nif")).unwrap(); // y.nif could be written: only x.nif is named
    let x = exported_nif(&d, "x.nif");
    assert_eq!(m.export_approved_for_test(&x, sha(b"junk")), Ok(1));
    assert_ne!(std::fs::read(&x).unwrap(), b"junk");
    assert!(!exported_nif(&d, "y.nif").exists());
    assert_eq!(review_paths(&m), [BOTH[1]]);
}

/// Scans `d` again, as after a change in MO2.
fn rescan(d: &tempfile::TempDir, m: &mut MeshesModel) {
    m.request_scan();
    assert!(m.take_request());
    m.start();
    let t = Instant::now();
    m.poll();
    while m.scanning() || m.rows_loading() {
        assert!(t.elapsed() < Duration::from_secs(60), "scan did not end");
        std::thread::sleep(Duration::from_millis(10));
        m.poll();
    }
    m.set_nif_export_root(Some(export_root(d)));
}

/// Note KG (review 1): a rescan ends the open edit; its export then starts from the mesh that wins now.
#[test]
fn an_edit_open_during_a_rescan_exports_from_the_new_source() {
    let (d, mut m) = export_session();
    edit_nif(&mut m, "x.nif", 12.5);
    let src = changed_source(&m);
    put(d.path(), "mods/B/meshes/x.nif", Some(&src));
    std::fs::write(
        d.path().join("profiles/Default/modlist.txt"),
        "+PGP\n+sdc NIF Edits\n+B\n+A\n",
    )
    .unwrap();
    rescan(&d, &mut m);
    assert!(m.edit.is_none(), "premise: the reload ended the session");
    assert_eq!(m.export_nif_edits(), Ok(1));
    let record = load(&nif_doc(&export_root(&d))).unwrap().unwrap();
    assert_eq!(record.source.sha256, sha256_hex(&src));
}

/// Note KG2 (review 1): with no project, an edit whose mesh the new scan does not hold leaves Review and the chips.
#[test]
fn an_edit_whose_mesh_left_the_scan_is_not_listed_without_a_project() {
    for open in [true, false] {
        let (d, mut m) = export_session();
        edit_nif(&mut m, "y.nif", 12.5);
        if !open {
            m.close_edit();
        }
        std::fs::remove_file(d.path().join("mods/A/meshes/y.nif")).unwrap();
        rescan(&d, &mut m);
        m.freeze_move_asides();
        assert!(m.nif_review_rows().is_empty(), "open {open}");
        assert_eq!(chip_of(&m, "y.nif"), None, "open {open}");
    }
}

/// Note KG3 (review 1): a draft that changed while a scan runs can't be read again yet: its row waits, and the old
/// edit is not written.
#[test]
fn a_changed_draft_waits_for_the_scan() {
    use sdc_gui::model::meshes::nif_edit::CLOSED_WAITS;
    let (d, mut m, p) = session_in_project("P", None);
    edit_nif(&mut m, "x.nif", 12.5);
    m.close_edit();
    let doc = with_value(load(&draft(&p)).unwrap().unwrap(), 77.25);
    save(&draft(&p), &doc).unwrap();
    m.set_scanning_for_test(true);
    m.freeze_move_asides();
    assert_eq!(review_row(&m).blocked.as_deref(), Some(CLOSED_WAITS));
    assert!(m.export_nif_edits().is_err());
    assert!(!exported(&d).exists());
    m.set_scanning_for_test(false);
    assert_eq!(m.export_nif_edits(), Ok(1));
    assert_eq!(doc_values(&nif_doc(&export_root(&d))), [77.25]);
}

/// Note KG (review 1): an edit of project A that outlived a refused switch to B is closed: Review lists B's edit of
/// that mesh, never A's.
#[test]
fn an_edit_of_another_project_closes_into_no_row() {
    let (d, mut m) = export_session();
    let (a, b) = (project_folder(&d, "a"), project_folder(&d, "b"));
    project_with_a_draft(&mut m, &b);
    m.set_project_root(Some(&a));
    m.open_edit();
    gloss(&mut m, 12.5);
    let saved = std::fs::read(draft(&a)).unwrap();
    std::fs::remove_dir_all(&a).unwrap();
    m.set_project_root(Some(&b));
    assert_eq!(vals(&m), [12.5], "premise: the switch waits");
    std::fs::create_dir_all(draft(&a).parent().unwrap()).unwrap();
    std::fs::write(draft(&a), saved).unwrap();
    m.close_edit();
    assert!(m.edit.is_none(), "{:?}", m.error);
    assert_eq!(m.export_nif_edits(), Ok(1));
    assert_eq!(doc_values(&nif_doc(&export_root(&d))), [7.5]);
}

/// Note KG (review 1): while the open edit can't take the new export folder, a closed one is not written to the old.
#[test]
fn a_closed_edit_waits_while_the_open_one_refuses_the_folder() {
    let (d, mut m) = export_session();
    edit_nif(&mut m, "y.nif", 21.5);
    edit_nif(&mut m, "x.nif", 12.5);
    m.set_nif_export_root(Some(d.path().join(r"mods\A"))); // x.nif's own source folder
    let rows = m.nif_review_rows();
    assert!(rows.iter().all(|r| r.blocked.is_some()), "{rows:?}");
    assert!(m.export_nif_edits().is_err());
    assert!(!exported_nif(&d, "y.nif").exists());
}

/// Notes IV2, KG (review 1): opening an approved edit during the texture run, with no change to it, does not stop its
/// export.
#[test]
fn an_edit_reopened_during_the_texture_run_is_still_exported() {
    let (_t, _d, mut h) = review_app();
    let (_, out_path, bytes) = nif_out(&h);
    h.state_mut().meshes.close_edit();
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut().model.export_from_review();
    assert!(h.state().model.export.running.is_some(), "guard");
    h.state_mut().meshes.open_edit();
    assert!(h.state().meshes.edit.is_some());
    finish_reviews_export(&mut h);
    assert_eq!(std::fs::read(&out_path).ok(), Some(bytes));
}

/// Note KG3 (review 1): a project draft that does not read is a blocked row that names the file.
#[test]
fn a_damaged_project_draft_is_a_blocked_row() {
    let (_d, mut m, p) = session_in_project("P", None);
    let bad = p.join(r"_sdc\nif-edits\meshes\y.nif.sdc-nifedit.toml");
    std::fs::create_dir_all(bad.parent().unwrap()).unwrap();
    std::fs::write(&bad, b"not = [toml").unwrap();
    m.set_project_root(None);
    m.set_project_root(Some(&p));
    m.freeze_move_asides();
    let row = review_row(&m);
    assert_eq!(row.path, BOTH[1]);
    let why = row.blocked.unwrap();
    assert!(why.contains("y.nif.sdc-nifedit.toml"), "{why}");
}

/// Note KG (review 1): a file moved aside by a closed edit's export is named in Messages.
#[test]
fn a_closed_edits_export_says_where_it_kept_a_replaced_file() {
    let (d, mut m, p) = session_in_project("P", None);
    edit_nif(&mut m, "x.nif", 12.5);
    m.close_edit();
    let rec = nif_doc(&export_root(&d));
    std::fs::create_dir_all(rec.parent().unwrap()).unwrap();
    save(&rec, &with_value(load(&draft(&p)).unwrap().unwrap(), 17.5)).unwrap();
    m.freeze_move_asides();
    let aside = review_row(&m).record_move_aside.expect("a backup name");
    m.messages.clear();
    assert_eq!(m.export_nif_edits(), Ok(1));
    assert!(aside.is_file());
    let name = aside.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        m.messages.iter().any(|l| l.contains(&name)),
        "{:?}",
        m.messages
    );
}

/// Note KG1 (review 1): with no project and no export folder, an edit undone to nothing loses its chip too.
#[test]
fn an_undone_edit_loses_its_chip_without_a_project_or_a_folder() {
    let (_d, mut m) = export_session();
    m.set_nif_export_root(None);
    edit_nif(&mut m, "x.nif", 12.5);
    m.close_edit();
    assert_eq!(chip_of(&m, "x.nif"), Some(DocBadge::Pending));
    m.open_edit();
    m.edit.as_mut().unwrap().revert(0);
    m.close_edit();
    assert_eq!(chip_of(&m, "x.nif"), None);
    assert!(m.nif_review_rows().is_empty());
}

/// Note KG3 (review 2): a draft rewritten with the same length and time is read again too.
#[test]
fn a_closed_edits_draft_is_compared_by_its_bytes() {
    let (d, mut m, p) = session_in_project("P", None);
    edit_nif(&mut m, "x.nif", 12.5);
    m.close_edit();
    let path = draft(&p);
    let (old, time) = (
        std::fs::read(&path).unwrap(),
        std::fs::metadata(&path).unwrap().modified().unwrap(),
    );
    save(&path, &with_value(load(&path).unwrap().unwrap(), 13.5)).unwrap();
    assert_eq!(std::fs::read(&path).unwrap().len(), old.len(), "guard");
    let f = std::fs::File::options().write(true).open(&path).unwrap();
    f.set_modified(time).unwrap();
    drop(f);
    assert_eq!(m.export_nif_edits(), Ok(1));
    assert_eq!(doc_values(&nif_doc(&export_root(&d))), [13.5]);
}

/// Note KG3 (review 2): Review opened while a scan ran; once the edit is read, its row names the backup its export makes.
#[test]
fn an_edit_read_after_review_opened_names_its_backup() {
    for reopen in [false, true] {
        let (d, mut m, p) = session_in_project("P", None);
        edit_nif(&mut m, "x.nif", 12.5);
        m.close_edit();
        let rec = nif_doc(&export_root(&d));
        std::fs::create_dir_all(rec.parent().unwrap()).unwrap();
        save(&rec, &with_value(load(&draft(&p)).unwrap().unwrap(), 17.5)).unwrap();
        m.refresh_docs_for_test(); // a reload was still reading when the scan started
        m.set_scanning_for_test(true);
        m.freeze_move_asides();
        m.set_scanning_for_test(false);
        if reopen {
            m.open_edit();
        } else {
            m.poll();
        }
        assert!(
            review_row(&m).record_move_aside.is_some(),
            "reopen {reopen}"
        );
        assert_eq!(m.export_nif_edits(), Ok(1), "reopen {reopen}");
    }
}

/// Note KG2 (review 2): the export folder's record of a mesh this scan does not hold brings its edit back no more.
#[test]
fn an_exported_edit_whose_mesh_left_the_scan_is_not_listed_without_a_project() {
    let (d, mut m) = export_session();
    edit_nif(&mut m, "y.nif", 12.5);
    assert_eq!(export(&mut m), Ok(1));
    gloss(&mut m, 13.5);
    m.close_edit();
    // Another instance, with the same export folder: neither its mods nor the exported file are in the scan.
    std::fs::remove_file(d.path().join("mods/A/meshes/y.nif")).unwrap();
    std::fs::remove_file(exported_nif(&d, "y.nif")).unwrap();
    rescan(&d, &mut m);
    m.freeze_move_asides();
    assert!(m.nif_review_rows().is_empty(), "{:?}", m.nif_review_rows());
    assert_ne!(chip_of(&m, "y.nif"), Some(DocBadge::Pending));
}

/// Note KG4 (review 1): a record that appeared after Review opened is not moved aside by the export: Review never named
/// its backup.
#[test]
fn a_record_that_appeared_after_review_opened_stops_the_closed_edit() {
    let (d, mut m, p) = session_in_project("P", None);
    edit_nif(&mut m, "x.nif", 12.5);
    m.close_edit();
    m.freeze_move_asides();
    let doc = load(&draft(&p)).unwrap().unwrap();
    let rec = nif_doc(&export_root(&d));
    std::fs::create_dir_all(rec.parent().unwrap()).unwrap();
    save(&rec, &with_value(doc, 17.5)).unwrap();
    let theirs = std::fs::read(&rec).unwrap();
    let mut draft_text = std::fs::read(draft(&p)).unwrap();
    draft_text.extend(b"\n"); // the same edit, read again
    std::fs::write(draft(&p), draft_text).unwrap();
    let why = m.export_nif_edits().unwrap_err();
    assert!(why.contains("changed since Review opened"), "{why}");
    assert_eq!(std::fs::read(&rec).unwrap(), theirs);
}

/// Notes E6-N, KG (review 1): an export of a closed edit that wrote its NIF and not its record finishes after a rescan
/// without asking about its own file.
#[test]
fn a_closed_edits_partial_export_finishes_after_a_rescan() {
    let (d, mut m) = export_session();
    edit_nif(&mut m, "x.nif", 12.5);
    m.fail_record_write_after_nif_for_test();
    export_fails(&mut m, "is in place");
    m.close_edit();
    let rec = nif_doc(&export_root(&d));
    let _ = std::fs::remove_file(&rec);
    m.refresh_docs_for_test();
    m.freeze_move_asides();
    assert_eq!(review_row(&m).foreign, None);
    assert_eq!(m.export_nif_edits(), Ok(1));
}

/// Note KH1: the NIF editor's four tabs are readable in both themes, with an edit ready to export, then with a warning
/// and a refused edit. Catches the dots' colours used for its text.
#[test]
fn the_nif_editor_is_readable_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let (_d, mut h) = app_edit(1400.0, 1000.0, false);
        h.ctx.set_theme(theme);
        gloss(&mut h.state_mut().meshes, 12.5);
        h.run_steps(8);
        h.get_by_label("Ready");
        for name in ["Shader", "Alpha", "Controllers", "Extra data"] {
            h.get_by_label(&format!("{name} tab")).click();
            h.run_steps(8);
            support::readable::assert_readable(&h, 40, &format!("{theme:?} {name}"));
        }
        h.get_by_label("Shader tab").click();
        h.run_steps(4);
        // An absolute path is a warning, a character outside Windows-1252 a refused edit.
        for (slot, path) in [
            (1, "C:\\Game\\Data\\textures\\a.dds"),
            (0, "textures\\\u{4e2d}.dds"),
        ] {
            let m = &mut h.state_mut().meshes;
            let e = m.edit.as_ref().unwrap();
            let (shape, shader) = lit_shape(e);
            let set = e.model.lighting[&shader].texture_set.unwrap();
            let slots = &e.model.texsets[&set].raw.slots;
            let base = String::from_utf8_lossy(&slots[slot as usize]).into_owned();
            let at = nif::edit::anchor_shape(&e.model, shape);
            let path = path.to_string();
            m.edit_push(
                vec![Op::SetTexturePath {
                    at,
                    slot,
                    path,
                    base,
                }],
                None,
            );
        }
        h.run_steps(8);
        h.get_by_label_contains("Blocked: ");
        h.get_by_label_contains(": Texture slot 1: ");
        let e = h.state().meshes.edit.as_ref().unwrap();
        let warning = e.warnings.first().expect("a warning").text.clone();
        assert!(h.query_all_by_label(&warning).next().is_some(), "{warning}");
        support::readable::assert_readable(&h, 40, &format!("{theme:?}, refused"));
    }
}

/// Note KH2: at the smallest window (RJ8), with an edit and the bottom panel open, the editor's tabs and Review… are
/// whole and in sight, and the 3D view keeps its 240 px.
#[test]
fn the_nif_editor_fits_the_smallest_window() {
    let (_d, mut h) = app_edit(960.0, 600.0, false);
    gloss(&mut h.state_mut().meshes, 12.5);
    h.state_mut()
        .model
        .show_tab(sdc_gui::model::bottom::BottomTab::Problems);
    h.run_steps(20);
    let edit = panel_rect(&h, "meshes-edit");
    assert!(edit.max.x <= 960.0 && edit.max.y < 600.0, "{edit:?}");
    for name in [
        "Shader tab",
        "Alpha tab",
        "Controllers tab",
        "Extra data tab",
        "Review…",
    ] {
        let r = h.get_by_label(name).rect();
        assert!(edit.contains_rect(r), "{name}: {r:?} in {edit:?}");
    }
    let frame3d = h
        .get_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
        .rect();
    assert!(frame3d.width() >= 239.0, "{frame3d:?}");
    assert!(frame3d.height() >= 120.0, "{frame3d:?}");
}

// ---- NB-2 review 1 ----

/// Undo and Redo change the ops, not which record is the draft's own: a reopen after them exports.
#[test]
fn a_reopened_draft_replaces_its_own_record_after_undo_and_redo() {
    for redo in [false, true] {
        let (d, mut m) = export_session();
        m.open_edit();
        gloss(&mut m, 7.5);
        assert_eq!(export(&mut m), Ok(1));
        assert!(m.undo_edit());
        if redo {
            gloss(&mut m, 12.5);
            assert_eq!(export(&mut m), Ok(1));
            assert!(m.undo_edit() && m.redo_edit());
            assert!(m.undo_edit());
        }
        m.close_edit();
        m.open_edit();
        assert_eq!(review_row(&m).blocked, None, "redo: {redo}");
        assert_eq!(export(&mut m), Ok(1), "redo: {redo}");
        assert_eq!(doc_values(&nif_doc(&export_root(&d))), Vec::<f32>::new());
    }
}

/// The box named `label`: the number box where a slider or a label shares the name.
fn number<'a>(h: &'a Harness<'static, MeshesModel>, label: &'a str) -> egui_kittest::Node<'a> {
    // The alpha tab's one number box is the slider's, which egui names through the slider.
    if label == "Threshold" {
        return h.get_by_role(AkRole::SpinButton);
    }
    h.query_all_by_label(label)
        .find(|n| n.accesskit_node().role() == AkRole::SpinButton)
        .unwrap_or_else(|| panic!("no number box {label}"))
}

/// Focuses the box `label`, types `text` over it and presses `end`.
fn type_over(h: &mut Harness<'static, MeshesModel>, label: &str, text: &str, end: egui::Key) {
    number(h, label).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    // Not through the box: while focused, the slider's number box is named as the slider.
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(end);
    h.run_steps(4);
}

/// Note RZ3: Esc leaves a number box with the old value, in every number box of the editor.
#[test]
fn esc_leaves_a_number_box_without_applying() {
    let mut applied = vec![];
    for (tab_name, label) in [
        (None, "UV scale U"),
        (None, "Specular colour R"),
        (Some("Alpha"), "Threshold"),
        (Some("Controllers"), "Emissive multiple frequency"),
        (Some("Extra data"), "Count value"),
        (Some("Extra data"), "Scale value"),
        (Some("Extra data"), "Zoom"),
        (Some("Extra data"), "Rotation X"),
        (Some("Extra data"), "Heel height (shape)"),
    ] {
        // The heel row has its own scene and shows once its entry is picked.
        let heel = label.starts_with("Heel");
        let mut h = if heel {
            heel_view("B", None)
        } else {
            let mut m = direct(ctrl_scene(0x82));
            select(&mut m, "S");
            view(m)
        };
        h.run_steps(2);
        if let Some(t) = tab_name.filter(|_| !heel) {
            tab(&mut h, t);
        }
        if tab_name == Some("Alpha") {
            h.get_by_label("Add alpha").click();
            h.run_steps(3);
        }
        number(&h, label).scroll_to_me();
        h.run_steps(3);
        let before = format!("{:?}", ops(h.state()));
        let value = number(&h, label).accesskit_node().numeric_value();
        type_over(&mut h, label, "2", egui::Key::Escape);
        if format!("{:?}", ops(h.state())) != before
            || number(&h, label).accesskit_node().numeric_value() != value
        {
            applied.push(label);
        }
    }
    assert!(applied.is_empty(), "Esc applied the text of {applied:?}");
}

/// [`ctrl_scene`] with a NaN Glossiness, specular red and float extra data, and an infinite emissive multiple.
fn odd_numbers() -> Vec<u8> {
    let mut b = ctrl_scene(0x82);
    let hd = nif::header::Header::parse(&b).unwrap();
    for (field, v) in [
        (Field::Glossiness, f32::NAN),
        (Field::SpecularColor(0), f32::NAN),
        (Field::EmissiveMultiple, f32::INFINITY),
    ] {
        let (rel, _) = nif::fields::locate(&hd, &b, 1, field).unwrap();
        let at = hd.offsets()[1] + rel;
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    let at = hd.offsets()[11] + 4;
    b[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    b
}

/// A look writes nothing whatever number the file holds; NaN reads as "NaN" and a typed number replaces it.
#[test]
fn a_nan_or_infinity_in_the_file_is_shown_and_stays_until_typed() {
    let mut m = direct(odd_numbers());
    select(&mut m, "S");
    let mut h = view(m);
    h.run_steps(3);
    for label in ["Glossiness", "Specular colour R", "Emissive multiple"] {
        number(&h, label).focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
    }
    let texts = |h: &Harness<'static, MeshesModel>| {
        h.output()
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    number(&h, "Glossiness").scroll_to_me();
    h.run_steps(3);
    assert!(texts(&h).iter().any(|t| t == "NaN"), "{:?}", texts(&h));
    tab(&mut h, "Extra data");
    number(&h, "Scale value").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(ops(h.state()), [], "a look");
    tab(&mut h, "Shader");
    type_over(&mut h, "Glossiness", "1.5", egui::Key::Enter);
    assert!(
        matches!(
            &ops(h.state())[..],
            [Op::SetField { field: Field::Glossiness, value: Value::F32(v), .. }] if *v == 1.5f32.to_bits()
        ),
        "{:?}",
        ops(h.state())
    );
}

/// L29: a project edit that is asked about at the close doesn't take the path being typed with it.
#[test]
fn a_path_typed_without_enter_survives_the_unsaved_question() {
    let mut lost = vec![];
    for answer in ["Save", "Don't save"] {
        let (_t, _d, mut h) = review_app();
        let m = &mut h.state_mut().model;
        m.set_field(
            "landscape/rock01.png",
            "subtype",
            serde_json::json!("diffuse"),
        );
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert!(m.unsaved(), "premise");
        let at = draft(h.state().model.root.as_deref().unwrap());
        let (shape, _) = lit_shape(h.state().meshes.edit.as_ref().unwrap());
        h.state_mut().meshes.select_edit(Selection::Shape(shape));
        h.run_steps(3);
        let field = "Diffuse path (slot 1)";
        h.get_by_role_and_label(AkRole::TextInput, field).focus();
        h.run_steps(1);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.get_by_role_and_label(AkRole::TextInput, field)
            .type_text("textures\\typed.dds");
        h.run_steps(1);
        // The first close takes the text, the one it sends again asks.
        assert!(!closes(&mut h));
        h.run_steps(3);
        assert!(!closes(&mut h), "the project is unsaved");
        h.run_steps(2);
        // The header has a Save too: the question's is the lower one.
        h.query_all_by_label(answer)
            .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
            .expect("the question's button")
            .click();
        h.run_steps(4);
        assert!(closes(&mut h), "{answer}");
        let saved = load(&at).unwrap().unwrap().ops();
        if !saved
            .iter()
            .any(|o| matches!(o, Op::SetTexturePath { path, .. } if path == "textures\\typed.dds"))
        {
            lost.push(answer);
        }
    }
    assert!(lost.is_empty(), "path lost after {lost:?}");
}

/// L29: a minimised window draws no field, so its close waits for the window to be back before it takes the text.
#[test]
fn a_minimized_close_leaves_the_typed_path_until_the_window_is_back() {
    use egui::{ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
    let (_t, _d, mut h) = review_app();
    let (shape, _) = lit_shape(h.state().meshes.edit.as_ref().unwrap());
    h.state_mut().meshes.select_edit(Selection::Shape(shape));
    h.run_steps(3);
    let field = "Diffuse path (slot 1)";
    h.get_by_role_and_label(AkRole::TextInput, field).focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_role_and_label(AkRole::TextInput, field)
        .type_text("textures\\typed.dds");
    h.run_steps(1);
    let mut raw = egui::RawInput::default();
    raw.viewports.insert(
        ViewportId::ROOT,
        ViewportInfo {
            minimized: Some(true),
            events: vec![ViewportEvent::Close],
            ..Default::default()
        },
    );
    let (ctx, mut frame) = (h.ctx.clone(), eframe::Frame::_new_kittest());
    // Two passes of eframe's minimised window: `App::logic` alone.
    for _ in 0..2 {
        let out = ctx.run_logic(&raw, |ctx| {
            eframe::App::logic(h.state_mut(), ctx, &mut frame)
        });
        let sent = &out.viewport_commands[&ViewportId::ROOT];
        assert!(sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
        assert!(
            sent.contains(&ViewportCommand::Minimized(false)),
            "{sent:?}"
        );
    }
    h.run_steps(3);
    assert!(!closes(&mut h), "restored: the text is taken now");
    h.run_steps(3);
    assert!(has_path(&h.state().meshes, "textures\\typed.dds"));
}

/// A worklist row without a field (a texture slot) selects the shape it is about too.
#[test]
fn a_worklist_row_of_a_texture_slot_selects_its_shape() {
    use sdc_gui::model::meshes::NifTab;
    let mut m = direct(scenes::reversed_owners("Data\\textures\\a.dds"));
    m.select_edit(Selection::Root);
    let row = m.nif_problems()[0].clone();
    assert_eq!(
        (row.tab, row.field),
        (NifTab::Shader, None),
        "premise: {row:?}"
    );
    // the set is both shapes'
    assert_eq!(row.shape.as_deref(), Some("A and 1 more"));
    assert!(row.several);
    m.show_nif_tab("meshes/x.nif", row.tab, row.field, row.target.as_ref());
    assert!(
        matches!(m.edit.as_ref().unwrap().selection, Selection::Shape(_)),
        "{:?}",
        m.edit.as_ref().unwrap().selection
    );
}

/// Two shapes named `a` and `b` under a root, each with its own BSLSP, the Skin Tint flag set on both: one warning
/// twice.
fn two_warned_shapes(a: &str, b: &str) -> (MeshesModel, [u32; 2]) {
    let mut n = builder::Nif::new(100);
    let (r, a, b) = (n.string("Root"), n.string(a), n.string(b));
    n.block(
        "NiNode",
        scenes::avobj(builder::W::default().i32(r).u32(0).i32(-1))
            .u32(2)
            .i32(1)
            .i32(2)
            .u32(0)
            .0,
    );
    n.block("BSTriShape", scenes::bstri_named(a, 4, -1));
    n.block("BSTriShape", scenes::bstri_named(b, 5, -1));
    n.block("BSShaderTextureSet", scenes::texset(&["textures\\a.dds"]));
    for _ in 0..2 {
        n.block("BSLightingShaderProperty", scenes::lsp(0, 3));
    }
    let mut m = direct(n.bytes());
    let shapes = [1, 2];
    for shape in shapes {
        let e = m.edit.as_ref().unwrap();
        let shader = e.model.shape(shape).unwrap().shader.unwrap();
        let base = e.model.lighting[&shader].lighting.slsf1;
        let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap();
        m.edit_push(
            vec![Op::SetBits {
                at,
                field: Field::Slsf1,
                mask: 1 << 21,
                value: 1 << 21,
                base,
            }],
            None,
        );
    }
    (m, shapes)
}

/// bug-163: the same warning on two shapes is two rows that say which shape, and a click selects that one.
#[test]
fn two_shapes_with_one_warning_have_rows_of_their_own() {
    let (mut m, [a, b]) = two_warned_shapes("A", "B");
    let rows = m.nif_problems();
    let rows: Vec<_> = rows
        .iter()
        .filter(|p| p.field == Some(Field::Slsf1))
        .cloned()
        .collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_ne!(rows[0], rows[1]);
    assert!(rows.iter().all(|p| p.several), "{rows:?}");
    m.select_edit(Selection::Shape(a));
    m.show_nif_tab(
        "meshes/x.nif",
        rows[1].tab,
        rows[1].field,
        rows[1].target.as_ref(),
    );
    assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Shape(b));
}

/// bug-163: two shapes of one name are told apart by the number on their cards.
#[test]
fn two_shapes_of_one_name_are_told_apart_by_their_number() {
    let (mut m, [a, b]) = two_warned_shapes("S", "S");
    let rows = m.nif_problems();
    let shapes: Vec<_> = rows
        .iter()
        .filter(|p| p.field == Some(Field::Slsf1))
        .map(|p| p.shape.clone().unwrap())
        .collect();
    let number = |s| {
        let e = m.edit.as_ref().unwrap();
        format!("#{} S", e.model.index3d[&s])
    };
    assert_eq!(shapes, [number(a), number(b)]);
    let row = rows.iter().find(|p| p.shape == Some(number(b))).unwrap();
    m.select_edit(Selection::Root);
    m.show_nif_tab("meshes/x.nif", row.tab, row.field, row.target.as_ref());
    assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Shape(b));
}

/// bug-163: a click on a row made before an undo, or whose block is gone, selects no other shape.
#[test]
fn a_stale_worklist_row_selects_no_other_shape() {
    let (mut m, [a, b]) = two_warned_shapes("A", "B");
    let rows = m.nif_problems();
    let row = rows
        .iter()
        .find(|p| p.shape.as_deref() == Some("B"))
        .unwrap();
    assert!(m.undo_edit() && m.undo_edit());
    m.select_edit(Selection::Shape(a));
    let gone = Target::Block { block: 99 };
    m.show_nif_tab("meshes/x.nif", row.tab, row.field, Some(&gone));
    assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Shape(a));
    m.show_nif_tab("meshes/x.nif", row.tab, row.field, row.target.as_ref());
    assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Shape(b));
}

/// An edit of U offset on `block`'s shader whose base the file doesn't hold: its row is a conflict or "missing".
fn stale_edit(m: &mut MeshesModel, shape: Option<&str>, block: u32) {
    m.edit_push(
        vec![Op::SetField {
            at: Anchor {
                block,
                kind: "BSLightingShaderProperty".into(),
                shape: shape.map(str::to_string),
                role: Role::Shader,
            },
            field: Field::UvOffset(0),
            value: Value::F32(1f32.to_bits()),
            base: Value::F32(5f32.to_bits()),
        }],
        None,
    );
}

fn shader_of(m: &MeshesModel, shape: u32) -> u32 {
    m.edit
        .as_ref()
        .unwrap()
        .model
        .shape(shape)
        .unwrap()
        .shader
        .unwrap()
}

fn rows_starting(m: &MeshesModel, start: &str) -> Vec<sdc_gui::model::meshes::NifProblem> {
    let rows = m.nif_problems();
    let rows = rows.iter().filter(|p| p.text.starts_with(start));
    rows.cloned().collect()
}

/// Review R1: the recorded block of an edit whose shape is gone is a number of the old file.
#[test]
fn a_row_of_an_edit_whose_shape_is_gone_selects_no_shape() {
    for (name, start) in [(Some("A"), "A: "), (None, "UV offset U")] {
        let (mut m, [b, c]) = two_warned_shapes("B", "C");
        let block = shader_of(&m, c);
        stale_edit(&mut m, name, block);
        let rows = rows_starting(&m, start);
        assert_eq!(rows.len(), 1, "{:?}", m.nif_problems());
        assert_eq!(rows[0].shape, None);
        m.select_edit(Selection::Shape(b));
        m.show_nif_tab("meshes/x.nif", rows[0].tab, None, rows[0].target.as_ref());
        assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Shape(b));
    }
}

/// Review R2: the row of a conflicted extra data edit selects the shape that has the data.
#[test]
fn a_conflicted_extra_data_edit_selects_its_shape() {
    let (mut m, [a, b]) = two_warned_shapes("A", "B");
    for shape in [a, b] {
        let e = m.edit.as_ref().unwrap();
        let at = nif::edit::anchor_role(&e.model, Some(shape), Role::Shape).unwrap();
        m.edit_push(
            vec![Op::AddExtra {
                at,
                kind: "NiIntegerExtraData".into(),
                name: "n".into(),
                value: ExtraValue::Int(5),
            }],
            None,
        );
    }
    let e = m.edit.as_ref().unwrap();
    let role = Role::Extra {
        on_root: false,
        name: "n".into(),
        kind: "NiIntegerExtraData".into(),
        nth: 0,
    };
    let at = nif::edit::anchor_role(&e.model, Some(b), role).unwrap();
    m.edit_push(
        vec![Op::EditExtra {
            at,
            value: ExtraValue::Int(1),
            base: ExtraValue::Int(2),
        }],
        None,
    );
    let rows = rows_starting(&m, "B: Edit extra data");
    assert_eq!(rows.len(), 1, "{:?}", m.nif_problems());
    m.select_edit(Selection::Shape(a));
    m.show_nif_tab("meshes/x.nif", rows[0].tab, None, rows[0].target.as_ref());
    assert_eq!(m.edit.as_ref().unwrap().selection, Selection::Shape(b));
}

/// Review R4: conflicts on two shapes of one name (or of none) say which.
#[test]
fn conflicts_on_two_shapes_of_one_name_are_told_apart() {
    let (mut m, shapes) = two_warned_shapes("S", "S");
    for shape in shapes {
        let block = shader_of(&m, shape);
        stale_edit(&mut m, Some("S"), block);
    }
    let told: Vec<_> = rows_starting(&m, "S: UV offset U")
        .into_iter()
        .map(|p| p.shape.unwrap_or_default())
        .collect();
    let number = |s| format!("#{}", m.edit.as_ref().unwrap().model.index3d[&s]);
    assert_eq!(told, shapes.map(number));
}

/// NB-10 review 2 S1: the edit no longer resolves, but one shape has its name, so its row still selects that one;
/// with two of the name it selects none.
#[test]
fn a_row_of_a_missing_edit_selects_the_one_shape_of_its_name() {
    for (names, found) in [(("A", "B"), true), (("A", "A"), false)] {
        let (mut m, [a, b]) = two_warned_shapes(names.0, names.1);
        m.edit_push(
            vec![Op::SetField {
                at: Anchor {
                    block: 99,
                    kind: "NiAlphaProperty".into(),
                    shape: Some("A".into()),
                    role: Role::Alpha,
                },
                field: Field::AlphaThreshold,
                value: Value::U8(1),
                base: Value::U8(2),
            }],
            None,
        );
        let rows = rows_starting(&m, "A: Alpha");
        assert_eq!(rows.len(), 1, "{:?}", m.nif_problems());
        m.select_edit(Selection::Shape(b));
        m.show_nif_tab("meshes/x.nif", rows[0].tab, None, rows[0].target.as_ref());
        let want = if found { a } else { b };
        assert_eq!(
            m.edit.as_ref().unwrap().selection,
            Selection::Shape(want),
            "{names:?}"
        );
    }
}

/// NB-10 review 2 S3: two edits that read the same are two rows, told apart.
#[test]
fn two_missing_edits_that_read_the_same_are_two_rows() {
    let (mut m, shapes) = two_warned_shapes("A", "B");
    for shape in shapes {
        let block = shader_of(&m, shape);
        stale_edit(&mut m, Some("Z"), block);
    }
    let rows = rows_starting(&m, "Z: ");
    assert_eq!(rows.len(), 2, "{:?}", m.nif_problems());
    assert_ne!(rows[0].text, rows[1].text);
}

// ---- bug-56: a NIF another program made during the run is listed under Not written ----

/// Review's Export pressed with no file at the NIF's export path, `b"theirs"` made there while the textures run, and
/// every frame until it has all ended.
fn made_during_the_run() -> (
    tempfile::TempDir,
    tempfile::TempDir,
    AppH,
    std::path::PathBuf,
    Vec<u8>,
) {
    let (t, d, mut h) = review_app();
    let (_, out_path, out) = nif_out(&h);
    assert!(!out_path.exists(), "premise: absent at the press");
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut().model.export_from_review();
    assert!(
        h.state().model.export.running.is_some(),
        "guard: the run is going"
    );
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    finish_reviews_export(&mut h);
    (t, d, h, out_path, out)
}

#[test]
fn a_nif_made_during_the_run_is_listed_and_untouched_without_approval() {
    let (_t, _d, mut h, out_path, _out) = made_during_the_run();
    assert_eq!(
        nif_rows_listed(&h),
        [(out_path.clone(), Some(sha256_hex(b"theirs")))]
    );
    h.run_steps(4);
    assert!(holds(&out_path, b"theirs"));
    h.state_mut().model.keep_not_written();
    h.run_steps(4);
    assert!(holds(&out_path, b"theirs"), "Keep leaves it");
}

#[test]
fn a_listed_nif_made_during_the_run_is_written_once_approved() {
    let (_t, _d, mut h, out_path, out) = made_during_the_run();
    overwrite_listed_nifs(&mut h);
    frames_until(&mut h, |h| h.state().model.review.is_some());
    assert!(holds(&out_path, b"theirs"), "not before Review's Export");
    h.state_mut().model.export_from_review();
    finish_reviews_export(&mut h);
    assert!(holds(&out_path, &out), "the approved overwrite wrote it");
    assert!(nif_rows_listed(&h).is_empty(), "{:?}", nif_rows_listed(&h));
}

#[test]
fn a_nif_changed_after_it_was_listed_is_refused_again() {
    let (_t, _d, mut h, out_path, _out) = made_during_the_run();
    std::fs::write(&out_path, b"changed").unwrap();
    overwrite_listed_nifs(&mut h);
    frames_until(&mut h, |h| h.state().model.review.is_some());
    h.state_mut().model.export_from_review();
    finish_reviews_export(&mut h);
    assert!(holds(&out_path, b"changed"));
    assert_eq!(
        nif_rows_listed(&h),
        [(out_path.clone(), Some(sha256_hex(b"changed")))]
    );
    // the row listed again goes with its file too
    std::fs::remove_file(&out_path).unwrap();
    h.run_steps(4);
    assert!(nif_rows_listed(&h).is_empty(), "{:?}", nif_rows_listed(&h));
}

#[test]
fn a_listed_nif_row_goes_with_its_file_or_its_edit() {
    for gone in [true, false] {
        let (_t, _d, mut h, out_path, _out) = made_during_the_run();
        assert_eq!(nif_rows_listed(&h).len(), 1, "premise");
        if gone {
            std::fs::remove_file(&out_path).unwrap();
        } else {
            while h.state_mut().meshes.edit.as_mut().unwrap().undo() {}
        }
        h.run_steps(4);
        assert!(nif_rows_listed(&h).is_empty(), "file gone: {gone}");
        assert_eq!(out_path.exists(), !gone, "nothing written or removed");
    }
}

/// Note OS: a rescan reads the closed edits again over several frames; a row waits for its draft, it does not go.
#[test]
fn a_listed_nif_row_stays_while_its_closed_edit_is_read_again() {
    let (_t, d, mut h) = review_app();
    let x = nif_out(&h).1;
    put(d.path(), "mods/A/meshes/y.nif", None);
    let m = &mut h.state_mut().meshes;
    m.request_scan();
    assert!(m.take_request());
    m.start();
    frames_until(&mut h, |h| !h.state().meshes.scanning());
    edit_nif(&mut h.state_mut().meshes, "y.nif", 21.5);
    let y = nif_out(&h).1;
    h.state_mut().meshes.close_edit();
    h.run_steps(4);
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut().model.export_from_review();
    assert!(
        h.state().model.export.running.is_some(),
        "guard: the run is going"
    );
    for p in [&x, &y] {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"theirs").unwrap();
    }
    finish_reviews_export(&mut h);
    let listed = nif_rows_listed(&h);
    assert_eq!(listed.len(), 2, "premise: {listed:?}");
    h.state_mut().meshes.stale_drafts_for_test(&BOTH);
    h.run_steps(1);
    assert_eq!(nif_rows_listed(&h), listed, "not read again yet");
    h.run_steps(4);
    assert_eq!(nif_rows_listed(&h), listed, "read again");
    std::fs::remove_file(&x).unwrap();
    // a closed edit's file is looked at once in a second or two
    std::thread::sleep(Duration::from_millis(2100));
    h.run_steps(4);
    assert_eq!(nif_rows_listed(&h).len(), 1, "gone with its file");
}

/// Note OS: a NIF something else blocks is not listed: its block is what Messages say.
#[test]
fn a_blocked_nif_made_during_the_run_is_not_listed() {
    let (_t, _d, mut h) = review_app();
    let (_, out_path, _) = nif_out(&h);
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut().model.export_from_review();
    let (shape, _) = lit_shape(h.state().meshes.edit.as_ref().unwrap());
    let block = shader_of(&h.state().meshes, shape);
    stale_edit(&mut h.state_mut().meshes, None, block);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    finish_reviews_export(&mut h);
    assert!(holds(&out_path, b"theirs"));
    let line = nif_skip_line(&h);
    assert!(line.contains("Resolve the conflicts first."), "{line}");
    assert!(nif_rows_listed(&h).is_empty(), "{:?}", nif_rows_listed(&h));
}

/// Note OS: an approved NIF, deleted before Review's Export and made again during its run, has one row.
#[test]
fn an_approved_nif_made_again_during_the_run_is_listed_once() {
    let (_t, _d, mut h) = review_app();
    let (path, out_path, _) = nif_out(&h);
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    std::fs::write(&out_path, b"theirs").unwrap();
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut()
        .model
        .answer_review_nif(&path, true, sha(b"theirs"));
    h.run_steps(4);
    std::fs::remove_file(&out_path).unwrap();
    h.state_mut().model.export_from_review();
    assert!(
        h.state().model.export.running.is_some(),
        "guard: the run is going"
    );
    std::fs::write(&out_path, b"other").unwrap();
    finish_reviews_export(&mut h);
    assert!(holds(&out_path, b"other"));
    assert_eq!(
        nif_rows_listed(&h),
        [(out_path, Some(sha256_hex(b"other")))]
    );
}

/// A NIF that was there at the press, Tessalith's own, and replaced during the run is skipped as before: Messages
/// only.
#[test]
fn a_nif_there_at_the_press_and_replaced_during_the_run_is_not_listed() {
    let (_t, _d, mut h) = review_app();
    let (_, out_path, _) = nif_out(&h);
    export_from_review(&mut h);
    assert!(out_path.exists(), "premise: written once");
    tick(&mut h.state_mut().meshes, 77.5);
    h.state_mut().meshes.edit.as_mut().unwrap().flush();
    h.run_steps(4);
    h.state_mut().model.open_review();
    h.run_steps(4);
    h.state_mut().model.export_from_review();
    std::fs::write(&out_path, b"theirs").unwrap();
    finish_reviews_export(&mut h);
    assert!(holds(&out_path, b"theirs"));
    assert!(nif_rows_listed(&h).is_empty(), "{:?}", nif_rows_listed(&h));
}

/// Outside Edit, In game / Source is greyed while a scan runs, not silently dead.
#[test]
fn the_side_toggle_is_greyed_while_a_scan_runs() {
    let (_d, mut m) = export_session();
    assert!(m.pair.is_some(), "premise: a patched mesh");
    m.set_scanning_for_test(true);
    let mut h = view(m);
    h.run_steps(3);
    for side in ["In game", "Source"] {
        assert!(
            h.get_by_label(side).accesskit_node().is_disabled(),
            "{side}"
        );
    }
}

// ---- NB-2 review 2 ----

/// L29: the palette's search field is not a field of the edit, so it does not hold the window's close.
#[test]
fn the_window_closes_while_the_palette_is_open() {
    let (_t, _d, mut h) = review_app();
    assert!(closes(&mut h), "premise: nothing to ask");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    h.run_steps(3);
    assert!(h.ctx.text_edit_focused(), "premise: the palette's field");
    assert!(closes(&mut h));
}

/// The Time box keeps the text typed while the animation moves on; Esc drops it and it keeps playing.
#[test]
fn a_time_typed_while_it_plays_is_taken_and_escape_leaves_it() {
    for (typed, end, taken) in [
        (true, egui::Key::Enter, true),
        (true, egui::Key::Escape, false),
        (false, egui::Key::Enter, false),
    ] {
        let (_d, m, _cmds) = playing_session();
        let mut h = view(m);
        h.run_steps(2);
        h.get_by_label("Play").click();
        h.run_steps(3);
        let range = h.state().v3.clock.unwrap().range;
        let to = range.0 + (range.1 - range.0) * 0.75;
        let text = if typed { to.to_string() } else { String::new() };
        type_over(&mut h, "Time", &text, end);
        let c = h.state().v3.clock.unwrap();
        assert_eq!(
            (c.playing, c.t == to),
            (!taken, taken),
            "{typed} {end:?}: {c:?}"
        );
    }
}

/// Note SJ: the NIF export asks too. A `meshes` folder of the export that links into the target mod gets no file; one
/// that links elsewhere gets the NIF.
#[test]
fn a_meshes_link_into_the_target_mod_refuses_the_nif_export() {
    for into_target in [true, false] {
        let (t, _d, mut h) = review_app();
        let target = t.path().join("target");
        std::fs::create_dir_all(&target).unwrap();
        h.state_mut()
            .model
            .set_target_mod(Some(target.clone()))
            .unwrap();
        h.run_steps(4);
        let (_, out_path, out) = nif_out(&h);
        let root = h.state().model.nif_export_root().unwrap();
        let behind = match into_target {
            true => target.join("meshes"),
            false => t.path().join("library"),
        };
        std::fs::create_dir_all(&behind).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        let meshes = root.join("meshes");
        if meshes.exists() {
            std::fs::remove_dir_all(&meshes).unwrap();
        }
        junction(&meshes, &behind);
        right_click_3d(&mut h);
        h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
            .click();
        h.run_steps(6);
        let said: Vec<String> = h
            .state()
            .model
            .messages
            .entries()
            .map(|e| e.text.clone())
            .collect();
        if into_target {
            assert!(support::tree_hashes(&[&behind]).is_empty(), "{said:?}");
            assert!(said.iter().any(|s| s.contains("target mod")), "{said:?}");
        } else {
            assert_eq!(std::fs::read(&out_path).ok(), Some(out), "{said:?}");
        }
    }
}

/// Note SJ: the draft a NIF export saves first is asked about where it lies, however deep the link.
#[test]
fn a_draft_link_into_the_target_mod_refuses_the_nif_export() {
    for review in [false, true] {
        let (t, _d, mut h) = review_app();
        let root = h.state().model.root.clone().unwrap();
        let target = t.path().join("target");
        std::fs::create_dir_all(&target).unwrap();
        h.state_mut()
            .model
            .set_target_mod(Some(target.clone()))
            .unwrap();
        h.run_steps(4);
        h.state_mut().meshes.close_edit();
        let path = draft(&root);
        let mut old = load(&path).unwrap().unwrap();
        old.id = None;
        save(&path, &old).unwrap();
        let meshes = root.join(r"_sdc\nif-edits\meshes");
        let behind = target.join("drafts");
        std::fs::rename(&meshes, &behind).unwrap();
        junction(&meshes, &behind);
        h.state_mut().meshes.open_edit();
        h.run_steps(4);
        let before = support::tree_hashes(&[&target]);
        if review {
            export_from_review(&mut h);
        } else {
            right_click_3d(&mut h);
            h.get_by_role_and_label(AkRole::Button, EXPORT_THIS_NIF)
                .click();
            h.run_steps(6);
        }
        let said: Vec<String> = h
            .state()
            .model
            .messages
            .entries()
            .map(|e| e.text.clone())
            .collect();
        assert_eq!(
            support::tree_hashes(&[&target]),
            before,
            "{review}: {said:?}"
        );
        assert!(
            said.iter().any(|s| s.contains("target mod")),
            "{review}: {said:?}"
        );
    }
}

// ---- NB-7 ----

/// An MO2 instance that no longer loads is said so, not taken for an export folder outside MO2.
#[test]
fn a_placement_with_an_instance_that_cannot_be_read_says_so() {
    let (d, mut m) = session_into("+PGP\n+A\n+MyOut\n", |r| r.join(r"mods\MyOut"));
    m.open_edit();
    std::fs::remove_file(d.path().join("ModOrganizer.ini")).unwrap();
    m.set_nif_export_root(Some(d.path().join(r"mods\Other")));
    let p = m.edit.as_ref().unwrap().placement.clone().unwrap();
    assert_eq!(
        p.text("Other"),
        "The MO2 instance could not be read: load order not checked."
    );
}

/// Drafts of closed edits read over several frames load the MO2 instance once, and again after a sync.
#[test]
fn drafts_read_over_several_frames_load_the_instance_once() {
    let d = files_with(false, "+A\n");
    let mut m = MeshesModel::empty();
    m.use_instance(d.path().to_path_buf(), "Default".into());
    m.stale_drafts_for_test(&["meshes/a.nif", "meshes/b.nif", "meshes/c.nif"]);
    let before = m.mo2_reads_for_test();
    for _ in 0..3 {
        m.read_a_draft_for_test();
    }
    assert_eq!(m.mo2_reads_for_test() - before, 1);
    m.stale_drafts_for_test(&["meshes/d.nif", "meshes/e.nif"]);
    m.read_a_draft_for_test();
    assert_eq!(
        m.mo2_reads_for_test() - before,
        2,
        "nothing was left waiting"
    );
    m.use_instance(d.path().to_path_buf(), "Default".into());
    m.stale_drafts_for_test(&["meshes/f.nif", "meshes/g.nif"]);
    m.read_a_draft_for_test();
    assert_eq!(
        m.mo2_reads_for_test() - before,
        3,
        "a sync dropped the kept one"
    );
}

/// Note OE1: the Speed box takes typed text when it is left, and not when Esc left it.
#[test]
fn a_typed_speed_is_taken_on_enter_and_dropped_on_escape() {
    for (end, rate) in [(egui::Key::Enter, 2.0), (egui::Key::Escape, 1.0)] {
        let (_d, m, _cmds) = playing_session();
        let mut h = view(m);
        h.run_steps(2);
        type_over(&mut h, "Speed", "2", end);
        assert_eq!(h.state().v3.clock.unwrap().rate, rate, "{end:?}");
    }
}

/// A newer file is said to be newer even when a step in it is one this version does not know.
#[test]
fn a_newer_edit_file_with_an_unknown_step_says_it_is_newer() {
    let text = "version = 2\n[[ops]]\nop = \"made_up\"\n";
    let why = EditDoc::from_text(text).unwrap_err();
    assert!(why.contains("newer sdc (version 2)"), "{why}");
}

/// Q180: a new controller starts flat at the value of the property it drives, for each float variable.
#[test]
fn a_new_controller_starts_at_the_value_of_its_variable() {
    let set = [
        (0, Some(Field::Refraction), 0.125),
        // No env map trailer on this shader: the scale the game assumes.
        (8, None, 1.0),
        (9, Some(Field::Glossiness), 31.0),
        (10, Some(Field::SpecularStrength), 2.5),
        (11, Some(Field::EmissiveMultiple), 3.5),
        (12, Some(Field::Alpha), 0.75),
        (20, Some(Field::UvOffset(0)), 0.25),
        (21, Some(Field::UvScale(0)), 4.0),
        (22, Some(Field::UvOffset(1)), 0.5),
        (23, Some(Field::UvScale(1)), 8.0),
    ];
    for (var, _, want) in set {
        let mut m = direct(scenes::emit_scene("BSX", 0x82, true));
        let s = select(&mut m, "S");
        // Every variable's field has its own value, so that a swapped one shows.
        let e = m.edit.as_ref().unwrap();
        let at = nif::edit::anchor_role(&e.model, Some(s), Role::Shader).unwrap();
        let p = &e.model.lighting[&e.model.shape(s).unwrap().shader.unwrap()]
            .lighting
            .params;
        let now = |f: Field| match f {
            Field::Refraction => p.refraction_strength,
            Field::Glossiness => p.glossiness,
            Field::SpecularStrength => p.specular_strength,
            Field::EmissiveMultiple => p.emissive_multiple,
            Field::Alpha => p.alpha,
            Field::UvOffset(i) => p.uv_offset[i as usize],
            Field::UvScale(i) => p.uv_scale[i as usize],
            f => panic!("{f:?}"),
        };
        let edits: Vec<Op> = set
            .iter()
            .filter_map(|&(_, f, v)| Some((f?, v)))
            .map(|(field, v): (Field, f32)| Op::SetField {
                at: at.clone(),
                field,
                value: Value::F32(v.to_bits()),
                base: Value::F32(now(field).to_bits()),
            })
            .collect();
        m.edit_push(edits, None);
        let mut h = view(m);
        h.run_steps(2);
        tab(&mut h, "Controllers");
        h.get_by_role_and_label(AkRole::ComboBox, "Add controller variable")
            .click();
        h.run_steps(3);
        let end = format!("({var})");
        let item = h
            .query_all_by_role(AkRole::Button)
            .find(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.ends_with(&end))
            })
            .unwrap_or_else(|| panic!("no variable {var}"));
        item.scroll_to_me();
        h.run_steps(3);
        h.query_all_by_role(AkRole::Button)
            .find(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.ends_with(&end))
            })
            .unwrap()
            .click();
        h.run_steps(3);
        h.get_by_label("Add controller to shader property").click();
        h.run_steps(4);
        let got = ops(h.state());
        let Some(Op::AddController {
            var: added,
            keys: KeyData::Float(g),
            ..
        }) = got.last()
        else {
            panic!("{var}: {got:?}")
        };
        assert_eq!(*added, Some(var));
        assert_eq!(
            g.keys.iter().map(|k| k.value).collect::<Vec<_>>(),
            [want, want],
            "variable {var}"
        );
    }
}

/// Q181: each switch of a controller and of the alpha settings flips its own bit of the flags in the file.
#[test]
fn every_controller_and_alpha_switch_flips_its_own_bit() {
    let mut m = direct(ctrl_scene(0x82));
    let s = select(&mut m, "S");
    let mut h = view(m);
    h.set_size(egui::vec2(1400.0, 1800.0));
    h.run_steps(2);
    tab(&mut h, "Controllers");
    let ctrl = |m: &MeshesModel| u32::from(m.edit.as_ref().unwrap().model.ctrls[&2].flags);
    for (label, bit) in [
        ("Emissive multiple active", 3),
        ("Emissive multiple play backwards", 4),
    ] {
        let before = ctrl(h.state());
        h.get_by_role_and_label(AkRole::CheckBox, label).click();
        h.run_steps(3);
        assert_eq!(ctrl(h.state()), before ^ (1 << bit), "{label}");
    }
    tab(&mut h, "Alpha");
    h.get_by_label("Add alpha").click();
    h.run_steps(3);
    let alpha = |m: &MeshesModel| {
        let e = m.edit.as_ref().unwrap();
        let block = e.model.shape(s).unwrap().alpha.unwrap();
        u32::from(e.model.alphas[&block].alpha.flags)
    };
    for (label, bit) in [
        ("Blend", 0),
        ("Test", 9),
        ("No sorter", 13),
        ("Clone unique", 14),
        ("Editor threshold", 15),
    ] {
        let before = alpha(h.state());
        h.get_by_role_and_label(AkRole::CheckBox, label).click();
        h.run_steps(3);
        assert_eq!(alpha(h.state()), before ^ (1 << bit), "{label}");
    }
}

/// Q152: a drag of a tangent handle upwards stores the slope with the sign of its side.
#[test]
fn dragging_a_tangent_handle_up_stores_its_slope() {
    let mut m = direct(scenes::keyed_pair(scenes::Share::No, [1, 2]));
    select(&mut m, "S");
    let mut h = view(m);
    // Tall enough that nothing scrolls under the drag.
    h.set_size(egui::vec2(1400.0, 1400.0));
    h.run_steps(2);
    tab(&mut h, "Controllers");
    h.run_steps(2);
    let tangents = |k: &KeyGroup<f32>| {
        k.keys
            .iter()
            .flat_map(|k| [k.backward.unwrap(), k.forward.unwrap()])
            .collect::<Vec<_>>()
    };
    let start = float_keys(h.state(), 3);
    assert_eq!(tangents(&start), [0.0; 4], "premise");
    // (handle, its place in `tangents`, the sign an upward drag stores)
    for (handle, at, sign) in [
        ("U offset key 1 backward handle", 0, 1.0f32),
        ("U offset key 2 forward handle", 3, -1.0),
    ] {
        let before = tangents(&float_keys(h.state(), 3));
        let y = |label: &str| h.get_by_label(label).rect().center().y;
        // The keys are one value unit apart; the axes rescale after a drag.
        let px = y("U offset key 1") - y("U offset key 2");
        let c = h.get_by_label(handle).rect().center();
        drag_from(&mut h, c, 30.0);
        let now = float_keys(h.state(), 3);
        for (k, was) in now.keys.iter().zip(&start.keys) {
            assert_eq!((k.time, k.value), (was.time, was.value), "{handle}");
        }
        for (i, (v, was)) in tangents(&now).into_iter().zip(before).enumerate() {
            let want = if i == at { sign * 3.0 * 30.0 / px } else { was };
            assert!((v - want).abs() < 0.01, "{handle}: {i} {v} != {want}");
        }
    }
}

/// bug-261: an edit that can't close keeps its mesh over a reload, whose records are the new scan's, even after a
/// scan that did not list the mesh.
#[test]
fn a_rescan_reads_the_new_records_of_an_edit_it_keeps() {
    let d = instance("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", Some(&lit_shapes(1)));
    let esm = |edid: &str| {
        let model = esps::sub(b"MODL", &esps::zstr("x.nif"));
        let stat = esps::rec(b"STAT", 0xDEF, &[esps::edid(edid), model]);
        esps::plugin(esp::FLAG_ESM, &[], &[esps::top(b"STAT", &[stat])])
    };
    put(d.path(), "Game/Data/Skyrim.esm", Some(&esm("Old")));
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    scan_and_select(&mut m, d.path());
    let named = |m: &MeshesModel| -> Vec<Option<String>> {
        m.plugin_uses.iter().map(|u| u.edid.clone()).collect()
    };
    assert_eq!(named(&m), [Some("Old".to_string())], "premise");
    m.open_edit();
    std::fs::write(d.path().join("nif-edits"), b"block autosave").unwrap();
    gloss(&mut m, 12.5);
    let rescan = |m: &mut MeshesModel, modlist: &str| {
        put(
            d.path(),
            "profiles/Default/modlist.txt",
            Some(modlist.as_bytes()),
        );
        run_scan_with(m, sdc_gui::model::meshes::no_procs, false);
        let t = Instant::now();
        while m.rows_loading() {
            assert!(t.elapsed() < Duration::from_secs(60), "rows did not land");
            std::thread::sleep(Duration::from_millis(5));
            m.poll();
        }
        assert!(m.scan_completed && m.edit.is_some(), "{:?}", m.error);
    };
    rescan(&mut m, "-A\n");
    put(d.path(), "Game/Data/Skyrim.esm", Some(&esm("Newer")));
    rescan(&mut m, "+A\n");
    assert_eq!(named(&m), [Some("Newer".to_string())]);
}
