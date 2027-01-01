//! Notes JW1 to JW7: set cards and dragging (owner additions A4 to A9).
use crate::support;
use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::sets::{
    set_views, slot_shown, BorrowOccupant, DropChoice, DropOutcome, SetView, SlotCommand, SlotFill,
    SlotKind, SlotShown,
};
use sdc_gui::model::AppModel;
use sdc_gui::ui::sets_column::{Pending, DEFAULT_HINT, DEFAULT_HOVER, DEFAULT_SUFFIX};
use sdc_gui::ui::State;
use std::path::Path;
use std::time::Duration;
use support::idle;
use support::*;

const ROCK: &str = "landscape/rock01";

#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// "no file yet" is in the strip's captions only.
fn strip_painted(h: &H) -> bool {
    shapes(h)
        .iter()
        .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text().contains("no file yet")))
}

/// Note NS5 (reverses JW2's strip): a drop from Explorer opens the folder and never fills a slot, so the strip does
/// not lie. A strip left from an in-app drag released off every card must not return either.
#[test]
fn an_explorer_drag_over_a_card_shows_no_strip() {
    use sdc_gui::model::Dialog;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()));
    h.run();
    h.run();
    let card = card_of(&h, ROCK);
    let from = outside_sets(&h, "leaf.png").rect().center();
    drag_over(&mut h, from, card.center(), egui::Modifiers::NONE);
    assert_eq!(
        h.state().1.drops.strip.as_ref().map(|s| s.0.as_str()),
        Some(ROCK),
        "premise: the in-app drag opens the strip"
    );
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(2);
    h.event(pointer_button(from, false, egui::Modifiers::NONE));
    h.run_steps(3);
    assert_eq!(
        h.state().1.drops.strip,
        None,
        "premise: released off every card"
    );
    let members = set_views(&h.state().0)
        .into_iter()
        .map(|v| (v.id, v.members))
        .collect::<Vec<_>>();
    h.hover_at(card.center());
    h.input_mut()
        .hovered_files
        .push(egui::HoveredFile::default());
    for frame in 2..=4 {
        h.step();
        assert!(!strip_painted(&h), "frame {frame}: a strip painted");
        assert_eq!(h.state().1.drops.strip, None, "frame {frame}: st.strip");
    }
    let path = h.state().0.root.clone().unwrap().join(LEAF);
    let folder = path.parent().unwrap().to_owned();
    h.input_mut().hovered_files.clear();
    h.input_mut()
        .dropped_files
        .push(std::sync::Arc::new(Dropped(path)));
    h.step();
    assert!(matches!(&h.state().0.dialog, Some(Dialog::OpenUnsaved(p)) if p == &folder));
    h.run_steps(2);
    assert!(h.state().1.drops.pending.is_none(), "no set act fired");
    let after = set_views(&h.state().0)
        .into_iter()
        .map(|v| (v.id, v.members))
        .collect::<Vec<_>>();
    assert_eq!(after, members);
}

#[test]
fn files_dragged_outside_the_cards_keep_polling_until_they_leave() {
    use sdc_gui::ui::paint_counts::Work::DropPosition;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()));
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run();
    let poll = Duration::from_millis(50);
    let before = DropPosition.count();
    let polls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&polls);
    h.ctx.set_repaint_observer(move |info| {
        if info.delay == poll {
            seen.fetch_add(1, Ordering::Relaxed);
        }
    });
    let delay = |h: &H| h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    h.input_mut()
        .hovered_files
        .push(egui::HoveredFile::default());
    h.run_steps(3);
    assert!(h.state().1.drops.strip.is_none());
    assert_eq!(
        DropPosition.count() - before,
        3,
        "one cursor read per hover frame"
    );
    assert_eq!(
        polls.load(Ordering::Relaxed),
        3,
        "one 50 ms request per hover frame"
    );
    assert!(
        delay(&h) <= poll,
        "files outside a card still need a repaint"
    );
    h.step();
    assert!(delay(&h) <= poll, "keep polling every hover frame");
    h.input_mut().hovered_files.clear();
    h.run_steps(3);
    assert!(delay(&h) > poll, "polling stops when the files leave");
    assert_eq!(
        DropPosition.count() - before,
        4,
        "idle frames skip the cursor read"
    );
    assert_eq!(
        polls.load(Ordering::Relaxed),
        4,
        "no hover, no more requests"
    );
}

/// `pbr_ready` with a new set from leaf (pbr_albedo, Vanilla target) that borrows rock01's normal; returns the model,
/// that set's id, and the normal's key.
fn leaf_borrows_normal(dir: &std::path::Path) -> (sdc_gui::model::AppModel, String, String) {
    let (mut m, id) = leaf_set(dir);
    let normal = key_of(&m, "rock01_normal.png");
    assert_eq!(
        m.drop_choice(&normal, &id, DropChoice::Share),
        DropOutcome::Joined
    );
    idle(&mut m);
    (m, id, normal)
}

fn leaf_set(dir: &Path) -> (AppModel, String) {
    let mut m = pbr_ready(dir);
    let leaf = key_of(&m, "leaf.png");
    m.set_field(&leaf, "subtype", serde_json::json!("pbr_albedo"));
    idle(&mut m);
    let id = m.drop_new_set(&leaf).unwrap();
    idle(&mut m);
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    (m, id)
}

fn key_of(m: &sdc_gui::model::AppModel, name: &str) -> String {
    m.items
        .iter()
        .find(|i| i.name == name)
        .unwrap_or_else(|| panic!("no item {name}"))
        .key
        .clone()
}

/// A drawn card has both its full-id card node and a position label inside it.
fn try_card_of(h: &H, id: &str) -> Option<egui::Rect> {
    let prefix = format!("Set {id}, position ");
    let node = h.query_by_label_contains(&prefix)?;
    let rect = node.rect();
    let label = node.accesskit_node().label()?;
    let position = format!("Position {}", label.strip_prefix(&prefix)?);
    let drawn = h
        .query_all_by_label(&position)
        .any(|n| rect.contains_rect(n.rect()));
    drawn.then_some(rect)
}

fn card_of(h: &H, id: &str) -> egui::Rect {
    try_card_of(h, id).unwrap_or_else(|| panic!("{id}'s card is not drawn"))
}

fn on_card_of<'a>(h: &'a H, id: &str, label: &'a str) -> Vec<egui_kittest::Node<'a>> {
    let card = card_of(h, id);
    h.query_all_by_label(label)
        .filter(|n| card.contains_rect(n.rect()))
        .collect()
}

/// Press at `at`, drag to `to`, and release with `release` held.
fn drag_to(h: &mut H, at: egui::Pos2, to: egui::Pos2, release: egui::Modifiers) {
    drag_with_modifiers(h, at, to, egui::Modifiers::NONE, release);
}

fn drag_with_modifiers(
    h: &mut H,
    at: egui::Pos2,
    to: egui::Pos2,
    start: egui::Modifiers,
    release: egui::Modifiers,
) {
    drag_over(h, at, to, start);
    h.event(egui::Event::ModifiersChanged(release));
    h.run_steps(1);
    h.event(pointer_button(to, false, release));
    h.run_steps(3);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
}

fn pointer_button(pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    }
}

fn drag_over(h: &mut H, at: egui::Pos2, to: egui::Pos2, start: egui::Modifiers) {
    h.event(egui::Event::ModifiersChanged(start));
    h.run_steps(1);
    h.hover_at(at);
    h.run();
    h.event(pointer_button(at, true, start));
    h.run();
    for step in 1..=6 {
        h.event(egui::Event::PointerMoved(
            at + (to - at) * (step as f32 / 6.0),
        ));
        h.run_steps(2);
    }
}

/// Note JW4: dropping a shared chip on another card shares it there through the card's real zone, with no dialog.
#[test]
fn a_shared_chip_dragged_onto_a_card_shares_it_with_no_question() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, leaf, _normal) = leaf_borrows_normal(d.path());
    let odd = m
        .items
        .iter()
        .find(|i| i.name == "odd.png")
        .unwrap()
        .key
        .clone();
    let other = m.drop_new_set(&odd).unwrap();
    idle(&mut m);
    let mut h = harness(m);
    h.run();
    h.run();
    let from = on_card_of(&h, &leaf, "N")[0].rect().center();
    let to = card_of(&h, &other).center();
    drag_to(&mut h, from, to, egui::Modifiers::NONE);
    assert_eq!(h.state().1.drops.pending, None, "no question");
    idle(&mut h.state_mut().0);
    let v = set_views(&h.state().0)
        .into_iter()
        .find(|v| v.id == other)
        .unwrap();
    assert!(
        matches!(v.slots.get(&SlotKind::Normal), Some(SlotFill::Borrowed { from, .. }) if from == ROCK),
        "{:?}",
        v.slots
    );
}

fn filled_normal(dir: &Path) -> (AppModel, String, String, String, String) {
    let (mut m, leaf, normal) = leaf_borrows_normal(dir);
    let odd = key_of(&m, "odd.png");
    let other = m.drop_new_set(&odd).unwrap();
    idle(&mut m);
    assert_eq!(
        m.drop_choice(&normal, &other, DropChoice::Duplicate),
        DropOutcome::Joined
    );
    idle(&mut m);
    let base = other.rsplit('/').next().unwrap();
    let copy_key = key_of(&m, &format!("{base}_normal.png"));
    m.decide(
        &copy_key,
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::PbrNormal),
    );
    m.decide(
        &copy_key,
        sdc_gui::model::Answer::Green(engine::config::GreenConvention::Directx),
    );
    idle(&mut m);
    let v = set_views(&m).into_iter().find(|v| v.id == other).unwrap();
    let Some(SlotFill::Own { item: copy }) = v.slots.get(&SlotKind::Normal).cloned() else {
        panic!(
            "premise: the duplicate fills the normal slot: {:?}",
            v.slots
        )
    };
    (m, leaf, normal, other, copy)
}

/// Every painted text whose rect lies inside `r` (grown by 1): its text, its rect and its colour (the galley's first
/// section, which `paint_letter` paints in one colour).
fn painted_text_in(h: &H, r: egui::Rect) -> Vec<(String, egui::Rect, egui::Color32)> {
    shapes(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => {
                let rect = t.visual_bounding_rect();
                let colour = t
                    .galley
                    .job
                    .sections
                    .first()
                    .map_or(t.fallback_color, |s| s.format.color);
                let colour = if colour == egui::Color32::PLACEHOLDER {
                    t.fallback_color
                } else {
                    colour
                };
                r.expand(1.0)
                    .contains_rect(rect)
                    .then(|| (t.galley.text().to_string(), rect, colour))
            }
            _ => None,
        })
        .collect()
}

/// The AccessKit description of set `id`'s card node ("Set {id}, position …").
fn card_description(h: &H, id: &str) -> Option<String> {
    let prefix = format!("Set {id}, position ");
    h.query_all(egui_kittest::kittest::by())
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(&prefix))
        })
        .unwrap_or_else(|| panic!("{id}'s card node"))
        .accesskit_node()
        .description() // accesskit_consumer 0.39: `Option<String>` already
}

/// The sets whose cards are drawn now, with their rects (stand-ins of off-screen cards are skipped).
fn drawn_cards(h: &H) -> Vec<(String, egui::Rect)> {
    set_views(&h.state().0)
        .into_iter()
        .filter_map(|v| try_card_of(h, &v.id).map(|r| (v.id, r)))
        .collect()
}

/// `pbr_opened_plain` with leaf (Diffuse, alpha Cutout) and odd (Diffuse, small image acknowledged) decided, as
/// `support::decide_all` decides them: three cards, rock01 first.
fn three_cards(dir: &Path) -> AppModel {
    use engine::config::{AlphaPolicy, Subtype};
    use sdc_gui::model::Answer;
    let mut m = pbr_opened_plain(dir);
    m.decide("landscape/odd.png", Answer::Subtype(Subtype::Diffuse));
    m.decide(
        "landscape/odd.png",
        Answer::Acknowledge(engine::codes::Code::DimSmall),
    );
    m.decide("landscape/leaf.png", Answer::Subtype(Subtype::Diffuse));
    m.decide("landscape/leaf.png", Answer::Alpha(AlphaPolicy::Cutout));
    idle(&mut m);
    m
}

/// Puts `payload` in flight and hovers `at` over three frames (the payload pass, then the painted one each).
fn hover_with<P: Clone + Send + Sync + 'static>(h: &mut H, payload: P, at: egui::Pos2) {
    h.hover_at(at);
    h.run();
    for step in 1..=3 {
        egui::DragAndDrop::set_payload(&h.ctx, payload.clone());
        h.event(egui::Event::PointerMoved(at + egui::vec2(step as f32, 0.0)));
        h.run_steps(2);
    }
}

const LEAF: &str = "landscape/leaf.png";

/// Note JW1, NS4: the "{label}: no file yet" captions under the strip's letter grid `g`, each painted whole as one galley inside the outer rect (the grid, a 2 px gap and the
/// captions) and its paint clip, in grid order, below the boxes, with exactly 2 px between rows. Returns the outer rect
/// and the caption rects in grid order.
fn caption_rows(h: &H, g: egui::Rect, labels: &[&str]) -> (egui::Rect, Vec<egui::Rect>) {
    let mut found: Vec<Option<(egui::Rect, egui::Rect, f32)>> = vec![None; labels.len()];
    for c in &h.output().shapes {
        let mut flat = vec![];
        let mut stack = vec![&c.shape];
        while let Some(s) = stack.pop() {
            match s {
                egui::Shape::Vec(v) => stack.extend(v),
                s => flat.push(s),
            }
        }
        for s in flat {
            let egui::Shape::Text(t) = s else { continue };
            let text = t.galley.text();
            if let Some(i) = labels
                .iter()
                .position(|l| text == format!("{l}: no file yet"))
            {
                assert!(found[i].is_none(), "{} is painted twice", labels[i]);
                found[i] = Some((
                    t.galley.rect.translate(t.pos.to_vec2()),
                    c.clip_rect,
                    t.galley.size().y,
                ));
            }
        }
    }
    let rows: Vec<_> = found
        .iter()
        .zip(labels)
        .map(|(f, l)| f.unwrap_or_else(|| panic!("{l} is painted")))
        .collect();
    let galleys: f32 = rows.iter().map(|r| r.2).sum();
    let outer = egui::Rect::from_min_size(
        g.min,
        egui::vec2(
            g.width(),
            g.height() + 2.0 + galleys + 2.0 * (rows.len() - 1) as f32,
        ),
    );
    let mut prev_bottom = g.max.y - 4.0;
    for ((b, clip, _), label) in rows.iter().zip(labels) {
        assert!(
            outer.contains_rect(*b) && clip.contains_rect(*b),
            "{label}: {b:?} in {outer:?}, clip {clip:?}"
        );
        // the first row starts 2 px under the boxes (the grid's own 4 px padding sits below them), later rows 2 px
        // under the one before: grid order, none touching
        assert!(
            (b.min.y - prev_bottom - 2.0).abs() <= 0.01,
            "{label} is 2 px under the row before: {b:?} after {prev_bottom}"
        );
        prev_bottom = b.max.y;
    }
    assert!(
        (outer.max.y - prev_bottom - 4.0).abs() <= 0.01,
        "4 px of padding under the last caption: {outer:?} against {prev_bottom}"
    );
    (outer, rows.iter().map(|r| r.0).collect())
}

