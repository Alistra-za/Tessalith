//! While a set's new id waits for its plan the cards still show the old one: nothing of a set changes until the plan
//! lands, and what is held by id then goes along.
use crate::support;
use engine::config::Subtype;
use sdc_gui::model::rename::RenameMode;
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::sets::{views, DropChoice, SetView, SlotCommand};
use sdc_gui::model::{Answer, AppModel, Dialog, DocKind, Selection, SetTarget};
use sdc_gui::sets_doc::{IntendedKey, SetEntry, SetsDoc, TxstMap};
use sdc_gui::worker::{PlanFailure, WorkerMsg};
use serde_json::json;
use std::path::Path;
use support::*;

const ROCK: &str = "landscape/rock01.png";
const LEAF: &str = "landscape/leaf.png";
const A: &str = "landscape/a";
const B: &str = "landscape/b";
const WAIT: &str = "Tessalith is still renaming this set. One moment.";

/// Rock's diffuse is read as `a` (level 0.5) and the leaf's as `b` (level 0.25), saved.
fn a_and_b(dir: &Path) -> AppModel {
    let mut m = pbr_opened(dir);
    m.decide(LEAF, Answer::Subtype(Subtype::PbrAlbedo));
    idle_long(&mut m);
    m.edit_docs("aliases", None, true, |p, _| {
        p.set_read_as(ROCK, Some("landscape/a.png"));
        p.set_read_as(LEAF, Some("landscape/b.png"));
    });
    idle_long(&mut m);
    for (id, level) in [(A, 0.5), (B, 0.25)] {
        m.set_json_value(id, "specular_level", Some(json!(level)));
    }
    idle_long(&mut m);
    m.save().unwrap();
    assert_eq!((shown(&m, ROCK), shown(&m, LEAF)), (A.into(), B.into()));
    m
}

/// The id of the card that holds `file`.
fn shown(m: &AppModel, file: &str) -> String {
    let all = views(m);
    let v = all.iter().find(|v| v.members.iter().any(|k| k == file));
    v.unwrap_or_else(|| panic!("no card holds {file}"))
        .id
        .clone()
}

fn view(m: &AppModel, id: &str) -> SetView {
    let all = views(m);
    all.iter().find(|v| v.id == id).expect(id).clone()
}

fn entry(m: &AppModel, id: &str) -> Option<SetEntry> {
    let entries = m.sets_doc.as_ref().unwrap().entries();
    entries.iter().find(|e| e.id == id).cloned()
}

fn level_in(entries: &[SetEntry], id: &str) -> Option<f64> {
    let e = entries.iter().find(|e| e.id == id)?;
    e.settings.get("specular_level")?.as_f64()
}

fn level(m: &AppModel, id: &str) -> Option<f64> {
    level_in(&m.sets_doc.as_ref().unwrap().entries(), id)
}

fn texts(m: &AppModel) -> (String, String) {
    (
        m.project.as_ref().unwrap().text(),
        m.sets_doc.as_ref().unwrap().text(),
    )
}

/// `a` and `b` swap ids; the plan is out and its result held back.
fn swap_held(m: &mut AppModel) {
    m.hold_plan_results = true;
    let swap = [(ROCK, "landscape/b.png"), (LEAF, "landscape/a.png")];
    assert!(rename_inputs(m, &swap));
    assert_eq!(shown(m, ROCK), A, "premise: not landed");
    assert_eq!(level(m, B), Some(0.5), "premise: the entries have moved");
}

fn land(m: &mut AppModel) {
    m.hold_plan_results = false;
    m.take_held();
    m.replan();
    idle_long(m);
}

fn wait_reason(m: &AppModel) -> Option<String> {
    m.sets_read_only_reason()
}

#[test]
fn a_delete_during_a_swap_never_takes_the_other_sets_settings() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    swap_held(&mut m);
    m.delete_set_with_toast(A);
    m.save().unwrap();
    let saved = SetsDoc::open(m.root.as_ref().unwrap());
    let entries = saved.entries();
    assert_eq!(level_in(&entries, A), Some(0.25), "the leaf's: {entries:?}");
    assert_eq!(level_in(&entries, B), Some(0.5), "the rock's: {entries:?}");
    assert!(saved.no_set().is_empty(), "{:?}", saved.no_set());
    assert!(
        m.messages.entries().any(|r| r.text.contains(WAIT)),
        "the menu that was open says why"
    );
}

type Route = (&'static str, fn(&mut AppModel));

/// Every kind of edit that names set `A`, or a file of it by its set.
const ROUTES: [Route; 21] = [
    ("Delete set", |m| {
        m.delete_set(A);
    }),
    ("the shader", |m| {
        m.set_shader(A, Some(engine::shader::Shader::ComplexMaterial))
    }),
    ("a material value", |m| {
        m.set_json_value(A, "roughness_scale", Some(json!(0.3)))
    }),
    ("a match", |m| {
        m.toggle_match(A, "match2", Some(json!(r"landscape\x_n")))
    }),
    ("a pick under a match", |m| {
        let _ = m.pick_match(A, 2, "textures/landscape/x_n");
    }),
    ("a slot command", |m| {
        let _ = m.set_slot_command(A, 2, SlotCommand::Clear);
    }),
    ("a slot pin", |m| {
        let _ = m.set_slot_lock(A, 2, true);
    }),
    ("a PGPatcher lock", |m| {
        let _ = m.set_pgp_lock(A, 2, true);
    }),
    ("Skip vanilla/CM", |m| m.set_skip_also(A, true)),
    ("the card's Rename", |m| {
        let _ = m.rename_set(A, "landscape/z");
    }),
    ("the name box", |m| {
        let _ = m.set_input_name(A, "textures/landscape/q");
    }),
    ("Rename inputs", |m| {
        rename_inputs(m, &[(ROCK, "landscape/q.png")]);
    }),
    ("Clear input alias", |m| {
        m.clear_input_alias(&[ROCK.to_string()]);
    }),
    ("Rename outputs", |m| {
        let _ = m.set_output_name(A, Some("z"));
    }),
    ("a group", |m| {
        let _ = m.move_to_group(&[A.to_string()], GroupTarget::New("g".into()));
    }),
    ("the order", |m| {
        m.reorder_set(A, 2);
    }),
    ("Mark as intended", |m| {
        let key = IntendedKey {
            code: "X".into(),
            subject: format!("set:{A}"),
            sentence: "s".into(),
        };
        m.mark_intended(key, true, "row");
    }),
    ("Remove from set", |m| {
        let _ = m.remove_member(A, ROCK);
    }),
    ("a drop on the set", |m| {
        m.drop_choice("landscape/rock01_normal.png", A, DropChoice::Move);
    }),
    ("a new set", |m| {
        let _ = m.drop_new_set(ROCK);
    }),
    ("the target record", |m| {
        let map = TxstMap {
            plugin: "a.esp".into(),
            formid: "000800".into(),
            edid: "E".into(),
            slots: [(1, "textures/landscape/z.dds".to_string())].into(),
            base: None,
        };
        let _ = m.map_record(A, map);
    }),
];

#[test]
fn nothing_of_a_set_changes_while_a_swap_waits() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    for (name, edit) in ROUTES {
        let before = texts(&m);
        edit(&mut m);
        assert_ne!(texts(&m), before, "premise: {name} writes when idle");
        idle_long(&mut m);
        m.undo();
        idle_long(&mut m);
    }
    let tried = |m: &mut AppModel| -> Vec<&str> {
        let mut changed = vec![];
        for (name, edit) in ROUTES {
            let (before, steps) = (texts(m), m.history.undo.len());
            edit(m);
            if texts(m) != before {
                changed.push(name);
            }
            while m.history.undo.len() > steps {
                m.undo();
            }
            m.dialog = None;
        }
        changed
    };
    swap_held(&mut m);
    assert_eq!(tried(&mut m), Vec::<&str>::new(), "while the swap waits");
    assert_eq!(wait_reason(&m).as_deref(), Some(WAIT));
}

