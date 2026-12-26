//! Task 9 (owner, 2026-10-13; DECISIONS Z11): when a texture's sub-type changes, its explicit format and tag that
//! the new sub-type does not allow are cleared, so the new type's default applies; a note says so.
use crate::support;
use engine::config::{ColorTag, Format, Subtype, Target};
use engine::policy::allowed_encodings;
use engine::shader::Shader;
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::sets::set_views;
use sdc_gui::model::AppModel;
use serde_json::json;
use std::time::Duration;
use support::idle;

const KEY: &str = "plants/g.png";

fn file(m: &AppModel, f: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(KEY, f)
}

fn job_of(m: &AppModel) -> engine::policy::ResolvedJob {
    m.item(KEY).and_then(|i| i.job.clone()).expect("job")
}

/// The owner's case: `g.png` with `g_rmaos.png` is a TruePBR set (its albedo `pbr_albedo`); under the complex_grass
/// shader the albedo becomes complex grass, and `e` is written on it explicitly. Returns the model and the set id.
fn grass_with(dir: &std::path::Path, e: Option<(Format, ColorTag)>) -> (AppModel, String) {
    let t = dir.join("textures/plants");
    std::fs::create_dir_all(&t).unwrap();
    image::ImageBuffer::from_fn(32, 64, |_, y| {
        image::Rgba([64u8, 128, 38, if y % 3 == 0 { 255 } else { 0 }])
    })
    .save(t.join("g.png"))
    .unwrap();
    image::ImageBuffer::from_fn(32, 32, |_, _| image::Rgb([100u8, 0, 255]))
        .save(t.join("g_rmaos.png"))
        .unwrap();
    let mut m = support::opened(dir);
    m.accept = engine::policy::AcceptSuggestions::High;
    m.replan();
    idle(&mut m);
    assert_eq!(job_of(&m).profile.subtype, Subtype::PbrAlbedo);
    // Note FC1: the accepted type is recorded; untouched, the shader below still re-types it (R5).
    assert_eq!(file(&m, "subtype"), Some(json!("pbr_albedo")));
    let set = set_views(&m)
        .into_iter()
        .find(|v| v.members.iter().any(|k| k == KEY))
        .expect("the set")
        .id;
    m.set_shader(&set, Some(Shader::ComplexGrass));
    idle(&mut m);
    assert_eq!(job_of(&m).profile.subtype, Subtype::ComplexGrass);
    if let Some((f, t)) = e {
        m.set_format(KEY, f, t);
        idle(&mut m);
    }
    m.encoding_note = None;
    (m, set)
}

const LINEAR: (Format, ColorTag) = (Format::Bc7, ColorTag::Unorm);

#[test]
fn switching_grass_to_pbr_resets_a_linear_albedo_and_says_so() {
    assert!(allowed_encodings(Subtype::ComplexGrass, Target::Cs).contains(&LINEAR));
    let d = tempfile::tempdir().unwrap();
    let (mut m, set) = grass_with(d.path(), Some(LINEAR));
    assert_eq!(file(&m, "format"), Some(json!("bc7")));
    m.set_shader(&set, Some(Shader::Pbr));
    idle(&mut m);
    let p = job_of(&m).profile;
    assert_ne!(p.subtype, Subtype::ComplexGrass);
    assert!(
        !allowed_encodings(p.subtype, m.target).contains(&LINEAR),
        "{:?} {:?}",
        p.subtype,
        m.target
    );
    assert_eq!(file(&m, "format"), None, "the explicit format is cleared");
    assert_eq!(file(&m, "color.tag"), None, "the explicit tag is cleared");
    assert_eq!((p.format, p.color.tag), (Format::Bc7, ColorTag::Srgb));
    let (line, _) = m.encoding_note.clone().expect("a note");
    assert!(
        line.starts_with("g.png: Complex grass → PBR albedo"),
        "{line}"
    );
    assert!(line.contains("BC7 · sRGB"), "{line}");
    assert!(
        m.messages.entries().any(|e| e.text == line),
        "the status-line note is in the Messages log"
    );
}

