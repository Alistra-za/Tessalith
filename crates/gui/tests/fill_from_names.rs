//! Item 18 (Task 12): "Fill from names…" proposes the files of a set's folder that share its base name and carry a
//! suffix the engine knows, and applies the ticked ones as one step.
mod support;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use image::{ImageBuffer, Luma, Rgb};
use sdc_gui::model::sets::{fill_proposals, set_views, FillProposal, SlotKind};
use sdc_gui::model::AppModel;
use sdc_gui::ui::sets_column::Pending;
use sdc_gui::ui::State;
use std::time::Duration;
use support::*;

const SET: &str = "a/wall";

fn idle(m: &mut AppModel) {
    assert!(m.wait_idle(Duration::from_secs(60)));
}

fn members(m: &AppModel) -> Vec<String> {
    set_views(m)
        .into_iter()
        .find(|v| v.id == SET)
        .unwrap()
        .members
}

/// a/wall with its `_g` and `_p` moved out, its normal replaced by brick_n.png, and its Height slot locked.
fn fixture(dir: &std::path::Path) -> AppModel {
    let a = dir.join("textures/a");
    std::fs::create_dir_all(&a).unwrap();
    ImageBuffer::from_fn(16, 16, |x, y| Rgb([(x * 16) as u8, (y * 16) as u8, 90u8]))
        .save(a.join("wall.png"))
        .unwrap();
    for n in ["wall_n.png", "brick_n.png"] {
        ImageBuffer::from_fn(16, 16, |_, _| Rgb([128u8, 128, 255]))
            .save(a.join(n))
            .unwrap();
    }
    ImageBuffer::from_fn(16, 16, |x, _| Rgb([(x * 16) as u8, 0, 0]))
        .save(a.join("wall_g.png"))
        .unwrap();
    ImageBuffer::from_fn(16, 16, |x, _| Luma([(x * 16) as u8]))
        .save(a.join("wall_p.png"))
        .unwrap();
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    m.remove_member(SET, "a/wall_g.png").unwrap();
    idle(&mut m);
    m.remove_member(SET, "a/wall_p.png").unwrap();
    idle(&mut m);
    accept_drop(
        &mut m,
        "a/brick_n.png",
        SET,
        sdc_gui::model::sets::DropChoice::Move,
    )
    .unwrap();
    idle(&mut m);
    m.set_slot_lock(SET, 4, true).unwrap();
    idle(&mut m);
    m
}

fn rows(p: &[FillProposal]) -> Vec<(&str, SlotKind, Option<&str>, Option<&str>)> {
    p.iter()
        .map(|r| {
            (
                r.item.as_str(),
                r.slot,
                r.replaces.as_deref(),
                r.blocked.as_deref(),
            )
        })
        .collect()
}

#[test]
fn proposals_come_from_the_engine_suffixes_with_replace_and_locked_rows() {
    let d = tempfile::tempdir().unwrap();
    let m = fixture(d.path());
    assert!(members(&m).contains(&"a/brick_n.png".to_string()));
    // `_g`, `_n`, `_p` are engine suffixes (engine::group::SUFFIXES); brick_n.png has another base name.
    assert!(engine::group::SUFFIXES.contains(&"g") && engine::group::SUFFIXES.contains(&"p"));
    assert_eq!(
        rows(&fill_proposals(&m, SET)),
        vec![
            ("a/wall_g.png", SlotKind::Emissive, None, None),
            ("a/wall_n.png", SlotKind::Normal, Some("brick_n.png"), None),
            ("a/wall_p.png", SlotKind::Height, None, Some("locked")),
        ]
    );
}

#[test]
fn only_the_ticked_rows_apply_as_one_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    let undo = m.history.undo.len();
    // The locked row is never applied, ticked or not.
    let n = m
        .fill_from_names(SET, &["a/wall_n.png".into(), "a/wall_p.png".into()])
        .unwrap();
    assert_eq!(n, 1);
    idle(&mut m);
    let mem = members(&m);
    assert!(mem.contains(&"a/wall_n.png".to_string()));
    assert!(!mem.contains(&"a/brick_n.png".to_string()), "replaced");
    assert!(!mem.contains(&"a/wall_g.png".to_string()), "not ticked");
    assert!(!mem.contains(&"a/wall_p.png".to_string()), "locked");
    assert_eq!(m.history.undo.len(), undo + 1);
    m.undo();
    idle(&mut m);
    assert!(members(&m).contains(&"a/brick_n.png".to_string()));
    assert!(m.fill_from_names(SET, &["a/wall_p.png".into()]).is_err());
}