#[test]
fn what_is_kept_by_file_goes_on_while_a_swap_waits() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    swap_held(&mut m);
    let target = SetTarget::view(&view(&m, B));
    m.select_target(target.clone());
    assert_eq!(m.selection.set_target(), Some(target));
    let before = texts(&m).0;
    m.set_field(LEAF, "mips.levels", json!(4));
    assert_ne!(texts(&m).0, before, "a texture's setting");
    assert_eq!(wait_reason(&m).as_deref(), Some(WAIT), "still waiting");
    m.save().unwrap();
    m.undo();
    assert_eq!(texts(&m).0, before);
    m.undo();
    assert_eq!(level(&m, A), Some(0.5), "the swap is taken back");
}

/// An ordinary plan, with no id change, locks nothing.
#[test]
fn an_ordinary_plan_locks_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.hold_plan_results = true;
    m.set_shader(A, Some(engine::shader::Shader::ComplexMaterial));
    assert!(m.full_plan_pending(), "premise");
    assert_eq!(wait_reason(&m), None);
}

fn fail_the_plan(m: &mut AppModel) {
    m.handle_held(WorkerMsg::Planned {
        generation: m.generation(),
        result: Err(PlanFailure {
            message: "the plan failed".into(),
            exit_code: 2,
        }),
    });
    m.dialog = None;
}

/// However the wait ends, it ends, and then an edit reaches the set its card shows.
#[test]
fn the_wait_always_ends() {
    type End = fn(&mut AppModel);
    let ends: [(&str, End); 5] = [
        ("Undo", |m| m.undo()),
        ("a failed plan", fail_the_plan),
        ("Reload", |m| {
            m.reload_documents();
            land(m);
        }),
        ("a reload of sdc-project.toml", |m| {
            m.save().unwrap();
            m.resolve_external_change(DocKind::Project, false);
            land(m);
        }),
        ("a repaired sdc.toml", |m| {
            m.save().unwrap();
            let p = m.project.as_ref().unwrap().path().to_path_buf();
            let good = std::fs::read(&p).unwrap();
            make_unusable(m);
            m.replan();
            assert!(wait_reason(m).unwrap().contains("sdc.toml"));
            std::fs::write(&p, good).unwrap();
            m.reload_documents();
            land(m);
        }),
    ];
    for (what, end) in ends {
        let d = tempfile::tempdir().unwrap();
        let mut m = a_and_b(d.path());
        swap_held(&mut m);
        assert_eq!(wait_reason(&m).as_deref(), Some(WAIT), "{what}");
        end(&mut m);
        assert_eq!(wait_reason(&m), None, "{what}");
        let rock = shown(&m, ROCK);
        assert_eq!(level(&m, &rock), Some(0.5), "{what}: {rock}");
        assert!(m.delete_set(&rock), "{what}");
        let left = m.sets_doc.as_ref().unwrap().entries();
        assert_eq!(level_in(&left, &rock), None, "{what}");
        let leaf = shown(&m, LEAF);
        assert_eq!(level_in(&left, &leaf), Some(0.25), "{what}: {left:?}");
    }
    // Another project.
    let (d, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut m = a_and_b(d.path());
    let next = a_and_b(other.path()).root.clone().unwrap();
    swap_held(&mut m);
    m.open_folder(next);
    assert_eq!(wait_reason(&m), None, "another project");
}

/// The documents read again can hold either side of the rename, so the sets wait for the plan of what was read.
#[test]
fn a_reload_waits_for_its_own_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    swap_held(&mut m);
    m.save().unwrap();
    m.reload_documents();
    assert_eq!(level(&m, B), Some(0.5), "premise: the rename was saved");
    assert_eq!(shown(&m, ROCK), A, "premise: not landed");
    assert!(!m.delete_set(A));
    land(&mut m);
    assert_eq!(wait_reason(&m), None);
    assert_eq!(level(&m, &shown(&m, ROCK)), Some(0.5));
}

/// A saved rename is read again and its plan fails: the cards still show the ids from before it, so the sets wait for a
/// plan that lands.
#[test]
fn a_failed_plan_after_a_reload_opens_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    swap_held(&mut m);
    m.save().unwrap();
    m.reload_documents();
    fail_the_plan(&mut m);
    assert_eq!(shown(&m, ROCK), A, "premise: not landed");
    let before = texts(&m);
    assert!(!m.delete_set(A));
    assert_eq!(texts(&m), before);
    let why = Some("The plan must run again first.");
    assert_eq!(wait_reason(&m).as_deref(), why);
    land(&mut m);
    assert_eq!(wait_reason(&m), None);
    assert_eq!(level(&m, &shown(&m, ROCK)), Some(0.5));
}

const READ_AGAIN: &str = "The project files were read again. One moment.";