#[test]
fn an_explicit_encoding_the_new_type_allows_is_kept() {
    // Complex grass allows BC7 linear only and a TruePBR albedo sRGB only, so a landscape diffuse becomes a diffuse:
    // both allow BC3 linear.
    const ROCK: &str = "landscape/rock01.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    let bc3 = (Format::Bc3, ColorTag::Unorm);
    m.set_field(ROCK, "alpha.policy", json!("blend"));
    idle(&mut m);
    m.set_format(ROCK, bc3.0, bc3.1);
    idle(&mut m);
    m.encoding_note = None;
    m.set_field(ROCK, "subtype", json!("diffuse"));
    idle(&mut m);
    let p = m
        .item(ROCK)
        .and_then(|i| i.job.clone())
        .expect("job")
        .profile;
    assert_eq!(p.subtype, Subtype::Diffuse);
    assert!(allowed_encodings(p.subtype, m.target).contains(&bc3));
    let own = |f| m.project.as_ref().unwrap().file_value(ROCK, f);
    assert_eq!(own("format"), Some(json!("bc3")));
    assert_eq!(own("color.tag"), Some(json!("unorm")));
    assert_eq!(m.encoding_note, None);
}

#[test]
fn a_texture_in_a_locked_slot_is_reset_too() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, set) = grass_with(d.path(), Some(LINEAR));
    assert_eq!(
        m.run_menu(MenuAction::SlotLock {
            set,
            n: 1,
            on: true
        }),
        None
    );
    idle(&mut m);
    // A pick leaves a pinned diffuse's type (Note PW); the Texture type row changes it.
    m.set_field(KEY, "subtype", json!("pbr_albedo"));
    idle(&mut m);
    // Note JG3: a lock no longer keeps a pair the type does not allow.
    assert_eq!(file(&m, "format"), None);
    assert_eq!(file(&m, "color.tag"), None);
    let (line, _) = m.encoding_note.clone().expect("a note");
    assert!(line.contains("format reset to the default"), "{line}");
}

#[test]
fn one_undo_restores_the_type_and_the_cleared_encoding() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, set) = grass_with(d.path(), Some(LINEAR));
    let steps = m.history.undo.len();
    m.set_shader(&set, Some(Shader::Pbr));
    idle(&mut m);
    assert_eq!(file(&m, "format"), None);
    assert_eq!(
        m.history.undo.len(),
        steps + 1,
        "the cleanup is part of the shader step"
    );
    m.undo();
    idle(&mut m);
    assert_eq!(job_of(&m).profile.subtype, Subtype::ComplexGrass);
    assert_eq!(file(&m, "format"), Some(json!("bc7")));
    assert_eq!(file(&m, "color.tag"), Some(json!("unorm")));
    assert_eq!(m.encoding_note, None, "the undo dismissed the note");
    assert!(m.can_redo(), "the undo did not start a new step");
    m.redo();
    idle(&mut m);
    assert_eq!(file(&m, "format"), None);
}

/// Note JG3: a mark made and undone before the type change's plan lands. The cleanup still joins the type change, and
/// the mark's Redo stays and keeps the cleanup. Catches a cleanup of its own step, which drops Redo.
#[test]
fn a_step_undone_before_the_plan_lands_keeps_its_redo() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, set) = grass_with(d.path(), Some(LINEAR));
    let steps = m.history.undo.len();
    m.set_shader(&set, Some(Shader::Pbr));
    let mark = sdc_gui::sets_doc::IntendedKey {
        code: "x".into(),
        subject: "project".into(),
        sentence: "row".into(),
    };
    m.mark_intended(mark.clone(), true, "row");
    assert_eq!(m.undo_label(), Some("Mark as intended: row"));
    m.undo();
    idle(&mut m);
    assert_eq!(file(&m, "format"), None, "the cleanup ran");
    assert_eq!(m.redo_label(), Some("Mark as intended: row"));
    assert_eq!(m.undo_label(), Some("Shader"));
    assert_eq!(m.history.undo.len(), steps + 1);

    m.redo();
    idle(&mut m);
    assert!(m.sets_doc.as_ref().unwrap().is_intended(&mark));
    assert_eq!(file(&m, "format"), None, "Redo keeps the cleanup");
    assert_eq!(m.undo_label(), Some("Mark as intended: row"));
    m.undo();
    m.undo();
    idle(&mut m);
    assert_eq!(
        file(&m, "format"),
        Some(json!("bc7")),
        "one Undo of the type change takes the cleanup back"
    );
}