/// Note JW1, NS4: in a narrow Sets column the letter boxes wrap to the rows `chips_per_row` gives before the
/// captions are measured, the captions still fit the outer rect and the clip, and the strip owns the captions.
#[test]
fn the_strip_captions_hold_in_a_narrow_column() {
    use sdc_gui::ui::columns::DOCK_INSET;
    use sdc_gui::ui::sets_column::{chips_per_row, DragItem};
    let d = tempfile::tempdir().unwrap();
    // rock01 first, so its captions hang over the cards below it
    let mut m = three_cards(d.path());
    assert!(m.reorder_set(ROCK, 0));
    idle(&mut m);
    let mut h = harness(m);
    h.ctx.data_mut(|d| {
        d.insert_persisted(sdc_gui::ui::panel_ids::chosen_width_id("sets"), 200.0_f32)
    });
    h.run();
    h.run();
    let card = card_of(&h, ROCK);
    let from = outside_sets(&h, "leaf.png").rect().center();
    drag_over(&mut h, from, card.center(), egui::Modifiers::NONE);
    assert!(egui::DragAndDrop::payload::<DragItem>(&h.ctx).is_some());
    let (set, r, _) = h.state().1.drops.strip.clone().expect("a strip on rock01");
    assert_eq!(set, ROCK);
    // the boxes' rows: the card's chips a row, as the card's own chip rows count them
    let frame_x = egui::Frame::group(&h.ctx.global_style())
        .total_margin()
        .sum()
        .x
        + 2.0 * DOCK_INSET;
    let per_row = chips_per_row(card.width(), frame_x);
    let rows = 4_usize.div_ceil(per_row);
    assert!(
        rows >= 2,
        "premise: the four boxes wrap at this width: {per_row} a row"
    );
    let drawn: std::collections::BTreeSet<i32> = painted_text_in(&h, r)
        .iter()
        .filter(|(t, ..)| ["G", "P", "CNR", "S"].contains(&t.as_str()))
        .map(|(_, at, _)| at.max.y.round() as i32)
        .collect();
    assert_eq!(drawn.len(), rows, "{per_row} boxes a row: {drawn:?}");
    let grid_h = 8.0 + rows as f32 * 32.0 + (rows - 1) as f32 * 8.0;
    let labels = [
        "PBR emissive",
        "Height (parallax)",
        "PBR coat normal",
        "PBR subsurface or coat colour",
    ];
    let (outer, captions) = caption_rows(
        &h,
        egui::Rect::from_min_size(r.min, egui::vec2(r.width(), grid_h)),
        &labels,
    );
    assert_eq!(r, outer, "the owned rect is the grid and the captions");
    let at = captions.last().unwrap().center();
    let others = drawn_cards(&h);
    assert!(
        others.iter().any(|(id, c)| id != ROCK && c.contains(at)),
        "premise: the last caption lies over another card: {at:?} in {others:?}"
    );
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(2);
    assert_eq!(
        h.state().1.drops.strip.as_ref().map(|s| s.0.as_str()),
        Some(ROCK),
        "a pointer over a caption keeps the strip"
    );
    egui::DragAndDrop::clear_payload(&h.ctx);
    h.run();
    assert_eq!(
        h.state().1.drops.strip,
        None,
        "the strip goes with the drag"
    );
}

/// Note JW1 (A4-1, A4-2, A4-3): rock01's empty slots (G, P, CNR, S under plain PBR) are not drawn at rest, are listed
/// in the card's description, and float in a strip under a dragged texture or a dragged share, never under a dragged
/// set. The strip's letters are dim and sit in their boxes where the D chip's letter sits (HP9).
#[test]
fn empty_slots_hide_at_rest_and_float_under_a_dragged_image() {
    use sdc_gui::ui::sets_column::{DragBorrow, DragItem, DragSet};
    const LINE: &str = "Empty: G, P, CNR, S";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.invalidate_views();
    let v = view(&m, ROCK);
    // `shader.rs` l.86: plain PBR's optional slots are _g, _s, _cnr, _f, _p; slot 7 shows Coat (CNR).
    assert_eq!(
        v.empty,
        [
            SlotKind::Emissive,
            SlotKind::Height,
            SlotKind::Coat,
            SlotKind::Subsurface
        ],
        "premise: rock01's empty slots under plain PBR, in row order"
    );
    assert_eq!(v.empty_line, LINE);
    let mut h = harness(m);
    h.run();
    h.run();
    let card = card_of(&h, ROCK);
    for l in ["G", "P", "CNR", "S"] {
        assert!(
            on_card_of(&h, ROCK, &format!("{l}, empty")).is_empty(),
            "no empty {l} chip at rest"
        );
    }
    assert_eq!(card_description(&h, ROCK).as_deref(), Some(LINE));
    assert_eq!(h.state().1.drops.strip, None);
    // 3d-R2: the explanations live in the strip and the legend, never on a resting card
    assert!(
        !shapes(&h)
            .iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text().contains("no file yet"))),
        "a resting card paints no empty-slot caption"
    );
    // the D chip's letter offset, to compare the strip's letters with (HP9)
    let d_chip = on_card_of(&h, ROCK, "D")[0].rect();
    let d_text = painted_text_in(&h, d_chip)
        .iter()
        .find(|(t, ..)| t == "D")
        .expect("the D letter")
        .1;
    hover_with(&mut h, DragSet(ROCK.into()), card.center());
    assert_eq!(
        h.state().1.drops.strip,
        None,
        "a dragged set is not an image"
    );
    egui::DragAndDrop::clear_payload(&h.ctx);
    h.run();
    hover_with(&mut h, DragItem(LEAF.into()), card.center());
    let (set, r, _) = h
        .state()
        .1
        .drops
        .strip
        .clone()
        .expect("a strip under a dragged texture");
    assert_eq!(set, ROCK);
    // four boxes at five per row (JJ2): the letter grid is 4·32 + 3·16 + 2·4 wide and 32 + 2·4 high, and the
    // captions hang below it
    assert_eq!(r.width(), 184.0);
    assert!(
        (r.min.x - card.min.x).abs() <= 1.0 && (r.min.y - (card.max.y + 2.0)).abs() <= 1.0,
        "{r:?} under {card:?}"
    );
    // the owned rect is the 40 px letter grid with the captions hanging below it
    let labels = [
        "PBR emissive",
        "Height (parallax)",
        "PBR coat normal",
        "PBR subsurface or coat colour",
    ];
    let (outer, _) = caption_rows(
        &h,
        egui::Rect::from_min_size(r.min, egui::vec2(r.width(), 40.0)),
        &labels,
    );
    assert_eq!(r, outer);
    let dim = sdc_gui::ui::sets_column::dim_letter_colour(&h.ctx.global_style().visuals);
    let texts = painted_text_in(&h, r);
    for (i, l) in ["G", "P", "CNR", "S"].into_iter().enumerate() {
        let (_, at, c) = texts
            .iter()
            .find(|(t, ..)| t == l)
            .unwrap_or_else(|| panic!("{l} in the strip: {texts:?}"));
        assert_eq!(*c, dim, "{l} is dim");
        let cell = egui::Rect::from_min_size(
            r.min + egui::vec2(4.0 + i as f32 * 48.0, 4.0),
            egui::vec2(32.0, 32.0),
        );
        let (off, expected) = if l.len() == 1 {
            (at.min - cell.min, d_text.min - d_chip.min)
        } else {
            (
                at.left_bottom() - cell.left_bottom(),
                d_text.left_bottom() - d_chip.left_bottom(),
            )
        };
        assert!(
            (off - expected).length() <= 1.0,
            "{l}: offset {off:?} against the D chip's {expected:?}"
        );
    }
    assert_eq!(card_of(&h, ROCK), card, "the card did not change size");
    egui::DragAndDrop::clear_payload(&h.ctx);
    h.run();
    assert_eq!(
        h.state().1.drops.strip,
        None,
        "the strip goes with the drag"
    );
    hover_with(
        &mut h,
        DragBorrow {
            item: NORMAL.into(),
            from: ROCK.into(),
        },
        card.center(),
    );
    assert!(
        h.state().1.drops.strip.is_some(),
        "a dragged share is an image too"
    );
    egui::DragAndDrop::clear_payload(&h.ctx);
}

/// Review Focus 5 (owner: "Floating strip"; FM32): no card's measured height or rect moves during a drag.
#[test]
fn no_card_changes_height_while_an_image_is_dragged() {
    use sdc_gui::ui::sets_column::DragItem;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(three_cards(d.path()));
    h.run();
    h.run();
    let before = drawn_cards(&h);
    assert!(
        before.len() >= 2,
        "premise: several cards are drawn: {before:?}"
    );
    let heights = h.state().1.drops.card_h.clone();
    let at = card_of(&h, ROCK).center();
    hover_with(&mut h, DragItem(LEAF.into()), at);
    assert!(
        h.state().1.drops.strip.is_some(),
        "premise: the strip is up"
    );
    assert_eq!(h.state().1.drops.card_h, heights);
    assert_eq!(drawn_cards(&h), before, "every drawn card keeps its rect");
    egui::DragAndDrop::clear_payload(&h.ctx);
}

/// Review Focus 1, ruling A4-4: "a release on the strip goes to the STRIP'S OWN card (the hovered card whose empty
/// slots it shows); a card the strip happens to cover takes nothing". The covered card shows no outline either.
#[test]
fn a_drop_on_the_strip_goes_to_its_card_not_the_one_under_it() {
    use sdc_gui::ui::sets_column::DragItem;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(three_cards(d.path()));
    h.run();
    h.run();
    let cards = drawn_cards(&h);
    // the first drawn card with an empty slot whose strip covers another drawn card
    let mut found = None;
    for (id, card) in &cards {
        hover_with(&mut h, DragItem(LEAF.into()), card.center());
        let strip = h.state().1.drops.strip.clone().map(|s| s.1);
        egui::DragAndDrop::clear_payload(&h.ctx);
        h.run();
        let Some(strip) = strip else { continue };
        if let Some((under, _)) = cards
            .iter()
            .find(|(o, r)| o != id && r.contains(strip.center()))
        {
            found = Some((id.clone(), *card, strip, under.clone()));
            break;
        }
    }
    let (owner, card, strip, under) = found.expect("premise: a strip covers another card");
    // The payload is a member of the covered card. Dropped on the covered card it would change nothing (it is
    // already there), so only a drop on the strip's card can make `landed` the owner.
    // The drag starts on the member's own Textures-column widget, so the payload is the real one: a press on a chip of
    // the owner's card would start a drag of that chip's own member instead.
    let member = view(&h.state().0, &under).members[0].clone();
    let source = h.state().0.item(&member).unwrap();
    let from = if source.helper.is_some() {
        helper_source(&h, &source.name)
    } else {
        outside_sets(&h, &source.name).rect().center()
    };
    let active = h.ctx.global_style().visuals.widgets.active.bg_stroke;
    drag_over(&mut h, from, card.center(), egui::Modifiers::NONE);
    assert!(
        egui::DragAndDrop::payload::<DragItem>(&h.ctx).is_some_and(|p| p.0 == member),
        "premise: {member} is in flight"
    );
    let edge = if strip.center().y > card.center().y {
        (card.bottom() + strip.top()) / 2.0
    } else {
        (card.top() + strip.bottom()) / 2.0
    };
    let gap = egui::pos2(strip.center().x, edge);
    assert!(
        !strip.contains(gap) && !card.contains(gap),
        "one frame strictly in the gap"
    );
    for p in [gap, strip.center(), strip.center()] {
        h.event(egui::Event::PointerMoved(p));
        h.run_steps(2);
        assert_eq!(
            h.state().1.drops.strip.as_ref().map(|s| s.0.as_str()),
            Some(owner.as_str())
        );
    }
    let under_rect = card_of(&h, &under);
    assert!(
        !shapes(&h).iter().any(|s| matches!(s, egui::Shape::Rect(r)
            if (r.rect.min - under_rect.min).length() < 1.0 && r.stroke == active)),
        "the covered card shows no drop outline"
    );
    assert_eq!(
        h.state().1.drops.strip.as_ref().map(|s| s.0.clone()),
        Some(owner.clone()),
        "the strip stays its card's"
    );
    h.event(pointer_button(strip.center(), false, egui::Modifiers::NONE));
    h.run_steps(3);
    let landed = match &h.state().1.drops.pending {
        Some(Pending::Replace { set, .. }) | Some(Pending::Choice { set, .. }) => Some(set.clone()),
        Some(other) => panic!("{other:?}"),
        None => set_views(&h.state().0)
            .into_iter()
            .find(|v| v.members.contains(&member))
            .map(|v| v.id),
    };
    assert_eq!(
        landed.as_deref(),
        Some(owner.as_str()),
        "dropped on the strip's card, not {under}"
    );
}

/// Note JW1: when the strip flips up, the covered card draws first and must leave the release for its owner.
#[test]
fn a_flipped_strip_takes_the_drop_before_the_card_under_it() {
    let d = tempfile::tempdir().unwrap();
    let m = three_cards(d.path());
    // rock01 stays last of three: the outer rect (grid and captions, about 100 high) needs two cards of room above
    // it to flip into; with rock01 second it no longer fits and clamps over the card.
    assert_eq!(set_views(&m).last().map(|v| v.id.as_str()), Some(ROCK));
    let mut h = harness(m);
    h.run();
    let cards = drawn_cards(&h);
    let first = cards[0].1;
    let (under, _) = cards[1].clone();
    assert_ne!(under, ROCK);
    let bottom = first.top() + h.state().1.drops.view.unwrap().1;
    let height = 1000.0 - (bottom - card_of(&h, ROCK).bottom()) + 8.0;
    h.set_size(egui::vec2(1600.0, height));
    h.run();
    let card = card_of(&h, ROCK);
    let member = view(&h.state().0, &under).members[0].clone();
    let from = outside_sets(&h, &h.state().0.item(&member).unwrap().name)
        .rect()
        .center();
    drag_over(&mut h, from, card.center(), egui::Modifiers::NONE);
    let (_, strip, _) = h.state().1.drops.strip.clone().expect("strip on rock01");
    assert!(
        strip.bottom() <= card.top() && card_of(&h, &under).contains(strip.center()),
        "{strip:?} above {card:?}"
    );
    // 3d-T5-3: the letter grid is the side next to the card, a 2 px bridge away; the captions sit above it
    assert!(
        strip.height() > 40.0,
        "the owned rect holds the captions too"
    );
    assert!(
        (card.top() - strip.bottom() - 2.0).abs() <= 0.5,
        "the grid touches the card side: {strip:?} over {card:?}"
    );
    let captions = flipped_captions(&h, flipped_grid(strip));
    assert_eq!(
        captions.len(),
        4,
        "one caption per empty slot: {captions:?}"
    );
    h.hover_at(egui::pos2(
        strip.center().x,
        (strip.bottom() + card.top()) / 2.0,
    ));
    h.run_steps(2);
    h.hover_at(strip.center());
    h.run_steps(2);
    assert_eq!(
        h.state().1.drops.strip.as_ref().map(|s| s.0.as_str()),
        Some(ROCK)
    );
    h.event(pointer_button(strip.center(), false, egui::Modifiers::NONE));
    h.run_steps(3);
    assert!(
        matches!(&h.state().1.drops.pending, Some(Pending::Choice { set, .. } | Pending::Replace { set, .. }) if set == ROCK),
        "the earlier card left the drop for rock01: {:?}",
        h.state().1.drops.pending
    );
}

/// The letter grid (40 high) at the bottom of a flipped strip's owned rect `strip`.
fn flipped_grid(strip: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(strip.min.x, strip.max.y - 40.0), strip.max)
}

/// The painted "...: no file yet" captions of a flipped strip whose letter grid is `grid`: each whole inside its paint
/// clip, above the grid (the last may reach 2 px into the grid's own padding, above its boxes), in grid order
/// top to bottom. Returns their rects.
fn flipped_captions(h: &H, grid: egui::Rect) -> Vec<egui::Rect> {
    let mut out = vec![];
    for c in &h.output().shapes {
        let mut stack = vec![&c.shape];
        while let Some(s) = stack.pop() {
            match s {
                egui::Shape::Vec(v) => stack.extend(v),
                egui::Shape::Text(t) if t.galley.text().ends_with(": no file yet") => {
                    let b = t.galley.rect.translate(t.pos.to_vec2());
                    assert!(
                        c.clip_rect.contains_rect(b),
                        "{b:?} inside the clip {:?}",
                        c.clip_rect
                    );
                    assert!(
                        b.max.y <= grid.min.y + 2.01,
                        "a caption lies above the grid: {b:?} against {grid:?}"
                    );
                    out.push(b);
                }
                _ => {}
            }
        }
    }
    out.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
    out
}

