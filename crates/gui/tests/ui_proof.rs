//! The UI driver's own tests, on tiny UIs. The journeys that drive the real app live in `ui_proof/<feature>.rs`.

mod app_harness;
#[path = "ui_drive/checks.rs"]
mod checks;
#[path = "ui_drive/fixtures.rs"]
mod fixtures;
#[path = "ui_drive/frame.rs"]
mod frame;
#[allow(
    dead_code,
    reason = "this test never reads the doc-shot manifest's shot and exempt lists, the render adapter and fonts, or `Manifest::png`; the doc_shots test does"
)]
#[path = "doc_shots/manifest.rs"]
mod manifest;
#[path = "ui_drive/oracles.rs"]
mod oracles;
#[path = "ui_drive/state.rs"]
mod state;
#[path = "ui_drive/steps.rs"]
mod steps;
mod support;

use checks::{run_checks, Finding};
use eframe::egui::{self, vec2, Key, Modifiers};
use egui_kittest::Harness;
use frame::{snapshot, tree_text};
use sdc_gui::model::sets;
use steps::{find, parse_key, parse_script, ui_step, Step, Target};

/// A test that replays a step script on a fixture; see `run_journey`.
macro_rules! journey {
    ($name:ident, $fixture:literal, [$($step:literal),* $(,)?]) => {
        #[test]
        fn $name() {
            crate::run_journey($fixture, &[$($step),*]);
        }
    };
}

#[path = "ui_proof/archives.rs"]
mod archives;
#[path = "ui_proof/invariants.rs"]
mod invariants;
#[path = "ui_proof/screens.rs"]
mod screens;
#[path = "ui_proof/sets_column.rs"]
mod sets_column;
#[path = "ui_proof/sets_column_hp.rs"]
mod sets_column_hp;
#[path = "ui_proof/sets_column_pins.rs"]
mod sets_column_pins;

/// Replays `lines` on `fixture` without wgpu; panics "step N `<line>`: <error>" at the first failing step.
pub fn run_journey(fixture: &str, lines: &[&str]) {
    replay(fixture, lines);
}

/// Replays `lines` like `run_journey` and returns the harness (and its temp dir) for further checks. Keep the
/// `TempDir` alive as long as the harness: dropping it deletes the project folder the app reads.
pub fn replay(fixture: &str, lines: &[&str]) -> (tempfile::TempDir, app_harness::H) {
    replay_with(fixture, |_| {}, lines)
}

/// `replay`, with `before` run once the fixture has opened and before the first line.
pub fn replay_with(
    fixture: &str,
    before: impl FnOnce(&mut app_harness::H),
    lines: &[&str],
) -> (tempfile::TempDir, app_harness::H) {
    replay_mid(fixture, before, lines, |_| {}, &[])
}

/// `replay_with`, then `mid` between `first` and `rest` (a change the first lines' clicks must not see).
pub fn replay_mid(
    fixture: &str,
    before: impl FnOnce(&mut app_harness::H),
    first: &[&str],
    mid: impl FnOnce(&mut app_harness::H),
    rest: &[&str],
) -> (tempfile::TempDir, app_harness::H) {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let (mut h, run) = fixtures::start(fixture, d.path(), false).unwrap();
    before(&mut h);
    play(&mut h, &run, first, 0);
    mid(&mut h);
    play(&mut h, &run, rest, first.len());
    (d, h)
}

/// Runs `lines`, numbering steps from `done + 1` (the lines already played).
pub(crate) fn play(h: &mut app_harness::H, run: &fixtures::Run, lines: &[&str], done: usize) {
    let script = parse_script(&lines.join("\n")).unwrap();
    for (i, (line, step)) in script.iter().enumerate() {
        let n = done + i + 1;
        match fixtures::app_step(h, run, step) {
            Err(e) => panic!("step {n} `{line}`: {e}"),
            // A journey's check must decide: a note is a check that proved nothing.
            Ok(Some(note)) if matches!(step, Step::Check { .. }) => {
                panic!("step {n} `{line}`: check did not decide: {note}")
            }
            Ok(_) => {}
        }
    }
}

/// `%APPDATA%` and `%LOCALAPPDATA%` in a temp dir for the whole process (its `appdata` folder); every test that starts
/// the app calls this. Returns that temp dir: the walk's screens make their project folders in it, beside `appdata`.
fn app_data() -> &'static std::path::Path {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let d = tempfile::tempdir().unwrap();
        app_harness::redirect_app_data(d.path());
        d
    })
    .path()
}

#[test]
fn close_with_only_a_focused_json_name_neither_prompts_nor_writes() {
    use egui_kittest::kittest::{NodeT, Queryable};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.save().unwrap();
    m.open_json_editor();
    let roots = [("project", d.path().to_owned())];
    let before = invariants::tree_of(&roots).unwrap();
    let mut h = app_harness::plain_harness_no_mo2(m);
    h.run_steps(3);
    let role = egui::accesskit::Role::TextInput;
    h.get_by_role_and_label(role, "JSON file name").click();
    h.run_steps(2);
    h.event(egui::Event::Text("my-pack".into()));
    h.run_steps(2);
    let field = h.get_by_role_and_label(role, "JSON file name");
    assert!(field.is_focused());
    assert_eq!(field.accesskit_node().value().as_deref(), Some("my-pack"));
    assert_eq!(h.state().model.sets_doc.as_ref().unwrap().json_name(), None);
    close_event(&mut h);
    h.run_steps(3);
    assert_eq!(
        h.state().model.dialog,
        None,
        "a field draft alone lets close proceed"
    );
    assert_eq!(h.state().model.sets_doc.as_ref().unwrap().json_name(), None);
    assert_eq!(invariants::tree_of(&roots).unwrap(), before);
}

fn close_event(h: &mut app_harness::H) {
    h.input_mut()
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
}

/// L29 replaced the older rule of 3c-94 (a close leaves the path being typed uncommitted): the close now commits it
/// first. What 3c-94 protected still holds: nothing is written at a draft that can't be saved or over the blocker,
/// no write starts while a question stands, and the window never goes with the edit unasked.
#[test]
fn a_close_commits_a_focused_mesh_slot_once_and_asks_before_losing_it() {
    close_with_mesh_slot_draft(false, "Keep open");
    close_with_mesh_slot_draft(false, "Close without saving");
    close_with_mesh_slot_draft(true, "Cancel");
    close_with_mesh_slot_draft(true, "Save");
    close_with_mesh_slot_draft(true, "Don't save");
}

/// Whether the window may close: the harness draws only, so eframe's own pass is run here.
fn closes(h: &mut app_harness::H) -> bool {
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

/// Every file below `dir` that holds the typed path.
fn holding_typed(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(holding_typed(&p));
        } else if std::fs::read(&p).is_ok_and(|b| b.windows(9).any(|w| w == b"typed.dds")) {
            out.push(p);
        }
    }
    out
}