/// Note RQ3: with a mark still on the type change, the fix joins the mark's step, so Redo stays. The note then offers no
/// Undo: it would take back the mark, and the fix would land again in the type change.
#[test]
fn a_fix_that_joins_a_step_it_did_not_come_from_offers_no_undo() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, set) = grass_with(d.path(), Some(LINEAR));
    m.set_shader(&set, Some(Shader::Pbr));
    for row in ["one", "two"] {
        let mark = sdc_gui::sets_doc::IntendedKey {
            code: "x".into(),
            subject: "project".into(),
            sentence: row.into(),
        };
        m.mark_intended(mark, true, row);
    }
    m.undo();
    idle(&mut m);
    assert_eq!(file(&m, "format"), None, "the cleanup ran");
    assert_eq!(m.redo_label(), Some("Mark as intended: two"));
    assert_eq!(m.undo_label(), Some("Mark as intended: one"));
    let rows = sdc_gui::model::bottom::problems(&m);
    let note = rows.iter().find(|p| p.text.contains("format reset"));
    assert_eq!(note.expect("the note").fix, None, "no Undo on the note");

    m.undo();
    idle(&mut m);
    assert_eq!(file(&m, "format"), None, "the type change has the fix now");
    assert_eq!(m.undo_label(), Some("Shader"));
    assert_eq!(m.redo_label(), Some("Mark as intended: one"));
    m.redo();
    m.redo();
    idle(&mut m);
    assert_eq!(m.undo_label(), Some("Mark as intended: two"));
    assert_eq!(file(&m, "format"), None, "Redo keeps the cleanup");
}

#[test]
fn the_cleanup_costs_one_extra_plan() {
    let flip = |e| {
        let d = tempfile::tempdir().unwrap();
        let (mut m, set) = grass_with(d.path(), e);
        let g = m.generation();
        m.set_shader(&set, Some(Shader::Pbr));
        idle(&mut m);
        m.generation() - g
    };
    let (plain, cleaned) = (flip(None), flip(Some(LINEAR)));
    assert!(
        cleaned == plain + 1,
        "{plain} plans without, {cleaned} with"
    );
}

/// `name.png` with `name_rmaos.png` under `textures/plants`: a TruePBR set once High suggestions are accepted.
fn pbr_pair(dir: &std::path::Path, name: &str) {
    let t = dir.join("textures/plants");
    std::fs::create_dir_all(&t).unwrap();
    image::ImageBuffer::from_fn(32, 64, |_, y| {
        image::Rgba([64u8, 128, 38, if y % 3 == 0 { 255 } else { 0 }])
    })
    .save(t.join(format!("{name}.png")))
    .unwrap();
    image::ImageBuffer::from_fn(32, 32, |_, _| image::Rgb([100u8, 0, 255]))
        .save(t.join(format!("{name}_rmaos.png")))
        .unwrap();
}

/// Review M6: two textures re-typed by one bulk edit give one count line, each listed on hover, in one step.
#[test]
fn several_textures_give_one_count_line_with_each_on_hover() {
    use sdc_gui::model::bulk::BulkOp;
    let d = tempfile::tempdir().unwrap();
    pbr_pair(d.path(), "g");
    pbr_pair(d.path(), "h");
    let mut m = support::opened(d.path());
    m.accept = engine::policy::AcceptSuggestions::High;
    m.replan();
    idle(&mut m);
    let keys = vec!["plants/g.png".to_string(), "plants/h.png".to_string()];
    for k in &keys {
        m.set_field(k, "subtype", json!("complex_grass"));
        m.set_format(k, Format::Bc7, ColorTag::Unorm);
    }
    idle(&mut m);
    let steps = m.history.undo.len();
    m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!("pbr_albedo")));
    idle(&mut m);
    assert_eq!(
        m.history.undo.len(),
        steps + 1,
        "one step for the edit and the cleanup"
    );
    for k in &keys {
        assert_eq!(
            m.project.as_ref().unwrap().file_value(k, "format"),
            None,
            "{k}"
        );
    }
    let (line, hover) = m.encoding_note.clone().expect("a note");
    assert!(
        line.starts_with("Encoding follows type: 2 textures"),
        "{line}"
    );
    assert!(
        hover.contains("g.png: Complex grass → PBR albedo"),
        "{hover}"
    );
    assert!(
        hover.contains("h.png: Complex grass → PBR albedo"),
        "{hover}"
    );
}