/// Note NS4: a release over the captions of a flipped strip lands on the strip's card, though the captions hang over
/// the card above.
#[test]
fn a_release_over_a_flipped_strips_captions_goes_to_the_strips_card() {
    use sdc_gui::ui::sets_column::DragItem;
    let d = tempfile::tempdir().unwrap();
    let m = three_cards(d.path());
    assert_eq!(set_views(&m).last().map(|v| v.id.as_str()), Some(ROCK));
    let mut h = harness(m);
    h.run();
    let cards = drawn_cards(&h);
    let first = cards[0].1;
    let bottom = first.top() + h.state().1.drops.view.unwrap().1;
    let height = 1000.0 - (bottom - card_of(&h, ROCK).bottom()) + 8.0;
    h.set_size(egui::vec2(1600.0, height));
    h.run();
    let card = card_of(&h, ROCK);
    let from = outside_sets(&h, "leaf.png").rect().center();
    drag_over(&mut h, from, card.center(), egui::Modifiers::NONE);
    assert!(egui::DragAndDrop::payload::<DragItem>(&h.ctx).is_some_and(|p| p.0 == LEAF));
    let (owner, strip, _) = h.state().1.drops.strip.clone().expect("strip on rock01");
    assert_eq!(owner, ROCK);
    assert!(
        strip.bottom() <= card.top(),
        "premise: the strip flipped above its card"
    );
    let captions = flipped_captions(&h, flipped_grid(strip));
    let at = captions[0].center();
    let (over, _) = drawn_cards(&h)
        .into_iter()
        .find(|(id, r)| id != ROCK && r.contains(at))
        .expect("premise: the first caption lies over another card");
    for step in 1..=3 {
        let p = card.center() + (at - card.center()) * (step as f32 / 3.0);
        h.event(egui::Event::PointerMoved(p));
        h.run_steps(2);
    }
    assert_eq!(
        h.state().1.drops.strip.as_ref().map(|s| s.0.as_str()),
        Some(ROCK),
        "a pointer over a caption keeps the strip"
    );
    h.event(pointer_button(at, false, egui::Modifiers::NONE));
    h.run_steps(3);
    assert!(
        matches!(&h.state().1.drops.pending, Some(Pending::Choice { set, .. } | Pending::Replace { set, .. }) if set == ROCK),
        "dropped on rock01, not on {over}: {:?}",
        h.state().1.drops.pending
    );
}

/// Note JW1: a borrowed payload released on the strip still uses the sharing path.
#[test]
fn a_borrow_released_on_the_strip_keeps_its_lender() {
    let d = tempfile::tempdir().unwrap();
    let mut m = three_cards(d.path());
    let leaf = "landscape/leaf";
    assert_eq!(
        m.drop_choice(NORMAL, leaf, DropChoice::Share),
        DropOutcome::Joined
    );
    idle(&mut m);
    assert!(!view(&m, ROCK).empty.is_empty());
    let mut h = harness(m);
    h.run();
    let from = on_card_of(&h, leaf, "N")[0].rect().center();
    let card = card_of(&h, ROCK);
    drag_over(&mut h, from, clear_of_strips(card), egui::Modifiers::NONE);
    let (owner, strip, _) = h
        .state()
        .1
        .drops
        .strip
        .clone()
        .expect("the borrowed chip opens the strip");
    assert_eq!(owner, ROCK);
    h.hover_at(strip.center());
    h.run_steps(2);
    h.event(pointer_button(strip.center(), false, egui::Modifiers::NONE));
    h.run_steps(3);
    assert!(h.state().1.drops.pending.is_none());
    assert_eq!(
        h.state().0.status_line,
        "Nothing to share: rock01_normal.png is already in landscape/rock01."
    );
}

/// Drags a texture over odd until its strip, captions included, hangs over the top of rock01's card. Returns the
/// odd's card and rock01's card.
fn odd_strip_over_rock(h: &mut H) -> (egui::Rect, egui::Rect) {
    use sdc_gui::ui::sets_column::DragItem;
    h.run();
    h.run();
    let (above, above_card) = drawn_cards(h)
        .into_iter()
        .find(|(id, _)| id == "landscape/odd")
        .unwrap();
    let from = outside_sets(h, "leaf.png").rect().center();
    drag_over(h, from, above_card.center(), egui::Modifiers::NONE);
    assert!(egui::DragAndDrop::payload::<DragItem>(&h.ctx).is_some_and(|p| p.0 == LEAF));
    assert_eq!(
        h.state().1.drops.strip.as_ref().map(|s| s.0.as_str()),
        Some(above.as_str())
    );
    (above_card, card_of(h, ROCK))
}

/// Moves the pointer to `to` in three steps, then releases there. Returns the set the dragged texture landed on.
fn release_on(h: &mut H, from: egui::Pos2, to: egui::Pos2) -> Option<String> {
    for step in 1..=3 {
        let p = from + (to - from) * (step as f32 / 3.0);
        h.event(egui::Event::PointerMoved(p));
        h.run_steps(2);
    }
    h.event(pointer_button(to, false, egui::Modifiers::NONE));
    h.run_steps(3);
    match &h.state().1.drops.pending {
        Some(Pending::Replace { set, .. }) | Some(Pending::Choice { set, .. }) => Some(set.clone()),
        Some(other) => panic!("{other:?}"),
        None => set_views(&h.state().0)
            .into_iter()
            .find(|v| v.members.iter().any(|m| m == LEAF))
            .map(|v| v.id),
    }
}

/// Note NS4 (owner Q5): the whole painted strip, captions included, owns a release, so a drop on a caption over
/// rock01's card goes to odd, the card the strip belongs to.
#[test]
fn a_release_on_a_caption_goes_to_the_strips_card() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(three_cards(d.path()));
    let (above_card, rock) = odd_strip_over_rock(&mut h);
    let captions = captions_union(&h);
    assert!(
        captions.is_positive() && rock.contains(captions.center()),
        "premise: a caption is painted inside rock01's rect: {captions:?} over {rock:?}"
    );
    let landed = release_on(&mut h, above_card.center(), captions.center());
    assert_eq!(
        landed.as_deref(),
        Some("landscape/odd"),
        "dropped on odd's caption"
    );
}

/// Note NS4: the bridge clip is unchanged, so rock01's pixels the strip does not paint over still belong to rock01.
#[test]
fn a_release_on_card_b_outside_the_strip_goes_to_b() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(three_cards(d.path()));
    let (above_card, rock) = odd_strip_over_rock(&mut h);
    let (strip, bridge) = {
        let s = h.state().1.drops.strip.as_ref().unwrap();
        (s.1, s.2)
    };
    let outside = rock.max - egui::vec2(6.0, 6.0);
    assert!(
        rock.contains(outside) && !strip.contains(outside) && !bridge.contains(outside),
        "premise: a pixel of rock01 beyond odd's strip: {strip:?} {bridge:?} {rock:?}"
    );
    let landed = release_on(&mut h, above_card.center(), outside);
    assert_eq!(
        landed.as_deref(),
        Some(ROCK),
        "dropped on rock01, outside the strip"
    );
}

/// The union of every painted "...: no file yet" caption.
fn captions_union(h: &H) -> egui::Rect {
    let mut union = egui::Rect::NOTHING;
    for s in shapes(h) {
        if let egui::Shape::Text(t) = s {
            if t.galley.text().ends_with(": no file yet") {
                union = union.union(t.galley.rect.translate(t.pos.to_vec2()));
            }
        }
    }
    union
}

/// A release on a letter cell still shares into the strip's card.
#[test]
fn a_release_on_a_letter_cell_still_shares_into_the_strip_owner() {
    let d = tempfile::tempdir().unwrap();
    let mut m = three_cards(d.path());
    let (leaf, odd) = ("landscape/leaf", "landscape/odd");
    assert_eq!(
        m.drop_choice(NORMAL, leaf, DropChoice::Share),
        DropOutcome::Joined
    );
    m.set_shader(odd, Some(engine::shader::Shader::Pbr.into()));
    idle(&mut m);
    let mut h = harness(m);
    h.run();
    let from = on_card_of(&h, leaf, "N")[0].rect().center();
    let card = card_of(&h, odd);
    drag_over(&mut h, from, card.center(), egui::Modifiers::NONE);
    let (owner, strip, _) = h.state().1.drops.strip.clone().expect("strip on odd");
    assert_eq!(owner, odd);
    // the first letter box's centre: 4 px of padding and half a 32 px box
    let cell = strip.min + egui::vec2(20.0, 20.0);
    h.event(egui::Event::PointerMoved(cell));
    h.run_steps(2);
    h.event(pointer_button(cell, false, egui::Modifiers::NONE));
    h.run_steps(3);
    idle(&mut h.state_mut().0);
    assert!(
        matches!(view(&h.state().0, odd).slots.get(&SlotKind::Normal),
        Some(SlotFill::Borrowed { from, item }) if from == ROCK && item == NORMAL),
        "a release on a letter cell shares into its owner"
    );
}

fn borrow_across_strip_edge(released_inside: bool) {
    let d = tempfile::tempdir().unwrap();
    let mut m = three_cards(d.path());
    let leaf = "landscape/leaf";
    let odd = "landscape/odd";
    assert_eq!(
        m.drop_choice(NORMAL, leaf, DropChoice::Share),
        DropOutcome::Joined
    );
    m.set_shader(odd, Some(engine::shader::Shader::Pbr.into()));
    idle(&mut m);
    let before = documents(&m);
    let mut h = harness(m);
    h.run();
    let from = on_card_of(&h, leaf, "N")[0].rect().center();
    let card = card_of(&h, odd);
    drag_over(&mut h, from, card.center(), egui::Modifiers::NONE);
    let (owner, strip, bridge) = h.state().1.drops.strip.clone().expect("strip on odd");
    assert_eq!(owner, odd);
    let inside = strip.left_center() + egui::vec2(1.0, 0.0);
    let outside = strip.left_center() - egui::vec2(2.0, 0.0);
    assert!(!bridge.contains(outside) && !card.contains(outside));
    let (release, later) = if released_inside {
        (inside, outside)
    } else {
        (outside, inside)
    };
    h.input_mut().events.extend([
        pointer_button(release, false, egui::Modifiers::NONE),
        egui::Event::PointerMoved(later),
    ]);
    h.step();
    assert_eq!(h.state().1.drops.pending, None);
    if released_inside {
        idle(&mut h.state_mut().0);
        assert!(
            matches!(view(&h.state().0, odd).slots.get(&SlotKind::Normal),
            Some(SlotFill::Borrowed { from, item }) if from == ROCK && item == NORMAL),
            "a release inside the strip shares into its owner"
        );
    } else {
        assert_eq!(
            documents(&h.state().0),
            before,
            "moving onto the strip after release cannot share"
        );
    }
}

#[test]
fn a_borrow_crossing_the_strip_after_release_outside_leaves_membership_alone() {
    borrow_across_strip_edge(false);
}

#[test]
fn a_borrow_crossing_the_strip_after_release_inside_shares_into_its_owner() {
    borrow_across_strip_edge(true);
}

#[test]
fn a_release_on_an_uncovered_card_stays_there_after_a_move_onto_the_strip() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(three_cards(d.path()));
    h.run();
    let from = outside_sets(&h, "rock01_normal.png").rect().center();
    let rock = card_of(&h, ROCK);
    drag_over(&mut h, from, rock.center(), egui::Modifiers::NONE);
    let (owner, strip, bridge) = h.state().1.drops.strip.clone().expect("strip on rock01");
    assert_eq!(owner, ROCK);
    let odd = "landscape/odd";
    let release = card_of(&h, odd).center();
    assert!(!strip.contains(release) && !bridge.contains(release));
    h.input_mut().events.extend([
        pointer_button(release, false, egui::Modifiers::NONE),
        egui::Event::PointerMoved(strip.center()),
    ]);
    h.step();
    assert_eq!(h.state().1.drops.pending, Some(choice(NORMAL, odd, ROCK)));
}

/// Note JW1: a strip covering the new-set area keeps both the hover and the release.
#[test]
fn the_new_set_area_stays_inactive_under_the_strip() {
    let d = tempfile::tempdir().unwrap();
    let mut m = three_cards(d.path());
    m.sets_filter.search = ROCK.into();
    let mut h = harness(m);
    h.run();
    let card = card_of(&h, ROCK);
    let from = outside_sets(&h, "leaf.png").rect().center();
    drag_over(&mut h, from, card.center(), egui::Modifiers::NONE);
    let (_, strip, _) = h
        .state()
        .1
        .drops
        .strip
        .clone()
        .expect("strip below the filtered card");
    let label = h.get_by_label("Drop here to start a new set").rect();
    let overlap = strip.intersect(label);
    assert!(
        overlap.is_positive(),
        "strip {strip:?} over new-set hint {label:?}"
    );
    h.hover_at(overlap.center());
    h.run_steps(3);
    let active = h.ctx.global_style().visuals.widgets.active.bg_stroke;
    assert!(!shapes(&h).iter().any(|s| matches!(s, egui::Shape::Rect(r) if r.rect.contains_rect(label) && r.stroke == active)), "covered new-set drop zone is inactive");
    let hints = painted_text_in(&h, label);
    assert!(
        hints
            .iter()
            .any(|(t, _, c)| t == "Drop here to start a new set"
                && *c == h.ctx.global_style().visuals.weak_text_color()),
        "covered new-set hint stays dim: {hints:?}"
    );
    h.event(pointer_button(
        overlap.center(),
        false,
        egui::Modifiers::NONE,
    ));
    h.run_steps(3);
    assert!(
        matches!(&h.state().1.drops.pending, Some(Pending::Choice { set, .. } | Pending::Replace { set, .. }) if set == ROCK),
        "strip release targets {ROCK}: {:?}",
        h.state().1.drops.pending
    );
}

/// Note JW1: a read-only card still identifies its empty slots during a drag.
#[test]
fn a_read_only_card_shows_the_strip_without_taking_a_drop() {
    use sdc_gui::ui::sets_column::DragItem;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.save().unwrap();
    std::fs::write(
        m.root.as_ref().unwrap().join("sdc-project.toml"),
        "[[sets]\nbroken",
    )
    .unwrap();
    m.reload_documents();
    idle(&mut m);
    assert!(m.sets_read_only_reason().is_some());
    let empties = view(&m, ROCK).empty_line;
    let letters = empties
        .strip_prefix("Empty: ")
        .expect("read-only set has empty slots");
    let before = documents(&m);
    let released = std::rc::Rc::new(std::cell::Cell::new(None));
    let probe = released.clone();
    let mut h = harness_observing(m, move |ctx| {
        if ctx.input(|i| i.pointer.any_released()) {
            probe.set(Some(egui::DragAndDrop::has_payload_of_type::<DragItem>(
                ctx,
            )));
        }
    });
    h.run();
    let card = card_of(&h, ROCK);
    let source = outside_sets(&h, "rock01_normal.png").rect().center();
    for on_strip in [true, false] {
        drag_over(&mut h, source, card.center(), egui::Modifiers::NONE);
        let (id, strip, _) = h
            .state()
            .1
            .drops
            .strip
            .clone()
            .expect("strip on read-only card");
        assert_eq!(id, ROCK);
        let painted = painted_text_in(&h, strip);
        assert!(
            painted.iter().any(|(text, ..)| text == "P"),
            "Height is empty on the reloaded read-only card and must paint P"
        );
        for letter in letters.split(", ") {
            assert!(
                painted.iter().any(|(t, ..)| t == letter),
                "{letter} on the read-only strip"
            );
        }
        let at = if on_strip {
            strip.center()
        } else {
            card.center()
        };
        h.hover_at(at);
        h.run_steps(2);
        assert_eq!(
            h.state().1.drops.strip.as_ref().map(|s| s.0.as_str()),
            Some(ROCK)
        );
        let active = h.ctx.global_style().visuals.widgets.active.bg_stroke;
        assert!(!shapes(&h)
            .iter()
            .any(|s| matches!(s, egui::Shape::Rect(r) if r.rect == card && r.stroke == active)));
        released.set(None);
        h.event(pointer_button(at, false, egui::Modifiers::NONE));
        h.run_steps(3);
        assert_eq!(
            released.get(),
            Some(true),
            "the read-only target leaves the payload in flight on release"
        );
        assert!(h.state().1.drops.pending.is_none());
        assert_eq!(documents(&h.state().0), before);
    }
}

