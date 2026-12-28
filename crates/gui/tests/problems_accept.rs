//! Owner amendment A (Note FB9): a Problems row with a suggestion accepts it in one click, Enter or Space; ▾ opens the
//! type picker; "Accept all suggestions (n)" sits at the top. Every accept edits the in-memory document only.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::config::Subtype;
use sdc_gui::model::bottom::{filtered, problems, At, Fix, Level, Problem, ProblemsFilter};
use sdc_gui::model::{Answer, AppModel};
use sdc_gui::ui::problems::row_id;
use serde_json::json;
use std::time::Duration;
use support::*;

/// A lone `_s` texture: no PBR evidence, so the engine suggests subsurface tint (Low), and its key sorts last.
const TINT: &str = "skin/x_s.png";

fn harness(m: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

fn idle(h: &mut Harness<'static, AppModel>) {
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
}

/// `opened` plus `skin/x_s.png`, Problems open on the undecided rows.
fn with_tint(dir: &std::path::Path) -> AppModel {
    let skin = dir.join("textures/skin");
    std::fs::create_dir_all(&skin).unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgb([(x * 4) as u8, (y * 4) as u8, 60u8])
    })
    .save(skin.join("x_s.png"))
    .unwrap();
    let mut m = opened(dir);
    assert_eq!(
        m.subtype_question(TINT),
        Some(Some(Subtype::SubsurfaceTint))
    );
    m.open_problems(Some(ProblemsFilter::Undecided));
    m
}

fn subtype(m: &AppModel, key: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(key, "subtype")
}

fn decide_row(m: &AppModel, key: &str) -> bool {
    problems(m)
        .iter()
        .any(|p| p.level == Level::Decide && p.at == At::Texture(key.into()))
}

fn rows(m: &AppModel) -> Vec<Problem> {
    filtered(m, Some(&ProblemsFilter::Undecided)).to_vec()
}

fn key_of(p: &Problem) -> &str {
    match &p.at {
        At::Texture(k) => k,
        other => panic!("{other:?}"),
    }
}

/// Focus the row of `key` as a keyboard user would land on it (AccessKit focus).
fn focus_row(h: &mut Harness<'static, AppModel>, key: &str) {
    let p = rows(h.state())
        .into_iter()
        .find(|p| key_of(p) == key)
        .unwrap();
    h.ctx.memory_mut(|m| m.request_focus(row_id(&p)));
    h.run();
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(row_id(&p)), "{key}");
}

fn focused_row(h: &Harness<'static, AppModel>) -> Option<String> {
    let f = h.ctx.memory(|m| m.focused())?;
    rows(h.state())
        .into_iter()
        .find(|p| row_id(p) == f)
        .map(|p| key_of(&p).to_string())
}

#[test]
fn one_click_accepts_the_suggestion() {
    let d = tempfile::tempdir().unwrap();
    let m = with_tint(d.path());
    let toml = d.path().join("textures/sdc.toml");
    let on_disk = std::fs::read_to_string(&toml).ok();
    let mut h = harness(m);
    h.run();
    h.get_by_label("Set type: Subsurface tint ✓").click();
    idle(&mut h);
    assert_eq!(subtype(h.state(), TINT), Some(json!("subsurface_tint")));
    assert!(!decide_row(h.state(), TINT), "the row leaves the list");
    assert!(h.query_by_label("Set type: Subsurface tint ✓").is_none());
    // One undo step, in memory: the file waits for Save.
    assert!(h.state().undo_label().is_some());
    assert!(h.state().is_dirty());
    assert_eq!(std::fs::read_to_string(&toml).ok(), on_disk);
}

/// Backlog L64: Review's Undecided row offers the same `Set type: X ✓` accept as a Problems row (one `fix_buttons`).
#[test]
fn review_undecided_row_offers_the_problems_accept() {
    use sdc_gui::ui::review::{apply, undecided_row};
    let d = tempfile::tempdir().unwrap();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(900.0, 300.0))
        .build_ui_state(
            |ui, m: &mut AppModel| {
                if let Some(p) = undecided_row(ui, m, TINT, None) {
                    apply(m, p);
                }
            },
            with_tint(d.path()),
        );
    h.run();
    h.get_by_label("Set type: Subsurface tint ✓").click();
    idle(&mut h);
    assert_eq!(subtype(h.state(), TINT), Some(json!("subsurface_tint")));
}