/// A swap that landed and was not saved is thrown away: until the plan of what was read, rock's card has the id of the
/// leaf's settings.
#[test]
fn a_reload_of_a_landed_swap_waits_for_its_own_plan() {
    let reads: [Route; 4] = [
        ("Discard and reload", |m| m.reload_documents()),
        ("sdc.toml", |m| {
            m.resolve_external_change(DocKind::SdcToml, false)
        }),
        ("sdc-project.toml", |m| {
            m.resolve_external_change(DocKind::Project, false)
        }),
        ("a hand edit of sdc.toml", |m| {
            m.save().unwrap();
            let p = m.project.as_ref().unwrap().path().to_path_buf();
            let text = std::fs::read_to_string(&p).unwrap();
            std::fs::write(&p, format!("{text}\n# by hand\n")).unwrap();
            assert!(m.check_sources() > 0, "premise");
        }),
    ];
    for (what, read) in reads {
        for fails in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let mut m = a_and_b(d.path());
            swap_held(&mut m);
            land(&mut m);
            assert_eq!(shown(&m, ROCK), B, "{what}: premise");
            assert_eq!(wait_reason(&m), None, "{what}: premise");
            m.hold_plan_results = true;
            read(&mut m);
            assert_eq!(wait_reason(&m).as_deref(), Some(READ_AGAIN), "{what}");
            if fails {
                fail_the_plan(&mut m);
                let why = Some("The plan must run again first.");
                assert_eq!(wait_reason(&m).as_deref(), why, "{what}");
            }
            let before = texts(&m);
            assert!(!m.delete_set(B), "{what}");
            assert_eq!(texts(&m), before, "{what}");
            land(&mut m);
            assert_eq!(wait_reason(&m), None, "{what}");
            assert!(m.delete_set(&shown(&m, ROCK)), "{what}");
        }
    }
}

/// `a` goes to `b` and `b` to `c`, where another set stands. With no plan the first can't take its new id either: `b`
/// would be on two cards.
#[test]
fn a_failed_chain_never_puts_one_id_on_two_cards() {
    const C: &str = "landscape/c";
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    let at = m.root.clone().unwrap().join("landscape");
    flat_png(&at, "c_g.png", [200, 90, 20]);
    m.replan();
    idle_long(&mut m);
    assert_eq!(shown(&m, "landscape/c_g.png"), C, "premise");
    m.hold_plan_results = true;
    let chain = [(ROCK, "landscape/b.png"), (LEAF, "landscape/c.png")];
    assert!(rename_inputs(&mut m, &chain));
    fail_the_plan(&mut m);
    let mut ids: Vec<String> = views(&m).iter().map(|v| v.id.clone()).collect();
    let all = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), all, "{ids:?}");
    let why = Some("The plan must run again first.");
    assert_eq!(wait_reason(&m).as_deref(), why);
    let before = texts(&m);
    assert!(!m.delete_set(B));
    assert_eq!(texts(&m), before);
    land(&mut m);
    assert_eq!(wait_reason(&m), None);
    assert_eq!((shown(&m, ROCK), shown(&m, LEAF)), (B.into(), C.into()));
    assert_eq!((level(&m, B), level(&m, C)), (Some(0.5), Some(0.25)));
}

/// The plan of a reload can give an id to another set, as a rename does.
#[test]
fn what_holds_a_set_id_goes_when_a_reload_lands() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.select_target(SetTarget::view(&view(&m, A)));
    m.open_rename(RenameMode::Outputs);
    let dialog = m.dialog.take();
    assert!(matches!(dialog, Some(Dialog::Rename(_))), "premise");
    swap_held(&mut m);
    m.dialog = dialog;
    m.save().unwrap();
    m.reload_documents();
    let held = m.ids_epoch;
    land(&mut m);
    assert_eq!(shown(&m, LEAF), A, "premise: the id is another set's");
    assert!(m.dialog.is_none(), "{:?}", m.dialog);
    assert_ne!(m.ids_epoch, held, "Slot commands and the set dialogs");
}

#[test]
fn a_second_rename_waits_for_the_first() {
    const X: &str = "landscape/x";
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.hold_plan_results = true;
    m.rename_set(A, X).unwrap();
    assert_eq!(m.rename_set(B, "landscape/X"), Err(WAIT.to_string()));
    let ids: Vec<String> = {
        let entries = m.sets_doc.as_ref().unwrap().entries();
        entries.iter().map(|e| e.id.clone()).collect()
    };
    assert_eq!(ids, [X, B]);

    // F2 on the texture, twice.
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.hold_plan_results = true;
    assert!(rename_inputs(&mut m, &[(ROCK, "landscape/x.png")]));
    m.click_item(ROCK, false, false);
    m.open_rename(RenameMode::Inputs);
    assert!(m.dialog.is_none(), "F2");
    assert_eq!(m.status_line, WAIT);
    assert!(!rename_inputs(&mut m, &[(ROCK, "landscape/y.png")]));
    land(&mut m);
    assert_eq!(shown(&m, ROCK), X);
    assert_eq!(level(&m, X), Some(0.5));
}

#[test]
fn an_open_dialog_that_holds_a_set_id_goes_when_the_set_is_renamed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.rename_set(A, "landscape/x").unwrap();
    idle_long(&mut m);
    m.select_target(SetTarget::view(&view(&m, "landscape/x")));
    m.open_rename(RenameMode::Outputs);
    assert!(matches!(m.dialog, Some(Dialog::Rename(_))), "premise");
    m.undo();
    idle_long(&mut m);
    assert!(m.dialog.is_none(), "{:?}", m.dialog);
}

/// `my_rock` is made by its normal's name; its diffuse was moved in. The name box reads both under the new name, so the
/// set is the new name's.
#[test]
fn a_set_goes_where_its_own_files_go() {
    for (id, normal) in [("my_rock", "my_rock_n.png"), ("sub/rock", "sub/rock_n.png")] {
        let d = tempfile::tempdir().unwrap();
        let extra = [("rock.png", [120, 90, 60], Subtype::PbrAlbedo)];
        let mut m = no_albedo_pair_at(d.path(), "arch", &extra);
        let root = m.root.clone().unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::copy(root.join("wall_n.png"), root.join(normal)).unwrap();
        m.replan();
        idle_long(&mut m);
        m.decide(normal, Answer::Subtype(Subtype::PbrNormal));
        idle_long(&mut m);
        m.edit_docs("t", None, true, |_, s| {
            s.add_member(id, "rock.png");
            s.set_value(id, "specular_level", Some(json!(0.5)));
            s.set_borrow("leaf", 1, Some(id));
        });
        idle_long(&mut m);
        assert_eq!(shown(&m, "rock.png"), id, "premise");
        m.select_target(SetTarget::view(&view(&m, id)));
        let before = texts(&m);
        m.set_input_name(id, "textures/arch/new").unwrap();
        idle_long(&mut m);
        let v = view(&m, "new");
        assert!(
            ["rock.png", normal]
                .iter()
                .all(|f| v.members.iter().any(|k| k == f)),
            "{id}: {:?}",
            v.members
        );
        assert!(v.missing.is_empty(), "{id}: {:?}", v.missing);
        assert_eq!(level(&m, "new"), Some(0.5), "{id}");
        assert!(entry(&m, id).is_none(), "{id}: the old entry");
        let leaf = entry(&m, "leaf").unwrap();
        assert_eq!(leaf.borrow.get(&1).map(String::as_str), Some("new"), "{id}");
        assert_eq!(m.selection, Selection::Set(v.key), "{id}");
        m.undo();
        idle_long(&mut m);
        assert_eq!(texts(&m), before, "{id}");
        assert_eq!(shown(&m, "rock.png"), id);
    }
}