/// Note JG3 (supersedes Review M6's lock): an explicit pair the type does not allow is cleared; with nothing explicit
/// the best allowed pair is pinned (BC7 first, the tag kept where it can be); an allowed pair is kept.
#[test]
fn the_verdict_clears_or_pins() {
    use sdc_gui::model::encoding_follow::{verdict, Verdict};
    let t = Target::Cs;
    let srgb = (Format::Bc7, ColorTag::Srgb);
    assert_eq!(verdict(t, Subtype::PbrAlbedo, LINEAR, true), Verdict::Clear);
    assert_eq!(
        verdict(t, Subtype::PbrAlbedo, LINEAR, false),
        Verdict::Pin(srgb),
        "nothing explicit: the best allowed pair"
    );
    assert_eq!(
        verdict(t, Subtype::PbrAlbedo, srgb, true),
        Verdict::Keep,
        "still allowed"
    );
    assert_eq!(
        verdict(t, Subtype::SkinSk, LINEAR, false),
        Verdict::Pin((Format::Bc4, ColorTag::Unorm)),
        "a grey map's best is BC4"
    );
}

#[test]
fn undo_after_the_encoding_cleanup_names_the_step_that_caused_it() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, set) = grass_with(d.path(), Some(LINEAR));
    m.set_shader(&set, Some(Shader::Pbr));
    idle(&mut m);
    assert_eq!(file(&m, "format"), None, "the cleanup ran");
    // The cleanup folded into the Shader step: no step of its own.
    assert_eq!(m.undo_label(), Some("Shader"));
    m.undo();
    assert!(
        m.status_line.starts_with("Undid: Shader."),
        "{}",
        m.status_line
    );
}

/// An explicit R8 on a texture re-typed to a `skin_wet` is cleared, grey or not: CS's loader reads no one-channel
/// skin map (the grey form is gone).
#[test]
fn a_skin_wet_clears_an_explicit_r8_grey_or_not() {
    use sdc_gui::model::encoding_follow::{verdict, Verdict};
    let r8 = (Format::R8, ColorTag::Unorm);
    let st = Subtype::SkinWet;
    assert_eq!(verdict(Target::Cs, st, r8, true), Verdict::Clear);
}

const HELD: &str = "landscape/rock01.png";
const OTHER: &str = "landscape/leaf.png";
const ODD: &str = "landscape/odd.png";
const INVALID: &str = "subtype = \"pbr_albedo\"\nformat = \"bc7\"\ncolor.tag = \"unorm\"\n";

/// Note NS12: each `(key, body)` of `entries` is a `[files]` entry. A PBR albedo with a linear BC7 (sRGB only) is
/// fixed by the open in its own step.
fn opened_with(dir: &std::path::Path, entries: &[(&str, &str)]) -> AppModel {
    support::mod_folder(dir);
    let toml: String = entries
        .iter()
        .map(|(k, body)| format!("[files.\"{k}\"]\n{body}"))
        .collect();
    std::fs::write(dir.join("textures/sdc.toml"), toml).unwrap();
    let mut m = support::opened(dir);
    idle(&mut m);
    assert_eq!(m.undo_label(), Some("Encoding follows type"));
    assert_eq!(held_value(&m, "format"), None, "the open fixed it");
    m
}

fn opened_with_an_invalid_pair(dir: &std::path::Path) -> AppModel {
    opened_with(
        dir,
        &[(HELD, INVALID), (OTHER, "subtype = \"pbr_albedo\"\n")],
    )
}

fn held_value(m: &AppModel, f: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(HELD, f)
}

fn stray_shows(m: &AppModel) -> bool {
    let p = m.item(HELD).and_then(|i| i.job.clone()).unwrap().profile;
    sdc_gui::model::fields::encoding_options(m.target, &p)
        .iter()
        .any(|(_, label)| label.ends_with(sdc_gui::model::fields::NOT_VALID))
}

/// Note NS12 (JG3's loop sentence): Ctrl+Z on the fix the open made leaves the old pair, shows its stray, and keeps
/// Redo. Catches a settled plan that fixes the pair again, which clears Redo.
#[test]
fn undo_of_an_auto_fix_stays_undone_and_keeps_redo() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with_an_invalid_pair(d.path());
    m.undo();
    idle(&mut m);
    assert_eq!(held_value(&m, "format"), Some(json!("bc7")));
    assert_eq!(held_value(&m, "color.tag"), Some(json!("unorm")));
    assert!(stray_shows(&m), "the NOT_VALID stray is listed");
    assert!(m.can_redo(), "the fix did not land again over Redo");
    m.redo();
    idle(&mut m);
    assert_eq!(held_value(&m, "format"), None, "Redo applies the fix");
    assert!(m.history.follow_held.is_empty(), "Redo released the hold");
}