#[test]
fn the_arrow_opens_the_picker_for_another_type() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(with_tint(d.path()));
    h.run();
    let main = h.get_by_label("Set type: Subsurface tint ✓").rect();
    // ▾ is named "Set type…": it is what the plain button was, the picker.
    let arrow = h
        .query_all_by_label("Set type…")
        .find(|n| (n.rect().center().y - main.center().y).abs() < 2.0)
        .expect("the row's ▾");
    assert!(
        arrow.rect().left() >= main.right() - 1.0,
        "▾ follows the suggestion"
    );
    arrow.click();
    h.run();
    h.run();
    h.get_by_label("Subsurface tint (suggested)");
    // The list scrolls: narrow it so the entry is on screen, as a user would.
    h.query_all_by_role(egui::accesskit::Role::TextInput)
        .find(|n| n.is_focused())
        .expect("the search box has focus")
        .type_text("back");
    h.run();
    h.get_by_label("Backlight tint").click();
    idle(&mut h);
    assert_eq!(subtype(h.state(), TINT), Some(json!("backlight_tint")));
}

/// The "Accept all suggestions (n)" Buttons on screen.
fn accept_all_buttons(h: &Harness<'static, AppModel>) -> usize {
    use egui_kittest::kittest::NodeT;
    h.query_all_by_role(egui::accesskit::Role::Button)
        .filter(|b| {
            b.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Accept all suggestions ("))
        })
        .count()
}

#[test]
fn accept_all_at_the_top_shows_the_count() {
    let d = tempfile::tempdir().unwrap();
    let m = with_tint(d.path());
    let n = m
        .undecided_keys()
        .iter()
        .filter(|k| matches!(m.subtype_question(k), Some(Some(_))))
        .count();
    assert!(n >= 2, "{n}");
    let toml = d.path().join("textures/sdc.toml");
    let on_disk = std::fs::read(&toml).ok();
    let mut h = harness(m);
    h.run();
    let all = h
        .get_by_label(&format!("Accept all suggestions ({n})"))
        .rect();
    for b in h.query_all_by_label_contains("Set type: ") {
        assert!(
            all.bottom() <= b.rect().top(),
            "{all:?} not above {:?}",
            b.rect()
        );
    }
    assert_eq!(accept_all_buttons(&h), 1, "the check below sees the button");
    h.get_by_label(&format!("Accept all suggestions ({n})"))
        .click();
    idle(&mut h);
    let m = h.state();
    assert!(m
        .undecided_keys()
        .iter()
        .all(|k| !matches!(m.subtype_question(k), Some(Some(_)))));
    assert_eq!(m.undo_label(), Some("Accept all suggestions"));
    assert_eq!(subtype(m, TINT), Some(json!("subsurface_tint")));
    // The button is gone; the header Undo, named `Undo: Accept all suggestions` (E28), is not it.
    assert_eq!(accept_all_buttons(&h), 0);
    assert!(m.is_dirty());
    assert_eq!(std::fs::read(&toml).ok(), on_disk, "only Save writes");
}

/// Review C7 round 1: with a texture selected, Enter on a focused row accepts it and does not also open the
/// preview (the Grid's Enter); the file waits for Save.
#[test]
fn enter_on_a_row_does_not_open_the_preview() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_tint(d.path());
    m.select_item("landscape/rock01.png");
    let toml = d.path().join("textures/sdc.toml");
    let on_disk = std::fs::read(&toml).ok();
    let mut h = harness(m);
    h.run();
    focus_row(&mut h, TINT);
    h.key_press(egui::Key::Enter);
    h.run();
    idle(&mut h);
    assert_eq!(subtype(h.state(), TINT), Some(json!("subsurface_tint")));
    assert_eq!(h.state().expanded, None, "Enter opened the preview");
    assert_eq!(std::fs::read(&toml).ok(), on_disk, "only Save writes");
}

/// Review C7 round 1: leaving the tab forgets the focused row, so a row answered meanwhile does not pull focus into
/// the list on the way back.
#[test]
fn coming_back_to_problems_does_not_take_focus() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(with_tint(d.path()));
    h.run();
    focus_row(&mut h, TINT);
    h.state_mut()
        .toggle_tab(sdc_gui::model::bottom::BottomTab::Messages);
    h.run();
    h.state_mut()
        .decide(TINT, Answer::Subtype(Subtype::SubsurfaceTint));
    idle(&mut h);
    h.state_mut().open_problems(Some(ProblemsFilter::Undecided));
    h.run();
    h.run();
    assert_eq!(focused_row(&h), None);
}