fn close_with_mesh_slot_draft(project_dirty: bool, answer: &str) {
    use egui_kittest::kittest::{NodeT, Queryable};
    use sdc_gui::model::meshes::nif_edit::{NifEdit, Selection};
    use sdc_gui::model::Dialog;
    let app = app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.save().unwrap();
    if project_dirty {
        m.set_json_name("unsaved");
    }
    let mut h = app_harness::plain_harness_no_mo2(m);
    h.run_steps(3);
    let blocker = d.path().join("not-a-directory");
    std::fs::write(&blocker, b"keep").unwrap();
    let path = d.path().join("slot-edit.toml");
    let copy = modscan::store::PathCopy {
        copy_id: 1,
        origin: "A".into(),
        kind: modscan::store::KIND_MOD,
        root: d.path().display().to_string(),
        priority: 1,
        derived: false,
    };
    let open = || {
        NifEdit::open(
            include_bytes!("../../nif/tests/fixtures/TestNifFile_Skinned_SE.nif").to_vec(),
            copy.clone(),
            "meshes/x.nif",
            None,
            None,
            Some(&path),
        )
        .unwrap()
    };
    let mut edit = open();
    let shape = edit
        .model
        .shapes
        .iter()
        .find(|s| {
            s.shader
                .is_some_and(|b| edit.model.lighting.contains_key(&b))
        })
        .unwrap();
    edit.selection = Selection::Shape(shape.block);
    edit.draft_path = blocker.join("slot-edit.toml");
    h.state_mut().meshes.edit = Some(edit);
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(3);
    let slot = "Diffuse path (slot 1)";
    let field = h.get_by_role_and_label(egui::accesskit::Role::TextInput, slot);
    field.focus();
    h.run_steps(1);
    h.event(egui::Event::Text("typed.dds".into()));
    h.run_steps(2);
    assert!(!path.exists());

    let case = format!("{project_dirty} {answer}");
    let ops = |h: &app_harness::H| h.state().meshes.edit.as_ref().unwrap().doc.ops.len();
    let typed_is_the_one_op = |h: &app_harness::H| {
        let ops = h.state().meshes.edit.as_ref().unwrap().doc.ops();
        assert!(
            matches!(&ops[..], [nif::edit::Op::SetTexturePath { path, .. }] if path.contains("typed.dds")),
            "{case}: {ops:?}"
        );
    };
    let untouched = || {
        assert!(!path.exists(), "{case}: written at the draft's path");
        assert_eq!(std::fs::read(&blocker).unwrap(), b"keep", "{case}");
    };
    // The first close takes the text, before anything is asked; the one it sends again asks.
    assert!(!closes(&mut h), "{case}");
    assert_eq!(h.state().model.dialog, None, "{case}");
    h.run_steps(4);
    typed_is_the_one_op(&h);
    assert!(!closes(&mut h), "{case}: never closed unasked");
    h.run_steps(4);
    typed_is_the_one_op(&h);
    untouched();
    let nif_question =
        |h: &app_harness::H| matches!(h.state().model.dialog, Some(Dialog::NifUnsaved { .. }));
    let click = |h: &mut app_harness::H, label: &str| {
        // The header has a Save too: the question's is the lower one.
        h.query_all_by_label(label)
            .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
            .unwrap_or_else(|| panic!("no button {label}"))
            .click();
        h.run_steps(5);
    };
    if project_dirty {
        // The project's question comes first, the NIF's after its answer.
        assert_eq!(h.state().model.dialog, Some(Dialog::CloseUnsaved), "{case}");
        click(&mut h, answer);
        if answer != "Cancel" {
            assert!(!closes(&mut h), "{case}: the NIF edit is still asked about");
            h.run_steps(4);
            assert!(nif_question(&h), "{case}: {:?}", h.state().model.dialog);
        }
    } else {
        assert!(nif_question(&h), "{case}: {:?}", h.state().model.dialog);
    }
    typed_is_the_one_op(&h);
    untouched();
    if answer == "Close without saving" || answer == "Don't save" {
        // "Don't save" is about the project: the NIF edit goes only on its own question's button.
        if project_dirty {
            click(&mut h, "Close without saving");
        } else {
            click(&mut h, answer);
        }
        assert!(closes(&mut h), "{case}");
        eframe::App::on_exit(&mut *h.state_mut());
        untouched();
        assert_eq!(
            holding_typed(app),
            Vec::<std::path::PathBuf>::new(),
            "{case}"
        );
        assert!(open().doc.ops.is_empty(), "{case}: back after a reopen");
    } else {
        if answer != "Cancel" {
            click(&mut h, "Keep open");
        }
        assert_eq!(h.state().model.dialog, None, "{case}");
        let field = h.get_by_role_and_label(egui::accesskit::Role::TextInput, slot);
        assert!(
            field
                .accesskit_node()
                .value()
                .unwrap()
                .contains("typed.dds"),
            "{case}"
        );
        assert_eq!(ops(&h), 1, "{case}");
        typed_is_the_one_op(&h);
        untouched();
    }
}
#[test]
fn popped_json_show_opens_the_second_borrower_from_meshes() {
    use egui_kittest::kittest::Queryable;
    use sdc_gui::model::{pbr_export::written_json_entries, CentreTab, Selection};
    use sdc_gui::ui::{header, json_editor::WINDOW_TITLE};

    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::key_less_json_sets(d.path());
    let id = "landscape/other";
    let entries = written_json_entries(&m);
    let at = entries
        .iter()
        .position(|(v, _)| v.key.is_empty() && v.id == id)
        .unwrap();
    m.expand("landscape/rock01.png");
    m.open_json_editor();
    let mut h = app_harness::plain_harness_no_mo2(m);
    h.run_steps(4);
    h.get_by_label(&format!("Pop out {WINDOW_TITLE}")).click();
    h.run_steps(4);
    assert!(h.state().model.json_editor_popped);
    header::set_meshes_view(&h.ctx, true);
    h.run_steps(4);
    assert!(header::meshes_view_active(&h.ctx));
    assert!(!h.state().model.reveal_centre);
    assert_eq!(
        h.state().model.expanded.as_deref(),
        Some("landscape/rock01.png")
    );
    h.get_by_label(&format!("Dock {WINDOW_TITLE}"));
    assert_eq!(h.query_all_by_label("Show").count(), entries.len());
    h.query_all_by_label("Show").nth(at).unwrap().scroll_to_me();
    h.run_steps(4);
    h.query_all_by_label("Show").nth(at).unwrap().click();
    h.run_steps(4);
    assert_eq!(h.state().model.selection, Selection::SetId(id.into()));
    assert!(h.state().model.expanded.is_none());
    assert!(
        !header::meshes_view_active(&h.ctx),
        "Show must reveal the main Textures view"
    );
    assert_eq!(h.state().model.centre_front(), CentreTab::Selection);
    assert!(h.state().model.json_editor_open && h.state().model.json_editor_popped);
    h.get_by_label(&format!("Close {WINDOW_TITLE}")).click();
    h.run_steps(4);
    let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
    assert!(h
        .query_all_by_label(id)
        .any(|n| centre.contains(n.rect().center())));
    // Preview is on from the texture's picture: the set shows on its mesh, which has no tabs.
    let up = |h: &app_harness::H, l| h.query_by_label(l).is_some();
    assert!(
        up(&h, sdc_gui::model::viewport3d::FRAME_LABEL)
            || up(&h, sdc_gui::ui::set_preview::PREPARING)
    );
    h.state_mut().model.set_preview_on(false);
    h.run_steps(4);
    h.get_by_label("Also export").scroll_to_me();
    h.run_steps(4);
    assert!(centre.contains(h.get_by_label("Also export").rect().center()));
}