/// A set keeps its id while one of its own files does, whatever the file moved into it is called.
#[test]
fn a_set_stays_while_one_of_its_own_files_does() {
    type Files = &'static [(&'static str, &'static str)];
    let renames: [Files; 2] = [
        &[("rock.png", "new.png")],
        &[("rock.png", "new.png"), ("my_rock_n.png", "new_n.png")],
    ];
    for files in renames {
        let d = tempfile::tempdir().unwrap();
        let extra = [
            ("rock.png", [120, 90, 60], Subtype::PbrAlbedo),
            ("my_rock_n.png", [128, 128, 255], Subtype::PbrNormal),
            ("my_rock_rmaos.png", [90, 20, 255], Subtype::Rmaos),
        ];
        let mut m = no_albedo_pair_at(d.path(), "arch", &extra);
        m.edit_docs("t", None, true, |_, s| {
            s.add_member("my_rock", "rock.png");
            s.set_value("my_rock", "specular_level", Some(json!(0.5)));
        });
        idle_long(&mut m);
        assert!(rename_inputs(&mut m, files));
        idle_long(&mut m);
        assert_eq!(shown(&m, "my_rock_rmaos.png"), "my_rock", "{files:?}");
        assert_eq!(shown(&m, "rock.png"), "my_rock", "{files:?}");
        assert_eq!(level(&m, "my_rock"), Some(0.5), "{files:?}");
    }
}

/// While a swap waits, a set that borrows from one of the two shows that one's file.
#[test]
fn a_borrowed_slot_shows_its_lenders_file_while_a_swap_waits() {
    use sdc_gui::model::sets::{SlotFill, SlotKind};
    const C: &str = "landscape/c";
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.edit_docs("t", None, true, |_, s| {
        s.create_set(C);
        s.set_borrow(C, 1, Some(A));
    });
    idle_long(&mut m);
    let borrowed = |m: &AppModel| {
        let v = view(m, C);
        let fill = v.slots.get(&SlotKind::Diffuse);
        fill.and_then(SlotFill::item).map(String::from)
    };
    assert_eq!(borrowed(&m).as_deref(), Some(ROCK), "premise");
    swap_held(&mut m);
    assert_eq!(borrowed(&m).as_deref(), Some(ROCK), "waiting");
    land(&mut m);
    assert_eq!(borrowed(&m).as_deref(), Some(ROCK), "landed");
}

/// Each of the two that swap can borrow from the other, also as a link of a longer chain.
#[test]
fn a_swap_with_its_own_lender_keeps_the_borrowed_file() {
    use sdc_gui::model::sets::{SlotFill, SlotKind};
    const NORMAL: &str = "landscape/rock01_normal.png";
    const C: &str = "landscape/c";
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.edit_docs("t", None, true, |p, s| {
        p.set_read_as(NORMAL, Some("landscape/b_n.png"));
        s.set_borrow(A, 2, Some(B));
        s.create_set(C);
        s.set_borrow(C, 2, Some(A));
    });
    idle_long(&mut m);
    m.save().unwrap();
    let normal = |m: &AppModel, id: &str| {
        let v = view(m, id);
        let fill = v.slots.get(&SlotKind::Normal);
        let item = fill.and_then(SlotFill::item).map(String::from);
        (item, v.missing.len())
    };
    let lent = (Some(NORMAL.to_string()), 0);
    assert_eq!(
        (normal(&m, A), normal(&m, C)),
        (lent.clone(), lent.clone()),
        "premise"
    );
    m.hold_plan_results = true;
    let swap = [
        (ROCK, "landscape/b.png"),
        (LEAF, "landscape/a.png"),
        (NORMAL, "landscape/a_n.png"),
    ];
    assert!(rename_inputs(&mut m, &swap));
    assert_eq!(shown(&m, ROCK), A, "premise: not landed");
    assert_eq!(
        (normal(&m, A), normal(&m, C)),
        (lent.clone(), lent.clone()),
        "waiting"
    );
    land(&mut m);
    assert_eq!(
        (normal(&m, B), normal(&m, C)),
        (lent.clone(), lent),
        "landed"
    );
}

/// The engine cuts the suffix before it folds the case, and a sigma folds by where it stands.
#[test]
fn a_final_sigma_names_the_set_as_the_engine_does() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    assert!(rename_inputs(&mut m, &[(ROCK, "landscape/ΟΣ.png")]));
    idle_long(&mut m);
    let id = shown(&m, ROCK);
    assert_eq!(id, "landscape/ος");
    assert_eq!(level(&m, &id), Some(0.5));
    assert!(entry(&m, A).is_none());
}

/// Each id with the Match slot the user chose for it, from `gui.toml`'s keys.
fn saved_slots(m: &AppModel) -> Vec<(String, u8)> {
    let slots = m.settings.match_slots.iter();
    slots
        .map(|(k, n)| (k.rsplit('|').next().unwrap().to_string(), *n))
        .collect()
}