/// Review C7 round 1: Tab reaches a Problems row, as Note FB9 says.
#[test]
fn tab_reaches_a_problems_row() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(with_tint(d.path()));
    h.run();
    let mut reached = false;
    for _ in 0..200 {
        h.key_press(egui::Key::Tab);
        h.run();
        if focused_row(&h).is_some() {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never focused a row");
}

#[test]
fn enter_accepts_and_moves_to_the_next_row() {
    let d = tempfile::tempdir().unwrap();
    let m = with_tint(d.path());
    let list = rows(&m);
    let i = list
        .iter()
        .position(|p| p.suggested.is_some())
        .expect("a row with a suggestion");
    assert!(i + 2 < list.len(), "{list:?}");
    let (first, second, third) = (
        key_of(&list[i]).to_string(),
        key_of(&list[i + 1]).to_string(),
        key_of(&list[i + 2]).to_string(),
    );
    let want = list[i].suggested.unwrap();
    let mut h = harness(m);
    h.run();
    focus_row(&mut h, &first);
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(focused_row(&h).as_deref(), Some(second.as_str()));
    idle(&mut h);
    assert_eq!(subtype(h.state(), &first), Some(json!(want)));
    assert_eq!(focused_row(&h).as_deref(), Some(second.as_str()));
    // Space does the same.
    let want = rows(h.state())
        .into_iter()
        .find(|p| key_of(p) == second)
        .and_then(|p| p.suggested)
        .expect("the second row has a suggestion");
    h.key_press(egui::Key::Space);
    h.run();
    assert_eq!(focused_row(&h).as_deref(), Some(third.as_str()));
    idle(&mut h);
    assert_eq!(subtype(h.state(), &second), Some(json!(want)));
}

#[test]
fn enter_on_the_last_row_accepts_and_keeps_focus_on_the_list() {
    let d = tempfile::tempdir().unwrap();
    let m = with_tint(d.path());
    assert_eq!(
        key_of(rows(&m).last().unwrap()),
        TINT,
        "x_s is the last row"
    );
    let mut h = harness(m);
    h.run();
    focus_row(&mut h, TINT);
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(focused_row(&h).as_deref(), Some(TINT), "no wrap to the top");
    idle(&mut h);
    assert_eq!(subtype(h.state(), TINT), Some(json!("subsurface_tint")));
    assert!(!decide_row(h.state(), TINT));
    h.run();
    let last = rows(h.state()).last().map(|p| key_of(p).to_string());
    assert!(last.is_some());
    assert_eq!(focused_row(&h), last, "focus stays on the list");
}

#[test]
fn a_row_with_nothing_to_confirm_ignores_enter_and_space() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_tint(d.path());
    // odd.png's sub-type decided: it asks only for an acknowledgement (DIM-SMALL), which is never a key press.
    let odd = "landscape/odd.png";
    m.decide(odd, Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let p = rows(&m).into_iter().find(|p| key_of(p) == odd).unwrap();
    assert_eq!(p.suggested, None);
    let undo = m.undo_label().map(str::to_string);
    let mut h = harness(m);
    h.run();
    focus_row(&mut h, odd);
    for k in [egui::Key::Enter, egui::Key::Space] {
        h.key_press(k);
        h.run();
        assert!(!h.state().busy(), "{k:?} started a plan");
        assert_eq!(h.state().undo_label().map(str::to_string), undo, "{k:?}");
        assert_eq!(focused_row(&h).as_deref(), Some(odd), "{k:?} moved focus");
    }
    assert!(decide_row(h.state(), odd));
}

/// Note FM35: a row that asks a sub-type (no suggestion) and an alpha question must not have Enter answer only the
/// alpha. The engine raises the alpha question only once the sub-type is settled, so the pair is built by hand.
#[test]
fn enter_on_a_row_with_a_subtype_and_an_alpha_question_does_nothing() {
    use sdc_gui::model::items::Decision;
    let d = tempfile::tempdir().unwrap();
    let mut m = with_tint(d.path());
    let leaf = "landscape/leaf.png";
    let item = m.items.iter_mut().find(|i| i.key == leaf).unwrap();
    item.decisions = vec![
        Decision::Subtype { suggested: None },
        Decision::AlphaMeaning,
    ];
    let undo = m.undo_label().map(str::to_string);
    let mut h = harness(m);
    h.run();
    let p = rows(h.state())
        .into_iter()
        .find(|p| key_of(p) == leaf)
        .expect("leaf's row");
    assert_eq!(p.suggested, None);
    focus_row(&mut h, leaf);
    for k in [egui::Key::Enter, egui::Key::Space] {
        h.key_press(k);
        h.run();
        assert!(!h.state().busy(), "{k:?} started a plan");
        let doc = h.state().project.as_ref().unwrap();
        assert_eq!(doc.file_value(leaf, "alpha.policy"), None, "{k:?}");
        assert_eq!(h.state().undo_label().map(str::to_string), undo, "{k:?}");
    }
}
/// Note FM35: a row that asks only its alpha shows the type its dropdown opens on, and Enter or Space on the focused row
/// confirms that type: the write the dropdown's own pick makes, in memory until Save.
#[test]
fn enter_on_a_proposed_alpha_row_confirms_the_shown_type() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_tint(d.path());
    let leaf = "landscape/leaf.png";
    m.decide(leaf, Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let p = rows(&m).into_iter().find(|p| key_of(p) == leaf).unwrap();
    assert_eq!(p.text, "Alpha: Cutout (proposed) — confirm");
    assert_eq!(p.suggested, None);
    let mut h = harness(m);
    h.run();
    focus_row(&mut h, leaf);
    h.key_press(egui::Key::Enter);
    idle(&mut h);
    let doc = h.state().project.as_ref().unwrap();
    assert_eq!(doc.file_value(leaf, "alpha.policy"), Some(json!("cutout")));
    assert!(doc.allow(leaf).is_empty());
    assert!(!decide_row(h.state(), leaf), "the row leaves the list");
    assert!(h.state().is_dirty());
}

/// Owner ruling (egui 0.37): a popup closes only on a click whose press started while it was open. A missing preset's
/// `Choose preset…` opens the header's preset list from a click in the Problems tab, and the list stays open for the
/// pick; the pick closes it and writes the preset into the in-memory `sdc.toml`, the default one too.
#[test]
fn choose_preset_opens_the_preset_list_and_a_pick_closes_it() {
    use egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let p = root.join("a/rock_n.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::ImageBuffer::from_fn(16, 16, |_, _| image::Rgb([128u8, 128, 255]))
        .save(p)
        .unwrap();
    // The `[files]` entry is what must survive the pick, so a blanked document fails the end check.
    const KEPT: &str = "[files.\"a/rock_n.png\"]\nsubtype = \"normal\"\n";
    std::fs::write(root.join("sdc.toml"), format!("preset = \"ghost\"\n{KEPT}")).unwrap();
    let mut m = opened_as_the_app(root, d.path().join("export"));
    m.toggle_tab(sdc_gui::model::bottom::BottomTab::Problems);
    let mut h = harness(m);
    h.run();
    assert!(!egui::Popup::is_any_open(&h.ctx), "no popup yet");
    h.get_by_label("Choose preset…").click();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx), "the preset list is open");
    let default = h
        .query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.ends_with(" · default"))
        })
        .expect("the list's default entry");
    default.click();
    h.run();
    assert!(
        !egui::Popup::is_any_open(&h.ctx),
        "the pick closes the list"
    );
    // Note PV: while the preset needs a choice, the default is written by its id, and the rest of the document is as it
    // was.
    let text = h.state().project.as_ref().unwrap().text();
    let doc: toml::Table = text.parse().unwrap();
    let want = format!("preset = \"cs-quality\"\n{KEPT}");
    assert_eq!(doc, want.parse::<toml::Table>().unwrap(), "{text}");
}