/// a/wall (diffuse only) with a `_cnr` and an `_f` beside it, neither yet a member (`_g` and `_sk` share slot 3 the
/// same way, but `_sk` needs a skin set, so this pins the slot 7 pair).
fn clash_fixture(dir: &std::path::Path) -> AppModel {
    let a = dir.join("textures/a");
    std::fs::create_dir_all(&a).unwrap();
    ImageBuffer::from_fn(16, 16, |x, y| Rgb([(x * 16) as u8, (y * 16) as u8, 90u8]))
        .save(a.join("wall.png"))
        .unwrap();
    for n in ["wall_cnr.png", "wall_f.png"] {
        ImageBuffer::from_fn(16, 16, |_, _| Rgb([128u8, 128, 255]))
            .save(a.join(n))
            .unwrap();
    }
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    for n in ["wall_cnr", "wall_f"] {
        let k = format!("a/{n}.png");
        if members(&m).contains(&k) {
            m.remove_member(SET, &k).unwrap();
            idle(&mut m);
        }
    }
    m
}

#[test]
fn a_batch_never_adds_both_cnr_and_f() {
    let d = tempfile::tempdir().unwrap();
    let m = clash_fixture(d.path());
    let p = fill_proposals(&m, SET);
    let blocked = |n: &str| {
        p.iter()
            .find(|r| r.name == n)
            .and_then(|r| r.blocked.clone())
    };
    let free = |a: &str, b: &str| blocked(a).is_none() as u8 + blocked(b).is_none() as u8;
    assert_eq!(free("wall_cnr.png", "wall_f.png"), 1, "{p:?}");
}

fn harness(m: AppModel) -> Harness<'static, (AppModel, State)> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 900.0))
        .build_ui_state(
            |ui, (model, state): &mut (AppModel, State)| sdc_gui::ui::draw_with(ui, model, state),
            (m, State::default()),
        );
    h
}

fn open(h: &mut Harness<'static, (AppModel, State)>) {
    let p = fill_proposals(&h.state().0, SET);
    h.state_mut().1.drops.pending = Some(Pending::FillNames {
        set: SET.into(),
        ticks: vec![true; p.len()],
        rows: p,
        changed: false,
    });
    h.run();
    h.run();
}

#[test]
fn the_dialog_lists_rows_esc_cancels_and_enter_applies() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(fixture(d.path()));
    h.run();
    open(&mut h);
    h.get_by_label_contains("Fill a/wall from names");
    h.get_by_label_contains("replaces brick_n.png");
    h.get_by_label_contains("locked");
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    assert!(h.state().1.drops.pending.is_none());
    assert!(members(&h.state().0).contains(&"a/brick_n.png".to_string()));
    open(&mut h);
    // Untick wall_g.png, then Enter applies the rest.
    if let Some(Pending::FillNames { ticks, .. }) = &mut h.state_mut().1.drops.pending {
        ticks[0] = false;
    }
    h.run();
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    assert!(h.state().1.drops.pending.is_none());
    idle(&mut h.state_mut().0);
    let mem = members(&h.state().0);
    assert!(mem.contains(&"a/wall_n.png".to_string()));
    assert!(!mem.contains(&"a/wall_g.png".to_string()));
}

/// a/wall shares its normal from a/brick, whose own normal is on its way there: that plan is still out, so a/wall's
/// slot looks empty.
fn the_lender_gains_a_file(dir: &std::path::Path) -> AppModel {
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    let a = dir.join("textures/a");
    for n in ["wall", "brick"] {
        colour(&a.join(format!("{n}.png")), 90);
        flat(&a.join(format!("{n}_n.png")));
    }
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    m.remove_member(SET, "a/wall_n.png").unwrap();
    idle(&mut m);
    if members(&m).contains(&"a/wall_g.png".to_string()) {
        m.remove_member(SET, "a/wall_g.png").unwrap();
        idle(&mut m);
    }
    m.remove_member("a/brick", "a/brick_n.png").unwrap();
    m.edit_docs("t", None, true, |_, s| {
        s.set_borrow(SET, 2, Some("a/brick"))
    });
    idle(&mut m);
    assert_eq!(normal(&m), None, "premise: the lender has no normal");
    assert_eq!(
        m.drop_choice("a/brick_n.png", "a/brick", DropChoice::Move),
        DropOutcome::Joined
    );
    assert!(m.full_plan_pending(), "premise: no plan in between");
    m
}

/// The normal a/wall shows.
fn normal(m: &AppModel) -> Option<String> {
    let views = set_views(m);
    let v = views.iter().find(|v| v.id == SET).unwrap();
    let fill = v.slots.get(&SlotKind::Normal);
    fill.and_then(sdc_gui::model::sets::SlotFill::item)
        .map(str::to_string)
}