#[test]
fn a_set_that_is_there_keeps_its_own_match_choice() {
    const C: &str = "landscape/c";
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.edit_docs("t", None, true, |_, s| {
        s.create_set(C);
        s.set_value(C, "roughness_scale", Some(json!(0.5)));
    });
    idle_long(&mut m);
    m.set_match_slot(A, 4);
    m.set_match_slot(C, 6);
    m.match_menu.insert(A.into(), 4);
    let both = [(A.to_string(), 4), (C.to_string(), 6)];
    let slot = |m: &AppModel, id: &str| {
        let shown = m.match_menu.get(id).copied();
        shown.unwrap_or_else(|| m.match_slot_start(&view(m, id)))
    };
    assert!(rename_inputs(&mut m, &[(ROCK, "landscape/c.png")]));
    idle_long(&mut m);
    assert_eq!(shown(&m, ROCK), C);
    assert_eq!(slot(&m, C), 6);
    assert_eq!(saved_slots(&m), both);
    m.undo();
    idle_long(&mut m);
    assert_eq!((slot(&m, A), slot(&m, C)), (4, 6));
    assert_eq!(saved_slots(&m), both);
}

/// The choice in `gui.toml` stays with the old id: the project can be left without saving the rename.
#[test]
fn a_rename_copies_the_saved_match_choice() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.set_match_slot(A, 4);
    m.rename_set(A, "landscape/x").unwrap();
    idle_long(&mut m);
    let both = [(A.to_string(), 4), ("landscape/x".to_string(), 4)];
    assert_eq!(saved_slots(&m), both);
    let (root, settings) = (m.root.clone().unwrap(), m.settings.clone());
    let mut m = AppModel::new(settings, None, session());
    m.open_folder(root);
    idle_long(&mut m);
    assert_eq!(m.match_slot_start(&view(&m, A)), 4, "not saved: still a");
}

#[test]
fn clearing_an_alias_copies_the_saved_match_choice() {
    const X: &str = "landscape/x";
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    assert!(rename_inputs(&mut m, &[(ROCK, "landscape/x.png")]));
    idle_long(&mut m);
    assert_eq!(shown(&m, ROCK), X, "premise");
    m.set_match_slot(X, 4);
    assert!(m.clear_input_alias(&[ROCK.to_string()]));
    idle_long(&mut m);
    let id = shown(&m, ROCK);
    assert_ne!(id, X, "premise");
    assert_eq!(m.match_slot_start(&view(&m, &id)), 4);
}

/// Save and close, or Save and open: the rename is in the project files, and its plan never lands here.
#[test]
fn a_save_during_a_rename_copies_the_saved_match_choice() {
    const X: &str = "landscape/x";
    let saves: [Route; 2] = [
        ("Save", |m| m.save().unwrap()),
        ("Overwrite", |m| {
            let p = m.root.clone().unwrap().join("sdc-project.toml");
            let text = std::fs::read_to_string(&p).unwrap();
            std::fs::write(&p, format!("{text}\n# by hand\n")).unwrap();
            assert!(m.save().is_err(), "premise");
            m.resolve_external_change(DocKind::Project, true);
        }),
    ];
    for (what, save) in saves {
        let d = tempfile::tempdir().unwrap();
        let mut m = a_and_b(d.path());
        m.set_match_slot(A, 4);
        m.set_match_slot(B, 6);
        m.hold_plan_results = true;
        m.rename_set(A, X).unwrap();
        save(&mut m);
        let all = [(A, 4), (B, 6), (X, 4)].map(|(id, n)| (id.to_string(), n));
        assert_eq!(saved_slots(&m), all, "{what}");
        let (root, settings) = (m.root.clone().unwrap(), m.settings.clone());
        let mut m = AppModel::new(settings, None, session());
        m.open_folder(root);
        idle_long(&mut m);
        assert_eq!(m.match_slot_start(&view(&m, X)), 4, "{what}");
    }
}

/// The reload does not know which of its ids are another set's now.
#[test]
fn a_reload_ends_the_all_slots_ticks() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.all_slots.insert(A.into());
    swap_held(&mut m);
    m.save().unwrap();
    m.reload_documents();
    land(&mut m);
    assert_eq!(shown(&m, LEAF), A, "premise: the id is another set's");
    assert!(m.all_slots.is_empty(), "{:?}", m.all_slots);
}

/// A set or a borrow that is being dragged is held by set id.
#[test]
fn a_drag_ends_when_the_ids_change() {
    use eframe::egui::{Context, DragAndDrop};
    use sdc_gui::ui::sets_column::{DragBorrow, DragItem, DragSet};
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    swap_held(&mut m);
    land(&mut m);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .build_ui_state(
            |ui, (m, st): &mut (AppModel, sdc_gui::ui::State)| sdc_gui::ui::draw_with(ui, m, st),
            (m, sdc_gui::ui::State::default()),
        );
    h.run();
    let held = |ctx: &Context| {
        [
            DragAndDrop::has_payload_of_type::<DragSet>(ctx),
            DragAndDrop::has_payload_of_type::<DragBorrow>(ctx),
            DragAndDrop::has_payload_of_type::<DragItem>(ctx),
        ]
    };
    let borrow = DragBorrow {
        item: LEAF.into(),
        from: B.into(),
    };
    for (undo, left) in [(false, true), (true, false)] {
        for kind in 0..3 {
            let ctx = h.ctx.clone();
            match kind {
                0 => DragAndDrop::set_payload(&ctx, DragSet(A.into())),
                1 => DragAndDrop::set_payload(&ctx, borrow.clone()),
                _ => DragAndDrop::set_payload(&ctx, DragItem(ROCK.into())),
            }
            h.run();
            let m = &mut h.state_mut().0;
            if undo && kind % 2 == 0 {
                m.undo();
            } else if undo {
                m.redo();
            }
            m.replan();
            idle_long(m);
            h.run();
            let mut want = [false; 3];
            want[kind] = left || kind == 2;
            assert_eq!(held(&h.ctx), want, "undo {undo}, payload {kind}");
        }
    }
}

#[test]
fn a_reload_drops_the_swap_it_discards() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.match_menu = [(A.to_string(), 4), (B.to_string(), 6)].into();
    m.select_target(SetTarget::view(&view(&m, A)));
    let (selection, menus) = (m.selection.clone(), m.match_menu.clone());
    swap_held(&mut m);
    m.reload_documents();
    land(&mut m);
    assert_eq!(shown(&m, ROCK), A, "premise: the saved names");
    assert_eq!(m.selection, selection);
    assert_eq!(m.match_menu, menus);
}