/// Only `ws` on rock01's first member (every other item and set warning cleared), Problems open on the default list.
fn with_item_warnings(dir: &std::path::Path, ws: &[engine::codes::Warning]) -> AppModel {
    let mut m = pbr_opened(dir);
    for i in m.items.iter_mut() {
        i.warnings = vec![];
    }
    for s in m.sets.iter_mut() {
        s.warnings.clear();
    }
    let view = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .unwrap();
    m.items
        .iter_mut()
        .find(|i| i.key == view.members[0])
        .unwrap()
        .warnings = ws.to_vec();
    m.invalidate_views();
    m.open_problems(None);
    m
}

fn three() -> [engine::codes::Warning; 3] {
    use engine::codes::{Code, Warning};
    [
        Warning::new(Code::SugContradiction, "name vs content"),
        Warning::new(Code::ValMipError, "mip 3"),
        Warning::new(Code::ChanNotGray, "not grey"),
    ]
}

fn intended_rows(m: &AppModel) -> usize {
    problems(m).iter().filter(|p| p.intended).count()
}

#[test]
fn bulk_mark_marks_every_shown_markable_row_in_one_step() {
    let d = tempfile::tempdir().unwrap();
    let m = with_item_warnings(d.path(), &three());
    let mut h = harness(m);
    h.run();
    assert_eq!(intended_rows(h.state()), 0);
    h.get_by_label("Mark 3 shown as intended").click();
    h.run();
    assert_eq!(intended_rows(h.state()), 3);
    h.state_mut().undo();
    assert_eq!(intended_rows(h.state()), 0, "one Ctrl+Z unmarks all three");
}