#[test]
fn fix_path_from_meshes_focuses_the_main_rename_with_json_popped() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    use sdc_gui::model::{CentreTab, Selection};
    use sdc_gui::ui::{header, json_editor::WINDOW_TITLE};

    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::key_less_json_sets(d.path());
    let id = "landscape/other";
    let bad = r"..\name";
    m.set_json_value(id, "rename", Some(serde_json::json!(bad)));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.open_problems(None);
    m.open_json_editor();
    let mut h = app_harness::plain_harness_no_mo2(m);
    h.get_by_label(&format!("Pop out {WINDOW_TITLE}")).click();
    h.run_steps(4);
    header::set_meshes_view(&h.ctx, true);
    h.run_steps(4);
    assert!(header::meshes_view_active(&h.ctx));
    h.get_by_label(&format!("Dock {WINDOW_TITLE}"));
    // Only popped JSON renders Rename on Meshes. Its value identifies the expanded written entry.
    let json_rename = h.get_by_role_and_label(Role::TextInput, "Rename");
    assert_eq!(json_rename.accesskit_node().value().as_deref(), Some(bad));
    let json_field_id = json_rename.accesskit_node().id();
    // Give the Problems row room below the embedded JSON window for a pointer click.
    h.set_size(vec2(1600.0, 1600.0));
    h.run_steps(4);
    h.get_by_label("Fix path").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Fix path").click();
    h.run_steps(12);

    assert!(!header::meshes_view_active(&h.ctx));
    assert_eq!(h.state().model.selection, Selection::SetId(id.into()));
    assert_eq!(h.state().model.centre_front(), CentreTab::Selection);
    assert!(h.state().model.json_editor_open && h.state().model.json_editor_popped);
    let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
    h.get_by_label("Advanced TruePBR settings");
    assert!(
        h.query_all_by_role_and_label(Role::TextInput, "Rename")
            .any(|n| n.accesskit_node().id() != json_field_id
                && n.accesskit_node().is_focused()
                && n.accesskit_node().value().as_deref() == Some(bad)
                && centre.contains(n.rect().center())),
        "Fix path must focus Rename in the main Material editor's Advanced group"
    );
}

#[test]
fn tab_after_fix_path_preserves_an_untouched_literal_rename() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};

    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::key_less_json_sets(d.path());
    m.save().unwrap();
    let doc = m.sets_doc.as_ref().unwrap();
    let path = doc.path().to_owned();
    let id = r#"id = "landscape/other""#;
    let literal = r"rename = '\custom'";
    let text = doc.text().replace(id, &format!("{id}\n{literal}"));
    assert!(text.contains(literal));
    std::fs::write(&path, &text).unwrap();
    m.open_folder(m.root.clone().unwrap());
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.open_problems(None);
    let mut h = app_harness::plain_harness_no_mo2(m);
    h.get_by_label("Fix path").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Fix path").click();
    h.run_steps(6);
    let rename = h.get_by_role_and_label(Role::TextInput, "Rename");
    assert!(rename.accesskit_node().is_focused());
    assert_eq!(rename.accesskit_node().value().as_deref(), Some(r"\custom"));
    let steps = h.state().model.history.pushes;
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert!(!h
        .get_by_role_and_label(Role::TextInput, "Rename")
        .accesskit_node()
        .is_focused());
    assert_eq!(
        h.state().model.history.pushes,
        steps,
        "Tab added an undo step"
    );
    h.state_mut().model.save().unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), text);
}

#[derive(Default)]
struct Tiny {
    clicks: Vec<u32>,
    text: String,
    dropped: bool,
    init: bool,
}

type T = Harness<'static, Tiny>;

fn tiny(ui: impl FnMut(&mut egui::Ui, &mut Tiny) + 'static) -> T {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(vec2(400.0, 300.0))
        .build_ui_state(
            ui,
            Tiny {
                clicks: vec![0; 64],
                ..Tiny::default()
            },
        );
    h.run_steps(3);
    h
}

fn step(h: &mut T, line: &str) -> Result<(), String> {
    let s = parse_script(line)?;
    ui_step(h, &s[0].1)
}

fn label(l: &str) -> Target {
    Target {
        label: Some(l.into()),
        ..Target::default()
    }
}

fn two_d_buttons(ui: &mut egui::Ui, s: &mut Tiny) {
    ui.horizontal(|ui| {
        for clicks in &mut s.clicks[..2] {
            if ui.button("D").clicked() {
                *clicks += 1;
            }
        }
    });
}

#[test]
fn every_op_parses() {
    let script = [
        r#"{"op":"click","at":{"label":"a"},"mods":"Ctrl"}"#,
        r#"{"op":"double_click","at":{"label":"a"}}"#,
        r#"{"op":"right_click","at":{"starts":"a"}}"#,
        r#"{"op":"hover","at":{"placeholder":"a"}}"#,
        r#"{"op":"type","text":"x"}"#,
        r#"{"op":"key","key":"Ctrl+K"}"#,
        r#"{"op":"drag","from":{"label":"a"},"to":{"label":"b"}}"#,
        r#"{"op":"scroll","at":{"label":"a"},"dir":"into_view"}"#,
        r#"{"op":"resize","w":800,"h":600}"#,
        r#"{"op":"settle"}"#,
        r#"{"op":"pick","path":"x"}"#,
        r#"{"op":"expect","fact":"f","equals":1}"#,
        r#"{"op":"check","name":"c"}"#,
    ];
    let steps = parse_script(&format!("{}\n\n", script.join("\n\n"))).unwrap();
    assert_eq!(steps.len(), 13);
    assert_eq!(steps[5].0, script[5]);
    assert_eq!(
        steps[5].1,
        Step::Key {
            key: "Ctrl+K".into()
        }
    );
}