/// An entry spelled without its extension is the same texture: a hold keyed by the entry's spelling would miss it and
/// fix the pair again.
#[test]
fn an_extensionless_entry_stays_undone_too() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with(d.path(), &[("landscape/rock01", INVALID)]);
    m.undo();
    idle(&mut m);
    assert_eq!(held_value(&m, "format"), Some(json!("bc7")));
    assert!(m.can_redo());
}

/// Catches a hold that is a global switch: editing `leaf.png` must not fix the held texture, and must not release it.
#[test]
fn an_edit_of_another_texture_does_not_refix_the_held_one() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with_an_invalid_pair(d.path());
    m.undo();
    idle(&mut m);
    m.set_field(OTHER, "alpha.policy", json!("remove"));
    idle(&mut m);
    assert_eq!(held_value(&m, "format"), Some(json!("bc7")));
    assert!(stray_shows(&m));
}

/// Note NS12: the hold is for what was judged (key, type, pair). An alpha write to the held texture, a
/// borrower's cleanup of a lender's alpha policy among them, changes neither, so the undone pair stays.
#[test]
fn an_edit_that_changes_neither_type_nor_pair_keeps_the_hold() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with_an_invalid_pair(d.path());
    m.undo();
    idle(&mut m);
    m.set_field(HELD, "alpha.policy", json!("remove"));
    idle(&mut m);
    assert_eq!(held_value(&m, "format"), Some(json!("bc7")));
    assert!(stray_shows(&m));
}

/// Catches a hold that never lets go: a type that allows the pair, then the old type again, is a new judgement.
#[test]
fn a_type_that_allows_the_pair_and_back_runs_the_fix_again() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with_an_invalid_pair(d.path());
    m.undo();
    idle(&mut m);
    m.set_field(HELD, "subtype", json!("complex_grass"));
    idle(&mut m);
    assert_eq!(held_value(&m, "format"), Some(json!("bc7")), "valid there");
    m.set_field(HELD, "subtype", json!("pbr_albedo"));
    idle(&mut m);
    assert_eq!(held_value(&m, "format"), None);
    assert!(!stray_shows(&m));
}

/// One Undo holds several textures. One changes type and is fixed again, the other stays held, and an invalid
/// texture nobody held is still fixed. Catches a global suppression while any hold exists.
#[test]
fn one_undo_holds_several_and_each_is_judged_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with(d.path(), &[(HELD, INVALID), (OTHER, INVALID)]);
    let other = |m: &AppModel, f| m.project.as_ref().unwrap().file_value(OTHER, f);
    m.undo();
    idle(&mut m);
    assert_eq!(other(&m, "format"), Some(json!("bc7")));
    m.set_field(OTHER, "subtype", json!("complex_grass"));
    idle(&mut m);
    m.set_field(OTHER, "subtype", json!("pbr_albedo"));
    idle(&mut m);
    assert_eq!(other(&m, "format"), None, "the retyped texture is fixed");
    assert_eq!(held_value(&m, "format"), Some(json!("bc7")), "still held");
    m.set_field(ODD, "subtype", json!("complex_grass"));
    m.set_format(ODD, Format::Bc7, ColorTag::Unorm);
    idle(&mut m);
    m.set_field(ODD, "subtype", json!("pbr_albedo"));
    idle(&mut m);
    let odd = m.project.as_ref().unwrap().file_value(ODD, "format");
    assert_eq!(odd, None, "an unheld invalid texture is fixed");
    assert_eq!(held_value(&m, "format"), Some(json!("bc7")), "still held");
}

/// Redo of an earlier step releases that step's judgement only: a later fix of the same texture, still undone, stays
/// held, so its Redo is not erased by a fresh fix.
#[test]
fn redo_releases_only_its_own_steps_judgement() {
    use sdc_gui::model::history::Command;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with_an_invalid_pair(d.path());
    let top = m.history.undo.last().cloned().unwrap();
    let first = top.auto_fixed.clone();
    assert_eq!(first.len(), 1, "{first:?}");
    let second = vec![(
        first[0].0.clone(),
        Subtype::SkinSk,
        (Format::Bc4, ColorTag::Unorm),
    )];
    let earlier = Command {
        auto_fixed: second.clone(),
        merge: None,
        ..top
    };
    m.history.undo.insert(0, earlier);
    m.undo();
    m.undo();
    idle(&mut m);
    assert_eq!(m.history.follow_held.len(), 2);
    m.redo();
    idle(&mut m);
    assert_eq!(
        m.history.follow_held,
        first.into_iter().collect(),
        "only the redone step's own"
    );
    assert!(m.can_redo());
}