#[test]
fn bulk_mark_skips_error_rows_and_marked_rows() {
    use engine::codes::{Code, Warning};
    let d = tempfile::tempdir().unwrap();
    let mut ws = three().to_vec();
    ws.push(Warning::new(Code::ValHeader, "bad header"));
    let mut m = with_item_warnings(d.path(), &ws);
    // A failed item is a Blocks row: pins that it is never marked (it has no key).
    let other = m.items.iter().position(|i| i.warnings.is_empty()).unwrap();
    m.items[other].status = sdc_gui::model::items::ItemStatus::Failed("boom".into());
    m.invalidate_views();
    assert!(problems(&m)
        .iter()
        .any(|p| p.level == Level::Blocks && p.mark.is_none() && p.text.contains("boom")));
    let first = problems(&m)
        .iter()
        .find(|p| p.code == Some(Code::SugContradiction))
        .cloned()
        .unwrap();
    let key = first.mark.clone().unwrap();
    m.mark_intended(key.clone(), true, "first");
    let text = m.sets_doc.as_ref().unwrap().text();
    // A key already marked is not written again: no edit, no undo step.
    m.mark_intended_many(std::slice::from_ref(&key));
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), text);
    assert_eq!(m.undo_label(), Some("Mark as intended: first"), "no step");
    let mut h = harness(m);
    h.run();
    h.get_by_label("Mark 2 shown as intended").click();
    h.run();
    let doc = h.state().sets_doc.as_ref().unwrap();
    let marks = doc.intended();
    assert_eq!(marks.len(), 3, "the pre-marked row once, two new ones");
    assert_eq!(marks[0], key, "the earlier entry stays first");
    assert!(problems(h.state())
        .iter()
        .any(|p| p.code == Some(Code::ValHeader) && !p.intended && p.mark.is_none()));
    assert!(problems(h.state())
        .iter()
        .any(|p| p.level == Level::Blocks && !p.intended && p.mark.is_none()));
}

/// A read-only document over a mix of markable and Error-level rows: the button counts only the markable ones, is
/// off, shows the reason, and writes nothing. (A mark cannot already exist there: an unreadable file has none.)
#[test]
fn bulk_mark_is_off_over_a_mix_on_a_read_only_document() {
    use engine::codes::{Code, Warning};
    let d = tempfile::tempdir().unwrap();
    let mut ws = three().to_vec();
    ws.push(Warning::new(Code::ValHeader, "bad header"));
    let mut m = with_item_warnings(d.path(), &ws);
    assert!(m.save().is_ok());
    let file = m.root.clone().unwrap().join("sdc-project.toml");
    std::fs::write(&file, "[project\n").unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let mut m = with_item_warnings_again(m, &ws);
    let other = m.items.iter().position(|i| i.warnings.is_empty()).unwrap();
    m.items[other].status = sdc_gui::model::items::ItemStatus::Failed("boom".into());
    m.invalidate_views();
    let why = m.mark_off_reason().expect("read-only");
    let before = std::fs::read(&file).unwrap();
    let mut h = harness(m);
    h.run();
    let b = h.get_by_label("Mark 3 shown as intended");
    assert!(b.accesskit_node().is_disabled());
    b.hover();
    h.run();
    assert!(
        h.query_all_by_label(&why).count() > 0,
        "the reason on hover"
    );
    h.get_by_label("Mark 3 shown as intended").click();
    h.run();
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(intended_rows(h.state()), 0);
    assert!(!h.state().can_undo());
}