fn documents(m: &AppModel) -> (String, String, usize) {
    (
        m.project.as_ref().unwrap().text(),
        m.sets_doc.as_ref().unwrap().text(),
        m.history.undo.len(),
    )
}

fn normal_fill(m: &AppModel, id: &str) -> Option<SlotFill> {
    set_views(m)
        .into_iter()
        .find(|v| v.id == id)
        .unwrap()
        .slots
        .get(&SlotKind::Normal)
        .cloned()
}

fn drag_normal(h: &mut H, leaf: &str, dest: &str, modifiers: egui::Modifiers) {
    let from = on_card_of(h, leaf, "N")[0].rect().center();
    let to = clear_of_strips(card_of(h, dest));
    drag_to(h, from, to, modifiers);
}

/// A point at a card's right edge, where no neighbour's empty-slot strip (NS4: its captions own what they cover)
/// hangs over it.
fn clear_of_strips(card: egui::Rect) -> egui::Pos2 {
    egui::pos2(card.max.x - 16.0, card.center().y)
}

fn click_replace(h: &mut H, copy: &str) {
    let name = h.state().0.item(copy).unwrap().name.clone();
    h.get_by_role_and_label(Role::Button, &format!("Replace {name}"))
        .click();
    h.run();
    idle(&mut h.state_mut().0);
}

/// Review 9a-3: a refused share stays on screen until it is read; a plan's status text cannot cover it.
fn refused_in_the_dialog(h: &H, why: &str) {
    assert_eq!(
        h.state().1.drops.pending,
        Some(Pending::Refused(why.into()))
    );
    h.get_by_label("Can't do that");
}

/// Note JW4 (spec A6, "Replace still asks"): a shared chip dropped on a card whose slot is filled opens Replace in the
/// UI, and its answer is a Share.
#[test]
fn a_shared_chip_dropped_on_a_filled_slot_opens_replace_as_a_share() {
    let d = tempfile::tempdir().unwrap();
    let (m, leaf, normal, other, copy) = filled_normal(d.path());
    let before = documents(&m);
    let selection = (m.selection.clone(), m.multi.clone());
    let mut h = harness(m);
    h.run();
    drag_normal(&mut h, &leaf, &other, egui::Modifiers::NONE);
    assert_eq!(
        h.state().1.drops.pending,
        Some(Pending::BorrowReplace {
            item: normal.clone(),
            from: ROCK.into(),
            set: other.clone(),
            kind: SlotKind::Normal,
            existing: BorrowOccupant::Own { item: copy.clone() }
        })
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.state().1.drops.pending, None);
    assert_eq!(documents(&h.state().0), before);
    assert_eq!(
        (h.state().0.selection.clone(), h.state().0.multi.clone()),
        selection
    );
    drag_normal(&mut h, &leaf, &other, egui::Modifiers::NONE);
    click_replace(&mut h, &copy);
    assert_eq!(h.state().1.drops.pending, None, "the dialog closed");
    assert_eq!(
        normal_fill(&h.state().0, &other),
        Some(SlotFill::Borrowed {
            item: normal,
            from: ROCK.into()
        })
    );
    assert_eq!(h.state().0.history.undo.len(), before.2 + 1);
    h.state_mut().0.undo();
    idle(&mut h.state_mut().0);
    assert_eq!(
        normal_fill(&h.state().0, &other),
        Some(SlotFill::Own { item: copy })
    );
}

#[test]
fn a_borrow_dropped_on_a_locked_card_opens_the_refusal() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, leaf, _) = leaf_borrows_normal(d.path());
    let odd = key_of(&m, "odd.png");
    let dest = m.drop_new_set(&odd).unwrap();
    idle(&mut m);
    m.set_slot_lock(&dest, 2, true).unwrap();
    idle(&mut m);
    let before = documents(&m);
    let mut h = harness(m);
    h.run();
    drag_normal(&mut h, &leaf, &dest, egui::Modifiers::NONE);
    assert_eq!(
        h.state().1.drops.pending,
        Some(Pending::Refused(format!(
            "slot 2 of {dest} is locked; unlock it first"
        )))
    );
    assert_eq!(documents(&h.state().0), before);
}

#[test]
fn replacing_before_the_source_move_lands_keeps_both_documents_and_undo() {
    let d = tempfile::tempdir().unwrap();
    let (m, leaf, normal, other, copy) = filled_normal(d.path());
    let mut h = harness(m);
    h.run();
    drag_normal(&mut h, &leaf, &other, egui::Modifiers::NONE);
    assert!(matches!(
        h.state().1.drops.pending,
        Some(Pending::BorrowReplace { .. })
    ));
    h.state_mut()
        .0
        .edit_docs("Move the source", None, true, |_, s| {
            s.create_set("landscape/new_lender");
            s.add_member("landscape/new_lender", &normal);
        });
    let before = documents(&h.state().0);
    let name = h.state().0.item(&copy).unwrap().name.clone();
    h.get_by_role_and_label(Role::Button, &format!("Replace {name}"))
        .click();
    h.run();
    let why = "Tessalith is still planning. Try again in a moment.";
    refused_in_the_dialog(&h, why);
    let m = &mut h.state_mut().0;
    assert!(m.full_plan_pending(), "the harness has not polled the move");
    assert_eq!(
        (m.status_line.as_str(), documents(m)),
        (why, before.clone())
    );
    assert_eq!(
        m.drop_borrow(&normal, ROCK, &other),
        Err("Tessalith is still planning. Try again in a moment.".into())
    );
    assert_eq!(documents(m), before);
}

#[test]
fn retyping_the_shared_normal_to_height_while_replace_is_open_keeps_both_slots() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, leaf, normal) = leaf_borrows_normal(d.path());
    let dest = "landscape/record";
    let path = "textures/black.dds";
    let map = sdc_gui::sets_doc::TxstMap {
        plugin: "a.esp".into(),
        formid: "1".into(),
        edid: "E".into(),
        slots: [(2, path.into()), (4, path.into())].into(),
        base: None,
    };
    m.edit_docs("Set up record slots", None, true, |_, s| {
        s.create_set(dest);
        s.set_txst(dest, Some(&map));
    });
    idle(&mut m);
    let mut h = harness(m);
    h.run();
    drag_normal(&mut h, &leaf, dest, egui::Modifiers::NONE);
    assert!(
        matches!(&h.state().1.drops.pending, Some(Pending::BorrowReplace {
        existing: BorrowOccupant::Record { path: old }, ..
    }) if old == path)
    );
    h.state_mut()
        .0
        .set_field(&normal, "subtype", serde_json::json!("height"));
    idle(&mut h.state_mut().0);
    let cards = set_views(&h.state().0);
    let owner = cards.iter().find(|v| v.id == ROCK).unwrap();
    assert_eq!(
        slot_shown(owner, SlotKind::Height),
        SlotShown::Own { item: &normal }
    );
    let card = cards.iter().find(|v| v.id == dest).unwrap();
    for kind in [SlotKind::Normal, SlotKind::Height] {
        assert_eq!(slot_shown(card, kind), SlotShown::Record { path });
    }
    let before = documents(&h.state().0);
    h.get_by_role_and_label(Role::Button, &format!("Replace {path}"))
        .click();
    h.run();
    refused_in_the_dialog(&h, "The destination slot changed. Drag the chip again.");
    assert_eq!(
        (h.state().0.status_line.as_str(), documents(&h.state().0)),
        ("The destination slot changed. Drag the chip again.", before)
    );
}

#[test]
fn pending_subtype_edit_refuses_replace_and_chip_release() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, normal, dest, copy) = filled_normal(d.path());
    let DropOutcome::AskReplace { kind, existing } =
        m.drop_choice(&normal, &dest, DropChoice::Move)
    else {
        panic!("the destination has its own normal");
    };
    let Ok(sdc_gui::model::sets::BorrowOutcome::AskReplace {
        kind: borrowed_kind,
        existing: borrowed,
    }) = m.drop_borrow(&normal, ROCK, &dest)
    else {
        panic!("the chip asks to replace the same normal");
    };
    m.set_field(&normal, "subtype", serde_json::json!("height"));
    assert!(m.full_plan_pending());
    let before = documents(&m);
    let why = "Tessalith is still planning. Try again in a moment.";
    assert_eq!(
        m.replace_borrow(&normal, ROCK, &dest, borrowed_kind, &borrowed),
        Err(why.into())
    );
    assert_eq!(documents(&m), before);
    assert_eq!(m.drop_borrow(&normal, ROCK, &dest), Err(why.into()));
    assert_eq!(documents(&m), before);
    assert_eq!(
        m.drop_replace(&normal, &dest, DropChoice::Move, kind, &existing),
        Err("Tessalith is still planning. Try again in a moment.".into())
    );
    assert_eq!(
        m.status_line,
        "Tessalith is still planning. Try again in a moment."
    );
    assert_eq!(documents(&m), before);
    idle(&mut m);
    assert_eq!(normal_fill(&m, &dest), Some(SlotFill::Own { item: copy }));
}

#[test]
fn a_failed_subtype_replan_refuses_replace_and_chip_release() {
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, normal, dest, _) = filled_normal(d.path());
    let DropOutcome::AskReplace { kind, existing } =
        m.drop_choice(&normal, &dest, DropChoice::Move)
    else {
        panic!("the destination has its own normal");
    };
    let Ok(sdc_gui::model::sets::BorrowOutcome::AskReplace {
        kind: borrowed_kind,
        existing: borrowed,
    }) = m.drop_borrow(&normal, ROCK, &dest)
    else {
        panic!("the chip asks to replace the same normal");
    };
    let fail_plan = |m: &mut AppModel| {
        assert!(m.full_plan_pending());
        m.handle_held(WorkerMsg::Planned {
            generation: m.generation(),
            result: Err(PlanFailure {
                message: "the plan failed".into(),
                exit_code: 3,
            }),
        });
        m.dialog = None;
        assert!(!m.full_plan_pending());
    };
    m.hold_plan_results = true;
    m.replan();
    fail_plan(&mut m);
    m.set_field(&normal, "subtype", serde_json::json!("height"));
    fail_plan(&mut m);
    let before = documents(&m);
    assert_eq!(
        m.drop_replace(&normal, &dest, DropChoice::Move, kind, &existing),
        Err("The plan must run again first.".into())
    );
    assert_eq!(m.status_line, "The plan must run again first.");
    assert_eq!(documents(&m), before);
    let why = "The plan must run again first.";
    assert_eq!(m.drop_borrow(&normal, ROCK, &dest), Err(why.into()));
    assert_eq!(documents(&m), before);
    assert_eq!(
        m.replace_borrow(&normal, ROCK, &dest, borrowed_kind, &borrowed),
        Err(why.into())
    );
    assert_eq!(documents(&m), before);
}

#[test]
fn a_fuzz_texture_cannot_share_its_lenders_coat() {
    use engine::config::Subtype;
    use sdc_gui::model::Answer;
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    for file in ["rock01_cnr.png", "rock01_f.png"] {
        std::fs::copy(root.join(NORMAL), root.join("landscape").join(file)).unwrap();
    }
    let (mut m, dest) = leaf_set(d.path());
    let fuzz = "landscape/rock01_f.png";
    m.decide(fuzz, Answer::Subtype(Subtype::PbrFuzz));
    m.decide(
        "landscape/rock01_cnr.png",
        Answer::Subtype(Subtype::CoatNormal),
    );
    idle(&mut m);
    let why = "The shared source changed. Drag the chip again.";
    assert_eq!(
        m.choice_refused(fuzz, &dest, DropChoice::Share).as_deref(),
        Some(why)
    );
    let before = documents(&m);
    assert_eq!(
        m.drop_choice(fuzz, &dest, DropChoice::Share),
        DropOutcome::Refused(why.into())
    );
    let mut h = harness(m);
    open_choice(&mut h, Some(DropChoice::Share), fuzz, &dest);
    let label = "Share (borrow its finished output)";
    let button = h.get_by_role_and_label(Role::Button, label);
    assert!(button.accesskit_node().is_disabled());
    assert_eq!(button.accesskit_node().description().as_deref(), Some(why));
    button.click();
    h.run();
    press_enter(&mut h);
    assert_eq!(h.state().1.drops.pending, Some(choice(fuzz, &dest, ROCK)));
    h.key_press(egui::Key::Escape);
    h.run();
    let from = outside_sets(&h, "rock01_f.png").rect().center();
    let to = card_of(&h, &dest).center();
    drag_to(&mut h, from, to, egui::Modifiers::SHIFT);
    assert_eq!(h.state().1.drops.pending, Some(choice(fuzz, &dest, ROCK)));
    assert_eq!(documents(&h.state().0), before);
}

#[test]
fn requesting_close_during_a_drag_blocks_shift_duplicate_on_the_strip() {
    let d = tempfile::tempdir().unwrap();
    let mut h = drag_normal_to_odd(three_cards(d.path()));
    let (owner, strip, _) = h.state().1.drops.strip.clone().expect("strip on odd");
    assert_eq!(owner, "landscape/odd");
    h.state_mut().1.drops.last_choice = Some(DropChoice::Duplicate);
    assert_eq!(
        h.state()
            .0
            .choice_refused(NORMAL, &owner, DropChoice::Duplicate),
        None
    );
    assert!(!h.state_mut().0.request_close());
    let before = documents(&h.state().0);
    let files = files_under(d.path());
    let at = strip.center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(at),
        pointer_button(at, false, egui::Modifiers::SHIFT),
    ]);
    h.step();
    assert_eq!(files_under(d.path()), files, "a modal owns this release");
    assert_eq!(documents(&h.state().0), before);
    assert!(h.state().0.dialog.is_some());
    assert_eq!(h.state().1.drops.pending, None);
}

#[test]
fn the_last_automatic_member_disables_share_before_replace() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let dest = "landscape/leaf";
    let mut h = harness(m);
    open_choice(
        &mut h,
        Some(DropChoice::Share),
        "landscape/rock01.png",
        dest,
    );
    let label = "Share (borrow its finished output)";
    let why =
        format!("{dest} would have no texture of its own left; move another texture in first");
    let button = h.get_by_label_contains(label);
    assert!(
        button.accesskit_node().is_disabled(),
        "the last member cannot be replaced by a share"
    );
    assert_eq!(
        button.accesskit_node().description().as_deref(),
        Some(why.as_str())
    );
    assert_eq!(h.query_all_by_label_contains(DEFAULT_SUFFIX).count(), 0);
    let before = documents(&h.state().0);
    press_enter(&mut h);
    assert_eq!(
        h.state().1.drops.pending,
        Some(choice("landscape/rock01.png", dest, ROCK))
    );
    assert_eq!(documents(&h.state().0), before);
}

#[test]
fn saving_and_restarting_forgets_the_drop_answer() {
    use sdc_gui::app::SdcApp;
    let d = tempfile::tempdir().unwrap();
    let settings = d.path().join("prefs/gui.toml");
    let start = |m| {
        Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(1600.0, 1000.0))
            .build_ui_state(
                |ui, app: &mut SdcApp| {
                    sdc_gui::ui::draw_with(ui, &mut app.model, &mut app.state);
                    app.sync_layout_at(ui.ctx(), std::time::Instant::now());
                },
                SdcApp::new(m),
            )
    };
    let (mut m, dest) = leaf_set(d.path());
    m.settings_path = Some(settings.clone());
    let mut h = start(m);
    h.state_mut().state.drops.pending = Some(choice(NORMAL, &dest, ROCK));
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Share (borrow its finished output)")
        .click();
    h.run_steps(3);
    idle(&mut h.state_mut().model);
    assert_eq!(h.state().state.drops.last_choice, Some(DropChoice::Share));
    h.state_mut().model.save().unwrap();
    h.state_mut().model.save_settings();
    eframe::App::on_exit(h.state_mut());
    assert!(settings.is_file());
    let root = h.state().model.root.clone().unwrap();
    drop(h);
    let (prefs, error) = sdc_gui::settings::GuiSettings::load(&settings);
    assert_eq!(error, None);
    let mut m = AppModel::new(prefs, Some(settings), session());
    m.open_folder(root);
    idle(&mut m);
    assert!(matches!(
        normal_fill(&m, &dest),
        Some(SlotFill::Borrowed { .. })
    ));
    let mut restarted = start(m);
    restarted.state_mut().state.drops.pending = Some(choice(NORMAL, &dest, ROCK));
    restarted.run_steps(3);
    assert_eq!(restarted.state().state.drops.last_choice, None);
    assert_eq!(
        restarted
            .query_all_by_label_contains(DEFAULT_SUFFIX)
            .count(),
        0
    );
}