/// Note PB9: filling a/wall before that plan lands would leave the line beside the new file, so it waits; then the line
/// fills the slot, and the fill replaces it.
#[test]
fn fill_from_names_waits_while_the_lender_gains_a_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = the_lender_gains_a_file(d.path());
    let before = m.sets_doc.as_ref().unwrap().text();
    let fill = |m: &mut AppModel| m.fill_from_names(SET, &["a/wall_n.png".into()]);
    assert_eq!(
        fill(&mut m),
        Err("Tessalith is still planning. Try again in a moment.".into())
    );
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before);
    idle(&mut m);
    assert_eq!(normal(&m).as_deref(), Some("a/brick_n.png"));
    assert_eq!(fill(&mut m), Ok(1));
    idle(&mut m);
    assert_eq!(normal(&m).as_deref(), Some("a/wall_n.png"));
}

/// Review 9a-1: the same setup, with another set's normal duplicated into a/wall. The slot looks empty, so Duplicate
/// would not ask Replace and the line would cover the copy once the lender has its file: it waits, and copies nothing.
#[test]
fn a_duplicate_into_a_sharing_slot_waits_while_the_lender_gains_a_file() {
    use sdc_gui::model::sets::{DropChoice, DropOutcome, SlotFill};
    let d = tempfile::tempdir().unwrap();
    flat(&d.path().join("textures/a/plank_n.png"));
    let mut m = the_lender_gains_a_file(d.path());
    let files = || {
        let mut f: Vec<_> = std::fs::read_dir(d.path().join("textures/a"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        f.sort();
        f
    };
    let before = (m.sets_doc.as_ref().unwrap().text(), files());
    let duplicate = |m: &mut AppModel| m.drop_choice("a/plank_n.png", SET, DropChoice::Duplicate);
    assert_eq!(
        duplicate(&mut m),
        DropOutcome::Refused("Tessalith is still planning. Try again in a moment.".into())
    );
    assert_eq!((m.sets_doc.as_ref().unwrap().text(), files()), before);
    idle(&mut m);
    assert_eq!(
        duplicate(&mut m),
        DropOutcome::AskReplace {
            kind: SlotKind::Normal,
            existing: SlotFill::Borrowed {
                from: "a/brick".into(),
                item: "a/brick_n.png".into()
            }
        }
    );
}

/// Review 9a-4: the dialog opens while the lender's plan is out, so its row replaces nothing. The plan lands under it.
/// Fill then writes nothing: the rows are drawn again, the changed one unticked and the other tick kept, with a line
/// that says so. The next Fill applies what the dialog shows.
#[test]
fn a_fill_dialog_whose_list_changed_shows_it_before_it_writes() {
    const CHANGED: &str =
        "The list changed while this was open. Check the unticked rows, then Fill again.";
    let d = tempfile::tempdir().unwrap();
    colour(&d.path().join("textures/a/wall_g.png"), 90);
    let mut h = harness(the_lender_gains_a_file(d.path()));
    let ticks = |h: &Harness<'static, (AppModel, State)>| match &h.state().1.drops.pending {
        Some(Pending::FillNames { rows, ticks, .. }) => rows
            .iter()
            .zip(ticks)
            .map(|(r, t)| (r.name.clone(), r.replaces.clone(), *t))
            .collect::<Vec<_>>(),
        p => panic!("{p:?}"),
    };
    open(&mut h);
    let row = |name: &str, replaces: Option<&str>, tick| {
        (name.to_string(), replaces.map(str::to_string), tick)
    };
    assert_eq!(
        ticks(&h),
        [row("wall_g.png", None, true), row("wall_n.png", None, true)],
        "premise"
    );
    idle(&mut h.state_mut().0);
    assert_eq!(normal(&h.state().0).as_deref(), Some("a/brick_n.png"));
    let before = h.state().0.sets_doc.as_ref().unwrap().text();
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    assert_eq!(h.state().0.sets_doc.as_ref().unwrap().text(), before);
    h.get_by_label(CHANGED);
    h.get_by_label_contains("replaces brick_n.png");
    let shown = [
        row("wall_g.png", None, true),
        row("wall_n.png", Some("brick_n.png"), false),
    ];
    assert_eq!(ticks(&h), shown);
    let tick_all_and_fill = |h: &mut Harness<'static, (AppModel, State)>| {
        if let Some(Pending::FillNames { ticks, .. }) = &mut h.state_mut().1.drops.pending {
            ticks.fill(true);
        }
        h.run();
        h.key_press(eframe::egui::Key::Enter);
        h.run();
    };
    // a/wall owns the file it shared: the row reads the same, but Fill would now take the file out of the set.
    let m = &mut h.state_mut().0;
    m.edit_docs("t", None, true, |_, s| {
        s.set_borrow(SET, 2, None);
        s.add_member(SET, "a/brick_n.png");
    });
    idle(m);
    let before = m.sets_doc.as_ref().unwrap().text();
    tick_all_and_fill(&mut h);
    assert_eq!(h.state().0.sets_doc.as_ref().unwrap().text(), before);
    assert_eq!(ticks(&h), shown);
    tick_all_and_fill(&mut h);
    assert!(h.state().1.drops.pending.is_none());
    idle(&mut h.state_mut().0);
    assert_eq!(normal(&h.state().0).as_deref(), Some("a/wall_n.png"));
}