/// **Export set** names a set by its key: off while the set waits for its new one, and moved along by a rename.
#[test]
fn export_set_follows_the_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    let key = view(&m, A).key;
    swap_held(&mut m);
    m.export_sets([key.clone()].into(), "Export set landscape/a".into());
    assert!(m.export_scope().is_none() && m.review.is_none());
    assert_eq!(m.status_line, WAIT);
    m.undo();
    land(&mut m);
    m.export_sets([key.clone()].into(), "Export set landscape/a".into());
    let scope = |m: &AppModel| m.export_scope().map(|s| s.keys.clone());
    assert_eq!(scope(&m), Some([key].into()), "premise: Review is open");
    m.rename_set(A, "landscape/x").unwrap();
    idle_long(&mut m);
    let key = view(&m, "landscape/x").key;
    assert_eq!(scope(&m), Some([key].into()));
    let label = m.export_scope().map(|s| s.label.clone());
    assert_eq!(label.as_deref(), Some("Export set landscape/x"));
}

fn own_levels(m: &AppModel, what: &str) {
    let of = |file| level(m, &shown(m, file));
    assert_eq!((of(ROCK), of(LEAF)), (Some(0.5), Some(0.25)), "{what}");
}

/// The project as the files on disk have it.
fn reopened(m: &AppModel) -> AppModel {
    let mut again = AppModel::new(m.settings.clone(), None, session());
    again.open_folder(m.root.clone().unwrap());
    idle_long(&mut again);
    again
}

fn by_hand(at: &Path) {
    let text = std::fs::read_to_string(at).unwrap();
    std::fs::write(at, format!("{text}\n# by hand\n")).unwrap();
}

/// A change from outside in one of the two files stops the save of a rename before it writes the other, and no answer
/// gives a set the settings of another.
#[test]
fn a_save_conflict_never_gives_a_set_the_settings_of_another() {
    let states: [Route; 5] = [
        ("not landed", swap_held),
        ("renamed again", |m| {
            swap_held(m);
            land(m);
            assert!(rename_inputs(m, &[(ROCK, "landscape/x.png")]));
            idle_long(m);
        }),
        ("landed", |m| {
            swap_held(m);
            land(m);
        }),
        ("saved and taken back", |m| {
            swap_held(m);
            land(m);
            m.save().unwrap();
            m.undo();
            idle_long(m);
        }),
        ("taken back and redone", |m| {
            swap_held(m);
            land(m);
            m.undo();
            idle_long(m);
            m.redo();
            idle_long(m);
        }),
    ];
    for (state, make) in states {
        for which in [DocKind::SdcToml, DocKind::Project] {
            for overwrite in [false, true] {
                let what = format!("{state}, {which:?}, overwrite {overwrite}");
                let d = tempfile::tempdir().unwrap();
                let mut m = a_and_b(d.path());
                make(&mut m);
                let root = m.root.clone().unwrap();
                by_hand(&root.join(which.file()));
                let files = [DocKind::SdcToml, DocKind::Project].map(|k| root.join(k.file()));
                let read = || files.clone().map(|f| std::fs::read_to_string(f).unwrap());
                let disk = read();
                assert!(m.save().is_err(), "{what}");
                assert_eq!(m.dialog, Some(Dialog::RenameConflict), "{what}");
                assert_eq!(read(), disk, "{what}: nothing is written");
                answer(&mut m, overwrite);
                land(&mut m);
                own_levels(&m, &what);
                if overwrite {
                    own_levels(&reopened(&m), &format!("{what}: on disk"));
                }
                m.save().unwrap();
                own_levels(&reopened(&m), &format!("{what}: saved"));
            }
        }
    }
}

/// With a change in both files too it is one question, and its answer is for both.
#[test]
fn a_rename_asks_once_for_both_files() {
    for overwrite in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = a_and_b(d.path());
        swap_held(&mut m);
        land(&mut m);
        let root = m.root.clone().unwrap();
        by_hand(&root.join(DocKind::SdcToml.file()));
        by_hand(&root.join(DocKind::Project.file()));
        let before = on_disk(&m);
        assert!(m.save().is_err());
        assert_eq!(m.dialog, Some(Dialog::RenameConflict));
        assert_eq!(on_disk(&m), before, "nothing is written");
        answer(&mut m, overwrite);
        assert!(m.dialog.is_none(), "{overwrite}: {:?}", m.dialog);
        assert!(!m.is_dirty(), "{overwrite}");
        let kept = on_disk(&m).map(|t| t.contains("# by hand"));
        assert_eq!(kept, [!overwrite; 2]);
        land(&mut m);
        own_levels(&m, "answered");
        own_levels(&reopened(&m), "on disk");
    }
}

/// Without a rename each file has its own question, and Overwrite writes that file alone: a save has written `sdc.toml`
/// by then, and a preference never does.
#[test]
fn an_overwrite_writes_the_other_file_only_for_a_save() {
    for by_save in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = a_and_b(d.path());
        m.set_field(LEAF, "mips.kaiser_width", json!(6));
        idle_long(&mut m);
        let root = m.root.clone().unwrap();
        by_hand(&root.join(DocKind::Project.file()));
        if by_save {
            m.set_json_value(A, "specular_level", Some(json!(0.75)));
            idle_long(&mut m);
            assert!(m.save().is_err(), "premise");
        } else {
            m.set_export_without_review(true);
        }
        assert_eq!(m.dialog, Some(Dialog::ExternalChange(DocKind::Project)));
        m.resolve_external_change(DocKind::Project, true);
        let toml = std::fs::read_to_string(root.join(DocKind::SdcToml.file())).unwrap();
        assert_eq!(toml.contains("kaiser_width"), by_save, "{toml}");
    }
}

/// Answers the open question about a project file that changed outside.
fn answer(m: &mut AppModel, overwrite: bool) {
    match m.dialog.clone() {
        Some(Dialog::ExternalChange(which)) => m.resolve_external_change(which, overwrite),
        Some(Dialog::RenameConflict) => m.resolve_rename_conflict(overwrite),
        other => panic!("no question: {other:?}"),
    }
}

fn on_disk(m: &AppModel) -> [String; 2] {
    let root = m.root.clone().unwrap();
    [DocKind::SdcToml, DocKind::Project]
        .map(|k| std::fs::read_to_string(root.join(k.file())).unwrap())
}

/// The same swap made in two windows is one swap, whatever the second one answers.
#[test]
fn a_swap_another_window_has_saved_is_not_made_twice() {
    for overwrite in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut first = a_and_b(d.path());
        let mut second = reopened(&first);
        for m in [&mut first, &mut second] {
            swap_held(m);
            land(m);
        }
        first.save().unwrap();
        assert!(second.save().is_err(), "premise");
        answer(&mut second, overwrite);
        assert!(second.dialog.is_none(), "{:?}", second.dialog);
        land(&mut second);
        own_levels(&second, &format!("overwrite {overwrite}"));
        second.save().unwrap();
        own_levels(&reopened(&second), &format!("overwrite {overwrite}: saved"));
    }
}