#[test]
fn dragging_a_shared_normal_retargets_borrowers_and_keeps_alpha_in_one_step() {
    const SOURCE: &str = "pbr/iron";
    const NORMAL_KEY: &str = "pbr/iron_n.png";
    const CHIP: &str = "pbr/carrier";
    const DEST: &str = "armor/steel";
    const FAR: &str = "pbr/downstream";
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::normal_alpha::two_sets(d.path());
    m.edit_docs(
        "Set up the chip and downstream borrow",
        None,
        true,
        |_, s| {
            for (id, from) in [(CHIP, SOURCE), (FAR, DEST)] {
                s.create_set(id);
                s.set_shader(id, Some(engine::shader::Shader::Pbr.into()));
                s.set_borrow(id, 2, Some(from));
            }
        },
    );
    idle(&mut m);
    let policy = |m: &AppModel| {
        m.project
            .as_ref()
            .unwrap()
            .file_value(NORMAL_KEY, "alpha.policy")
    };
    assert_eq!(policy(&m), None);
    let entries = m.sets_doc.as_ref().unwrap().entries();
    assert_eq!(
        entries
            .iter()
            .find(|e| e.id == FAR)
            .unwrap()
            .borrow
            .get(&2)
            .map(String::as_str),
        Some(DEST)
    );
    let before = documents(&m);
    let mut h = harness(m);
    h.run();
    drag_normal(&mut h, CHIP, DEST, egui::Modifiers::NONE);
    let m = &mut h.state_mut().0;
    let entries = m.sets_doc.as_ref().unwrap().entries();
    for id in [DEST, FAR] {
        assert_eq!(
            entries
                .iter()
                .find(|e| e.id == id)
                .unwrap()
                .borrow
                .get(&2)
                .map(String::as_str),
            Some(SOURCE),
            "lender of {id}"
        );
    }
    assert_eq!(policy(m), Some(serde_json::json!("data")));
    assert_eq!(m.sets_doc.as_ref().unwrap().auto_data(), [NORMAL_KEY]);
    assert_eq!(m.history.undo.len(), before.2 + 1);
    m.undo();
    idle(m);
    assert_eq!(documents(m), before);
}

#[test]
fn an_explorer_replace_keeps_the_approved_slot_when_both_files_are_retyped() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, normal, dest, copy) = filled_normal(d.path());
    let file = m.item(&normal).unwrap().input.clone();
    let dropped = m.drop_file_on_slot(&dest, SlotKind::Normal, &[file]);
    assert_eq!(dropped.item.as_deref(), Some(normal.as_str()));
    let DropOutcome::AskReplace { kind, existing } = dropped.outcome else {
        panic!("the Explorer drop asks before moving over the destination normal");
    };
    assert_eq!(kind, SlotKind::Normal);
    m.edit_docs("Retype both normals", None, true, |p, _| {
        for key in [&normal, &copy] {
            p.set_file_value(key, "subtype", &serde_json::json!("height"));
        }
    });
    idle(&mut m);
    assert_eq!(
        view(&m, &dest).slots.get(&SlotKind::Height),
        Some(&existing)
    );
    let before = documents(&m);
    assert_eq!(
        m.drop_replace(&normal, &dest, DropChoice::Move, kind, &existing),
        Err("The destination slot changed. Drag the chip again.".into())
    );
    assert_eq!(documents(&m), before);
}

#[test]
fn ordinary_replace_refuses_a_changed_occupant() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, normal, other, copy) = filled_normal(d.path());
    let before = documents(&m);
    assert_eq!(
        m.drop_replace(
            &normal,
            &other,
            DropChoice::Move,
            SlotKind::Normal,
            &SlotFill::Empty
        ),
        Err("The destination slot changed. Drag the chip again.".into())
    );
    assert_eq!(documents(&m), before);
    let mut h = harness(m);
    open_choice(&mut h, Some(DropChoice::Move), &normal, &other);
    press_enter(&mut h);
    assert!(matches!(
        h.state().1.drops.pending,
        Some(Pending::Replace { .. })
    ));
    h.state_mut()
        .0
        .edit_docs("Change the occupant", None, true, |_, s| {
            s.create_set("landscape/new_lender");
            s.add_member("landscape/new_lender", &copy);
            s.set_borrow(&other, 2, Some("landscape/new_lender"));
        });
    idle(&mut h.state_mut().0);
    assert!(
        matches!(normal_fill(&h.state().0, &other), Some(SlotFill::Borrowed { item, .. }) if item == copy)
    );
    let before = documents(&h.state().0);
    let name = h.state().0.item(&copy).unwrap().name.clone();
    h.get_by_role_and_label(Role::Button, &format!("Replace {name}"))
        .click();
    h.run();
    assert_eq!(
        documents(&h.state().0),
        before,
        "Replace must keep the unapproved borrower"
    );
    assert!(
        matches!(&h.state().1.drops.pending, Some(Pending::Refused(why)) if why.starts_with("The destination slot changed"))
    );
}

#[test]
fn a_borrow_replace_click_refuses_a_now_owned_file() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, leaf, normal, other, copy) = filled_normal(d.path());
    let recipient = "landscape/recipient";
    m.edit_docs("Create recipient", None, true, |_, s| {
        s.create_set(recipient);
        s.set_borrow(recipient, 2, Some(&other));
    });
    idle(&mut m);
    let mut h = harness(m);
    h.run();
    drag_normal(&mut h, &leaf, recipient, egui::Modifiers::NONE);
    assert_eq!(
        h.state().1.drops.pending,
        Some(Pending::BorrowReplace {
            item: normal,
            from: ROCK.into(),
            set: recipient.into(),
            kind: SlotKind::Normal,
            existing: BorrowOccupant::Borrowed {
                item: copy.clone(),
                from: other
            }
        })
    );
    h.state_mut()
        .0
        .edit_docs("Make normal local", None, true, |_, s| {
            s.set_borrow(recipient, 2, None);
            s.add_member(recipient, &copy);
        });
    idle(&mut h.state_mut().0);
    let own = Some(SlotFill::Own { item: copy.clone() });
    assert_eq!(normal_fill(&h.state().0, recipient), own);
    let before = documents(&h.state().0);
    click_replace(&mut h, &copy);
    refused_in_the_dialog(&h, "The destination slot changed. Drag the chip again.");
    assert_eq!(
        h.state().0.status_line,
        "The destination slot changed. Drag the chip again."
    );
    assert_eq!(documents(&h.state().0), before);
    assert_eq!(normal_fill(&h.state().0, recipient), own);
}

#[test]
fn a_borrow_drop_uses_the_keyless_cards_document_id() {
    let d = tempfile::tempdir().unwrap();
    let mut m = key_less_json_sets(d.path());
    let (leaf, other) = ("landscape/empty", "landscape/other");
    let normal = key_of(&m, "rock01_normal.png");
    m.edit_docs("Share normal", None, true, |_, s| {
        s.set_borrow(leaf, 2, Some(ROCK))
    });
    idle(&mut m);
    let shared = SlotShown::Borrowed {
        item: &normal,
        from: ROCK,
    };
    let view = |m: &AppModel, id: &str| set_views(m).into_iter().find(|v| v.id == id).unwrap();
    assert_eq!(slot_shown(&view(&m, leaf), SlotKind::Normal), shared);
    let dest = view(&m, other);
    assert!(dest.created && dest.key.is_empty() && !dest.slots.contains_key(&SlotKind::Normal));
    m.select_set(&view(&m, ROCK).key);
    let mut selection = (m.selection.clone(), m.multi.clone());
    // The one Share replan invalidates the selection cache in prune_selection.
    selection.1.selection_rev += 1;
    let steps = m.history.undo.len();
    let mut h = harness(m);
    h.run();
    drag_normal(&mut h, leaf, other, egui::Modifiers::SHIFT);
    assert_eq!(h.state().1.drops.pending, None);
    idle(&mut h.state_mut().0);
    let m = &h.state().0;
    assert_eq!((m.selection.clone(), m.multi.clone()), selection);
    assert_eq!(m.history.undo.len(), steps + 1);
    let entries = m.sets_doc.as_ref().unwrap().entries();
    for id in [leaf, other] {
        assert_eq!(slot_shown(&view(m, id), SlotKind::Normal), shared);
        let entry = entries.iter().find(|e| e.id == id).unwrap();
        assert_eq!(entry.borrow.get(&2).map(String::as_str), Some(ROCK));
    }
    let path = r"textures\other\guard.dds";
    h.state_mut()
        .0
        .set_slot_command(other, 2, SlotCommand::Path(path.into()))
        .unwrap();
    idle(&mut h.state_mut().0);
    h.run();
    let before = documents(&h.state().0);
    drag_normal(&mut h, leaf, other, egui::Modifiers::NONE);
    let why = format!("{other}'s Normal is linked to {path}: Unlink it first.");
    refused_in_the_dialog(&h, &why);
    assert_eq!(h.state().0.status_line, why);
    assert_eq!(documents(&h.state().0), before);
}

/// Note JW4 (A6-2): a share held over the new-set zone lights nothing there, and a release there writes nothing.
#[test]
fn a_share_over_the_new_set_zone_draws_no_highlight() {
    let d = tempfile::tempdir().unwrap();
    let (m, leaf, _normal) = leaf_borrows_normal(d.path());
    let steps = m.history.undo.len();
    let mut h = harness(m);
    h.run();
    h.run();
    let from = on_card_of(&h, &leaf, "N")[0].rect().center();
    let zone = h.get_by_label("Drop here to start a new set").rect();
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    h.hover_at(from);
    h.run();
    h.event(press(from, true));
    h.run();
    for step in 1..=6 {
        h.event(egui::Event::PointerMoved(
            from + (zone.center() - from) * (step as f32 / 6.0),
        ));
        h.run_steps(2);
    }
    assert!(
        egui::DragAndDrop::has_payload_of_type::<sdc_gui::ui::sets_column::DragBorrow>(&h.ctx),
        "premise: a share is in flight"
    );
    let active = h.ctx.global_style().visuals.widgets.active.bg_stroke;
    let lit = shapes(&h).iter().any(
        |s| matches!(s, egui::Shape::Rect(r) if r.rect.contains_rect(zone) && r.stroke == active),
    );
    assert!(
        !lit,
        "the new-set zone draws no drop highlight under a share"
    );
    h.event(press(zone.center(), false));
    h.run_steps(3);
    assert_eq!(h.state().1.drops.pending, None);
    assert_eq!(h.state().0.history.undo.len(), steps, "nothing written");
}

/// Note JW4: dropped on its source's card, a shared chip changes nothing and says why.
#[test]
fn a_shared_chip_dropped_on_its_source_says_so() {
    let d = tempfile::tempdir().unwrap();
    let (m, leaf, _normal) = leaf_borrows_normal(d.path());
    let steps = m.history.undo.len();
    let mut h = harness(m);
    h.run();
    h.run();
    let from = on_card_of(&h, &leaf, "N")[0].rect().center();
    let to = clear_of_strips(card_of(&h, ROCK));
    drag_to(&mut h, from, to, egui::Modifiers::NONE);
    assert_eq!(h.state().1.drops.pending, None);
    assert_eq!(
        h.state().0.status_line,
        "Nothing to share: rock01_normal.png is already in landscape/rock01."
    );
    assert_eq!(h.state().0.history.undo.len(), steps);
}

const AO: &str = "a/rock_ao.png";
const A: &str = "a/rock";
const B: &str = "b/stone";

/// Task 1's fixture: set `a` (rock, rock_ao) and set `b` (stone, stone_roughness).
fn ab(dir: &Path) -> AppModel {
    support::textures_fixture(
        dir,
        &["a/rock.png", AO, "b/stone.png", "b/stone_roughness.png"],
        "",
    )
}

/// `ab` with rock_ao moved out to no set.
fn no_set_ao(dir: &Path) -> AppModel {
    let mut m = ab(dir);
    m.remove_member(A, AO).expect("removed");
    idle(&mut m);
    assert!(m.is_no_set(AO));
    m
}

type H = Harness<'static, (AppModel, State)>;

fn harness(m: AppModel) -> H {
    harness_observing(m, |_| {})
}

fn harness_observing(m: AppModel, after_draw: impl Fn(&egui::Context) + 'static) -> H {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1600.0, 1000.0))
        .with_step_dt(0.02)
        .build_ui_state(
            move |ui, (m, s): &mut (AppModel, State)| {
                sdc_gui::ui::draw_with(ui, m, s);
                after_draw(ui.ctx());
            },
            (m, State::default()),
        );
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h
}

fn choice(item: &str, set: &str, from: &str) -> Pending {
    Pending::Choice {
        item: item.into(),
        set: set.into(),
        from: from.into(),
    }
}

/// Pinned before Step 3 replaces the hand-built button list: a no-set helper's dialog offers Move and Share today,
/// and still does after (A7-1 adds no button). Passes on the stub and after.
#[test]
fn a_no_set_helper_dialog_keeps_move_and_share() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(no_set_ao(d.path()));
    h.state_mut().1.drops.pending = Some(choice(AO, B, "no set"));
    h.run();
    h.run();
    let all = [
        "Move it here",
        "Share (use this file here too, no copy)",
        "Duplicate the source for this set",
    ];
    let offered: Vec<&str> = all
        .into_iter()
        .filter(|l| h.query_by_role_and_label(Role::Button, l).is_some())
        .collect();
    assert_eq!(
        offered,
        ["Move it here", "Share (use this file here too, no copy)"]
    );
}

/// Note JW5 (A7-1): the dialog for a helper from a real set offers Move and Share only.
#[test]
fn the_drop_dialog_offers_a_helper_no_duplicate() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(ab(d.path()));
    h.state_mut().1.drops.pending = Some(choice(AO, B, A));
    h.run();
    h.run();
    h.get_by_role_and_label(Role::Button, "Move it here");
    h.get_by_role_and_label(Role::Button, "Share (use this file here too, no copy)");
    assert!(h
        .query_by_label("Duplicate the source for this set")
        .is_none());
}

fn assert_refused_button(h: &mut H, dir: &Path, label: &str, reason: &str) {
    let files = || {
        walkdir::WalkDir::new(dir)
            .sort_by_file_name()
            .into_iter()
            .map(Result::unwrap)
            .filter(|e| e.file_type().is_file())
            .map(|e| (e.path().to_owned(), std::fs::read(e.path()).unwrap()))
            .collect::<Vec<_>>()
    };
    h.run();
    let before = files();
    let undo = h.state().0.history.undo.len();
    let button = h.get_by_role_and_label(Role::Button, label);
    assert!(button.accesskit_node().is_disabled(), "{label} is enabled");
    assert_eq!(
        button.accesskit_node().description().as_deref(),
        Some(reason)
    );
    button.hover();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Label, reason);
    h.get_by_role_and_label(Role::Button, label).click();
    h.run();
    assert!(matches!(
        h.state().1.drops.pending,
        Some(Pending::Choice { .. })
    ));
    assert_eq!(h.state().0.history.undo.len(), undo);
    assert_eq!(files(), before);
}