#[test]
fn an_unknown_op_or_field_names_its_line() {
    let e = parse_script("\n{\"op\":\"clik\"}").unwrap_err();
    assert!(e.starts_with("line 2:"), "{e}");
    assert!(parse_script(r#"{"op":"click","at":{"label":"a"},"bogus":1}"#).is_err());
    let e = parse_script(r#"{"op":"click","at":{"label":"a","placeholder":"b"}}"#).unwrap_err();
    assert!(
        e.contains("exactly one of label, starts, placeholder"),
        "{e}"
    );
}

#[test]
fn key_chords_parse() {
    assert_eq!(
        parse_key("Ctrl+Shift+Z").unwrap(),
        (Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
    );
    assert_eq!(parse_key("Enter").unwrap(), (Modifiers::NONE, Key::Enter));
    assert!(parse_key("Hyper+Q").is_err());
}

#[test]
fn two_matches_without_index_list_both() {
    let mut h = tiny(|ui, _| {
        let _ = ui.button("D");
        let _ = ui.button("D");
    });
    let s = snapshot(&h);
    let e = find(&s, &label("D")).unwrap_err();
    assert!(e.contains("2 nodes labelled \"D\""), "{e}");
    assert_eq!(e.matches("Button@(").count(), 2, "{e}");
    assert!(
        e.contains("add \"index\" (0 = first in reading order) or \"role\""),
        "{e}"
    );
    h.run_steps(1);
}

#[test]
fn index_picks_in_reading_order() {
    let mut h = tiny(two_d_buttons);
    step(&mut h, r#"{"op":"click","at":{"label":"D","index":1}}"#).unwrap();
    assert_eq!(&h.state().clicks[..2], &[0, 1]);
}

#[test]
fn a_missing_label_lists_labels_that_share_a_word() {
    let mut h = tiny(|ui, _| {
        let _ = ui.button("Open folder…");
        let _ = ui.button("Save");
    });
    let e = step(&mut h, r#"{"op":"click","at":{"label":"Open"}}"#).unwrap_err();
    assert!(e.contains("Open folder…") && !e.contains("Save"), "{e}");
    let e = step(&mut h, r#"{"op":"click","at":{"label":"Zebra"}}"#).unwrap_err();
    assert!(e.contains("Open folder…") && e.contains("Save"), "{e}");
}

#[test]
fn an_off_screen_target_is_scrolled_into_view_first() {
    let mut h = tiny(|ui, s| {
        egui::ScrollArea::vertical()
            .max_height(100.0)
            .show(ui, |ui| {
                for (i, clicks) in s.clicks[..50].iter_mut().enumerate() {
                    if ui.button(format!("Item {i}")).clicked() {
                        *clicks += 1;
                    }
                }
            });
    });
    step(&mut h, r#"{"op":"click","at":{"label":"Item 45"}}"#).unwrap();
    assert_eq!(h.state().clicks[45], 1);
    assert_eq!(h.state().clicks.iter().sum::<u32>(), 1);
}

#[test]
fn typing_without_a_focused_field_is_refused() {
    let mut h = tiny(|ui, s| {
        ui.add(egui::TextEdit::singleline(&mut s.text).hint_text("name"));
    });
    let e = step(&mut h, r#"{"op":"type","text":"x"}"#).unwrap_err();
    assert!(e.contains("no text field has focus"), "{e}");
    step(
        &mut h,
        r#"{"op":"type","text":"x","at":{"placeholder":"name"}}"#,
    )
    .unwrap();
    assert_eq!(h.state().text, "x");
}

#[test]
fn type_reaches_a_focused_multiline_field() {
    let mut h = tiny(|ui, s| {
        ui.add(egui::TextEdit::multiline(&mut s.text))
            .accessible_name("Rules");
    });
    step(&mut h, r#"{"op":"click","at":{"label":"Rules"}}"#).unwrap();
    step(&mut h, r#"{"op":"type","text":"a\nb"}"#).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().text, "a\nb");
}

#[test]
fn the_crafted_export_refuses_an_existing_folder() {
    let d = tempfile::tempdir().unwrap();
    let taken = d.path().join("taken");
    std::fs::create_dir_all(taken.join("bsa")).unwrap();
    std::fs::write(taken.join("bsa").join("hostile.bsa"), b"sentinel bytes").unwrap();
    assert!(fixtures::export_crafted(&taken).is_err());
    assert_eq!(
        std::fs::read(taken.join("bsa").join("hostile.bsa")).unwrap(),
        b"sentinel bytes"
    );
    let fresh = d.path().join("fresh");
    fixtures::export_crafted(&fresh).unwrap();
    assert!(fresh.join("bsa").join("hostile.bsa").is_file());
    assert!(fresh.join("bsa").join("clean.bsa").is_file());
}

/// L173: the crafted export is the generated files alone, whatever folder of real archives the run named.
#[test]
fn the_crafted_export_holds_no_real_archive() {
    let real = app_data().join("real_archives");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("zz_real.bsa"), b"a real one").unwrap();
    fixtures::set_real_archives(real);
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("crafted");
    fixtures::export_crafted(&out).unwrap();
    assert!(!out.join("bsa").join("zz_real.bsa").exists());
}

/// L174: a real `.BSA` is copied like a `.bsa`, and one with a generated file's name stops the fixture instead of being
/// written over.
#[test]
fn real_archives_are_copied_in_any_case_and_never_written_over() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src");
    std::fs::create_dir(&src).unwrap();
    std::fs::write(src.join("UPPER.BSA"), b"upper").unwrap();
    let out = d.path().join("out");
    fixtures::export_with(&out, Some(&src)).unwrap();
    assert_eq!(
        std::fs::read(out.join("bsa").join("UPPER.BSA")).unwrap(),
        b"upper"
    );
    std::fs::write(src.join("clean.bsa"), b"mine").unwrap();
    assert!(fixtures::export_with(&d.path().join("clash"), Some(&src)).is_err());
}

#[test]
fn a_failed_export_removes_the_folder_it_made_but_not_a_taken_one() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("no-such-source");
    let out = d.path().join("out");
    assert!(fixtures::export_with(&out, Some(&missing)).is_err());
    assert!(!out.exists(), "a retry would be refused");
    fixtures::export_with(&out, None).unwrap();
    let taken = d.path().join("taken");
    std::fs::create_dir(&taken).unwrap();
    assert!(fixtures::export_with(&taken, None).is_err());
    assert!(taken.is_dir(), "a folder the export did not make stays");
}

#[test]
fn the_archives_variables_matter_only_for_the_archives_fixture() {
    use fixtures::{archives_env_plan as plan, ArchivesEnv};
    let (b, c) = (Some("src".into()), Some("out".into()));
    let none = ArchivesEnv {
        bsa: None,
        crafted: None,
    };
    assert_eq!(plan("demo", None, c.clone()), none);
    assert_eq!(plan("nope", b.clone(), c.clone()), none);
    assert_eq!(
        plan("archives", b, c),
        ArchivesEnv {
            bsa: Some("src".into()),
            crafted: Some("out".into())
        }
    );
}

/// Only `ui_drive/main.rs` reads `SDC_ARCHIVES_BSA` and `SDC_ARCHIVES_CRAFTED`. A test cannot set a variable (process
/// state, see `it::process_state_needles_match_the_files_kept_apart`), so the source is what is checked.
#[test]
fn the_archives_fixture_ignores_the_environment() {
    let src = include_str!("ui_drive/fixtures.rs");
    for needle in ["env::var", "var_os"] {
        assert!(
            !src.contains(needle),
            "fixtures.rs reads the environment: {needle}"
        );
    }
}

#[test]
fn drag_carries_a_payload_between_widgets() {
    let mut h = tiny(|ui, s| {
        ui.dnd_drag_source(egui::Id::unique("src"), 7u32, |ui| {
            ui.label("a");
        });
        ui.add_space(40.0);
        let (_, dropped) = ui.dnd_drop_zone::<u32, _>(egui::Frame::new().inner_margin(8.0), |ui| {
            let _ = ui.button("zone");
        });
        if dropped.is_some() {
            s.dropped = true;
        }
    });
    step(
        &mut h,
        r#"{"op":"drag","from":{"label":"a"},"to":{"label":"zone"}}"#,
    )
    .unwrap();
    assert!(h.state().dropped);
}

#[test]
fn the_tree_marks_focus_disabled_and_hover() {
    let mut h = tiny(|ui, s| {
        let r = ui
            .text_edit_singleline(&mut s.text)
            .accessible_name("Test field");
        if !s.init {
            r.request_focus();
            s.init = true;
        }
        ui.add_enabled(false, egui::Button::new("Off"));
        let _ = ui.button("On");
    });
    step(&mut h, r#"{"op":"hover","at":{"label":"On"}}"#).unwrap();
    let text = tree_text(&snapshot(&h));
    let line = |needle: &str, flag: &str| {
        assert!(
            text.lines().any(|l| l.contains(needle) && l.contains(flag)),
            "no `{needle}` line with `{flag}` in:\n{text}"
        );
    };
    line("TextInput", "focused");
    line("Button \"Off\"", "disabled");
    line("Button \"On\"", "hovered");
}

#[test]
fn the_tree_folds_unnamed_containers_and_long_lists() {
    let h = tiny(|ui, _| {
        ui.vertical(|ui| {
            for i in 0..500 {
                ui.label(format!("row {i}"));
            }
        });
    });
    let text = tree_text(&snapshot(&h));
    assert_eq!(
        text.lines().filter(|l| l.contains("\"row ")).count(),
        400,
        "{text}"
    );
    assert!(text.lines().any(|l| l.trim() == "… 100 more"), "{text}");
    assert!(
        !text
            .lines()
            .any(|l| l.trim_start().starts_with("GenericContainer \"\"")),
        "{text}"
    );
}

#[test]
fn a_label_is_scrolled_into_view() {
    let mut h = tiny(|ui, _| {
        egui::ScrollArea::vertical()
            .max_height(100.0)
            .show(ui, |ui| {
                for i in 0..50 {
                    ui.label(format!("Row {i}"));
                }
            });
    });
    step(
        &mut h,
        r#"{"op":"scroll","at":{"label":"Row 45"},"dir":"into_view"}"#,
    )
    .unwrap();
    let s = snapshot(&h);
    let n = find(&s, &label("Row 45")).unwrap();
    // inside the 100 px scroll area (8..108) and, when the join is trusted, inside its clip
    assert!(n.rect.min.y >= 8.0 && n.rect.max.y <= 108.5, "{n:?}");
    assert!(
        n.clip.is_none_or(|c| c.contains(frame::visible_centre(n))),
        "{n:?}"
    );
}

#[test]
fn a_click_carries_its_modifiers() {
    let mut h = tiny(|ui, s| {
        if ui.button("M").clicked() {
            s.dropped = ui.input(|i| i.modifiers.command);
        }
    });
    step(&mut h, r#"{"op":"click","at":{"label":"M"},"mods":"Ctrl"}"#).unwrap();
    assert!(h.state().dropped);
}

#[test]
fn an_index_with_no_match_still_lists_labels() {
    let h = tiny(|ui, _| {
        let _ = ui.button("Open folder…");
    });
    let t = Target {
        index: Some(0),
        ..label("Open")
    };
    let e = find(&snapshot(&h), &t).unwrap_err();
    assert!(
        e.contains("no node labelled \"Open\"") && e.contains("Open folder…"),
        "{e}"
    );
}

#[test]
fn the_driver_picker_answers_in_order_then_cancels() {
    use sdc_gui::model::picker::{PickerBackend, PickerSpec};
    let p = fixtures::DriverPicker::default();
    p.queue("a".into());
    p.queue("b".into());
    let spec = PickerSpec::folder();
    assert_eq!(p.pick(&spec), Some("a".into()));
    assert_eq!(p.pick(&spec), Some("b".into()));
    assert_eq!(p.pick(&spec), None);
    let asked = p.asked.lock().unwrap();
    assert_eq!(asked.len(), 3);
    assert!(asked[2].ends_with("cancel"), "{asked:?}");
}

#[test]
fn pick_refuses_paths_outside_the_fixture() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let (mut h, run) = fixtures::start("demo", d.path(), false).unwrap();
    for bad in [r"..\x", r"C:\x", r"\x", r"a\..\..\x"] {
        let step = Step::Pick { path: bad.into() };
        let e = fixtures::app_step(&mut h, &run, &step).unwrap_err();
        assert!(e.contains("inside the fixture folder"), "{bad}: {e}");
    }
    let step = Step::Pick {
        path: "export2".into(),
    };
    fixtures::app_step(&mut h, &run, &step).unwrap();
}

#[test]
fn explorer_requests_are_recorded_not_spawned() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let (mut h, _run) = fixtures::start("demo", d.path(), false).unwrap();
    let file = d.path().join("textures/armor/steel.png");
    h.state_mut().model.reveal(&file).unwrap();
    app_harness::settle(&mut h, 2);
    let log = h.state().shell_log.clone().unwrap();
    assert_eq!(log, vec![sdc_gui::model::shell::ShellRequest::Reveal(file)]);
}

#[test]
fn the_open_folder_entry_asks_the_fake_dialog() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let (mut h, run) = fixtures::start("demo", d.path(), false).unwrap();
    let root = h.state().model.root.clone();
    assert!(root.is_some());
    for line in [
        r#"{"op":"click","at":{"label":"Open"}}"#,
        r#"{"op":"click","at":{"label":"Open folder…"}}"#,
    ] {
        let s = parse_script(line).unwrap();
        fixtures::app_step(&mut h, &run, &s[0].1).unwrap();
    }
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.state().model.picker.busy() {
        assert!(std::time::Instant::now() < end, "the picker never finished");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app_harness::settle(&mut h, 2);
    let asked = run.picker.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0], "folder: cancel");
    assert_eq!(h.state().model.root, root, "the fake answered Cancel");
}

#[test]
fn the_state_names_selection_dirt_and_outputs() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let (mut h, run) = fixtures::start("demo", d.path(), false).unwrap();
    // an unknown check names the known ones
    let unknown = parse_script(r#"{"op":"check","name":"nope"}"#).unwrap();
    let e = fixtures::app_step(&mut h, &run, &unknown[0].1).unwrap_err();
    assert!(e.contains("sets_pills_match_their_counts"), "{e}");
    let key = sets::views(&h.state().model)
        .iter()
        .find(|v| v.id == "architecture/stone/stonewall")
        .unwrap()
        .key
        .clone();
    h.state_mut().model.select_set(&key);
    app_harness::settle(&mut h, 2);
    let m = &h.state().model;
    let s = state::state_json(m);
    let at = |p: &str| s.pointer(p).unwrap_or_else(|| panic!("no {p} in {s}"));
    assert_eq!(at("/selection"), "set:architecture/stone/stonewall");
    assert!(at("/dirty").is_boolean());
    assert_eq!(at("/review_open"), false);
    let out = at("/items/architecture~1stone~1stonewall.png/output");
    assert!(out.as_str().unwrap().ends_with("stonewall.dds"), "{out}");
    assert!(at("/sets/architecture~1stone~1cobble/slots")
        .as_object()
        .unwrap()
        .values()
        .any(|v| v.as_str().unwrap().starts_with("own:")));
    assert_eq!(at("/counts/sets"), sets::views(m).len());
}

#[test]
fn expect_reads_equals_contains_and_absent() {
    use serde_json::json;
    use state::eval_expect as ev;
    let s = json!({"a": [1, 2], "s": "hello", "o": {"k": 1}});
    assert!(ev(&s, "/a", None, Some(&json!(2)), false).is_ok());
    let e = ev(&s, "/a", None, Some(&json!(3)), false).unwrap_err();
    assert!(e.contains("found [1,2]"), "{e}");
    assert!(ev(&s, "/s", None, Some(&json!("ell")), false).is_ok());
    assert!(ev(&s, "/o", None, Some(&json!("k")), false).is_ok());
    assert!(ev(&s, "/nope", None, None, true).is_ok());
    assert!(ev(&s, "/a", None, None, true).is_err());
    assert!(ev(&s, "/s", Some(&json!("hello")), None, false).is_ok());
    let e = ev(&s, "/s", Some(&json!("hello")), None, true).unwrap_err();
    assert!(e.contains("exactly one"), "{e}");
}

#[test]
fn filter_matches_names_wrong_rows_and_flags_hide_all_and_no_change() {
    use oracles::filter_matches as fm;
    let all: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
    let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(fm(&v(&["a"]), &all, |n| n == "a"), Ok(None));
    let e = fm(&v(&["a", "b"]), &all, |n| n == "a").unwrap_err();
    assert!(e.contains('b') && !e.contains("\"a\""), "{e}");
    assert_eq!(
        fm(&v(&[]), &all, |_| false),
        Ok(Some("hides everything".into()))
    );
    assert_eq!(fm(&all, &all, |_| true), Ok(Some("changes nothing".into())));
}

#[test]
fn one_set_open_resolves_a_key_less_selection() {
    use sdc_gui::model::SetTarget;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::key_less_json_sets(d.path());
    let (_, run) = oracles::ORACLES
        .iter()
        .find(|(n, _)| *n == "one_set_open")
        .unwrap();
    m.select_target(SetTarget::Id("landscape/other".into()));
    assert_eq!(run(&m), Ok(None));
    let id = "landscape/other";
    m.sets_filter.search = "rock01".into();
    let state = state::state_json(&m);
    assert_eq!(state["selection"], "set:landscape/other");
    assert_eq!(state["selected_sets"], serde_json::json!([id]));
    assert_eq!(state["sets"][id]["selected"], true);
    assert_eq!(state["sets"]["landscape/empty"]["selected"], false);
    assert_eq!(state["sets"][id]["visible"], false);
    let (_, hidden) = oracles::ORACLES
        .iter()
        .find(|(n, _)| *n == "selected_set_kept_while_hidden")
        .unwrap();
    assert_eq!(hidden(&m), Ok(None));
    m.select_target(SetTarget::Id("Landscape/Other".into()));
    assert_eq!(state::state_json(&m)["selection"], "set:landscape/other");
    m.select_target(SetTarget::Id("missing-card".into()));
    assert!(run(&m).is_err());
    assert!(hidden(&m).is_err());
    assert_eq!(state::state_json(&m)["selection"], "set:missing-card");
}

#[test]
fn one_set_open_decides_on_the_selection() {
    let run = |m: &sdc_gui::model::AppModel| {
        let (_, f) = oracles::ORACLES
            .iter()
            .find(|(n, _)| *n == "one_set_open")
            .expect("registered");
        f(m)
    };
    let (_d, mut h) = replay("demo", &[]);
    let e = run(&h.state().model).unwrap_err();
    assert!(e.contains("not a set"), "{e}");
    let key = sets::views(&h.state().model)[0].key.clone();
    h.state_mut().model.select_set(&key);
    assert_eq!(run(&h.state().model), Ok(None));
    h.state_mut().model.selection = sdc_gui::model::Selection::Item("x.png".into());
    assert!(run(&h.state().model).unwrap_err().contains("not a set"));
}

journey!(
    clicking_a_set_card_opens_the_set,
    "demo",
    [
        r#"{"op":"click","at":{"label":"architecture/stone/stonewall"}}"#,
        r#"{"op":"expect","fact":"/selection","equals":"set:architecture/stone/stonewall"}"#
    ]
);

journey!(
    the_not_ready_pill_shows_what_it_counts,
    "demo",
    [
        r#"{"op":"click","at":{"starts":"Not ready","role":"Button"}}"#,
        r#"{"op":"check","name":"sets_pills_match_their_counts"}"#,
        r#"{"op":"expect","fact":"/sets_filter/attention","equals":true}"#
    ]
);

#[test]
#[should_panic(expected = "expect /review_open")]
fn a_false_expect_fails_the_journey() {
    run_journey(
        "demo",
        &[r#"{"op":"expect","fact":"/review_open","equals":true}"#],
    );
}

#[test]
fn an_unknown_fixture_lists_the_known_ones() {
    let d = tempfile::tempdir().unwrap();
    let e = fixtures::start("nope", d.path(), false).err().unwrap();
    assert!(e.contains("nope") && e.contains("demo"), "{e}");
}

// ---- mechanical frame checks (checks.rs) ----

type Shared = std::rc::Rc<std::cell::Cell<egui::Rect>>;

/// Findings of every check on one frame of a tiny UI in a `w`x`h` window.
fn found(w: f32, h: f32, ui: impl FnMut(&mut egui::Ui) + 'static) -> Vec<Finding> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(vec2(w, h))
        .build_ui(ui);
    h.run();
    run_checks(&snapshot(&h))
}

fn of<'a>(f: &'a [Finding], check: &str) -> Vec<&'a Finding> {
    f.iter().filter(|x| x.check == check).collect()
}

fn rect4(r: egui::Rect) -> [f32; 4] {
    [r.min.x, r.min.y, r.width(), r.height()]
}

/// A 32x32 clickable tile named `name`, with `paint` drawing its text.
fn tile(
    ui: &mut egui::Ui,
    name: &str,
    paint: impl FnOnce(&egui::Painter, egui::Rect),
) -> egui::Rect {
    let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    paint(ui.painter(), r);
    r
}

fn centred(letter: &'static str) -> impl FnOnce(&egui::Painter, egui::Rect) {
    move |p, r| {
        p.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            letter,
            egui::FontId::proportional(14.0),
            egui::Color32::WHITE,
        );
    }
}

#[test]
fn names_flags_an_unnamed_clickable_widget() {
    let empty = Shared::new(std::cell::Cell::new(egui::Rect::NOTHING));
    let e2 = empty.clone();
    let f = found(400.0, 200.0, move |ui| {
        egui::Panel::left("side").resizable(true).show(ui, |ui| {
            ui.label("side");
        });
        ui.horizontal(|ui| {
            // A clickable painted widget with no role and no name: egui_kittest 0.37 checks only input roles
            // (`egui::accessibility::is_input`), so this one reaches the detector, which flags any interactive node.
            let r = ui.allocate_response(vec2(16.0, 21.0), egui::Sense::click());
            e2.set(r.rect);
            let _ = ui.button("Save");
        });
    });
    let n = of(&f, "names");
    assert_eq!(
        n.len(),
        1,
        "{:?}",
        n.iter().map(|x| &x.detail).collect::<Vec<_>>()
    );
    assert_eq!(n[0].subject.rect, rect4(empty.get()));
    assert!(n[0].rule.starts_with("egui-ui-rules 8.2"));
}

#[test]
fn clipped_text_flags_a_cut_label_but_not_a_truncated_one() {
    let f = found(400.0, 200.0, |ui| {
        ui.scope(|ui| {
            ui.set_clip_rect(egui::Rect::from_min_size(
                egui::pos2(10.0, 10.0),
                vec2(40.0, 40.0),
            ));
            ui.put(
                egui::Rect::from_min_size(egui::pos2(10.0, 10.0), vec2(200.0, 20.0)),
                egui::Label::new("cut label sticking out"),
            );
        });
        ui.allocate_ui(vec2(60.0, 20.0), |ui| {
            ui.add(egui::Label::new("truncated label that is long").truncate());
        });
        ui.scope(|ui| {
            ui.set_clip_rect(egui::Rect::from_min_size(
                egui::pos2(10.0, 100.0),
                vec2(300.0, 6.0),
            ));
            ui.put(
                egui::Rect::from_min_size(egui::pos2(10.0, 100.0), vec2(200.0, 20.0)),
                egui::Label::new("cut at the bottom"),
            );
        });
    });
    let c = of(&f, "clipped_text");
    assert_eq!(
        c.len(),
        1,
        "{:?}",
        c.iter().map(|x| &x.subject.label).collect::<Vec<_>>()
    );
    assert_eq!(c[0].subject.label, "cut label sticking out");
    assert!(c[0].detail.contains("hover"), "{}", c[0].detail);
    let s = of(&f, "summary");
    assert!(
        s.len() == 1 && s[0].detail.contains("clipped_text"),
        "the bottom cut is counted in the summary: {:?}",
        s.iter().map(|x| &x.detail).collect::<Vec<_>>()
    );
}

#[test]
fn off_window_flags_a_button_cut_by_the_edge() {
    let f = found(300.0, 200.0, |ui| {
        let at = |x| egui::Rect::from_min_size(egui::pos2(x, 20.0), vec2(60.0, 24.0));
        ui.put(at(280.0), egui::Button::new("Far"));
        ui.put(at(10.0), egui::Button::new("Near"));
    });
    let o = of(&f, "off_window");
    assert_eq!(
        o.len(),
        1,
        "{:?}",
        o.iter().map(|x| &x.subject.label).collect::<Vec<_>>()
    );
    assert_eq!(o[0].subject.label, "Far");
}

/// Note HP: the dock's badge hit rects sit on a chip's corner by design; anything else that overlaps still counts.
#[test]
fn overlap_spares_a_badge_centred_on_a_chip_corner() {
    let hit = |ui: &mut egui::Ui, at: egui::Rect, name: &str| {
        let r = ui.interact(at, ui.scope_id().with(name), egui::Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    };
    let chip = egui::Rect::from_min_size(egui::pos2(100.0, 60.0), vec2(32.0, 32.0));
    let overlaps = |badge: egui::Rect| {
        let f = found(300.0, 200.0, move |ui| {
            hit(ui, chip, "chip");
            hit(ui, badge, "badge");
        });
        of(&f, "overlap").len()
    };
    // 18x20, centre 1 px left of the top-right corner (a clamped badge)
    let corner = egui::Rect::from_center_size(chip.right_top() - vec2(1.0, 0.0), vec2(18.0, 20.0));
    assert_eq!(overlaps(corner), 0, "a badge on the corner");
    // 20x20 centred on the top edge's midpoint is a real overlap
    let mid = egui::Rect::from_center_size(chip.center_top(), vec2(20.0, 20.0));
    assert_eq!(overlaps(mid), 1, "a badge on the edge's middle");
    // two buttons sharing an edge
    let side = egui::Rect::from_min_size(chip.right_top(), vec2(32.0, 32.0));
    assert_eq!(overlaps(side), 0, "touching edges");
    // a big rect centred on the corner is not a badge (over 24 px)
    let big_chip = egui::Rect::from_min_size(egui::pos2(100.0, 60.0), vec2(60.0, 60.0));
    let big = egui::Rect::from_center_size(big_chip.right_top(), vec2(60.0, 60.0));
    let f = found(300.0, 200.0, move |ui| {
        hit(ui, big_chip, "chip");
        hit(ui, big, "big");
    });
    assert_eq!(of(&f, "overlap").len(), 1, "two 60x60 buttons on a corner");
}

#[test]
fn overlap_flags_two_buttons_on_top_of_each_other() {
    let f = found(300.0, 200.0, |ui| {
        let at = |x, y| egui::Rect::from_min_size(egui::pos2(x, y), vec2(50.0, 30.0));
        ui.put(at(10.0, 10.0), egui::Button::new("A"));
        ui.put(at(40.0, 20.0), egui::Button::new("B"));
        ui.put(at(10.0, 100.0), egui::Button::new("C"));
        ui.put(at(70.0, 100.0), egui::Button::new("D"));
    });
    let o = of(&f, "overlap");
    assert_eq!(
        o.len(),
        1,
        "{:?}",
        o.iter().map(|x| &x.detail).collect::<Vec<_>>()
    );
    let pair = [&o[0].subject.label, &o[0].other.as_ref().unwrap().label];
    assert!(
        pair.contains(&&"A".to_string()) && pair.contains(&&"B".to_string()),
        "{pair:?}"
    );
}

#[test]
fn alignment_flags_a_tile_whose_letter_moved_and_a_tile_with_none() {
    let f = found(400.0, 200.0, |ui| {
        ui.horizontal(|ui| {
            tile(ui, "tile 1", centred("A"));
            tile(ui, "tile 2", centred("B"));
            tile(ui, "tile 3", |p, r| {
                p.text(
                    r.left_bottom(),
                    egui::Align2::LEFT_BOTTOM,
                    "C",
                    egui::FontId::proportional(14.0),
                    egui::Color32::WHITE,
                );
            });
            tile(ui, "tile 4", |_, _| {});
            tile(ui, "tile 5", centred("E"));
        });
    });
    let a = of(&f, "alignment");
    let who: Vec<_> = a
        .iter()
        .map(|x| (x.subject.label.as_str(), x.detail.as_str()))
        .collect();
    assert_eq!(a.len(), 2, "{who:?}");
    let moved = a
        .iter()
        .find(|x| x.subject.label == "tile 3")
        .expect("moved tile");
    assert!(moved.detail.contains("offset"), "{}", moved.detail);
    let none = a
        .iter()
        .find(|x| x.subject.label == "tile 4")
        .expect("empty tile");
    assert!(none.detail.contains("no painted text"), "{}", none.detail);

    // left-aligned names of different widths are one placement
    let f = found(400.0, 200.0, |ui| {
        ui.horizontal(|ui| {
            for name in ["a", "abc", "abcdef"] {
                tile(ui, name, move |p, r| {
                    p.text(
                        r.left_center() + vec2(4.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        name,
                        egui::FontId::proportional(14.0),
                        egui::Color32::WHITE,
                    );
                });
            }
        });
    });
    assert!(of(&f, "alignment").is_empty(), "{:?}", of(&f, "alignment"));
}

#[test]
fn lonely_wrap_flags_one_tile_alone_on_its_row() {
    fn wrapped(n: usize) -> Vec<Finding> {
        found(500.0, 300.0, move |ui| {
            let w = 4.0 * 32.0 + 3.0 * ui.spacing().item_spacing.x + 1.0;
            ui.allocate_ui(vec2(w, 200.0), |ui| {
                ui.horizontal_wrapped(|ui| {
                    for i in 0..n {
                        tile(ui, &format!("tile {i}"), centred("T"));
                    }
                });
            });
        })
    }
    let l = wrapped(5);
    assert_eq!(
        of(&l, "lonely_wrap").len(),
        1,
        "{:?}",
        of(&l, "lonely_wrap")
    );
    assert_eq!(of(&l, "lonely_wrap")[0].subject.label, "tile 4");
    assert!(of(&wrapped(4), "lonely_wrap").is_empty());
    assert!(of(&wrapped(8), "lonely_wrap").is_empty());
}

#[test]
fn painted_only_matches_whole_words_and_skips_glyphs() {
    let f = found(400.0, 200.0, |ui| {
        ui.horizontal(|ui| {
            for (name, painted) in [
                ("Normal thumbnail", "N"),
                ("Textures view", "Textures"),
                ("Smaller tiles", "\u{2212}"),
            ] {
                let (r, resp) = ui.allocate_exact_size(vec2(90.0, 30.0), egui::Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
                ui.painter().text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    painted,
                    egui::FontId::proportional(14.0),
                    egui::Color32::WHITE,
                );
            }
        });
    });
    let p = of(&f, "painted_only");
    assert_eq!(
        p.len(),
        1,
        "{:?}",
        p.iter().map(|x| &x.subject.label).collect::<Vec<_>>()
    );
    assert_eq!(p[0].subject.label, "N");
}

#[test]
fn tree_text_prints_sixty_siblings_without_a_more_line() {
    let h = tiny(|ui, _| {
        for i in 0..60 {
            ui.label(format!("row{i:02}"));
        }
    });
    let t = tree_text(&snapshot(&h));
    for i in 0..60 {
        assert!(t.contains(&format!("row{i:02}")), "row{i:02} missing");
    }
    assert!(!t.contains(" more"), "{t}");
}

/// run.json `size` is where the run started and `final_size` where it ended. Needs the ui_drive exe (built by
/// `cargo test --test ui_drive --no-run`) and a GPU, so it is opt-in.
#[test]
#[ignore = "needs the built ui_drive exe and a GPU"]
fn run_json_records_the_start_size_and_the_final_size() {
    let deps = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let exe = std::fs::read_dir(&deps)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy().into_owned();
            n.starts_with("ui_drive-") && n.ends_with(".exe")
        })
        .max_by_key(|p| p.metadata().unwrap().modified().unwrap())
        .expect("no ui_drive exe; run `cargo test --test ui_drive --no-run`");
    let d = tempfile::tempdir().unwrap();
    let script = d.path().join("steps.jsonl");
    std::fs::write(&script, "{\"op\":\"resize\",\"w\":1100,\"h\":700}\n").unwrap();
    let out = d.path().join("out");
    let status = std::process::Command::new(exe)
        .args(["--fixture", "demo", "--size", "1300x800", "--script"])
        .arg(&script)
        .arg("--out")
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success(), "ui_drive exited {status}");
    let run: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("run.json")).unwrap()).unwrap();
    assert_eq!(run["size"], serde_json::json!([1300.0, 800.0]));
    assert_eq!(run["final_size"], serde_json::json!([1100.0, 700.0]));
}