/// A preference writes `sdc-project.toml` and nothing else, whatever waits in `sdc.toml`.
#[test]
fn a_preference_never_writes_the_other_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.save().unwrap();
    assert!(rename_inputs(&mut m, &[(ROCK, "landscape/x.png")]));
    m.set_field(LEAF, "mips.kaiser_width", json!(6));
    idle_long(&mut m);
    assert!(
        !m.sets_doc.as_ref().unwrap().is_dirty(),
        "premise: no entry has the id"
    );
    by_hand(&m.root.clone().unwrap().join(DocKind::Project.file()));
    let [toml, _] = on_disk(&m);
    m.set_export_without_review(true);
    answer(&mut m, true);
    let [now, sets] = on_disk(&m);
    assert_eq!(now, toml);
    assert!(sets.contains("export_without_review = true"), "{sets}");
    assert!(m.dialog.is_none(), "{:?}", m.dialog);
}

/// With both files changed outside a preference is still written: it asks about its own file alone.
#[test]
fn a_preference_is_written_when_both_files_changed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    m.set_field(LEAF, "mips.kaiser_width", json!(6));
    idle_long(&mut m);
    let root = m.root.clone().unwrap();
    by_hand(&root.join(DocKind::SdcToml.file()));
    by_hand(&root.join(DocKind::Project.file()));
    let [toml, _] = on_disk(&m);
    m.set_export_without_review(true);
    while m.dialog.is_some() {
        answer(&mut m, true);
    }
    let [now, sets] = on_disk(&m);
    assert!(sets.contains("export_without_review = true"), "{sets}");
    assert_eq!(now, toml, "the texture edit waits for Save");
}

/// Where one of the two files can't be written, a rename writes neither.
#[test]
fn a_rename_writes_both_files_or_none() {
    for changed in [None, Some(DocKind::SdcToml), Some(DocKind::Project)] {
        for locked in [DocKind::SdcToml, DocKind::Project] {
            let what = format!("{changed:?} changed, {locked:?} read-only");
            let d = tempfile::tempdir().unwrap();
            let mut m = a_and_b(d.path());
            swap_held(&mut m);
            land(&mut m);
            let root = m.root.clone().unwrap();
            if let Some(changed) = changed {
                by_hand(&root.join(changed.file()));
                assert!(m.save().is_err(), "{what}");
            }
            let before = on_disk(&m);
            let flagged = root.join(locked.file());
            let was = std::fs::metadata(&flagged).unwrap().permissions();
            let mut read_only = was.clone();
            read_only.set_readonly(true);
            std::fs::set_permissions(&flagged, read_only).unwrap();
            match changed {
                Some(_) => answer(&mut m, true),
                None => assert!(m.save().is_err(), "{what}"),
            }
            let after = on_disk(&m);
            std::fs::set_permissions(&flagged, was).unwrap();
            assert_eq!(after, before, "{what}");
            if changed.is_some() {
                assert!(m.save().is_err(), "{what}: the change is still there");
                answer(&mut m, true);
            } else {
                m.save().unwrap_or_else(|e| panic!("{what}: {e}"));
            }
            assert!(!m.is_dirty(), "{what}");
            own_levels(&reopened(&m), &what);
        }
    }
}

/// Reload means the files as they are: a crash recovery of one of them, still newer than its file, doesn't come back with
/// names or ids of its own.
#[test]
fn a_reload_of_both_files_brings_back_no_crash_edits() {
    for changed in [DocKind::SdcToml, DocKind::Project] {
        let what = format!("{changed:?}");
        let d = tempfile::tempdir().unwrap();
        let mut m = a_and_b(d.path());
        swap_held(&mut m);
        land(&mut m);
        for (file, text) in m.recovery_snapshot() {
            sdc_gui::crash_log::write_recovery_one(&file, &text).expect("written");
        }
        let mut again = reopened(&m);
        assert!(again.unsaved(), "{what}, premise: restored");
        own_levels(&again, &format!("{what}, premise"));
        by_hand(&again.root.clone().unwrap().join(changed.file()));
        assert!(again.save().is_err(), "{what}");
        assert_eq!(again.dialog, Some(Dialog::RenameConflict), "{what}");
        answer(&mut again, false);
        land(&mut again);
        own_levels(&again, &what);
        assert!(!again.unsaved(), "{what}");
    }
}

/// A rename is in both files too where only a mark or an **Also export** opt-out names the set.
#[test]
fn a_rename_that_moves_a_mark_or_an_opt_out_is_in_both_files() {
    let rows: [Route; 2] = [
        ("a mark", |m| {
            let key = IntendedKey {
                code: "X".into(),
                subject: "set:landscape/rock01".into(),
                sentence: "s".into(),
            };
            m.mark_intended(key, true, "row");
            m.save().unwrap();
            assert!(rename_inputs(m, &[(ROCK, "landscape/x.png")]));
        }),
        ("an opt-out", |m| {
            m.set_skip_also("landscape/rock01", true);
            m.save().unwrap();
            m.rename_set("landscape/rock01", "landscape/x").unwrap();
        }),
    ];
    let mut apart = vec![];
    for (what, rename) in rows {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        rename(&mut m);
        idle_long(&mut m);
        let dirty = |m: &AppModel| {
            m.project.as_ref().unwrap().is_dirty() && m.sets_doc.as_ref().unwrap().is_dirty()
        };
        assert!(dirty(&m), "{what}, premise: it is in both");
        by_hand(&m.root.clone().unwrap().join(DocKind::Project.file()));
        assert!(m.save().is_err(), "{what}");
        if m.dialog != Some(Dialog::RenameConflict) || !dirty(&m) {
            apart.push(format!("{what}: {:?}", m.dialog));
        }
    }
    assert!(apart.is_empty(), "{apart:?}");
}