#[test]
fn refused_button_for_a_non_raw_helper() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    m.items.iter_mut().find(|i| i.key == AO).unwrap().helper = None;
    let DropOutcome::AskChoice { from } = m.drop_on_set(AO, B) else {
        panic!("expected a choice for the helper");
    };
    let mut h = harness(m);
    h.state_mut().1.drops.pending = Some(choice(AO, B, &from));
    assert_refused_button(
        &mut h,
        d.path(),
        "Share (borrow its finished output)",
        "Only a raw helper can be shared as a file.",
    );
}

#[test]
fn refused_buttons_for_a_packed_map() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let packed = m
        .items
        .iter()
        .find(|i| i.name == "rock01_rmaos")
        .unwrap()
        .key
        .clone();
    let set = "landscape/leaf";
    let DropOutcome::AskChoice { from } = m.drop_on_set(&packed, set) else {
        panic!("expected a choice for the packed map");
    };
    let mut h = harness(m);
    h.state_mut().1.drops.pending = Some(choice(&packed, set, &from));
    assert_refused_button(
        &mut h,
        d.path(),
        "Duplicate the source for this set",
        "A packed map cannot be duplicated. Share its finished output or move its raw maps.",
    );
    assert_refused_button(
        &mut h,
        d.path(),
        "Move it here",
        "a packed map follows its raw maps; move those, or share the finished map",
    );
}

const NORMAL: &str = "landscape/rock01_normal.png";

/// `key_press` only queues the key; the run delivers it.
fn press_enter(h: &mut H) {
    h.key_press(egui::Key::Enter);
    h.run();
}

fn open_choice(h: &mut H, last: Option<DropChoice>, item: &str, set: &str) {
    h.state_mut().1.drops.last_choice = last;
    h.state_mut().1.drops.pending = Some(choice(item, set, ROCK));
    h.run();
    h.run();
}

fn remembered_share() -> (tempfile::TempDir, H, String) {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    open_choice(&mut h, Some(DropChoice::Share), NORMAL, &id);
    (d, h, id)
}

#[test]
fn the_default_button_uses_the_selection_fill() {
    let (_d, h, _) = remembered_share();
    let b = h
        .get_by_label_contains("Share (borrow its finished output)")
        .rect();
    let fill = h.ctx.global_style().visuals.selection.bg_fill;
    assert!(shapes(&h)
        .iter()
        .any(|s| matches!(s, egui::Shape::Rect(r) if r.rect == b && r.fill == fill)));
}

#[test]
fn the_default_button_explains_enter_and_shift_on_hover() {
    let (_d, mut h, _) = remembered_share();
    h.get_by_label_contains("Share (borrow its finished output)")
        .hover();
    h.run_steps(4);
    h.get_by_label(DEFAULT_HOVER);
}

#[test]
fn the_choice_dialog_shows_the_keyboard_hint() {
    let (_d, h, _) = remembered_share();
    h.get_by_label(DEFAULT_HINT);
}

/// Note JW6 (A8-2): the default is named and Enter writes the borrow.
#[test]
fn enter_picks_the_remembered_share() {
    let (_d, mut h, id) = remembered_share();
    let label = format!("Share (borrow its finished output){DEFAULT_SUFFIX}");
    h.get_by_role_and_label(Role::Button, &label);
    assert!(h
        .query_by_label(&format!("Move it here{DEFAULT_SUFFIX}"))
        .is_none());
    press_enter(&mut h);
    assert_eq!(h.state().1.drops.pending, None);
    idle(&mut h.state_mut().0);
    assert!(matches!(
        view(&h.state().0, &id).slots.get(&SlotKind::Normal),
        Some(SlotFill::Borrowed { .. })
    ));
}

/// Note JW6: Enter on Duplicate writes one new image. Undo removes the copy.
#[test]
fn enter_picks_a_remembered_duplicate() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    let before = files_under(d.path());
    open_choice(&mut h, Some(DropChoice::Duplicate), NORMAL, &id);
    press_enter(&mut h);
    idle(&mut h.state_mut().0);
    let after = files_under(d.path());
    let new: Vec<_> = after.iter().filter(|p| !before.contains(p)).collect();
    assert_eq!(new.len(), 1, "one copy: {new:?}");
    assert!(new[0].extension().is_some_and(|x| x == "png"), "{new:?}");
    h.state_mut().0.undo();
    idle(&mut h.state_mut().0);
    assert_eq!(files_under(d.path()), before, "Undo removes the copy");
}

#[test]
fn enter_cancels_unsaved_changes_above_choice() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    open_choice(&mut h, Some(DropChoice::Duplicate), NORMAL, &id);
    let before = documents(&h.state().0);
    let files = files_under(d.path());
    assert!(!h.state_mut().0.request_close());
    h.run();
    h.get_by_label("Unsaved changes");
    assert!(h.ctx.memory(|m| m.focused().is_none()));
    press_enter(&mut h);
    assert!(h.state().0.dialog.is_none(), "Enter cancelled the close");
    assert_eq!(h.state().1.drops.pending, Some(choice(NORMAL, &id, ROCK)));
    assert_eq!(files_under(d.path()), files);
    assert_eq!(documents(&h.state().0), before);
}

#[test]
fn enter_on_the_close_request_frame_leaves_choice_pending() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    open_choice(&mut h, Some(DropChoice::Duplicate), NORMAL, &id);
    let before = documents(&h.state().0);
    let files = files_under(d.path());
    assert!(!h.state_mut().0.request_close());
    h.input_mut().events.push(egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    assert_eq!(files_under(d.path()), files, "Choice must not duplicate");
    assert_eq!(documents(&h.state().0), before);
    assert_eq!(h.state().1.drops.pending, Some(choice(NORMAL, &id, ROCK)));
    h.run();
    h.get_by_label("Unsaved changes");
}

#[test]
fn escape_before_enter_in_one_frame_cancels_duplicate() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    open_choice(&mut h, Some(DropChoice::Duplicate), NORMAL, &id);
    h.get_by_label(&format!(
        "Duplicate the source for this set{DEFAULT_SUFFIX}"
    ));
    let files = files_under(d.path());
    let before = documents(&h.state().0);
    for key in [egui::Key::Escape, egui::Key::Enter] {
        h.input_mut().events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.step();
    assert_eq!(
        files_under(d.path()),
        files,
        "Escape must not create a copy"
    );
    assert_eq!(documents(&h.state().0), before);
    assert_eq!(h.state().1.drops.pending, None);
    assert_eq!(h.state().1.drops.last_choice, Some(DropChoice::Duplicate));
}

#[test]
fn choice_rechecks_only_when_its_inputs_change_or_it_reopens() {
    use sdc_gui::model::sets::DROP_PRECHECKS;
    let checks = || DROP_PRECHECKS.with(std::cell::Cell::get);
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = leaf_set(d.path());
    let odd = key_of(&m, "odd.png");
    let other = m.drop_new_set(&odd).unwrap();
    idle(&mut m);
    let mut h = harness(m);
    h.run();
    let start = checks();
    h.state_mut().1.drops.pending = Some(choice(NORMAL, &id, ROCK));
    h.step();
    let opened = checks();
    h.step();
    h.step();
    assert_eq!(checks(), opened, "two unchanged frames repeated prechecks");
    assert_eq!(opened - start, 3, "one check per offered answer");

    h.state_mut().0.replan();
    h.step();
    assert_eq!(checks() - opened, 3, "a new plan generation");
    idle(&mut h.state_mut().0);
    h.run();
    let settled = checks();
    h.state_mut().1.drops.pending = Some(choice("landscape/rock01.png", &id, ROCK));
    h.step();
    assert_eq!(checks() - settled, 3, "a different dragged item");
    h.state_mut().1.drops.pending = Some(choice("landscape/rock01.png", &other, ROCK));
    h.step();
    assert_eq!(checks() - settled, 6, "a different destination");
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.state().1.drops.pending, None);
    h.state_mut().1.drops.pending = Some(choice("landscape/rock01.png", &other, ROCK));
    h.step();
    assert_eq!(checks() - settled, 9, "a fresh opening of the same choice");
}

#[test]
fn enter_picks_a_remembered_move() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    open_choice(&mut h, Some(DropChoice::Move), NORMAL, &id);
    press_enter(&mut h);
    idle(&mut h.state_mut().0);
    assert!(view(&h.state().0, &id).members.iter().any(|k| k == NORMAL));
    assert!(!view(&h.state().0, ROCK).members.iter().any(|k| k == NORMAL));
}

/// Note JW6: Enter on the frame the dialog opens does nothing (the Enter that ended something else).
#[test]
fn enter_on_the_opening_frame_does_nothing() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    h.run();
    h.state_mut().1.drops.last_choice = Some(DropChoice::Share);
    h.state_mut().1.drops.pending = Some(choice(NORMAL, &id, ROCK));
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().1.drops.pending, Some(choice(NORMAL, &id, ROCK)));
}

/// Note JW6 (A8-1): a remembered answer refused for this item highlights nothing, and Enter does nothing.
#[test]
fn a_refused_remembered_answer_highlights_nothing_and_enter_does_nothing() {
    // a helper with Duplicate remembered (A7)
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(ab(d.path()));
    h.state_mut().1.drops.last_choice = Some(DropChoice::Duplicate);
    h.state_mut().1.drops.pending = Some(choice(AO, B, A));
    h.run();
    h.run();
    assert_eq!(h.query_all_by_label_contains(DEFAULT_SUFFIX).count(), 0);
    assert!(h.query_by_label(DEFAULT_HINT).is_none());
    press_enter(&mut h);
    assert_eq!(h.state().1.drops.pending, Some(choice(AO, B, A)));
    // Under the default target, rock01 packs rock01_rmaos. It can be shared into odd.
    let d2 = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d2.path());
    let odd = key_of(&m, "odd.png");
    let id = m.drop_new_set(&odd).unwrap();
    idle(&mut m);
    let rmaos = key_of(&m, "rock01_rmaos");
    assert!(
        m.choice_refused(&rmaos, &id, DropChoice::Move).is_some(),
        "premise: Move of a packed map is refused"
    );
    let mut h = harness(m);
    open_choice(&mut h, Some(DropChoice::Move), &rmaos, &id);
    assert_eq!(h.query_all_by_label_contains(DEFAULT_SUFFIX).count(), 0);
    press_enter(&mut h);
    assert_eq!(h.state().1.drops.pending, Some(choice(&rmaos, &id, ROCK)));
}

/// Note JW6 (A8-2): after a real drop opens the question, Enter picks the remembered answer.
#[test]
fn a_real_drop_then_enter_picks_the_remembered_answer() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    h.run();
    h.run();
    h.state_mut().1.drops.last_choice = Some(DropChoice::Share);
    let from = outside_sets(&h, "rock01_normal.png").rect().center();
    let to = card_of(&h, &id).center();
    drag_to(&mut h, from, to, egui::Modifiers::NONE);
    assert_eq!(
        h.state().1.drops.pending,
        Some(choice(NORMAL, &id, ROCK)),
        "no Shift: it asks"
    );
    h.run(); // Deliver Enter after the opening frame.
    press_enter(&mut h);
    assert_eq!(h.state().1.drops.pending, None);
    idle(&mut h.state_mut().0);
    assert!(matches!(
        view(&h.state().0, &id).slots.get(&SlotKind::Normal),
        Some(SlotFill::Borrowed { .. })
    ));
}

/// Note JW6 (A8-2): a remembered Duplicate into a filled slot leads to Replace, and Enter never presses Replace.
#[test]
fn enter_never_presses_replace() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    let steps = h.state().0.history.undo.len();
    open_choice(
        &mut h,
        Some(DropChoice::Duplicate),
        "landscape/rock01.png",
        &id,
    );
    press_enter(&mut h);
    let Some(Pending::Replace { choice: c, set, .. }) = h.state().1.drops.pending.clone() else {
        panic!("Replace asks: {:?}", h.state().1.drops.pending)
    };
    assert_eq!((c, set.as_str()), (DropChoice::Duplicate, id.as_str()));
    press_enter(&mut h);
    assert!(
        matches!(h.state().1.drops.pending, Some(Pending::Replace { .. })),
        "Enter did nothing on Replace"
    );
    assert_eq!(h.state().0.history.undo.len(), steps, "nothing written");
}

#[test]
fn choosing_duplicate_is_remembered_even_if_replace_is_cancelled() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let before = documents(&m);
    let mut h = harness(m);
    open_choice(&mut h, Some(DropChoice::Move), "landscape/rock01.png", &id);
    h.get_by_role_and_label(Role::Button, "Duplicate the source for this set")
        .click();
    h.run();
    assert!(matches!(
        h.state().1.drops.pending,
        Some(Pending::Replace {
            choice: DropChoice::Duplicate,
            ..
        })
    ));
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.state().1.drops.pending, None);
    assert_eq!(h.state().1.drops.last_choice, Some(DropChoice::Duplicate));
    assert_eq!(documents(&h.state().0), before);
}

#[test]
fn clicking_share_with_empty_memory_remembers_share() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    open_choice(&mut h, None, NORMAL, &id);
    h.get_by_role_and_label(Role::Button, "Share (borrow its finished output)")
        .click();
    h.run();
    idle(&mut h.state_mut().0);
    assert_eq!(
        normal_fill(&h.state().0, &id),
        Some(SlotFill::Borrowed {
            item: NORMAL.into(),
            from: ROCK.into(),
        })
    );
    assert_eq!(h.state().1.drops.last_choice, Some(DropChoice::Share));
}

/// Note JW6: an answer is remembered; Cancel and a refused answer leave it as it was.
#[test]
fn an_answer_is_remembered_and_cancel_is_not() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = leaf_set(d.path());
    let odd = key_of(&m, "odd.png");
    let fresh = m.drop_new_set(&odd).unwrap();
    idle(&mut m);
    let mut h = harness(m);
    open_choice(&mut h, None, NORMAL, &id);
    h.get_by_role_and_label(Role::Button, "Duplicate the source for this set")
        .click();
    h.run();
    assert_eq!(h.state().1.drops.last_choice, Some(DropChoice::Duplicate));
    idle(&mut h.state_mut().0);
    h.state_mut().1.drops.pending = Some(choice(NORMAL, &fresh, ROCK));
    h.run();
    h.get_by_label(&format!(
        "Duplicate the source for this set{DEFAULT_SUFFIX}"
    ));
    let files = files_under(d.path());
    let before = documents(&h.state().0);
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.state().1.drops.pending, None);
    assert_eq!(h.state().1.drops.last_choice, Some(DropChoice::Duplicate));
    assert_eq!(
        files_under(d.path()),
        files,
        "Escape must not create a copy"
    );
    assert_eq!(documents(&h.state().0), before);
}

/// Note JW6 (A8-1): "for the session": opening another folder keeps the remembered answer.
#[test]
fn the_remembered_answer_survives_opening_another_folder() {
    let d = tempfile::tempdir().unwrap();
    let (m, _id) = leaf_set(d.path());
    let mut h = harness(m);
    h.state_mut().1.drops.last_choice = Some(DropChoice::Move);
    h.run();
    let d2 = tempfile::tempdir().unwrap();
    h.state_mut().0.open_folder(support::mod_folder(d2.path()));
    idle(&mut h.state_mut().0);
    h.run();
    h.run();
    assert_eq!(h.state().1.drops.last_choice, Some(DropChoice::Move));
}

fn release_then_change_shift(release: egui::Modifiers, after: egui::Modifiers) {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    h.run();
    h.state_mut().1.drops.last_choice = Some(DropChoice::Share);
    let from = outside_sets(&h, "rock01_normal.png").rect().center();
    let to = card_of(&h, &id).center();
    drag_over(&mut h, from, to, release);
    let before = documents(&h.state().0);
    // Harness::event draws each event separately. RawInput delivers both to this single step.
    h.input_mut().events.extend([
        pointer_button(to, false, release),
        egui::Event::ModifiersChanged(after),
    ]);
    h.step();
    if release.shift {
        assert_eq!(h.state().1.drops.pending, None, "Shift was held at release");
        idle(&mut h.state_mut().0);
        assert!(matches!(
            view(&h.state().0, &id).slots.get(&SlotKind::Normal),
            Some(SlotFill::Borrowed { .. })
        ));
    } else {
        assert_eq!(h.state().1.drops.pending, Some(choice(NORMAL, &id, ROCK)));
        assert_eq!(documents(&h.state().0), before);
    }
}