/// Note NS12: two undone steps judged the same pair. Redo of the first leaves the pair as it was, and the second is
/// still on Redo, so the hold stays for it. Catches a Redo that releases the pair for every step: the settled plan
/// fixes it afresh and clears Redo.
#[test]
fn redo_keeps_a_hold_that_a_step_left_on_redo_shares() {
    use sdc_gui::model::history::Command;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with_an_invalid_pair(d.path());
    let top = m.history.undo.last().cloned().unwrap();
    let earlier = Command {
        after: top.before.clone(),
        merge: None,
        ..top
    };
    m.history.undo.insert(0, earlier);
    m.undo();
    m.undo();
    idle(&mut m);
    m.redo();
    idle(&mut m);
    assert_eq!(held_value(&m, "format"), Some(json!("bc7")));
    assert!(m.can_redo(), "the second step's Redo is not erased");
    m.redo();
    idle(&mut m);
    assert_eq!(held_value(&m, "format"), None, "Redo applies the fix");
    assert!(m.history.follow_held.is_empty(), "nothing is left to hold");
}

/// Note NS12: a plan that has no job for the held texture (its file cannot be read for a moment) says nothing about its
/// type or pair, so the hold stays and the pair is not fixed when the file is back. Catches a hold dropped with the job.
#[test]
fn a_hold_survives_a_plan_without_the_textures_job() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with_an_invalid_pair(d.path());
    m.undo();
    idle(&mut m);
    // Another edit clears Redo, so the plan below judges the holds.
    m.set_field(OTHER, "alpha.policy", json!("remove"));
    idle(&mut m);
    assert!(!m.can_redo());
    let file = d.path().join("textures").join(HELD);
    let bytes = std::fs::read(&file).unwrap();
    std::fs::write(&file, b"half written").unwrap();
    m.replan();
    idle(&mut m);
    assert!(m.item(HELD).is_some_and(|i| i.job.is_none()), "no job");
    std::fs::write(&file, bytes).unwrap();
    m.replan();
    idle(&mut m);
    assert!(
        m.item(HELD).is_some_and(|i| i.job.is_some()),
        "the file is back"
    );
    assert_eq!(held_value(&m, "format"), Some(json!("bc7")));
}

/// A pin: Undo and Redo of a fix over a project of 10,000 textures hold and release each of them once.
#[test]
fn undo_and_redo_of_a_large_fix_hold_each_texture_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with_an_invalid_pair(d.path());
    let (_, st, pair) = m.history.undo.last().unwrap().auto_fixed[0].clone();
    let judged: Vec<_> = (0..10_000)
        .map(|i| (format!("a/{i}.png"), st, pair))
        .collect();
    m.history.undo.last_mut().unwrap().auto_fixed = judged;
    m.undo();
    assert_eq!(m.history.follow_held.len(), 10_000);
    m.redo();
    assert!(m.history.follow_held.is_empty());
    idle(&mut m);
}

/// Whatever clears the history drops the hold with it (a reload, an open).
#[test]
fn clearing_the_history_drops_the_hold() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with_an_invalid_pair(d.path());
    m.undo();
    idle(&mut m);
    assert_eq!(m.history.follow_held.len(), 1);
    m.history.clear();
    assert!(m.history.follow_held.is_empty());
}