/// I1: a packed map's key follows its sources' names, so after a swap the other set's pack has this one's.
#[test]
fn a_set_looked_up_again_after_a_swap_of_packed_sets_is_found_by_its_files() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("textures/landscape");
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["leaf_roughness.png", "leaf_ao.png"] {
        flat_png(&dir, name, [90, 90, 90]);
    }
    let mut m = a_and_b(d.path());
    // Each whole set read under `a` or `b`, so that its pack is named after it.
    let read_as = |m: &mut AppModel, rock: &str, leaf: &str| {
        let mut to = vec![];
        for (stem, name) in [("rock01", rock), ("leaf", leaf)] {
            for tail in ["", "_roughness", "_ao"] {
                to.push((
                    format!("landscape/{stem}{tail}.png"),
                    format!("landscape/{name}{tail}.png"),
                ));
            }
        }
        let pairs: Vec<(&str, &str)> = to.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert!(rename_inputs(m, &pairs));
        idle_long(m);
    };
    read_as(&mut m, "a", "b");
    let files = view(&m, A).members.clone();
    assert!(
        files.len() > 3,
        "premise: three files and their pack: {files:?}"
    );
    read_as(&mut m, "b", "a");
    assert_eq!(shown(&m, ROCK), B, "premise: the ids swapped");
    let held = |id: &str| view(&m, id).members.iter().any(|k| files.contains(k));
    assert!(
        held(A) && held(B),
        "premise: the new pack of a has the old key: {files:?} / {:?} / {:?}",
        view(&m, A).members,
        view(&m, B).members
    );
    let target = m.set_again(A, &files).unwrap();
    let all = views(&m);
    let found = all.iter().find(|v| target.matches(v)).unwrap();
    assert!(found.members.iter().any(|k| k == ROCK), "{}", found.id);
}

#[test]
fn a_set_looked_up_again_after_a_swap_is_found_by_its_files() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_and_b(d.path());
    let files = view(&m, A).members.clone();
    swap_held(&mut m);
    land(&mut m);
    assert_eq!(shown(&m, ROCK), B, "premise: the ids swapped");
    let target = m.set_again(A, &files).unwrap();
    let all = views(&m);
    let found = all.iter().find(|v| target.matches(v)).unwrap();
    assert!(found.members.iter().any(|k| k == ROCK), "{}", found.id);
    // With no files to go by, the id.
    let target = m.set_again(A, &[]).unwrap();
    assert!(target.matches(&view(&m, A)));
}

/// What another window writes to `sdc-project.toml` alone.
fn another_window(m: &AppModel, id: &str, level: f64) {
    let mut s = SetsDoc::open(m.root.as_ref().unwrap());
    s.set_value(id, "specular_level", Some(json!(level)));
    s.save(true).unwrap();
}

/// A rename that is no Undo step any more: the crash restore brought the new input name back, or the sets alone were
/// reloaded after it. Another window then gives the set settings under its old id, so the save has to ask about both files.
#[test]
fn a_rename_without_an_undo_step_still_asks_about_both_files() {
    for restored in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let files = ["a/rock.png", "a/rock_ao.png", "a/wall.png"];
        let mut m = support::textures_fixture(d.path(), &files, "");
        assert!(rename_inputs(
            &mut m,
            &[
                ("a/rock.png", "a/stone.png"),
                ("a/rock_ao.png", "a/stone_ao.png")
            ]
        ));
        idle_long(&mut m);
        assert!(
            !m.sets_doc.as_ref().unwrap().is_dirty(),
            "premise: sdc.toml alone"
        );
        if restored {
            for (file, text) in m.recovery_snapshot() {
                sdc_gui::crash_log::write_recovery_one(&file, &text).expect("written");
            }
            m = reopened(&m);
        }
        another_window(&m, "a/rock", 0.5);
        if !restored {
            m.resolve_external_change(DocKind::Project, false);
            idle_long(&mut m);
            another_window(&m, "a/rock", 0.25);
        }
        assert!(m.unsaved(), "{restored}, premise");
        assert!(m.save().is_err(), "{restored}");
        assert_eq!(m.dialog, Some(Dialog::RenameConflict), "{restored}");
        let expected = m.sets_doc.as_ref().unwrap().text();
        m.resolve_rename_conflict(true);
        assert!(m.dialog.is_none(), "{:?}", m.dialog);
        let [project, sets] = on_disk(&m);
        assert!(project.contains("a/stone.png"), "{project}");
        assert_eq!(sets.replace("\r\n", "\n"), expected);
        assert!(!m.sets_doc.as_ref().unwrap().changed_on_disk());
        m.set_json_value("a/stone", "specular_level", Some(json!(0.75)));
        idle_long(&mut m);
        m.save().unwrap();
        assert!(m.dialog.is_none());
        assert!(on_disk(&m)[1].contains("0.75"));
    }
}

#[test]
fn a_restored_rename_that_merges_two_sets_protects_the_displaced_id() {
    let d = tempfile::tempdir().unwrap();
    let files = ["a/rock.png", "a/wall_ao.png"];
    let mut m = support::textures_fixture(d.path(), &files, "");
    assert!(rename_inputs(&mut m, &[("a/wall_ao.png", "a/rock_ao.png")]));
    idle_long(&mut m);
    for (file, text) in m.recovery_snapshot() {
        sdc_gui::crash_log::write_recovery_one(&file, &text).expect("written");
    }
    let mut m = reopened(&m);
    another_window(&m, "a/wall", 0.5);
    assert!(m.unsaved(), "premise");

    assert!(m.save().is_err());
    assert_eq!(m.dialog, Some(Dialog::RenameConflict));
}

fn restored_split(dir: &Path, planned: bool) {
    let mut m = support::textures_fixture(dir, &["a/rock.png", "a/rock_ao.png"], "");
    assert!(rename_inputs(&mut m, &[("a/rock.png", "a/stone.png")]));
    idle_long(&mut m);
    for (file, text) in m.recovery_snapshot() {
        sdc_gui::crash_log::write_recovery_one(&file, &text).unwrap();
    }
    let mut again = AppModel::new(m.settings.clone(), None, session());
    again.open_folder(m.root.clone().unwrap());
    if planned {
        idle_long(&mut again);
    } else {
        // The worker can finish at any time. Keep the saving side on a fresh session until it has asked.
        again.session = Some(session());
    }
    another_window(&again, "a/rock", 0.5);
    let path = again.project.as_ref().unwrap().path().to_owned();
    let before = std::fs::read(&path).ok();
    assert!(again.unsaved());
    assert!(again.save().is_err());
    assert_eq!(again.dialog, Some(Dialog::RenameConflict));
    assert_eq!(std::fs::read(path).ok(), before);
}

#[test]
fn a_restored_split_protects_the_saved_id() {
    restored_split(tempfile::tempdir().unwrap().path(), true);
}

#[test]
fn a_restored_split_asks_before_the_first_plan() {
    restored_split(tempfile::tempdir().unwrap().path(), false);
}