fn release(
    pos: egui::Pos2,
    button: egui::PointerButton,
    modifiers: egui::Modifiers,
) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed: false,
        modifiers,
    }
}

fn assert_release_frame_asks<const N: usize>(
    releases: impl FnOnce(egui::Pos2, egui::Pos2) -> [egui::Event; N],
) {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    h.run();
    h.state_mut().1.drops.last_choice = Some(DropChoice::Share);
    let from = outside_sets(&h, "rock01_normal.png").rect().center();
    let to = card_of(&h, &id).center();
    drag_over(&mut h, from, to, egui::Modifiers::NONE);
    let before = documents(&h.state().0);
    h.input_mut().events.extend(releases(from, to));
    h.step();
    assert_eq!(h.state().1.drops.pending, Some(choice(NORMAL, &id, ROCK)));
    assert_eq!(documents(&h.state().0), before);
}

#[test]
fn a_drop_asks_after_a_shift_secondary_release_then_a_plain_primary_release() {
    use egui::{Modifiers, PointerButton};
    assert_release_frame_asks(|outside, card| {
        [
            release(outside, PointerButton::Secondary, Modifiers::SHIFT),
            release(card, PointerButton::Primary, Modifiers::NONE),
        ]
    });
}

#[test]
fn a_drop_asks_without_one_primary_release_over_the_card() {
    use egui::{Modifiers, PointerButton};
    assert_release_frame_asks(|_, card| {
        [release(card, PointerButton::Secondary, Modifiers::SHIFT)]
    });
    assert_release_frame_asks(|_, card| {
        [
            release(card, PointerButton::Primary, Modifiers::SHIFT),
            release(card, PointerButton::Primary, Modifiers::SHIFT),
        ]
    });
    assert_release_frame_asks(|outside, card| {
        [
            release(outside, PointerButton::Primary, Modifiers::SHIFT),
            release(card, PointerButton::Secondary, Modifiers::NONE),
        ]
    });
}

#[test]
fn shift_changed_after_release_down_still_asks() {
    release_then_change_shift(egui::Modifiers::NONE, egui::Modifiers::SHIFT);
}

#[test]
fn shift_changed_after_release_up_still_shares() {
    release_then_change_shift(egui::Modifiers::SHIFT, egui::Modifiers::NONE);
}

fn drag_normal_to_odd(mut m: AppModel) -> H {
    let odd = "landscape/odd";
    m.set_shader(odd, Some(engine::shader::Shader::Pbr.into()));
    idle(&mut m);
    assert_eq!(m.choice_refused(NORMAL, odd, DropChoice::Share), None);
    let mut h = harness(m);
    h.run();
    h.state_mut().1.drops.last_choice = Some(DropChoice::Share);
    let from = outside_sets(&h, "rock01_normal.png").rect().center();
    let card = card_of(&h, odd);
    drag_over(&mut h, from, card.center(), egui::Modifiers::NONE);
    h
}

fn assert_strip_release_asks(events: impl FnOnce(egui::Pos2, egui::Pos2) -> Vec<egui::Event>) {
    let d = tempfile::tempdir().unwrap();
    let mut h = drag_normal_to_odd(three_cards(d.path()));
    let odd = "landscape/odd";
    let (owner, strip, bridge) = h.state().1.drops.strip.clone().expect("strip on odd");
    let at = strip.center();
    assert_eq!(owner, odd);
    assert!(!card_of(&h, odd).contains(at));
    let outside = card_of(&h, ROCK).right_center() - egui::vec2(2.0, 0.0);
    assert!(!strip.contains(outside) && !bridge.contains(outside));
    let before = documents(&h.state().0);
    h.input_mut().events.extend(events(at, outside));
    h.step();
    assert_eq!(h.state().1.drops.pending, Some(choice(NORMAL, odd, ROCK)));
    assert_eq!(documents(&h.state().0), before);
}

#[test]
fn two_primary_releases_on_the_strip_ask() {
    assert_strip_release_asks(|at, _| {
        vec![
            pointer_button(at, false, egui::Modifiers::SHIFT),
            pointer_button(at, false, egui::Modifiers::SHIFT),
        ]
    });
}

#[test]
fn a_secondary_only_release_on_the_strip_asks() {
    assert_strip_release_asks(|at, _| {
        vec![release(
            at,
            egui::PointerButton::Secondary,
            egui::Modifiers::SHIFT,
        )]
    });
}

#[test]
fn a_secondary_only_strip_release_asks_when_its_owner_scrolls_off_screen() {
    let d = tempfile::tempdir().unwrap();
    let mut m = three_cards(d.path());
    m.edit_docs("Add sets below the drop target", None, true, |_, sets| {
        for i in 0..20 {
            sets.create_set(&format!("landscape/z{i:02}"));
        }
    });
    idle(&mut m);
    let mut h = drag_normal_to_odd(m);
    let (owner, strip, _) = h.state().1.drops.strip.clone().expect("strip on odd");
    let at = strip.center();
    assert_eq!(owner, "landscape/odd");
    assert!(!card_of(&h, &owner).contains(at));
    let far = "landscape/z19";
    assert!(try_card_of(&h, far).is_none());
    let before = documents(&h.state().0);

    h.state_mut().0.nav.reveal_set = Some(sdc_gui::model::SetTarget::Id(far.into()));
    h.input_mut().events.push(release(
        at,
        egui::PointerButton::Secondary,
        egui::Modifiers::SHIFT,
    ));
    h.step();
    assert!(try_card_of(&h, far).is_some());
    assert!(try_card_of(&h, &owner).is_none());
    assert_eq!(
        h.state().1.drops.pending,
        Some(choice(NORMAL, &owner, ROCK))
    );
    assert_eq!(documents(&h.state().0), before);
}

#[test]
fn a_last_release_on_the_strip_asks_when_the_shift_primary_was_elsewhere() {
    assert_strip_release_asks(|at, outside| {
        vec![
            pointer_button(outside, false, egui::Modifiers::SHIFT),
            release(at, egui::PointerButton::Secondary, egui::Modifiers::NONE),
            egui::Event::PointerMoved(outside),
        ]
    });
}

fn shift_share_at_strip(bridge: bool) {
    let d = tempfile::tempdir().unwrap();
    let mut h = drag_normal_to_odd(three_cards(d.path()));
    let odd = "landscape/odd";
    let card = card_of(&h, odd);
    let (owner, strip, hit) = h.state().1.drops.strip.clone().expect("strip on odd");
    assert_eq!(owner, odd);
    let at = if bridge {
        let y = if strip.top() >= card.bottom() {
            (strip.top() + card.bottom()) / 2.0
        } else {
            (strip.bottom() + card.top()) / 2.0
        };
        let gap = egui::pos2(hit.center().x, y);
        assert!(hit.contains(gap) && !strip.contains(gap));
        gap
    } else {
        strip.center()
    };
    assert!(!card.contains(at));
    h.input_mut().events.extend([
        egui::Event::PointerMoved(at),
        pointer_button(at, false, egui::Modifiers::SHIFT),
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
    ]);
    h.step();
    assert_eq!(
        h.state().1.drops.pending,
        None,
        "Shift on the release uses Share"
    );
    idle(&mut h.state_mut().0);
    assert!(
        matches!(view(&h.state().0, odd).slots.get(&SlotKind::Normal),
        Some(SlotFill::Borrowed { from, item }) if from == ROCK && item == NORMAL)
    );
}

#[test]
fn a_shift_drop_on_the_strip_writes_the_remembered_share() {
    shift_share_at_strip(false);
}

#[test]
fn a_shift_drop_on_the_strip_bridge_writes_the_remembered_share() {
    shift_share_at_strip(true);
}

/// Note JW6 (A8-3): Shift held at the drop answers with the remembered Share: no dialog, the borrow is written.
#[test]
fn shift_at_the_drop_skips_the_question_with_the_remembered_answer() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    h.run();
    h.run();
    h.state_mut().1.drops.last_choice = Some(DropChoice::Share);
    let from = outside_sets(&h, "rock01_normal.png").rect().center();
    let to = card_of(&h, &id).center();
    drag_to(&mut h, from, to, egui::Modifiers::SHIFT);
    assert_eq!(h.state().1.drops.pending, None, "no question");
    idle(&mut h.state_mut().0);
    assert!(matches!(
        view(&h.state().0, &id).slots.get(&SlotKind::Normal),
        Some(SlotFill::Borrowed { .. })
    ));
}

/// Note JW6 (A8-3): with nothing remembered, or a refused answer, Shift still asks.
#[test]
fn shift_with_nothing_remembered_or_a_refused_answer_still_asks() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    let mut h = harness(m);
    h.run();
    h.run();
    let from = outside_sets(&h, "rock01_normal.png").rect().center();
    let to = card_of(&h, &id).center();
    drag_to(&mut h, from, to, egui::Modifiers::SHIFT);
    assert_eq!(
        h.state().1.drops.pending,
        Some(choice(NORMAL, &id, ROCK)),
        "nothing remembered: it asks"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    // a helper with Duplicate remembered
    let d2 = tempfile::tempdir().unwrap();
    let mut h = harness(ab(d2.path()));
    h.run();
    h.run();
    h.state_mut().1.drops.last_choice = Some(DropChoice::Duplicate);
    let from = helper_source(&h, "rock_ao.png");
    let to = card_of(&h, B).center();
    let before = (
        documents(&h.state().0),
        h.state().0.selection.clone(),
        h.state().0.multi.clone(),
    );
    drag_to(&mut h, from, to, egui::Modifiers::SHIFT);
    assert_eq!(
        (
            documents(&h.state().0),
            h.state().0.selection.clone(),
            h.state().0.multi.clone()
        ),
        before
    );
    assert_eq!(
        h.state().1.drops.pending,
        Some(choice(AO, B, A)),
        "a refused answer: it asks"
    );
}

#[test]
fn shift_release_with_a_packed_map_and_remembered_move_still_asks() {
    use sdc_gui::model::sets::DropChoice::Move;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let odd = key_of(&m, "odd.png");
    let id = m.drop_new_set(&odd).unwrap();
    idle(&mut m);
    let item = key_of(&m, "rock01_rmaos");
    let mut h = harness(m);
    h.run();
    h.run();
    h.state_mut().1.drops.last_choice = Some(Move);
    let snapshot = |h: &H| {
        let m = &h.state().0;
        (documents(m), m.selection.clone(), m.multi.clone())
    };
    let before = snapshot(&h);
    let at = outside_sets(&h, "rock01_rmaos").rect().center();
    let to = card_of(&h, &id).center();
    drag_to(&mut h, at, to, egui::Modifiers::SHIFT);
    assert_eq!(h.state().1.drops.pending, Some(choice(&item, &id, ROCK)));
    assert_eq!(snapshot(&h), before);
    for previous in [Move, DropChoice::Share] {
        h.state_mut().1.drops.last_choice = Some(previous);
        h.run();
        let b = h.get_by_role_and_label(Role::Button, "Move it here");
        assert!(b.accesskit_node().is_disabled());
        b.click();
        h.run();
        assert_eq!(h.state().1.drops.pending, Some(choice(&item, &id, ROCK)));
        assert_eq!(h.state().1.drops.last_choice, Some(previous));
        assert_eq!(snapshot(&h), before);
    }
}

/// Note JW6 (A8-5): Shift held from before the press still skips the question at the drop, and the drag selects
/// nothing (a tile range-selects on a click only).
#[test]
fn shift_held_from_before_the_press_skips_the_question_and_selects_nothing() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = leaf_set(d.path());
    let odd = key_of(&m, "odd.png");
    m.select_item(&odd);
    let mut h = harness(m);
    h.run();
    h.run();
    h.state_mut().1.drops.last_choice = Some(DropChoice::Share);
    let before = h.state().0.selected_items();
    let from = outside_sets(&h, "rock01_normal.png").rect().center();
    let to = card_of(&h, &id).center();
    drag_with_modifiers(
        &mut h,
        from,
        to,
        egui::Modifiers::SHIFT,
        egui::Modifiers::SHIFT,
    );
    assert_eq!(h.state().1.drops.pending, None, "no question");
    assert_eq!(
        h.state().0.selected_items(),
        before,
        "the drag range-selected nothing"
    );
    idle(&mut h.state_mut().0);
    assert!(matches!(
        view(&h.state().0, &id).slots.get(&SlotKind::Normal),
        Some(SlotFill::Borrowed { .. })
    ));
}

/// Note JW6 (A8-5): a Shift-click on a Textures tile, with no move, range-selects as today.
#[test]
fn a_shift_click_on_a_tile_still_range_selects() {
    let (d, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut m, _id) = leaf_set(d.path());
    let (mut twin, _) = leaf_set(d2.path());
    let odd = key_of(&m, "odd.png");
    m.select_item(&odd);
    twin.select_item(&odd);
    twin.click_item(NORMAL, false, true);
    let want = twin.selected_items();
    assert!(want.len() >= 2, "premise: a range: {want:?}");
    let mut h = harness(m);
    h.run();
    h.run();
    let at = outside_sets(&h, "rock01_normal.png").rect().center();
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::SHIFT,
    };
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    h.run_steps(1);
    h.hover_at(at);
    h.run();
    h.event(click(true));
    h.event(click(false));
    h.run();
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
    assert_eq!(h.state().0.selected_items(), want);
}

fn helper_source(h: &H, file: &str) -> egui::Pos2 {
    let row = format!("Helper {file}:");
    h.query_all_by_role(Role::Button)
        .filter(|n| !in_sets_column(h, n.rect()))
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(&row))
        })
        .unwrap_or_else(|| panic!("helper row for {file} outside the Sets column"))
        .rect()
        .center()
}

fn view(m: &AppModel, id: &str) -> SetView {
    set_views(m).into_iter().find(|v| v.id == id).unwrap()
}

fn files_under(dir: &Path) -> Vec<std::path::PathBuf> {
    walkdir::WalkDir::new(dir)
        .sort_by_file_name()
        .into_iter()
        .map(Result::unwrap)
        .filter(|e| e.file_type().is_file() && e.path().extension().is_none_or(|x| x != "toml"))
        .map(|e| e.into_path())
        .collect()
}

/// Note JW6 (SC-13): Share explains why a memberless set cannot use a raw helper.
#[test]
fn share_into_an_empty_set_is_disabled_with_the_models_reason() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    let set = "e/empty";
    m.edit_docs("Create empty set", None, true, |_, s| s.create_set(set));
    idle(&mut m);
    assert_eq!(
        m.drop_on_set(AO, set),
        DropOutcome::AskChoice { from: A.into() }
    );
    let mut h = harness(m);
    h.state_mut().1.drops.pending = Some(choice(AO, set, A));
    assert_refused_button(
        &mut h,
        d.path(),
        "Share (use this file here too, no copy)",
        "e/empty has no texture of its own; move one in first",
    );
}

/// A failed copy leaves the last successful answer in place, including when Shift skips Choice.
#[test]
fn a_copy_error_keeps_the_remembered_answer_and_shows_the_reason() {
    let d = tempfile::tempdir().unwrap();
    let (m, id) = leaf_set(d.path());
    std::fs::remove_file(&m.item(NORMAL).unwrap().input).unwrap();
    let before = documents(&m);
    let mut h = harness(m);
    open_choice(&mut h, Some(DropChoice::Share), NORMAL, &id);
    h.get_by_role_and_label(Role::Button, "Duplicate the source for this set")
        .click();
    h.run();
    assert!(
        matches!(&h.state().1.drops.pending, Some(Pending::Refused(why)) if why.starts_with("could not copy"))
    );
    assert_eq!(h.state().1.drops.last_choice, Some(DropChoice::Share));
    h.key_press(egui::Key::Escape);
    h.run();
    h.state_mut().1.drops.last_choice = Some(DropChoice::Duplicate);
    let from = outside_sets(&h, "rock01_normal.png").rect().center();
    let to = card_of(&h, &id).center();
    drag_to(&mut h, from, to, egui::Modifiers::SHIFT);
    assert!(
        matches!(&h.state().1.drops.pending, Some(Pending::Refused(why)) if why.starts_with("could not copy"))
    );
    assert_eq!(h.state().1.drops.last_choice, Some(DropChoice::Duplicate));
    assert_eq!(documents(&h.state().0), before);
}