/// Note FC3 (supersedes Z11's status line): a cleared format is an Info row per texture, with Undo while its step is
/// the last one; it leaves "ready" alone.
#[test]
fn a_cleared_format_is_an_info_row_with_undo() {
    use sdc_gui::model::bottom::{counts_as_ready_problem, problems, At, Fix, Level};
    let d = tempfile::tempdir().unwrap();
    let (mut m, set) = grass_with(d.path(), Some(LINEAR));
    m.set_shader(&set, Some(Shader::Pbr));
    idle(&mut m);
    // Note FC1's "types set automatically" row is the opening's, not this edit's. The fixture's PACK-DEFAULTED notes
    // are Info rows too (review E2); the cleared format's row has no code.
    let edit_rows =
        |p: &&sdc_gui::model::bottom::Problem| p.level == Level::Info && p.code.is_none();
    let rows: Vec<_> = problems(&m)
        .iter()
        .filter(edit_rows)
        .filter(|p| !p.text.contains("set automatically"))
        .cloned()
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].at, At::Project);
    assert!(
        rows[0]
            .text
            .starts_with("g.png: Complex grass → PBR albedo"),
        "{}",
        rows[0].text
    );
    assert_eq!(rows[0].fix, Some(Fix::UndoLast));
    assert!(!counts_as_ready_problem(&rows[0]));
    m.undo();
    idle(&mut m);
    assert!(!problems(&m)
        .iter()
        .any(|p| edit_rows(&p) && !p.text.contains("set automatically")));
    assert_eq!(
        file(&m, "format"),
        Some(json!("bc7")),
        "the undo restored it"
    );
}

/// The work of the settled plan that fixes `n` textures (Note PB5): cube scans, comparisons of `sdc.toml` and of
/// `sdc-project.toml`, `[files]` walks.
/// Half of them have an entry spelled in another case.
fn cleanup_work(n: usize) -> [usize; 4] {
    use std::fmt::Write;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("many")).unwrap();
    let mut toml = String::new();
    for i in 0..n {
        image::RgbImage::from_pixel(8, 8, image::Rgb([i as u8, 90, 40]))
            .save(root.join(format!("many/t{i:03}.png")))
            .unwrap();
        let name = if i % 2 == 0 { "t" } else { "T" };
        writeln!(toml, "[files.\"many/{name}{i:03}.png\"]\n{INVALID}").unwrap();
    }
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    let settings = sdc_gui::settings::GuiSettings::default();
    let mut m = AppModel::new(settings, None, support::session());
    m.hold_plan_results = true;
    m.open_folder(root);
    let end = std::time::Instant::now() + Duration::from_secs(60);
    let counts = |m: &AppModel| {
        let [files, sets] = sdc_gui::project::doc_texts();
        [m.cube_scans(), files, sets, sdc_gui::project::key_walks()]
    };
    // The first plans of an open can start another for their own inputs; the one that settles runs the cleanup.
    let work = 'settled: loop {
        m.poll();
        for x in m.take_held() {
            let before = counts(&m);
            m.handle_held(x);
            if m.undo_label() == Some("Encoding follows type") {
                let after = counts(&m);
                break 'settled std::array::from_fn(|i| after[i] - before[i]);
            }
        }
        assert!(std::time::Instant::now() < end, "no plan settled");
        std::thread::sleep(Duration::from_millis(5));
    };
    m.hold_plan_results = false;
    let last = m.history.undo.last().unwrap();
    assert_eq!(last.auto_fixed.len(), n);
    assert!(
        !last.after.sdc_toml.contains("format"),
        "every one is fixed"
    );
    idle(&mut m);
    work
}

/// Note PB5: the cleanup of a whole project scans for cubes once, compares each document's text once and walks the
/// `[files]` keys as often for 400 textures as for 40.
#[test]
fn a_cleanup_of_many_textures_does_its_project_wide_work_once() {
    let (few, many) = (cleanup_work(40), cleanup_work(400));
    println!("40 {few:?}, 400 {many:?}");
    for [cubes, files, sets, walks] in [few, many] {
        assert_eq!(cubes, 1, "40 {few:?}, 400 {many:?}");
        assert_eq!((files, sets), (1, 0), "40 {few:?}, 400 {many:?}");
        assert_eq!(walks, few[3], "40 {few:?}, 400 {many:?}");
    }
}

/// Writes `text` over `sdc-project.toml` behind the app's back and takes it, as the changed-on-disk question does.
fn take_sets_file(m: &mut AppModel, text: &str) {
    std::fs::write(m.root.as_ref().unwrap().join("sdc-project.toml"), text).unwrap();
    m.resolve_external_change(sdc_gui::model::DocKind::Project, false);
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), text, "taken");
}