#[test]
fn bulk_mark_is_off_on_a_read_only_sets_document() {
    use engine::codes::{Code, Warning};
    let d = tempfile::tempdir().unwrap();
    let ws = [Warning::new(Code::ChanNotGray, "not grey")];
    let mut m = with_item_warnings(d.path(), &ws);
    assert!(m.save().is_ok());
    let file = m.root.clone().unwrap().join("sdc-project.toml");
    std::fs::write(&file, "[project\n").unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let m2 = with_item_warnings_again(m, &ws);
    let why = m2.mark_off_reason().expect("read-only");
    let before = std::fs::read(&file).unwrap();
    let mut h = harness(m2);
    h.run();
    let b = h.get_by_label("Mark 1 shown as intended");
    assert!(b.accesskit_node().is_disabled());
    b.hover();
    h.run();
    assert!(
        h.query_all_by_label(&why).count() > 0,
        "the reason on hover"
    );
    h.get_by_label("Mark 1 shown as intended").click();
    h.run();
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert!(!h.state().can_undo());
}

/// A reload plans again and replaces injected warnings: inject them again.
fn with_item_warnings_again(mut m: AppModel, ws: &[engine::codes::Warning]) -> AppModel {
    let view = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .unwrap();
    for i in m.items.iter_mut() {
        i.warnings = vec![];
    }
    for s in m.sets.iter_mut() {
        s.warnings.clear();
    }
    m.items
        .iter_mut()
        .find(|i| i.key == view.members[0])
        .unwrap()
        .warnings = ws.to_vec();
    m.invalidate_views();
    m.open_problems(None);
    m
}

/// A `project` that is valid TOML but not a table: both Mark buttons are off with the reason, and nothing is written.
#[test]
fn marks_are_off_when_project_is_not_a_table() {
    use engine::codes::{Code, Warning};
    let d = tempfile::tempdir().unwrap();
    let ws = [Warning::new(Code::ChanNotGray, "not grey")];
    let mut m = with_item_warnings(d.path(), &ws);
    assert!(m.save().is_ok());
    let file = m.root.clone().unwrap().join("sdc-project.toml");
    std::fs::write(&file, "project = \"bad\"\n").unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let m2 = with_item_warnings_again(m, &ws);
    assert_eq!(m2.sets_read_only_reason(), None, "the file reads");
    let why = m2.mark_off_reason().expect("project is a string");
    assert!(why.contains("project"), "{why}");
    let before = std::fs::read(&file).unwrap();
    let mut h = harness(m2);
    h.run();
    assert!(h
        .get_by_label("Mark 1 shown as intended")
        .accesskit_node()
        .is_disabled());
    assert!(h
        .query_all_by_label_contains("Mark as intended: ")
        .next()
        .unwrap()
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Mark 1 shown as intended").click();
    h.run();
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert!(!h.state().can_undo());
}

/// Note FM35: only the row that asks answers. The Info row of an undecided texture takes focus, and Enter or Space on it
/// writes nothing.
#[test]
fn enter_on_an_info_row_of_an_undecided_texture_answers_nothing() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("exrmod");
    let path = root.join("textures/sky/glow.exr");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::Rgba32FImage::from_fn(16, 16, |x, _| {
        image::Rgba([0.4, 0.3, 0.2, if x < 8 { 0.5 } else { 1.0 }])
    })
    .save(path)
    .unwrap();
    let mut m = opened_as_the_app(root, d.path().join("out"));
    idle_long(&mut m);
    let key = "textures/sky/glow.exr";
    m.decide(key, Answer::Subtype(Subtype::Diffuse));
    idle_long(&mut m);
    let asks = problems(&m)
        .iter()
        .any(|p| p.level == Level::Decide && p.text.starts_with("Alpha"));
    assert!(asks, "premise: {:?}", problems(&m));
    m.open_problems(None);
    let info = problems(&m)
        .iter()
        .find(|p| p.level == Level::Info && matches!(p.fix, Some(Fix::StraightAlpha(_))))
        .cloned()
        .expect("premise: the EXR row");
    let mut h = harness(m);
    h.run();
    h.ctx.memory_mut(|m| m.request_focus(row_id(&info)));
    h.run();
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(row_id(&info)));
    for k in [egui::Key::Enter, egui::Key::Space] {
        h.key_press(k);
        h.run();
        assert!(!h.state().busy(), "{k:?} started a plan");
        let doc = h.state().project.as_ref().unwrap();
        assert_eq!(doc.file_value(key, "alpha.policy"), None, "{k:?}");
    }
}