/// Review 9a-3: the app polls before it draws, so a plan can land between a refused chip drop and the next frame and
/// put its own text in the status line. The refusal is still on screen.
#[test]
fn a_refused_chip_drop_outlives_the_plan_that_lands_next() {
    let d = tempfile::tempdir().unwrap();
    let (m, leaf, normal, _, _) = filled_normal(d.path());
    let mut m = m;
    m.edit_docs("Create recipient", None, true, |_, s| {
        s.create_set("landscape/recipient")
    });
    idle(&mut m);
    let mut h = harness(m);
    h.run();
    h.state_mut().0.hold_plan_results = true;
    h.state_mut()
        .0
        .edit_docs("Move the source", None, true, |_, s| {
            s.create_set("landscape/new_lender");
            s.add_member("landscape/new_lender", &normal);
        });
    h.run();
    let before = documents(&h.state().0);
    drag_normal(&mut h, &leaf, "landscape/recipient", egui::Modifiers::NONE);
    let m = &mut h.state_mut().0;
    assert!(m.full_plan_pending(), "premise");
    m.hold_plan_results = false;
    m.replan();
    idle(m);
    let why = "Tessalith is still planning. Try again in a moment.";
    assert_ne!(
        m.status_line, why,
        "premise: the plan wrote the status line"
    );
    h.run();
    refused_in_the_dialog(&h, why);
    assert_eq!(documents(&h.state().0), before);
}

/// Review 9a-6: a plan that fails between a refusal and its first frame has its own dialog. One dialog shows at a time:
/// the error first, and the refusal once it is closed.
#[test]
fn a_refusal_waits_until_the_error_dialog_closes() {
    use sdc_gui::model::Dialog;
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()));
    h.run();
    let m = &mut h.state_mut().0;
    m.hold_plan_results = true;
    m.replan();
    assert!(m.full_plan_pending(), "premise");
    let why = "Tessalith is still planning. Try again in a moment.";
    h.state_mut().1.drops.pending = Some(Pending::Refused(why.into()));
    let m = &mut h.state_mut().0;
    m.handle_held(WorkerMsg::Planned {
        generation: m.generation(),
        result: Err(PlanFailure {
            message: "the plan failed".into(),
            exit_code: 3,
        }),
    });
    assert!(matches!(m.dialog, Some(Dialog::Error(_))), "premise");
    h.run();
    h.get_by_label("Error");
    assert!(h.query_by_label("Can't do that").is_none());
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.state().0.dialog.is_none());
    assert!(h.query_by_label("Error").is_none());
    refused_in_the_dialog(&h, why);
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().1.drops.pending, None);
}

/// Review 9b-7: the Choice dialog can outlive its file, when an Undo in another view takes a duplicate back. No answer
/// writes a line for it, and Redo stays.
#[test]
fn a_choice_for_a_file_an_undo_took_back_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, normal) = leaf_borrows_normal(d.path());
    let odd = key_of(&m, "odd.png");
    let other = m.drop_new_set(&odd).unwrap();
    idle(&mut m);
    m.edit_docs("Create recipient", None, true, |_, s| {
        s.create_set("landscape/recipient")
    });
    idle(&mut m);
    assert_eq!(
        m.drop_choice(&normal, &other, DropChoice::Duplicate),
        DropOutcome::Joined
    );
    idle(&mut m);
    let base = other.rsplit('/').next().unwrap();
    let copy = key_of(&m, &format!("{base}_normal.png"));
    m.undo();
    idle(&mut m);
    assert!(m.item(&copy).is_none(), "premise");
    let before = documents(&m);
    let redo = m.history.redo.len();
    assert!(redo > 0, "premise");
    for choice in [DropChoice::Move, DropChoice::Share, DropChoice::Duplicate] {
        assert_eq!(
            m.drop_choice(&copy, "landscape/recipient", choice),
            DropOutcome::Refused(format!("{copy} is gone")),
            "{choice:?}"
        );
    }
    assert_eq!(documents(&m), before);
    assert_eq!(m.history.redo.len(), redo);
}

/// Note RU2: `normal` fills the set's normal slot, and the plan writes no output twice. Two files of one output are both
/// skipped, so every file in a set has to have a job.
#[track_caller]
fn no_output_twice(m: &AppModel, set: &str, normal: &str) {
    let v = view(m, set);
    assert_eq!(
        v.slots.get(&SlotKind::Normal),
        Some(&SlotFill::Own {
            item: normal.into()
        }),
        "{set}"
    );
    let mut outputs = std::collections::HashSet::new();
    for i in m.items.iter().filter(|i| !m.is_no_set(&i.key)) {
        let job = i.job.as_ref();
        let job = job.unwrap_or_else(|| panic!("{} is not converted: {:?}", i.key, i.status));
        assert!(outputs.insert(&job.output), "{:?}", job.output);
    }
}

/// Note RU2: `bar_n.tga` and `bar_n.png` both write `bar_n.dds`, and so does `bar_normal.tga`, whatever set each is in.
#[test]
fn a_duplicate_takes_no_name_whose_output_another_file_writes() {
    for (src, copy) in [
        ("a/iron_n.tga", "a/bar-2_n.tga"),
        ("a/iron_normal.tga", "a/bar-2_normal.tga"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let files = ["a/iron.png", src, "a/bar.png", "a/bar_n.png", "a/foo.png"];
        let mut m = support::textures_fixture(d.path(), &files, "");
        support::accept_drop(&mut m, "a/bar_n.png", "a/foo", DropChoice::Move).unwrap();
        idle(&mut m);
        support::accept_drop(&mut m, src, "a/bar", DropChoice::Duplicate).unwrap();
        idle(&mut m);
        no_output_twice(&m, "a/bar", copy);
        no_output_twice(&m, "a/foo", "a/bar_n.png");
    }
}

/// Note RU2: the file a Replace puts in no set writes nothing, so its name is free for the copy.
#[test]
fn a_duplicate_that_replaces_a_file_may_write_its_output() {
    let d = tempfile::tempdir().unwrap();
    let files = ["a/iron.png", "a/iron_n.tga", "a/bar.png", "a/bar_n.png"];
    let mut m = support::textures_fixture(d.path(), &files, "");
    support::accept_drop(&mut m, "a/iron_n.tga", "a/bar", DropChoice::Duplicate).unwrap();
    idle(&mut m);
    assert!(m.is_no_set("a/bar_n.png"));
    no_output_twice(&m, "a/bar", "a/bar_n.tga");
}

/// Note RU2: a copy made before the plan has seen the last one.
#[test]
fn two_duplicates_in_a_row_write_two_outputs() {
    let d = tempfile::tempdir().unwrap();
    let files = [
        "a/iron.png",
        "a/iron_n.tga",
        "a/zinc.png",
        "a/zinc_n.png",
        "b/bar.png",
        "c/bar.png",
    ];
    let mut m = support::textures_fixture(d.path(), &files, "");
    support::accept_drop(&mut m, "a/iron_n.tga", "b/bar", DropChoice::Duplicate).unwrap();
    support::accept_drop(&mut m, "a/zinc_n.png", "c/bar", DropChoice::Duplicate).unwrap();
    idle(&mut m);
    no_output_twice(&m, "b/bar", "a/bar_n.tga");
    no_output_twice(&m, "c/bar", "a/bar-2_n.png");
}

/// Note RU2: a copy whose name alone puts it in a set `a/zinc` would undo the user's rename of `a/wall` to that name.
#[test]
fn a_duplicate_into_a_renamed_set_keeps_the_rename() {
    for (tail, slot) in [
        ("_n", SlotKind::Normal),
        ("_detail", SlotKind::DetailNormal),
    ] {
        let d = tempfile::tempdir().unwrap();
        let src = format!("landscape/iron{tail}.png");
        let files = [
            "landscape/iron.png",
            src.as_str(),
            "landscape/wall.png",
            "landscape/tin.png",
        ];
        let mut m = support::textures_fixture(d.path(), &files, "");
        m.edit_docs("rename", None, true, |_, s| {
            s.rename_set("landscape/wall", "landscape/zinc");
            s.rename_set("landscape/tin", "landscape/zinc-2");
        });
        idle(&mut m);
        support::accept_drop(&mut m, &src, "landscape/zinc", DropChoice::Duplicate).unwrap();
        idle(&mut m);
        let copy = format!("landscape/zinc-3{tail}.png");
        let zinc = view(&m, "landscape/zinc");
        let own = |item: &str| Some(SlotFill::Own { item: item.into() });
        assert_eq!(
            zinc.slots.get(&SlotKind::Diffuse).cloned(),
            own("landscape/wall.png")
        );
        assert_eq!(zinc.slots.get(&slot).cloned(), own(&copy));
        assert_eq!(view(&m, "landscape/zinc-2").members, ["landscape/tin.png"]);
        let ids: Vec<String> = set_views(&m).into_iter().map(|v| v.id).collect();
        assert_eq!(ids.len(), 3, "{ids:?}");
    }
}

/// Note RU2: a `no_set` line without an extension keeps every file of that name out of the sets.
#[test]
fn a_duplicate_brings_no_file_back_from_no_set() {
    let d = tempfile::tempdir().unwrap();
    let files = ["a/iron.png", "a/iron_n.tga", "a/bar.png", "a/bar_n.png"];
    let mut m = support::textures_fixture(d.path(), &files, "");
    let doc = m.sets_doc.as_ref().unwrap().path().to_owned();
    let own = "[project]\nno_set = [\"a/bar_n\"]";
    std::fs::write(&doc, format!("{own}\n")).unwrap();
    m.reload_documents();
    idle(&mut m);
    support::accept_drop(&mut m, "a/iron_n.tga", "a/bar", DropChoice::Duplicate).unwrap();
    idle(&mut m);
    for reopened in [false, true] {
        if reopened {
            m.save().unwrap();
            let saved = std::fs::read_to_string(&doc).unwrap();
            assert!(saved.contains(own), "{saved}");
            m.reload_documents();
            idle(&mut m);
        }
        assert!(m.is_no_set("a/bar_n.png"));
        let normal = SlotFill::Own {
            item: "a/bar-2_n.tga".into(),
        };
        assert_eq!(
            view(&m, "a/bar").slots.get(&SlotKind::Normal),
            Some(&normal)
        );
    }
}

/// Note RU2: a file that can't be read still has its output, and the plan counts it.
#[test]
fn a_duplicate_takes_no_output_of_a_damaged_file() {
    let d = tempfile::tempdir().unwrap();
    let files = ["a/iron.png", "a/iron_n.tga", "a/bar.png", "a/bar_n.png"];
    let mut m = support::textures_fixture(d.path(), &files, "");
    std::fs::write(m.root.as_ref().unwrap().join("a/bar_n.png"), b"no image").unwrap();
    m.reload_changed();
    idle(&mut m);
    assert!(m.item("a/bar_n.png").unwrap().job.is_none(), "premise");
    support::accept_drop(&mut m, "a/iron_n.tga", "a/bar", DropChoice::Duplicate).unwrap();
    idle(&mut m);
    let normal = SlotFill::Own {
        item: "a/bar-2_n.tga".into(),
    };
    assert_eq!(
        view(&m, "a/bar").slots.get(&SlotKind::Normal),
        Some(&normal)
    );
}

/// The Messages lines that say another file still fills a slot.
fn still_fills(m: &AppModel) -> Vec<&str> {
    let texts = m.messages.entries().map(|e| e.text.as_str());
    texts.filter(|t| t.contains(" still fills ")).collect()
}

/// Note RU3: Replace takes out the one file its question names. Where another file of the set then fills the slot instead
/// of the dropped one, a message names both; where the dropped file has the slot, there is none.
#[test]
fn a_replace_says_which_file_keeps_the_slot() {
    const WALL: &str = "a/wall_n.png still fills the Normal slot of a/wall";
    let files = [
        "a/wall.png",
        "a/wall_msn.png",
        "a/wall_n.png",
        "a/aged.png",
        "a/aged_n.png",
        "x/zinc.png",
        "x/zinc_n.png",
    ];
    let own = |k: &str| Some(SlotFill::Own { item: k.into() });
    for (src, choice, slot, said) in [
        ("x/zinc_n.png", DropChoice::Move, "a/wall_n.png", true),
        ("x/zinc_n.png", DropChoice::Duplicate, "a/wall_n.png", true),
        ("a/aged_n.png", DropChoice::Move, "a/aged_n.png", false),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::textures_fixture(d.path(), &files, "");
        m.decide(
            "a/wall_msn.png",
            sdc_gui::model::Answer::Subtype(engine::config::Subtype::Msn),
        );
        idle(&mut m);
        let normal = |m: &AppModel| view(m, "a/wall").slots.get(&SlotKind::Normal).cloned();
        assert_eq!(normal(&m), own("a/wall_msn.png"), "premise");
        support::accept_drop(&mut m, src, "a/wall", choice).unwrap();
        idle(&mut m);
        assert!(m.is_no_set("a/wall_msn.png"));
        assert!(!m.is_no_set("a/wall_n.png"), "nobody asked about it");
        assert_eq!(normal(&m), own(slot), "{src}");
        let said_now = still_fills(&m);
        assert_eq!(said_now.len(), usize::from(said), "{src}: {said_now:?}");
        assert!(said_now.iter().all(|t| t.starts_with(WALL)), "{said_now:?}");
    }
}

/// Note RU3: the same where Replace drops a share and the set's own file, which it covered, comes back.
#[test]
fn a_replaced_share_says_which_own_file_comes_back() {
    let d = tempfile::tempdir().unwrap();
    let files = [
        "a/wall.png",
        "a/wall_n.png",
        "b/iron.png",
        "b/iron_n.png",
        "x/zinc.png",
        "x/zinc_n.png",
    ];
    let mut m = support::textures_fixture(d.path(), &files, "");
    m.edit_docs("t", None, true, |_, s| {
        s.set_borrow("a/wall", 2, Some("b/iron"))
    });
    idle(&mut m);
    support::accept_drop(&mut m, "x/zinc_n.png", "a/wall", DropChoice::Move).unwrap();
    idle(&mut m);
    assert_eq!(still_fills(&m).len(), 1);
    assert_eq!(
        view(&m, "a/wall").slots.get(&SlotKind::Normal),
        Some(&SlotFill::Own {
            item: "a/wall_n.png".into()
        })
    );
}

/// F35: no insertion line over the dragged set's own place or its own group. A later member dragged out of its group
/// keeps the line, though the set stays (RN1).
#[test]
fn no_insertion_line_for_a_drop_that_moves_nothing() {
    use sdc_gui::model::set_groups::GroupTarget;
    let lines = |h: &H| {
        shapes(h)
            .iter()
            .filter(|s| matches!(s, egui::Shape::LineSegment { stroke, .. } if stroke.width == 3.0))
            .count()
    };
    // The sets put into one group (by position), the dragged one, the one under it, and the lines.
    for (group, from, to, want) in [(0, 0, 1, 1), (3, 0, 1, 0), (2, 1, 2, 1), (2, 1, 0, 1)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = three_cards(d.path());
        let ids: Vec<String> = set_views(&m).into_iter().map(|v| v.id).collect();
        if group > 0 {
            m.move_to_group(&ids[..group], GroupTarget::New("g".into()))
                .unwrap();
            idle(&mut m);
        }
        let mut h = harness(m);
        h.run();
        let at = on_card_of(&h, &ids[from], "≡")[0].rect().center();
        let over = card_of(&h, &ids[to]).center();
        drag_over(&mut h, at, over, egui::Modifiers::NONE);
        assert_eq!(lines(&h), want, "group of {group}: {from} over {to}");
    }
}