/// Note PB6: the switch to a preset with BC6H diffuses pins the 8-bit file's old format, but waits while a step is on
/// Redo. Taking a changed `sdc-project.toml` then clears the history, not the switch, which is in `sdc.toml`: the pin
/// is written. Catches a reload that forgets the switch, after which the file stays blocked.
#[test]
fn reloading_only_the_sets_file_keeps_a_held_preset_pin() {
    use sdc_gui::model::items::ItemStatus;
    const LO: &str = "a/lo.png";
    const HDR: &str =
        "schema_version = 1\nid = \"hdr\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
[subtypes.diffuse]\nformat = \"bc6h_uf16\"\ncolor = { tag = \"n/a\" }\n";
    let d = tempfile::tempdir().unwrap();
    let mut m = super::bc6h_colour_gui::project_in(
        d.path(),
        Some("preset = \"cs-compact\"\n"),
        &[("hdr", HDR)],
        |a| support::colour(&a.join("lo.png"), 90),
        support::session(),
    );
    let format = |m: &AppModel| m.item(LO).unwrap().job.as_ref().unwrap().profile.format;
    assert_eq!(format(&m), Format::Bc1, "premise");
    m.set_preset(Some("hdr".into()));
    m.set_field(LO, "mips.levels", json!(4));
    m.undo();
    idle(&mut m);
    let status = |m: &AppModel| m.item(LO).unwrap().status.clone();
    assert_eq!(format(&m), Format::Bc6hUf16, "premise: the pin waits");
    assert_ne!(status(&m), ItemStatus::Ready, "premise: the pin waits");
    take_sets_file(&mut m, "[project]\njson_name = \"other\"\n");
    idle(&mut m);
    assert_eq!(status(&m), ItemStatus::Ready);
    assert_eq!(format(&m), Format::Bc1);
    let own = m.project.as_ref().unwrap().file_value(LO, "format");
    assert_eq!(own, Some(json!("bc1")));
}

/// Note PB6: a type choice is in `sdc.toml`, so taking a changed `sdc-project.toml` before its plan lands still says
/// which set the choice made.
#[test]
fn reloading_only_the_sets_file_still_announces_a_new_set() {
    use sdc_gui::model::messages::EntryAction;
    const TEETH: &str = "actors/teeth_albedo2.png";
    let d = tempfile::tempdir().unwrap();
    support::colour(&d.path().join("textures").join(TEETH), 90);
    let mut m = support::opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    m.decide(TEETH, sdc_gui::model::Answer::Subtype(Subtype::Diffuse));
    m.save().unwrap();
    take_sets_file(&mut m, "[project]\njson_name = \"other\"\n");
    idle(&mut m);
    let entry = m
        .messages
        .entries()
        .find(|e| e.text.contains("New set"))
        .expect("the new set is announced");
    assert_eq!(
        entry.text,
        "teeth_albedo2.png is now Diffuse. New set actors/teeth_albedo2 (1 texture)."
    );
    assert!(
        matches!(&entry.action, Some(EntryAction::ShowSet { id, .. }) if id == "actors/teeth_albedo2"),
        "{:?}",
        entry.action
    );
}

/// Notes NS12, BF, PB6: a file renamed only in case is the same texture, so its undone fix stays undone, also once
/// nothing is left to Redo; a type that allows the pair, and back, still ends the hold. Catches a hold that misses the
/// new spelling, and one that a new spelling makes last for ever.
#[test]
fn a_case_only_rename_keeps_an_undone_fix_undone() {
    const RENAMED: &str = "landscape/Rock01.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_with_an_invalid_pair(d.path());
    m.undo();
    let root = m.root.clone().unwrap();
    std::fs::rename(root.join(HELD), root.join(RENAMED)).unwrap();
    m.replan();
    idle(&mut m);
    assert!(m.item(RENAMED).is_some(), "premise: the new spelling");
    let format = |m: &AppModel| m.project.as_ref().unwrap().file_value(RENAMED, "format");
    assert_eq!(format(&m), Some(json!("bc7")), "no new fix");
    assert!(m.can_redo(), "the fix is still on Redo");
    m.set_field(OTHER, "alpha.policy", json!("remove"));
    idle(&mut m);
    assert!(!m.can_redo());
    m.replan();
    idle(&mut m);
    assert_eq!(format(&m), Some(json!("bc7")), "still held");
    m.set_field(RENAMED, "subtype", json!("complex_grass"));
    idle(&mut m);
    assert!(m.history.follow_held.is_empty(), "another type ends it");
    m.set_field(RENAMED, "subtype", json!("pbr_albedo"));
    idle(&mut m);
    assert_eq!(format(&m), None, "a new judgement is fixed");
}