/// Review 9a-7: the dialog opens while its one file is already on its way into the set. Once that lands nothing is left,
/// so Fill says so and offers only OK.
#[test]
fn a_fill_dialog_whose_list_emptied_only_closes() {
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("textures/a");
    colour(&a.join("wall.png"), 90);
    flat(&a.join("wall_n.png"));
    let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    m.remove_member(SET, "a/wall_n.png").unwrap();
    idle(&mut m);
    assert_eq!(
        m.drop_choice("a/wall_n.png", SET, DropChoice::Move),
        DropOutcome::Joined
    );
    assert!(m.full_plan_pending(), "premise: no plan in between");
    let mut h = harness(m);
    open(&mut h);
    assert!(
        matches!(&h.state().1.drops.pending, Some(Pending::FillNames { rows, .. }) if rows.len() == 1),
        "premise"
    );
    idle(&mut h.state_mut().0);
    let before = h.state().0.sets_doc.as_ref().unwrap().text();
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    h.get_by_label("Nothing is left to fill. No other file in a/wall's folder has its base name and a suffix Tessalith knows.");
    assert!(h.query_by_label("Fill").is_none());
    assert!(h.query_by_label("Cancel").is_none());
    h.get_by_label("OK").click();
    h.run();
    assert!(h.state().1.drops.pending.is_none());
    assert_eq!(h.state().0.sets_doc.as_ref().unwrap().text(), before);
}

/// Review 9a-9: the fast re-plan landing does not end that wait. Any edit of another texture has the full plan behind its
/// partial, and the sharing line is judged on a full plan only.
#[test]
fn a_duplicate_into_a_sharing_slot_waits_behind_a_partial() {
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    use sdc_gui::worker::WorkerMsg;
    use std::time::Instant;
    let d = tempfile::tempdir().unwrap();
    flat(&d.path().join("textures/a/plank_n.png"));
    let mut m = the_lender_gains_a_file(d.path());
    idle(&mut m);
    m.hold_plan_results = true;
    m.set_format("a/wall.png", Format::Bc7, ColorTag::Unorm);
    let seq = m.edit_seq;
    assert!(seq > m.applied_seq, "premise: the edit plans");
    let (mut partial, mut full) = (None, None);
    let end = Instant::now() + Duration::from_secs(60);
    while partial.is_none() || full.is_none() {
        assert!(Instant::now() < end, "plan messages did not arrive");
        m.poll();
        let now = m.generation();
        for x in m.take_held() {
            match x {
                WorkerMsg::Partial { seq: s, .. } if s == seq => partial = Some(x),
                WorkerMsg::Planned { generation, .. } if generation == now => full = Some(x),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    m.handle_held(partial.unwrap());
    assert!(
        !m.plan_wait() && m.full_plan_pending(),
        "premise: only the partial landed"
    );
    let files = || {
        let mut f: Vec<_> = std::fs::read_dir(d.path().join("textures/a"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        f.sort();
        f
    };
    let before = (m.sets_doc.as_ref().unwrap().text(), files());
    let duplicate = |m: &mut AppModel| m.drop_choice("a/plank_n.png", SET, DropChoice::Duplicate);
    assert_eq!(
        duplicate(&mut m),
        DropOutcome::Refused("Tessalith is still planning. Try again in a moment.".into())
    );
    assert_eq!((m.sets_doc.as_ref().unwrap().text(), files()), before);
    m.handle_held(full.unwrap());
    assert!(!m.full_plan_pending(), "premise");
    assert!(matches!(
        duplicate(&mut m),
        DropOutcome::AskReplace {
            kind: SlotKind::Normal,
            ..
        }
    ));
}
