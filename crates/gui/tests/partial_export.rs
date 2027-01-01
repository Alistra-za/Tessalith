//! Note HF9: Export set, Export group, Export N sets and Exclude from export. A scoped export writes the chosen sets
//! and the sets they borrow from; an excluded group's sets are left out of a whole export. Files of sets outside the
//! run stay as they are on disk, and their per-set JSON and PGPatcher entries stay while their files exist.
use crate::support;
use engine::config::Target;
use engine::presets::AlsoTarget;
use image::{ImageBuffer, Rgb, Rgba};
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::cs_pbr::Kind;
use sdc_gui::model::review::JsonKind;
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::sets::{set_views, DropChoice, DropOutcome};
use sdc_gui::model::{Answer, AppModel, Dialog};
use sdc_gui::settings::GuiSettings;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use support::idle_long;
use support::*;

/// `support::project_with`: sets `ready` and a set per `warn` with an undecided alpha, opened as the app opens it.
fn plain(dir: &Path, ready: &[&str], warn: &[&str]) -> AppModel {
    project_with(dir, ready, warn)
}

/// `textures/pbr/arm`: PBR sets `steel` and `iron` (colour, `_n`, `_rmaos`).
fn pbr(dir: &Path) -> AppModel {
    pbr_with(dir, true)
}

/// `pbr`; without `iron_rmaos` unless `iron_rmaos`.
fn pbr_with(dir: &Path, iron_rmaos: bool) -> AppModel {
    let t = dir.join("textures/pbr/arm");
    for (n, tint) in [("steel", 200u8), ("iron", 120)] {
        colour(&t.join(format!("{n}.png")), tint);
        flat(&t.join(format!("{n}_n.png")));
        if n == "steel" || iron_rmaos {
            colour(&t.join(format!("{n}_rmaos.png")), 30);
        }
    }
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    idle_long(&mut m);
    m
}

fn key(m: &AppModel, id: &str) -> String {
    set_views(m)
        .iter()
        .find(|v| v.id == id)
        .unwrap_or_else(|| panic!("no set {id}"))
        .key
        .clone()
}

fn id_ending(m: &AppModel, end: &str) -> String {
    set_views(m)
        .iter()
        .find(|v| v.id.ends_with(end))
        .unwrap_or_else(|| panic!("no set ending {end}"))
        .id
        .clone()
}

pub(crate) fn keys(m: &AppModel, ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|i| key(m, i)).collect()
}

pub(crate) fn group(m: &mut AppModel, name: &str, ids: &[&str]) {
    let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    m.move_to_group(&ids, GroupTarget::New(name.into()))
        .expect("grouped");
}

/// Share `item` into set `to`, replacing its own occupant.
pub(crate) fn share(m: &mut AppModel, item: &str, to: &str) {
    if let DropOutcome::AskReplace { kind, existing } = m.drop_choice(item, to, DropChoice::Share) {
        m.drop_replace(item, to, DropChoice::Share, kind, &existing)
            .unwrap();
    }
    idle_long(m);
}

/// Through Review when it opens, as a user would, then wait for the export.
fn finish(m: &mut AppModel) {
    if m.review.is_some() {
        m.export_from_review();
    }
    idle_long(m);
}

pub(crate) fn export_sets(m: &mut AppModel, ids: &[&str], label: &str) {
    let k = keys(m, ids);
    m.export_sets(k, label.into());
    finish(m);
}

fn whole(m: &mut AppModel) {
    idle_long(m);
    export_through(m);
    idle_long(m);
}

fn out(m: &AppModel, rel: &str) -> PathBuf {
    m.export_root().join(rel)
}

fn notes(m: &AppModel) -> String {
    m.export.notes.join("\n")
}

fn stamp(p: &Path) -> (Vec<u8>, SystemTime) {
    (
        std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
        std::fs::metadata(p).unwrap().modified().unwrap(),
    )
}

fn pgp_text(m: &AppModel) -> String {
    std::fs::read_to_string(pgp_json_path(m)).unwrap_or_default()
}

// ---- What a scope writes ----

#[test]
fn export_set_writes_only_that_set_and_its_borrow_host() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "h", "u"], &[]);
    share(&mut m, "g/h_n.png", "g/u");
    export_sets(&mut m, &["g/u"], "Export set g/u");
    assert!(out(&m, "textures/g/u.dds").is_file(), "{}", notes(&m));
    // The host comes in as a whole set.
    assert!(out(&m, "textures/g/h.dds").is_file());
    assert!(out(&m, "textures/g/h_n.dds").is_file());
    assert!(!out(&m, "textures/g/a.dds").exists(), "a is not in the run");
    assert!(m.export_scope().is_none(), "the export ended the scope");
}

#[test]
fn removing_a_borrow_in_review_leaves_the_previous_host_out_of_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["h", "u"], &[]);
    share(&mut m, "g/h_n.png", "g/u");
    m.export_sets(keys(&m, &["g/u"]), "Export set g/u".into());
    let host = key(&m, "g/h");
    assert!(m.export_scope().unwrap().keys.contains(&host));
    m.set_slot_command("g/u", 2, sdc_gui::model::sets::SlotCommand::FromSet)
        .unwrap();
    idle_long(&mut m);
    assert!(!m.export_scope().unwrap().keys.contains(&host));
    finish(&mut m);
    assert!(out(&m, "textures/g/u.dds").is_file(), "{}", notes(&m));
    assert!(!out(&m, "textures/g/h.dds").exists());
}

#[test]
fn export_group() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b", "c"], &[]);
    group(&mut m, "Armor", &["g/a", "g/b"]);
    m.export_group("armor");
    finish(&mut m);
    assert!(out(&m, "textures/g/a.dds").is_file(), "{}", notes(&m));
    assert!(out(&m, "textures/g/b.dds").is_file());
    assert!(!out(&m, "textures/g/c.dds").exists());
}

#[test]
fn export_n_sets() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b", "c"], &[]);
    let (a, c) = (key(&m, "g/a"), key(&m, "g/c"));
    m.click_set(&a, false, false);
    m.click_set(&c, true, false);
    let entry = m
        .set_menu()
        .into_iter()
        .find(|e| e.action == MenuAction::ExportSets)
        .expect("the Export N sets entry");
    assert_eq!(entry.label, "Export 2 sets");
    assert!(m.run_menu(entry.action).is_none());
    finish(&mut m);
    assert!(out(&m, "textures/g/a.dds").is_file(), "{}", notes(&m));
    assert!(out(&m, "textures/g/c.dds").is_file());
    assert!(!out(&m, "textures/g/b.dds").exists());
}

// ---- When it starts ----

#[test]
fn a_clean_scoped_export_opens_its_review_and_writes_from_there() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b"], &[]);
    let k = keys(&m, &["g/a"]);
    m.export_sets(k, "Export set g/a".into());
    assert!(m.review.is_some(), "a scoped export opens Review (E3)");
    assert!(m.export.running.is_none() && !m.export_queued());
    assert!(!out(&m, "textures/g/a.dds").exists());
    m.export_from_review();
    idle_long(&mut m);
    assert!(out(&m, "textures/g/a.dds").is_file(), "{}", notes(&m));
    assert!(!out(&m, "textures/g/b.dds").exists());
}

#[test]
fn export_set_opens_a_scoped_review() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "u"], &[]);
    m.export_sets(keys(&m, &["g/u"]), "Export set g/u".into());
    assert!(m.review.is_some() && m.export.running.is_none());
    assert!(m.review_button_text().contains("Export set g/u"));
    m.close_review();
    m.set_export_without_review(true);
    m.export_sets(keys(&m, &["g/u"]), "Export set g/u".into());
    assert!(
        m.review.is_none() && m.export.running.is_some(),
        "the opt-out covers scoped exports too"
    );
}

#[test]
fn a_scoped_export_ignores_other_sets_problems_and_also_ticks() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "u"], &["w"]); // w: undecided alpha in another set
    m.set_also_tick(AlsoTarget::Vanilla, true);
    assert!(m.also_on(), "the tick took (cs mode): {}", m.status_line);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_export_without_review(true);
    m.export_sets(keys(&m, &["g/u"]), "Export set g/u".into());
    assert!(m.review.is_none() && m.export.running.is_some());
}

#[test]
fn others_problems_do_not_block() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a"], &["w"]);
    m.export_clicked();
    assert!(m.review.is_some(), "the whole export stops at w's question");
    m.close_review();
    let k = keys(&m, &["g/a"]);
    m.export_sets(k, "Export set g/a".into());
    assert!(m.review.is_some(), "Review opens for the scope");
    assert!(
        m.review_gate().is_ok(),
        "w is outside the run, so its question does not gate the scope: {:?}",
        m.review_gate()
    );
    m.export_from_review();
    idle_long(&mut m);
    assert!(out(&m, "textures/g/a.dds").is_file(), "{}", notes(&m));
    assert!(!out(&m, "textures/g/w.dds").exists());
}

#[test]
fn its_own_warning_still_stops_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a"], &["w"]);
    let k = keys(&m, &["g/w"]);
    m.export_sets(k, "Export set g/w".into());
    assert!(m.review.is_some(), "w's own question opens Review");
    assert!(m.export.running.is_none());
    assert_eq!(
        m.export_scope().map(|s| s.label.as_str()),
        Some("Export set g/w")
    );
}

#[test]
fn whole_export_with_nothing_excluded_sends_none() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b"], &[]);
    assert_eq!(m.write_only(), None);
    group(&mut m, "Armor", &["g/a"]);
    assert_eq!(m.write_only(), None, "a group alone leaves nothing out");
    m.set_group_excluded("Armor", true).unwrap();
    assert_eq!(m.write_only(), Some(keys(&m, &["g/b"])));
    m.set_group_excluded("Armor", false).unwrap();
    assert_eq!(m.write_only(), None);
}

// ---- Exclude ----

#[test]
fn an_excluded_group_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b"], &[]);
    whole(&mut m);
    let a = out(&m, "textures/g/a.dds");
    let before = stamp(&a);
    group(&mut m, "Armor", &["g/a"]);
    m.set_group_excluded("Armor", true).unwrap();
    colour(&d.path().join("textures/g/a.png"), 10);
    colour(&d.path().join("textures/g/b.png"), 10);
    m.replan();
    whole(&mut m);
    assert_eq!(stamp(&a), before, "a.dds untouched");
    assert!(out(&m, "textures/g/b.dds").is_file(), "{}", notes(&m));
}

#[test]
fn an_excluded_groups_json_entry_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr(d.path());
    whole(&mut m);
    assert!(pgp_text(&m).contains("iron"), "{}", notes(&m));
    group(&mut m, "Iron", &["pbr/arm/iron"]);
    m.set_group_excluded("Iron", true).unwrap();
    whole(&mut m);
    let j = pgp_text(&m);
    assert!(
        j.contains("iron") && j.contains("steel"),
        "{j}\n{}",
        notes(&m)
    );
}

#[test]
fn export_group_on_an_excluded_group_works_and_keeps_the_flag() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b"], &[]);
    group(&mut m, "Armor", &["g/a"]);
    m.set_group_excluded("Armor", true).unwrap();
    m.export_group("Armor");
    finish(&mut m);
    assert!(out(&m, "textures/g/a.dds").is_file(), "{}", notes(&m));
    assert!(!out(&m, "textures/g/b.dds").exists());
    assert!(m.group_of("g/a").unwrap().excluded, "the flag stays");
}

#[test]
fn a_borrower_of_an_excluded_host_stays_in_the_json_and_the_host_is_untouched() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_with(d.path(), false);
    share(&mut m, "pbr/arm/steel_rmaos.png", "pbr/arm/iron");
    whole(&mut m);
    let host = out(&m, "textures/pbr/arm/steel.dds");
    let before = stamp(&host);
    group(&mut m, "Steel", &["pbr/arm/steel"]);
    m.set_group_excluded("Steel", true).unwrap();
    colour(&d.path().join("textures/pbr/arm/steel.png"), 7);
    m.replan();
    whole(&mut m);
    assert_eq!(stamp(&host), before, "the host is left alone");
    assert!(pgp_text(&m).contains("iron"), "{}", notes(&m));
    // Export set on the borrower does not pull in an excluded host either.
    export_sets(&mut m, &["pbr/arm/iron"], "Export set pbr/arm/iron");
    assert_eq!(stamp(&host), before);
}

// ---- The PGPatcher JSON on a partial run ----

#[test]
fn the_json_keeps_a_set_outside_the_run_while_its_files_exist() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr(d.path());
    whole(&mut m);
    export_sets(&mut m, &["pbr/arm/steel"], "Export set pbr/arm/steel");
    let j = pgp_text(&m);
    assert!(
        j.contains("iron") && j.contains("steel"),
        "{j}\n{}",
        notes(&m)
    );
}

#[test]
fn one_never_exported_stays_out_with_a_note() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr(d.path());
    export_sets(&mut m, &["pbr/arm/steel"], "Export set pbr/arm/steel");
    let j = pgp_text(&m);
    assert!(j.contains("steel") && !j.contains("iron"), "{j}");
    assert!(
        m.export.rows.iter().all(|r| !r.job_key.contains("iron")),
        "iron is outside the run: no Files row"
    );
    assert!(
        notes(&m).contains("iron") && notes(&m).contains("not exported yet"),
        "{}",
        notes(&m)
    );
}

#[test]
fn an_emptied_export_folder_drops_others_with_notes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr(d.path());
    whole(&mut m);
    std::fs::remove_dir_all(out(&m, "textures")).unwrap();
    export_sets(&mut m, &["pbr/arm/steel"], "Export set pbr/arm/steel");
    let j = pgp_text(&m);
    assert!(j.contains("steel") && !j.contains("iron"), "{j}");
    assert!(notes(&m).contains("not exported yet"), "{}", notes(&m));
}

/// Spec C9 (supersedes Note FC5's question for the PGPatcher JSON): a scoped export keeps a hand-edited JSON and lists
/// it as not written, as a whole-project export does.
#[test]
fn a_hand_edited_json_is_kept_and_listed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr(d.path());
    whole(&mut m);
    let p = pgp_json_path(&m);
    std::fs::write(&p, "{ \"edited\": true }\n").unwrap();
    let k = keys(&m, &["pbr/arm/steel"]);
    m.export_sets(k, "Export set pbr/arm/steel".into());
    assert!(m.review.is_some());
    m.export_from_review();
    idle_long(&mut m);
    assert!(m.export.summary.is_some(), "{}", m.status_line);
    assert!(std::fs::read_to_string(&p).unwrap().contains("edited"));
    let listed: Vec<_> = m
        .export
        .not_written
        .iter()
        .map(|r| r.entry.path.clone())
        .collect();
    assert_eq!(listed, [p]);
}

// ---- Per-set files ----

fn lines_of(m: &AppModel, kind: JsonKind) -> usize {
    m.review_json().iter().filter(|l| l.kind == kind).count()
}

/// CS PBR and XPMF: rock01 (PBR Landscape) has a texture-set block and an XPMF block; leaf is a plain set whose
/// undecided alpha keeps Review open, so its JSON lines are read for a scope without and then with rock01.
#[test]
fn per_set_files_only_for_the_run_cs_pbr_and_xpmf() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    const ROCK: &str = "landscape/rock01";
    const LEAF: &str = "landscape/leaf";
    m.add_cs_block(ROCK, Kind::Txst);
    m.set_cs_edids(ROCK, Kind::Txst, &["LandscapeRock01".into()]);
    m.add_cs_block(ROCK, Kind::Mato);
    m.set_cs_edids(ROCK, Kind::Mato, &["MatoA".into()]);
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_xpmf(ROCK, json!({"shelterFade": 40}).as_object().cloned());
    idle_long(&mut m);
    let txst = out(&m, "PBRTextureSets/LandscapeRock01.json");
    let xpmf = m
        .output_root()
        .join("SKSE/Plugins/XPMF/tessalith_rock01.json");
    let k = keys(&m, &[LEAF]);
    m.export_sets(k, "Export set landscape/leaf".into());
    assert!(m.review.is_some(), "leaf's question opens Review");
    assert_eq!(lines_of(&m, JsonKind::CsPbr), 0);
    assert_eq!(lines_of(&m, JsonKind::Xpmf), 0);
    // The scope changes while Review is open: its lines follow at once.
    let k = keys(&m, &[LEAF, ROCK]);
    m.export_sets(k, "Export 2 sets".into());
    assert!(m.review.is_some());
    assert_eq!(
        m.export_scope().map(|s| s.label.as_str()),
        Some("Export 2 sets")
    );
    assert!(lines_of(&m, JsonKind::CsPbr) > 0);
    assert!(lines_of(&m, JsonKind::Xpmf) > 0);
    m.close_review();
    m.decide(
        "landscape/leaf.png",
        Answer::Subtype(engine::config::Subtype::Diffuse),
    );
    m.decide(
        "landscape/leaf.png",
        Answer::Alpha(engine::config::AlphaPolicy::Cutout),
    );
    idle_long(&mut m);
    export_sets(&mut m, &[LEAF], "Export set landscape/leaf");
    assert!(!txst.exists(), "{}", notes(&m));
    assert!(!xpmf.exists(), "{}", notes(&m));
    export_sets(&mut m, &[ROCK], "Export set landscape/rock01");
    assert!(txst.is_file(), "{}", notes(&m));
    assert!(xpmf.is_file(), "{}", notes(&m));
}

/// Complex material: iron and axe both export a JSON; a scope of iron writes iron's only.
#[test]
fn per_set_files_only_for_the_run_complex_material() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("src/m");
    for base in ["iron", "axe"] {
        colour(&r.join(format!("{base}.png")), 90);
    }
    // w's alpha needs a decision: in the scope, it keeps Review open.
    half_alpha(&r.join("w.png"));
    for name in ["iron_m.png", "axe_em.png"] {
        ImageBuffer::from_fn(64, 64, |x, y| {
            Rgba([(x * 4) as u8, (y * 4) as u8, 90, (40 + x * 2) as u8])
        })
        .save(r.join(name))
        .unwrap();
    }
    let mut m = AppModel::new(
        sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        },
        None,
        session(),
    );
    m.accept = engine::policy::AcceptSuggestions::High;
    m.open_folder(d.path().join("src"));
    idle_long(&mut m);
    choose_export(&mut m, d.path().join("export"));
    assert_eq!(m.target, Target::Cs);
    for id in ["m/iron", "m/axe"] {
        m.set_cm_export(id, true);
        m.set_cm_value(id, "glossiness", Some(json!(80)));
    }
    idle_long(&mut m);
    let k = keys(&m, &["m/iron", "m/w"]);
    m.export_sets(k, "Export 2 sets".into());
    assert!(m.review.is_some(), "w's question opens Review");
    assert_eq!(lines_of(&m, JsonKind::ComplexMaterial), 1);
    m.close_review();
    export_sets(&mut m, &["m/iron"], "Export set m/iron");
    assert!(out(&m, "m/iron_m.json").is_file(), "{}", notes(&m));
    assert!(!out(&m, "m/axe_em.json").exists(), "{}", notes(&m));
}

/// Advanced skin: a scope of skin set a writes a's `.csskin.json` only.
#[test]
fn per_set_files_only_for_the_run_cs_skin() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/x");
    for base in ["a", "b"] {
        for s in ["", "_rfaos", "_wet", "_detail_n"] {
            colour(&r.join(format!("{base}{s}.png")), 90);
        }
    }
    // w's alpha needs a decision: in the scope, it keeps Review open.
    half_alpha(&r.join("w.png"));
    let mut m = opened_as_the_app(d.path().to_path_buf(), d.path().join("export"));
    let (a, b, w) = (
        id_ending(&m, "x/a"),
        id_ending(&m, "x/b"),
        id_ending(&m, "x/w"),
    );
    for id in [&a, &b] {
        m.set_skin_value(id, "Roughness", Some(json!(0.6)));
    }
    idle_long(&mut m);
    let k = keys(&m, &[&a, &w]);
    m.export_sets(k, "Export 2 sets".into());
    assert!(m.review.is_some(), "w's question opens Review");
    assert_eq!(lines_of(&m, JsonKind::CsSkin), 1);
    m.close_review();
    export_sets(&mut m, &[&a], "Export set x/a");
    assert!(
        out(&m, "textures/x/a.csskin.json").is_file(),
        "{}",
        notes(&m)
    );
    assert!(!out(&m, "textures/x/b.csskin.json").exists());
}

#[test]
fn no_orphan_notes_on_a_partial_or_excluding_run() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    const ROCK: &str = "landscape/rock01";
    m.add_cs_block(ROCK, Kind::Txst);
    m.set_cs_edids(ROCK, Kind::Txst, &["One".into(), "Two".into()]);
    whole(&mut m);
    assert!(
        out(&m, "PBRTextureSets/Two.json").is_file(),
        "{}",
        notes(&m)
    );
    // Two is no longer bound: a whole export would report it.
    m.set_cs_edids(ROCK, Kind::Txst, &["One".into()]);
    idle_long(&mut m);
    let orphan = |m: &AppModel| notes(m).contains("no set binds this EDID");
    export_sets(&mut m, &[ROCK], "Export set landscape/rock01");
    assert!(!orphan(&m), "scoped: {}", notes(&m));
    let other = set_views(&m)
        .iter()
        .find(|v| v.id != ROCK)
        .unwrap()
        .id
        .clone();
    group(&mut m, "Other", &[&other]);
    m.set_group_excluded("Other", true).unwrap();
    whole(&mut m);
    assert!(!orphan(&m), "excluding: {}", notes(&m));
    m.set_group_excluded("Other", false).unwrap();
    whole(&mut m);
    assert!(orphan(&m), "a whole export still reports it: {}", notes(&m));
}

// ---- Also ----

/// `<tmp>/mods/Mod`: a PBR set `pbr/arm/steel` and a plain set `clutter/cup`, as `also_export.rs`.
fn also_project(d: &Path) -> AppModel {
    let t = d.join("mods/Mod/textures");
    let px = |p: &Path, c: [u8; 4]| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        ImageBuffer::from_pixel(16, 16, Rgba(c)).save(p).unwrap();
    };
    px(&t.join("pbr/arm/steel.png"), [200, 200, 200, 255]);
    px(&t.join("pbr/arm/steel_n.png"), [128, 128, 255, 255]);
    px(&t.join("pbr/arm/steel_rmaos.png"), [128, 255, 200, 255]);
    std::fs::create_dir_all(t.join("clutter")).unwrap();
    ImageBuffer::from_fn(16, 16, |x, y| {
        Rgb([(x * 16) as u8, (y * 16) as u8, ((x + y) * 8) as u8])
    })
    .save(t.join("clutter/cup.png"))
    .unwrap();
    px(&t.join("clutter/cup_n.png"), [128, 128, 255, 255]);
    let mut m = opened_as_the_app(d.join("mods/Mod"), d.join("out"));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    assert!(m.also_on());
    m
}

#[test]
fn also_does_not_run_on_a_scoped_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = also_project(d.path());
    m.export_clicked();
    assert!(m.review.is_some(), "a tick opens Review for a whole export");
    m.close_review();
    let cup = id_ending(&m, "clutter/cup");
    let k = keys(&m, &[&cup]);
    m.export_sets(k, "Export set clutter/cup".into());
    // E3: a scoped export opens Review too; its gate and button leave the tick out (an Also run is whole).
    assert!(m.review.is_some(), "a scoped export opens Review");
    assert!(m.review_gate().is_ok());
    assert!(
        !m.review_button_text().contains("Vanilla"),
        "the tick is not part of a scoped run: {}",
        m.review_button_text()
    );
    m.export_from_review();
    idle_long(&mut m);
    let [p, v, _] = m.also_folders();
    assert!(
        p.join("textures/clutter/cup.dds").is_file(),
        "{}",
        notes(&m)
    );
    assert!(
        !v.join("textures/clutter/cup.dds").exists(),
        "no Vanilla phase"
    );
}

#[test]
fn whole_export_with_also_skips_excluded_sets() {
    let d = tempfile::tempdir().unwrap();
    let mut m = also_project(d.path());
    whole(&mut m);
    let [p, v, _] = m.also_folders();
    let (pc, vc) = (
        p.join("textures/clutter/cup.dds"),
        v.join("textures/clutter/cup.dds"),
    );
    assert!(vc.is_file(), "{}", notes(&m));
    let before = (stamp(&pc), stamp(&vc));
    let cup = id_ending(&m, "clutter/cup");
    group(&mut m, "Cups", &[&cup]);
    m.set_group_excluded("Cups", true).unwrap();
    ImageBuffer::from_pixel(16, 16, Rgb([9u8, 9, 9]))
        .save(d.path().join("mods/Mod/textures/clutter/cup.png"))
        .unwrap();
    m.replan();
    whole(&mut m);
    assert_eq!((stamp(&pc), stamp(&vc)), before, "{}", notes(&m));
    // The Files tab lists only what the run wrote: no "not run" row for the excluded set in any phase.
    assert!(
        m.export.rows.iter().all(|r| !r.job_key.contains("cup")),
        "{:?}",
        m.export
            .rows
            .iter()
            .map(|r| (&r.job_key, r.state.label()))
            .collect::<Vec<_>>()
    );
    assert!(v.join("textures/arm/steel.dds").is_file());
}

/// Every DDS under the three Also folders of `m`.
fn also_dds(m: &AppModel) -> Vec<PathBuf> {
    let mut todo = m.also_folders().to_vec();
    let mut found = vec![];
    while let Some(dir) = todo.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if p.extension().is_some_and(|x| x == "dds") {
                found.push(p);
            }
        }
    }
    found.sort();
    found
}

/// Note FW1: a Cancel that lands after the last file, which leaves the run's list of cancelled files empty, still writes
/// no JSON. The same end as a Cancel between two Also folders (`cancelled_after`).
#[test]
fn a_cancel_after_the_last_file_writes_no_json() {
    let d = tempfile::tempdir().unwrap();
    let mut m = also_project(d.path());
    whole(&mut m);
    let all = also_dds(&m);
    let json = m.also_folders()[0].join("PBRNIFPatcher");
    assert!(json.is_dir(), "premise: {}", notes(&m));
    std::fs::remove_dir_all(d.path().join("out")).unwrap();
    export_through(&mut m);
    // No poll until the Cancel, so the run's end is still unread when the token is cancelled.
    let end = std::time::Instant::now() + Duration::from_secs(120);
    while also_dds(&m) != all {
        assert!(std::time::Instant::now() < end, "the files never came");
        std::thread::yield_now();
    }
    m.export.running.as_ref().expect("not polled").cancel();
    idle_long(&mut m);
    assert!(!json.exists(), "{}", notes(&m));
    assert!(
        notes(&m).contains("PGPatcher JSON not written: the export was cancelled"),
        "{}",
        notes(&m)
    );
}

/// Note FW1: a Cancel between two Also folders writes no JSON, though no file of the run is cancelled.
#[test]
fn a_cancel_between_two_also_folders_writes_no_json() {
    use sdc_gui::worker::CANCEL_BETWEEN_FOLDERS;
    let d = tempfile::tempdir().unwrap();
    let mut m = also_project(d.path());
    CANCEL_BETWEEN_FOLDERS.set(true);
    export_through(&mut m);
    idle_long(&mut m);
    CANCEL_BETWEEN_FOLDERS.set(false);
    assert!(
        !m.also_folders()[1].join("textures").exists(),
        "premise: cancelled before Vanilla"
    );
    let json = m.also_folders()[0].join("PBRNIFPatcher");
    assert!(!json.exists(), "{}", notes(&m));
    assert!(
        notes(&m).contains("PGPatcher JSON not written: the export was cancelled"),
        "{}",
        notes(&m)
    );
}

/// The JSON files are read again only for the walk of an Also export.
#[test]
fn only_an_also_export_reads_its_json_again() {
    use sdc_gui::model::{hot_calls, Hot};
    let d = tempfile::tempdir().unwrap();
    let mut m = also_project(d.path());
    let steel = id_ending(&m, "arm/steel");
    m.set_cs_value(&steel, Kind::Txst, "specularLevel", Some(json!(0.03)));
    m.set_cs_edids(&steel, Kind::Txst, &["ArmorSteel".to_string()]);
    idle_long(&mut m);
    let before = hot_calls(Hot::WalkListReads);
    whole(&mut m);
    assert!(
        hot_calls(Hot::WalkListReads) > before,
        "control: {}",
        notes(&m)
    );
    m.set_also_tick(AlsoTarget::Vanilla, false);
    idle_long(&mut m);
    let before = hot_calls(Hot::WalkListReads);
    whole(&mut m);
    assert!(notes(&m).contains("CS PBR JSON written"), "{}", notes(&m));
    assert_eq!(hot_calls(Hot::WalkListReads), before);
}

/// Note HF9: a project opened below `textures`: `armor/iron/x` is in the run while `iron/x` is left out, and its row in
/// Files stays. Only an Also folder's name is cut from the front of a job key.
#[test]
fn a_set_named_like_an_excluded_one_keeps_its_row() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for dir in ["armor/iron", "iron"] {
        colour(&root.join(dir).join("x.png"), 90);
        flat(&root.join(dir).join("x_n.png"));
    }
    let mut m = opened_as_the_app(root, d.path().join("export"));
    idle_long(&mut m);
    group(&mut m, "Out", &["iron/x"]);
    m.set_group_excluded("Out", true).unwrap();
    // Twice: a file that is up to date gets its path from its discovery alone.
    whole(&mut m);
    whole(&mut m);
    let rows: Vec<_> = m.export.rows.iter().map(|r| r.job_key.as_str()).collect();
    let of = |set: &str| rows.iter().filter(|r| r.starts_with(set)).count();
    assert_eq!(
        (of("armor/iron/x"), of("iron/x")),
        (2, 0),
        "{rows:?} {}",
        notes(&m)
    );
    let paths = m.export.outputs.keys();
    assert_eq!(
        paths.filter(|k| k.starts_with("armor/iron/x")).count(),
        2,
        "{:?}",
        m.export.outputs
    );
}

/// Note HF9: an Also folder's name cuts no primary key, so a folder of the project may share it.
#[test]
fn an_also_folder_named_like_a_project_folder_keeps_the_primary_rows() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for dir in ["armor/iron", "iron"] {
        colour(&root.join(dir).join("x.png"), 90);
        flat(&root.join(dir).join("x_n.png"));
    }
    let mut m = opened_as_the_app(root, d.path().join("export"));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_settings(|c| c.names.vanilla = Some("armor".into()));
    idle_long(&mut m);
    group(&mut m, "Out", &["iron/x"]);
    m.set_group_excluded("Out", true).unwrap();
    whole(&mut m);
    whole(&mut m);
    for k in ["armor/iron/x.dds", "armor/iron/x_n.dds"] {
        assert!(
            m.export.outputs.contains_key(k),
            "{k}: {:?}",
            m.export.outputs
        );
    }
}

/// Two phases can give one job key: an Also folder's name in front of its key can spell a primary key.
#[test]
fn an_also_folder_named_pbr_leaves_the_primary_rows_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_settings(|c| c.names.vanilla = Some("pbr".into()));
    idle_long(&mut m);
    // A file Tessalith did not write refuses Vanilla's steel; its iron is written.
    let foreign = m.also_folders()[1].join("textures/arm/steel.dds");
    std::fs::create_dir_all(foreign.parent().unwrap()).unwrap();
    std::fs::write(&foreign, b"foreign").unwrap();
    whole(&mut m);
    let json = m.also_folders()[0].join("PBRNIFPatcher/textures.json");
    let json = std::fs::read_to_string(json).unwrap_or_default();
    assert!(
        json.contains("steel") && json.contains("iron"),
        "{json} {}",
        notes(&m)
    );
    let rows = |k: &str| m.export.rows.iter().filter(|r| r.job_key == k).count();
    assert_eq!(rows("pbr/arm/steel.dds"), 2, "{}", notes(&m));
    assert_eq!(std::fs::read(&foreign).unwrap(), b"foreign");
}

/// An up-to-date derived output has only its source at discovery; Show in Explorer takes the planned file.
#[test]
fn an_up_to_date_also_row_shows_its_output() {
    let d = tempfile::tempdir().unwrap();
    let mut m = also_project(d.path());
    m.set_also_tick(AlsoTarget::Cm, true);
    idle_long(&mut m);
    whole(&mut m);
    whole(&mut m);
    let [_, vanilla, cm] = m.also_folders();
    let mut shown = std::collections::BTreeMap::new();
    for r in m.export.rows.iter().filter(|r| r.also) {
        let path = m.row_reveal_path(r, &mut |p| p.is_file());
        shown.insert(r.job_key.clone(), path);
    }
    for (folder, rel) in [
        (&vanilla, "textures/arm/steel.dds"),
        (&vanilla, "textures/arm/steel_n.dds"),
        (&vanilla, "textures/clutter/cup.dds"),
        (&vanilla, "textures/clutter/cup_n.dds"),
        (&cm, "textures/arm/steel_m.dds"),
    ] {
        let key = format!("{}/{rel}", folder.file_name().unwrap().to_string_lossy());
        let expected = folder.join(rel);
        assert_eq!(
            shown.get(&key),
            Some(&Some(expected.as_path())),
            "{shown:?}"
        );
    }
}

/// Note HF11: an excluded PBR grass set is in `[export] skip` too, so Review's CM text does not promise its
/// complex-grass stack.
#[test]
fn an_excluded_grass_set_gives_also_no_grass() {
    let d = tempfile::tempdir().unwrap();
    let mut m = also_project(d.path());
    let steel = id_ending(&m, "arm/steel");
    m.set_shader(&steel, Some(engine::shader::Shader::PbrGrass.into()));
    idle_long(&mut m);
    assert!(m.also_grass());
    m.set_skip_also(&steel, true);
    idle_long(&mut m);
    assert!(!m.also_grass());
    m.set_skip_also(&steel, false);
    idle_long(&mut m);
    assert!(m.also_grass());
    group(&mut m, "Grass", &[&steel]);
    m.set_group_excluded("Grass", true).unwrap();
    assert!(!m.also_grass(), "the excluded grass set writes nothing");
    assert!(m
        .also_spec()
        .cfg
        .skip
        .iter()
        .any(|s| engine::sets::same_id(s, &steel)));
    m.set_group_excluded("Grass", false).unwrap();
    assert!(m.also_grass());
}

// ---- The scope's life ----

#[test]
fn closing_review_ends_the_scope() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a"], &["w"]);
    let k = keys(&m, &["g/w"]);
    m.export_sets(k, "Export set g/w".into());
    assert!(m.export_scope().is_some());
    m.close_review();
    assert!(m.export_scope().is_none());
}

/// Note HF10: a queued scoped export that is dropped (a dialog open when the plan lands) leaves its scope to the Review that queued it.
#[test]
fn a_dropped_queued_export_ends_the_scope() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b"], &[]);
    // Round 2 (3c-25): a scoped click never queues a write; Review's own Export is what waits, and only for a
    // scan-finished read (Note NW8).
    let _read = scan_read_pending(&mut m);
    let k = keys(&m, &["g/a"]);
    m.export_sets(k, "Export set g/a".into());
    assert!(
        m.review.is_some() && !m.export_queued(),
        "Review opens at once"
    );
    m.export_from_review();
    assert!(m.export_queued(), "waits for the read");
    assert!(m.export_scope().is_some());
    m.dialog = Some(sdc_gui::model::Dialog::Error("x".into()));
    idle_long(&mut m);
    assert!(
        m.status_line.starts_with("Export not started"),
        "{}",
        m.status_line
    );
    // An open dialog may park a scoped export, so the scope waits for its answer.
    assert!(m.export_scope().is_some(), "kept while the dialog is open");
    m.dialog = None;
    idle_long(&mut m);
    // The Review that queued the export is still open, so it keeps its scope until it closes.
    assert!(m.export_scope().is_some(), "Review keeps its scope");
    m.close_review();
    assert!(m.export_scope().is_none(), "closing ends it");
    assert_eq!(m.write_only(), None, "the next export is whole");
}

/// Note HF10 (final review I4), ruling 3c-20 (revising 3c-16): a scoped click that waits for a plan under the opt-out
/// always lands in its scoped Review and writes nothing there, whatever the counts. Review's Export then writes only
/// the scope.
#[test]
fn a_queued_scoped_export_writes_only_its_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b"], &[]);
    m.set_export_without_review(true);
    m.replan();
    let k = keys(&m, &["g/a"]);
    m.export_sets(k, "Export set g/a".into());
    assert!(
        m.review.is_some() && !m.export_queued(),
        "3c-25: the scoped Review opens at once, nothing queues"
    );
    idle_long(&mut m);
    // E3 (3c-20): the landed plan opens the scoped Review and writes nothing; Review's Export then writes only the
    // scope.
    assert!(m.review.is_some(), "a different count opens Review");
    assert!(!out(&m, "textures/g/a.dds").exists());
    assert_eq!(
        m.export_scope().map(|s| s.label.as_str()),
        Some("Export set g/a")
    );
    m.export_from_review();
    idle_long(&mut m);
    assert!(out(&m, "textures/g/a.dds").is_file(), "{}", notes(&m));
    assert!(
        !out(&m, "textures/g/b.dds").exists(),
        "b is outside the scope"
    );
}

/// Ruling 3c-20: a scope can equal the whole project's count (one set, or a group holding every set); the queued
/// scoped click still opens its Review and writes nothing.
#[test]
fn a_queued_scoped_export_that_covers_the_whole_project_still_opens_its_review() {
    for via_group in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = plain(d.path(), &["a"], &[]);
        m.set_export_without_review(true);
        if via_group {
            group(&mut m, "All", &["g/a"]);
        }
        m.replan();
        assert!(m.full_plan_pending(), "guard");
        if via_group {
            m.export_group("All");
        } else {
            let k = keys(&m, &["g/a"]);
            m.export_sets(k, "Export set g/a".into());
        }
        assert!(
            m.review.is_some() && !m.export_queued(),
            "via_group={via_group}: the scoped Review opens at once (3c-25)"
        );
        idle_long(&mut m);
        assert!(
            m.writes_without_review(),
            "guard: the landed plan is clean under the scope, and its count is the project's"
        );
        assert!(
            m.review.is_some(),
            "via_group={via_group}: the scoped click opens Review"
        );
        assert!(
            m.export.running.is_none() && !out(&m, "textures/g/a.dds").exists(),
            "via_group={via_group}: nothing was written"
        );
        assert!(m.export_scope().is_some(), "via_group={via_group}");
    }
}
/// E3: without the opt-out a scoped click during a plan opens its Review at once (nothing queues) and writes
/// nothing. Note NW8: Review's own Export during the plan writes nothing either; pressed after it lands, it writes only
/// the scope.
#[test]
fn a_scoped_click_during_a_plan_opens_its_review_at_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b"], &[]);
    m.replan();
    assert!(m.full_plan_pending());
    let k = keys(&m, &["g/a"]);
    m.export_sets(k, "Export set g/a".into());
    assert!(m.review.is_some() && !m.export_queued());
    assert_eq!(
        m.export_scope().map(|s| s.label.as_str()),
        Some("Export set g/a")
    );
    m.export_from_review();
    assert!(
        !m.export_queued(),
        "Review's Export during the plan queues nothing"
    );
    idle_long(&mut m);
    assert!(!out(&m, "textures/g/a.dds").exists());
    m.export_from_review();
    idle_long(&mut m);
    assert!(out(&m, "textures/g/a.dds").is_file(), "{}", notes(&m));
    assert!(!out(&m, "textures/g/b.dds").exists());
}

/// Note HF10 (final review I6): Export set is off, with the reason, on a set with no files.
#[test]
fn export_set_is_off_for_a_set_with_no_files() {
    use eframe::egui;
    use egui_kittest::kittest::{NodeT, Queryable};
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a"], &[]);
    m.edit_docs("New set", None, true, |_, s| s.create_set("g/ghost"));
    idle_long(&mut m);
    let ghost = set_views(&m)
        .into_iter()
        .find(|v| v.id == "g/ghost")
        .expect("the created set has a card");
    assert!(ghost.key.is_empty(), "no files, so no key");
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h.query_all_by_label_contains("ghost")
        .next()
        .expect("the ghost card")
        .click_secondary();
    h.run();
    assert!(h.get_by_label("Export set").accesskit_node().is_disabled());
}

/// Note HF1 (final review I3): an excluded set's packed output stays in the Textures column, as its raw maps do.
#[test]
fn an_excluded_sets_packed_output_stays_listed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    const RMAOS: &str = "landscape/rock01_rmaos";
    let listed = |m: &AppModel| {
        m.visible_items()
            .into_iter()
            .chain(m.visible_helpers_shared().iter().copied())
            .any(|n| m.items[n].key == RMAOS)
    };
    assert!(listed(&m), "the packed output is listed");
    group(&mut m, "Rock", &["landscape/rock01"]);
    m.set_group_excluded("Rock", true).unwrap();
    assert!(listed(&m), "still listed when excluded");
}

/// Note HF10: while an export runs, Export N sets is off with the reason and Export set changes nothing.
#[test]
fn export_sets_is_off_while_an_export_runs() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b"], &[]);
    let (a, b) = (key(&m, "g/a"), key(&m, "g/b"));
    m.click_set(&a, false, false);
    m.click_set(&b, true, false);
    m.export_clicked();
    assert!(m.export.running.is_some(), "a clean export starts at once");
    let entry = m
        .set_menu()
        .into_iter()
        .find(|e| e.action == MenuAction::ExportSets)
        .expect("the Export N sets entry");
    assert_eq!(
        entry.disabled.as_deref(),
        Some("Wait for the export to finish")
    );
    m.export_sets(keys(&m, &["g/a"]), "Export set g/a".into());
    assert!(
        m.export_scope().is_none(),
        "no scope under a running export"
    );
    idle_long(&mut m);
    assert!(out(&m, "textures/g/b.dds").is_file(), "{}", notes(&m));
}

#[test]
fn the_next_plain_export_is_whole_project() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a", "b"], &[]);
    export_sets(&mut m, &["g/a"], "Export set g/a");
    assert!(!out(&m, "textures/g/b.dds").exists());
    whole(&mut m);
    assert!(out(&m, "textures/g/b.dds").is_file(), "{}", notes(&m));
}

#[test]
fn the_scope_keys_the_caches() {
    use sdc_gui::model::bottom::problems;
    let d = tempfile::tempdir().unwrap();
    // w and x each ask a question; a scope of w keeps Review open and leaves x's rows out.
    let mut m = plain(d.path(), &["a"], &["w", "x"]);
    let before = problems(&m).len();
    let w = keys(&m, &["g/w"]);
    m.export_sets(w, "Export set g/w".into());
    assert!(m.review.is_some());
    let during = problems(&m).len();
    assert!(
        0 < during && during < before,
        "during {during}, before {before}"
    );
    m.close_review();
    assert_eq!(problems(&m).len(), before, "the scope's end restores them");
}

/// Note HF10 (final review I2): the Textures column's pill counts and lists follow the scope too.
#[test]
fn the_scope_keys_the_texture_counts_and_lists() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a"], &["w", "x"]);
    m.filter.needs_decision = true;
    let before = (m.filter_counts().needs_decision, m.visible_items().len());
    // The first ask starts the size reads; once they land the folder total has every estimate.
    m.folder_size();
    idle_long(&mut m);
    let size = m.folder_size();
    assert_eq!(size.1, 0, "every estimate is in");
    assert_eq!(before.0, 2);
    let w = keys(&m, &["g/w"]);
    m.export_sets(w, "Export set g/w".into());
    assert!(m.review.is_some());
    assert_eq!(m.filter_counts().needs_decision, 1);
    assert!(
        m.visible_items().len() < before.1,
        "x's tile leaves the list"
    );
    assert!(
        m.folder_size().0 < size.0,
        "the folder size counts the scope"
    );
    m.close_review();
    assert_eq!(
        (m.filter_counts().needs_decision, m.visible_items().len()),
        before
    );
    assert_eq!(m.folder_size(), size);
}

/// Note HF10 (final review M5): a scoped Review has no Also column; Also runs on whole exports only.
#[test]
fn a_scoped_review_has_no_also_column() {
    use eframe::egui;
    use egui_kittest::kittest::Queryable;
    let also_column = |mut m: AppModel| {
        m.review.as_mut().unwrap().options_open = true;
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(1500.0, 900.0))
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        h.run();
        let shown = h.query_all_by_label("Also export as").next().is_some();
        shown
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a"], &["w"]);
    m.export_clicked();
    assert!(m.review.is_some());
    assert!(also_column(m), "a whole export's Review has it (cs mode)");
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a"], &["w"]);
    m.export_sets(keys(&m, &["g/w"]), "Export set g/w".into());
    assert!(m.review.is_some());
    assert!(!also_column(m), "a scoped Review has none");
}

#[test]
fn review_says_export_group_armor() {
    use eframe::egui;
    use egui_kittest::kittest::{NodeT, Queryable};
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a"], &["w"]);
    group(&mut m, "Armor", &["g/w"]);
    m.export_group("Armor");
    assert!(m.review.is_some());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    assert!(
        h.query_all_by_label("Export group Armor").next().is_some(),
        "the heading"
    );
    assert!(
        h.query_all_by_label_contains("Export group Armor")
            .any(|n| n.accesskit_node().role() == egui::accesskit::Role::Button),
        "the button"
    );
}

// ---- Note HS1: the scope follows a new export folder ----

#[test]
fn export_set_survives_choosing_the_folder_from_review() {
    let d = tempfile::tempdir().unwrap();
    for n in ["a", "b"] {
        colour(&d.path().join(format!("textures/g/{n}.png")), 90);
        flat(&d.path().join(format!("textures/g/{n}_n.png")));
    }
    let mut m = AppModel::new(GuiSettings::default(), None, session());
    m.open_folder(d.path().join("textures"));
    idle_long(&mut m);
    assert!(m.export_folder_chosen().is_none());
    let k = keys(&m, &["g/a"]);
    m.export_sets(k, "Export set g/a".into());
    assert!(m.review.is_some() && m.export_scope().is_some());
    let export = d.path().join("export");
    m.set_export_folder(export.clone());
    idle_long(&mut m);
    assert_eq!(
        m.export_scope().map(|s| s.keys.clone()),
        Some(keys(&m, &["g/a"]))
    );
    assert_eq!(m.export_files(), 2);
    m.export_from_review();
    idle_long(&mut m);
    assert!(export.join("textures/g/a.dds").is_file(), "{}", notes(&m));
    assert!(export.join("textures/g/a_n.dds").is_file());
    assert!(!export.join("textures/g/b.dds").exists());
    assert!(m.export_scope().is_none());
}

#[test]
fn export_set_survives_a_folder_change_while_review_is_open() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["a"], &["w"]);
    let k = keys(&m, &["g/w"]);
    m.export_sets(k, "Export set g/w".into());
    assert!(m.review.is_some());
    let export2 = d.path().join("export2");
    m.set_export_folder(export2.clone());
    idle_long(&mut m);
    m.decide(
        "g/w.png",
        Answer::Alpha(engine::config::AlphaPolicy::Cutout),
    );
    idle_long(&mut m);
    m.export_from_review();
    idle_long(&mut m);
    assert!(export2.join("textures/g/w.dds").is_file(), "{}", notes(&m));
    assert!(!export2.join("textures/g/a.dds").exists());
}

#[test]
fn a_scoped_set_gone_after_the_folder_change_does_not_stop_the_others() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain(d.path(), &["x"], &["w", "v"]);
    let k = keys(&m, &["g/w", "g/v"]);
    m.export_sets(k, "Export 2 sets".into());
    assert!(m.review.is_some());
    for f in ["v.png", "v_n.png"] {
        std::fs::remove_file(d.path().join("textures/g").join(f)).unwrap();
    }
    let export2 = d.path().join("export2");
    m.set_export_folder(export2.clone());
    idle_long(&mut m);
    m.decide(
        "g/w.png",
        Answer::Alpha(engine::config::AlphaPolicy::Cutout),
    );
    idle_long(&mut m);
    m.export_from_review();
    idle_long(&mut m);
    assert!(export2.join("textures/g/w.dds").is_file(), "{}", notes(&m));
    assert!(!export2.join("textures/g/x.dds").exists());
    assert!(m.dialog.is_none(), "{:?}", m.dialog);
}

// ---- Note HS7: a scoped export with a tick checks the PBR folder ----

fn scoped_cup_export(m: &mut AppModel) {
    let cup = id_ending(m, "clutter/cup");
    let k = keys(m, &[&cup]);
    m.export_sets(k, "Export set clutter/cup".into());
    // E3: a scoped export opens its Review; Review's Export runs the same guards (`export_stopped`).
    assert!(m.review.is_some(), "a scoped export opens Review");
    m.export_from_review();
    idle_long(m);
}

#[test]
fn a_scoped_export_with_a_tick_checks_the_pbr_folder_it_writes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = also_project(d.path());
    m.set_export_folder(d.path().join("mods"));
    idle_long(&mut m);
    scoped_cup_export(&mut m);
    assert!(m.dialog.is_none(), "{:?}", m.dialog);
    let pbr = d.path().join("mods/Mod PBR");
    assert_eq!(m.also_folders()[0], pbr);
    assert!(
        pbr.join("textures/clutter/cup.dds").is_file(),
        "{}",
        notes(&m)
    );
}

/// Note HS7: a scoped export whose PBR folder is the source mod is refused, not written in place.
#[test]
fn a_scoped_export_with_a_tick_never_writes_into_the_source_mod() {
    let d = tempfile::tempdir().unwrap();
    let mut m = also_project(d.path());
    m.set_also_location(&d.path().join("mods"));
    idle_long(&mut m);
    m.set_also_settings(|c| c.names.pbr = Some("Mod".into()));
    idle_long(&mut m);
    scoped_cup_export(&mut m);
    let cup = d.path().join("mods/Mod/textures/clutter/cup.dds");
    assert!(
        !cup.exists(),
        "written into the source mod: {}",
        cup.display()
    );
    assert!(matches!(m.dialog, Some(Dialog::Error(_))), "{:?}", m.dialog);
}

// ---- Review E1 (Task 15a): with no link and no clear, Export is what it was ----

/// `textures/arch` with no link and no clear: `wall` a PBR set with a height (Parallax), `lacq` a set with both `_cnr`
/// and `_f`, a borrow chain (`leaf` slot 4 from `stone`, `stone` slot 4 from `wall`), `iron` with a texture-set block
/// whose statics are Never, and `stone` with a typed `slot5` no set writes.
fn guard_project(dir: &Path) -> AppModel {
    use engine::config::{GreenConvention, Subtype};
    use sdc_gui::model::cs_pbr::{Kind as CsKind, Statics};
    let mut m = no_albedo_pair_with(
        dir,
        &[
            ("wall_p.png", [128, 128, 128], Subtype::Height),
            ("stone.png", [120, 110, 100], Subtype::PbrAlbedo),
            ("stone_n.png", [128, 128, 255], Subtype::PbrNormal),
            ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
            ("lacq_f.png", [200, 200, 200], Subtype::PbrFuzz),
            ("iron.png", [150, 150, 160], Subtype::PbrAlbedo),
            ("iron_n.png", [128, 128, 255], Subtype::PbrNormal),
        ],
    );
    for n in ["arch/stone_n.png", "arch/iron_n.png"] {
        m.decide(n, Answer::Green(GreenConvention::Directx));
    }
    idle_long(&mut m);
    m.edit_docs("chain", None, true, |_, s| {
        s.set_borrow("arch/leaf", 4, Some("arch/stone"));
        s.set_borrow("arch/stone", 4, Some("arch/wall"));
    });
    idle_long(&mut m);
    m.add_cs_block("arch/iron", CsKind::Txst);
    m.set_cs_statics("arch/iron", Statics::Never);
    idle_long(&mut m);
    m.set_json_value(
        "arch/stone",
        "slot5",
        Some(json!(r"textures\cubemaps\shiny_e.dds")),
    );
    idle_long(&mut m);
    m
}

/// Captured on the task's base (3c919443).
const GUARD_BLOCKS: &[&str] = &["arch/lacq: _cnr and _f both use slot 7"];

/// Captured on the task's base (3c919443), `leaf`'s files under `textures\pbr\` since (Note RL): `iron` (statics Never)
/// has no entry, `lacq` (excluded) none yet.
const GUARD_JSON: &str = r#"{
  "$schema": "https://raw.githubusercontent.com/hakasapl/PGPatcher/main/schema/pbr.schema.json",
  "default": {
    "emissive": false,
    "parallax": false,
    "displacement_scale": 1.0,
    "specular_level": 0.04,
    "roughness_scale": 1.0,
    "subsurface": false
  },
  "entries": [
    {
      "match1": "arch\\leaf.dds",
      "parallax": true,
      "slot1": "textures\\arch\\leaf.dds",
      "slot2": "textures\\pbr\\arch\\leaf_n.dds",
      "slot4": "textures\\pbr\\arch\\stone_p.dds",
      "slot6": "textures\\pbr\\arch\\leaf_rmaos.dds"
    },
    {
      "match1": "arch\\stone.dds",
      "parallax": true,
      "slot4": "textures\\pbr\\arch\\stone_p.dds",
      "slot5": "textures\\cubemaps\\shiny_e.dds"
    },
    {
      "match1": "arch\\wall.dds",
      "parallax": true,
      "slot4": "textures\\pbr\\arch\\stone_p.dds"
    }
  ]
}
"#;

/// Task 15a's guard, written first and kept unchanged through the task: on a project with no link and no clear, the
/// export blocks and the written PGPatcher JSON are what the task's base gave (captured there). The `_cnr` + `_f` set
/// blocks a whole export, so the JSON is taken from a whole export with that set's group excluded.
#[test]
fn with_no_link_and_no_clear_export_blocks_and_writes_what_it_did() {
    let d = tempfile::tempdir().unwrap();
    let mut m = guard_project(d.path());
    let blocks: Vec<String> = sdc_gui::model::pbr_export::export_blocks(&m)
        .iter()
        .map(|i| i.text.clone())
        .collect();
    assert_eq!(blocks, GUARD_BLOCKS);
    group(&mut m, "Clash", &["arch/lacq"]);
    m.set_group_excluded("Clash", true).unwrap();
    idle_long(&mut m);
    assert!(
        sdc_gui::model::pbr_export::export_blocks(&m).is_empty(),
        "{:?}",
        sdc_gui::model::pbr_export::export_blocks(&m)
    );
    whole(&mut m);
    assert_eq!(pgp_text(&m), GUARD_JSON, "{}", notes(&m));
    assert_eq!(
        notes(&m)
            .lines()
            .filter(|l| l.starts_with("not in JSON"))
            .collect::<Vec<_>>(),
        ["not in JSON: arch/lacq (not exported yet)"]
    );
}

/// Ruling 3b-F12: `textures/arch` with no stored slot command anywhere. `lacq` gets `_cnr` + `_f` and `stone` turns
/// emissive on with no `_g`, after earlier exports wrote their files (`lacq_f` was a height then, `lacq_cnr` another).
fn no_command_project(dir: &Path) -> AppModel {
    use engine::config::{GreenConvention, Subtype};
    let mut m = no_albedo_pair_with(
        dir,
        &[
            ("stone.png", [120, 110, 100], Subtype::PbrAlbedo),
            ("stone_n.png", [128, 128, 255], Subtype::PbrNormal),
            ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
            ("lacq_f.png", [128, 128, 128], Subtype::Height),
        ],
    );
    m.decide("arch/stone_n.png", Answer::Green(GreenConvention::Directx));
    idle_long(&mut m);
    m
}

/// Captured with the same steps on the code before fix round 1 (06035d6c, main's rule for a set with no slot command):
/// `task-15a-fix2-f12-capture-06035d6c.log`. `leaf` and `lacq` write under `textures\pbr\` since (Note RL).
const NO_COMMAND_JSON: &str = r#"{
  "$schema": "https://raw.githubusercontent.com/hakasapl/PGPatcher/main/schema/pbr.schema.json",
  "default": {
    "emissive": false,
    "parallax": false,
    "displacement_scale": 1.0,
    "specular_level": 0.04,
    "roughness_scale": 1.0,
    "subsurface": false
  },
  "entries": [
    {
      "match1": "arch\\lacq.dds",
      "lock_normal": true,
      "lock_rmaos": true,
      "multilayer": true,
      "coat_color": [1.0, 1.0, 1.0],
      "coat_specular_level": 0.04,
      "coat_roughness": 1.0,
      "coat_strength": 1.0,
      "coat_normal": true,
      "slot1": "textures\\arch\\lacq.dds",
      "slot7": "textures\\pbr\\arch\\lacq_f.dds"
    },
    {
      "match1": "arch\\stone.dds",
      "emissive": true,
      "emissive_scale": 1.0,
      "emissive_color": [1.0, 1.0, 1.0, 1.0]
    },
    {
      "match1": "arch\\leaf.dds",
      "slot1": "textures\\arch\\leaf.dds",
      "slot2": "textures\\pbr\\arch\\leaf_n.dds",
      "slot6": "textures\\pbr\\arch\\leaf_rmaos.dds"
    },
    {
      "match1": "arch\\wall.dds"
    }
  ]
}
"#;

/// Ruling 3b-F12, the guard's variant: with no slot command anywhere, a set left out of the run is not checked. Its
/// files are on disk from an earlier export, so its entry is written as main writes it, a slot 7 clash and a feature
/// with no map included.
#[test]
fn with_no_slot_command_an_excluded_set_is_written_as_main_writes_it() {
    use engine::config::Subtype;
    let d = tempfile::tempdir().unwrap();
    let mut m = no_command_project(d.path());
    whole(&mut m);
    m.decide("arch/lacq_f.png", Answer::Subtype(Subtype::PbrFuzz));
    m.decide("arch/lacq_cnr.png", Answer::Subtype(Subtype::Height));
    idle_long(&mut m);
    whole(&mut m);
    m.decide("arch/lacq_cnr.png", Answer::Subtype(Subtype::CoatNormal));
    m.set_json_value("arch/stone", "emissive", Some(json!(true)));
    idle_long(&mut m);
    let blocks = |m: &AppModel| -> Vec<String> {
        sdc_gui::model::pbr_export::export_blocks(m)
            .iter()
            .map(|i| i.text.clone())
            .collect()
    };
    assert_eq!(
        blocks(&m),
        [
            "arch/lacq: _cnr and _f both use slot 7",
            "arch/stone: emissive is on but the set has no emissive texture (_g)"
        ],
        "premise"
    );
    group(&mut m, "Bad", &["arch/lacq", "arch/stone"]);
    m.set_group_excluded("Bad", true).unwrap();
    idle_long(&mut m);
    assert!(blocks(&m).is_empty(), "{:?}", blocks(&m));
    whole(&mut m);
    assert_eq!(pgp_text(&m), NO_COMMAND_JSON, "{}", notes(&m));
    assert!(!notes(&m).contains("not in JSON"), "{}", notes(&m));
}

// ---- Review E1 (Task 15a, R2): a resolved local link is a dependency exactly as a borrow is ----

/// `no_albedo_pair` with a PBR set `arch/stone` (an albedo and a `_p`, written under its prefix) and a `wall_p`:
/// `arch/leaf` has no height of its own.
fn lender_project(dir: &Path) -> AppModel {
    use engine::config::Subtype;
    no_albedo_pair_with(
        dir,
        &[
            ("stone.png", [120, 110, 100], Subtype::PbrAlbedo),
            ("stone_p.png", [128, 128, 128], Subtype::Height),
            ("wall_p.png", [100, 100, 100], Subtype::Height),
        ],
    )
}

/// `arch/leaf`'s slot 4 takes `arch/stone`'s height: through a borrow, or through a link to the same file.
fn leaf_takes_stone(m: &mut AppModel, by_link: bool) {
    if by_link {
        let a = MenuAction::SlotLink {
            set: "arch/leaf".into(),
            n: 4,
            item: "arch/stone_p.png".into(),
        };
        assert_eq!(m.run_menu(a), None);
    } else {
        m.edit_docs("share", None, true, |_, s| {
            s.set_borrow("arch/leaf", 4, Some("arch/stone"))
        });
    }
    idle_long(m);
}

/// Every file under `root`, as `/`-separated paths relative to it, sorted. An unreadable folder or entry fails the
/// test, naming the folder (ruling 3b-F10: a skipped one would hide a missing file).
fn files_under(root: &Path) -> Vec<String> {
    let mut out = vec![];
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        let entries = std::fs::read_dir(&d).unwrap_or_else(|e| panic!("{}: {e}", d.display()));
        for e in entries {
            let p = e.unwrap_or_else(|e| panic!("{}: {e}", d.display())).path();
            if p.is_dir() {
                todo.push(p);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy();
                out.push(rel.replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

/// What a run left: the files under the export folder, `arch/leaf`'s entry in the written JSON, and the "not in JSON"
/// notes.
fn what_the_run_left(m: &AppModel) -> (Vec<String>, Option<serde_json::Value>, Vec<String>) {
    let entry = serde_json::from_str::<serde_json::Value>(&pgp_text(m))
        .ok()
        .and_then(|j| {
            j["entries"]
                .as_array()?
                .iter()
                .find(|e| e["match1"] == r"arch\leaf.dds")
                .cloned()
        });
    let held = notes(m)
        .lines()
        .filter(|l| l.starts_with("not in JSON"))
        .map(String::from)
        .collect();
    (files_under(&m.export_root()), entry, held)
}

/// R2: Export set on the consumer alone, into a fresh folder: a borrow and a link to the same lender file end the same
/// way (the lender comes in, the same files, the same entry).
#[test]
fn a_scoped_export_treats_a_linked_lender_as_a_borrowed_one() {
    let run = |by_link: bool| {
        let d = tempfile::tempdir().unwrap();
        let mut m = lender_project(d.path());
        leaf_takes_stone(&mut m, by_link);
        let whole = m.export_files();
        m.export_sets(keys(&m, &["arch/leaf"]), "Export set arch/leaf".into());
        let n = m.export_files();
        assert!(n < whole);
        idle_long(&mut m);
        assert_eq!(m.header_answer().files, whole);
        let writes = m.review_writes();
        let dds: Vec<_> = writes
            .outputs
            .iter()
            .filter(|o| o.path.extension().is_some_and(|e| e == "dds"))
            .collect();
        assert_eq!(dds.len(), n);
        assert!(dds.iter().any(|o| o.path.ends_with("arch/stone_p.dds")));
        assert!(!dds.iter().any(|o| o.path.ends_with("arch/wall_p.dds")));
        m.export_from_review();
        assert_eq!(m.export.progress(), (0, n));
        idle_long(&mut m);
        assert_eq!(m.export.progress(), (n, n));
        assert_eq!(m.export.result.as_ref().unwrap().primary.written, n);
        what_the_run_left(&m)
    };
    let (borrowed, linked) = (run(false), run(true));
    assert!(
        borrowed.0.iter().any(|f| f.ends_with("stone_p.dds")),
        "premise: the borrow brings the lender in: {borrowed:?}"
    );
    assert!(borrowed.1.is_some(), "premise: {borrowed:?}");
    assert_eq!(linked, borrowed);
}

#[test]
fn linking_a_lender_in_open_scoped_review_refreshes_the_preview() {
    let d = tempfile::tempdir().unwrap();
    let mut m = lender_project(d.path());
    m.export_sets(keys(&m, &["arch/leaf"]), "Export set arch/leaf".into());
    idle_long(&mut m);
    let lender = |m: &AppModel| {
        m.review_writes()
            .outputs
            .iter()
            .any(|o| o.path.ends_with("arch/stone_p.dds"))
    };
    assert!(!lender(&m));
    leaf_takes_stone(&mut m, true);
    assert!(lender(&m), "the open Review omitted the linked lender");
    assert!(m.review_gate().is_ok());
}

/// R2: a lender left out of the run on purpose (an excluded group) and never exported: the entry is held with the same
/// note whether it borrows or links the lender's file.
#[test]
fn an_excluded_linked_lender_holds_the_entry_as_a_borrowed_one_does() {
    let run = |by_link: bool| {
        let d = tempfile::tempdir().unwrap();
        let mut m = lender_project(d.path());
        leaf_takes_stone(&mut m, by_link);
        group(&mut m, "Lender", &["arch/stone"]);
        m.set_group_excluded("Lender", true).unwrap();
        whole(&mut m);
        what_the_run_left(&m)
    };
    let (borrowed, linked) = (run(false), run(true));
    assert!(
        borrowed
            .2
            .contains(&"not in JSON: arch/leaf (not exported yet)".to_string()),
        "premise: {borrowed:?}"
    );
    assert!(
        linked.1.is_none(),
        "the held consumer reached disk: {linked:?}"
    );
    assert!(
        !linked.0.iter().any(|f| f.ends_with("stone_p.dds")),
        "{linked:?}"
    );
    assert_eq!(linked, borrowed);
}

fn excluded_unicode_lender(by_link: bool) {
    let d = tempfile::tempdir().unwrap();
    let mut m = lender_project(d.path());
    m.set_json_value("arch/stone", "rename", Some(json!(r"textures\İ\stone")));
    idle_long(&mut m);
    leaf_takes_stone(&mut m, by_link);
    whole(&mut m);
    let slot = what_the_run_left(&m).1.unwrap()["slot4"]
        .as_str()
        .unwrap()
        .to_owned();
    let actual = out(&m, &slot.replace('\\', "/"));
    assert!(slot.contains('İ') && actual.is_file(), "{slot}");
    group(&mut m, "Lender", &["arch/stone"]);
    m.set_group_excluded("Lender", true).unwrap();
    let folded = out(&m, &slot.to_lowercase().replace('\\', "/"));
    std::fs::create_dir_all(folded.parent().unwrap()).unwrap();
    std::fs::rename(&actual, &folded).unwrap();
    whole(&mut m);
    let (_, entry, held) = what_the_run_left(&m);
    assert!(entry.is_none(), "the combining-dot DDS admitted {entry:?}");
    assert!(held.contains(&"not in JSON: arch/leaf (not exported yet)".to_owned()));
    std::fs::rename(folded, actual).unwrap();
    whole(&mut m);
    assert_eq!(what_the_run_left(&m).1.unwrap()["slot4"], json!(slot));
}

#[test]
fn an_excluded_unicode_lenders_link_checks_the_written_path() {
    excluded_unicode_lender(true);
}

#[test]
fn an_excluded_unicode_lenders_borrow_checks_the_written_path() {
    excluded_unicode_lender(false);
}

/// R2: a borrow under a link is not in the JSON, so it is no dependency of the entry: a never-exported excluded lender
/// of that borrow holds nothing.
#[test]
fn a_borrow_under_a_link_is_no_dependency() {
    let d = tempfile::tempdir().unwrap();
    let mut m = lender_project(d.path());
    leaf_takes_stone(&mut m, false);
    let a = MenuAction::SlotLink {
        set: "arch/leaf".into(),
        n: 4,
        item: "arch/wall_p.png".into(),
    };
    assert_eq!(m.run_menu(a), None);
    group(&mut m, "Lender", &["arch/stone"]);
    m.set_group_excluded("Lender", true).unwrap();
    whole(&mut m);
    let (files, entry, held) = what_the_run_left(&m);
    assert!(!held.iter().any(|l| l.contains("arch/leaf")), "{held:?}");
    assert!(
        !files.iter().any(|f| f.ends_with("stone_p.dds")),
        "premise: the lender was left out: {files:?}"
    );
    assert!(entry.is_some(), "{}", notes(&m));
}

// ---- Task 15a fix round 1 (ruling 3b-F7): an entry left out of the run passes the run's own checks ----

/// 3b-F7: an entry left out of the run that the run's own checks would refuse (Parallax on with its height cleared) is
/// held with the "not in JSON" note naming why, and the selected sets still export.
#[test]
fn an_entry_left_out_of_the_run_is_held_when_its_own_checks_refuse_it() {
    use engine::config::Subtype;
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[("leaf_p.png", [128, 128, 128], Subtype::Height)],
    );
    m.set_json_value("arch/leaf", "parallax", Some(json!(true)));
    whole(&mut m);
    assert!(
        what_the_run_left(&m).1.is_some(),
        "premise: the entry is written while it has its height: {}",
        notes(&m)
    );
    m.set_json_value("arch/leaf", "slot4", Some(json!("")));
    group(&mut m, "Leaf", &["arch/leaf"]);
    m.set_group_excluded("Leaf", true).unwrap();
    idle_long(&mut m);
    assert!(
        sdc_gui::model::pbr_export::export_blocks(&m).is_empty(),
        "an entry outside the run blocks nothing: {:?}",
        sdc_gui::model::pbr_export::export_blocks(&m)
    );
    whole(&mut m);
    let (_, entry, held) = what_the_run_left(&m);
    assert_eq!(
        held,
        ["not in JSON: arch/leaf (parallax is on but the set has no height texture (_p))"],
        "{}",
        notes(&m)
    );
    assert!(entry.is_none(), "{entry:?}");
    assert!(
        pgp_text(&m).contains(r"arch\\wall.dds"),
        "the run's own set is written"
    );
}

/// The same entry, whatever ends the run: known before it, so no gate loses it. Catches an omission told by the finisher.
#[test]
fn a_held_entry_is_an_omission_however_the_export_ends() {
    use engine::config::Subtype;
    use engine::outcome::{FileKind, Omission};
    let break_manifest = |m: &AppModel| {
        let root = engine::discover::effective_output_root(
            m.root.as_ref().unwrap(),
            &m.output_root(),
            &[],
        );
        std::fs::create_dir_all(root.join("_sdc/manifest.jsonl")).unwrap();
    };
    let ends: [Option<fn(&AppModel)>; 3] = [
        None,
        Some(|m| m.export.running.as_ref().unwrap().cancel()),
        Some(break_manifest),
    ];
    for end in ends {
        let d = tempfile::tempdir().unwrap();
        let mut m = no_albedo_pair_with(
            d.path(),
            &[("leaf_p.png", [128, 128, 128], Subtype::Height)],
        );
        m.set_json_value("arch/leaf", "parallax", Some(json!(true)));
        m.set_json_value("arch/leaf", "slot4", Some(json!("")));
        group(&mut m, "Leaf", &["arch/leaf"]);
        m.set_group_excluded("Leaf", true).unwrap();
        m.before_export_worker = end;
        whole(&mut m);
        let why = "parallax is on but the set has no height texture (_p)";
        let held = Omission {
            failure: false,
            ..Omission::failure(FileKind::PgPatcher, "arch/leaf", why)
        };
        let entries = m.export.omissions.iter();
        let entries: Vec<_> = entries.filter(|o| o.kind == FileKind::PgPatcher).collect();
        assert_eq!(entries, [&held], "{}", notes(&m));
    }
}

/// 3b-F7 (pin): an entry's dependencies are the local files its slots name, for a clear as for a link, so a clear over
/// a borrow from a never-exported set left out of the run lets the entry in.
#[test]
fn a_clear_over_a_never_exported_borrow_lets_the_entry_in() {
    let d = tempfile::tempdir().unwrap();
    let mut m = lender_project(d.path());
    leaf_takes_stone(&mut m, false);
    m.set_json_value("arch/leaf", "slot4", Some(json!("")));
    group(&mut m, "Lender", &["arch/stone"]);
    m.set_group_excluded("Lender", true).unwrap();
    whole(&mut m);
    let (files, entry, held) = what_the_run_left(&m);
    assert!(
        !files.iter().any(|f| f.ends_with("stone_p.dds")),
        "premise: the lender was left out: {files:?}"
    );
    assert!(!held.iter().any(|l| l.contains("arch/leaf")), "{held:?}");
    assert_eq!(entry.expect("the entry is written")["slot4"], json!(""));
}

/// `g/a` borrows `g/u`'s normal to the name `g/x`'s own normal was written under, with `g/x` in the run or not.
/// Catches a claim granted on the hash alone, and a check of the sets in the run alone.
#[test]
fn a_borrowed_copy_never_lands_on_the_file_of_a_set_outside_the_run() {
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    for run in ["excluded", "set", "whole"] {
        let d = tempfile::tempdir().unwrap();
        let g = d.path().join("textures/g");
        for (name, tint) in [("a", 40), ("a_n", 140), ("x", 60), ("u", 90), ("u_n", 190)] {
            colour(&g.join(format!("{name}.png")), tint);
        }
        let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
        m.set_target(engine::config::Target::Vanilla);
        idle_long(&mut m);
        let moved = m.drop_choice("g/a_n.png", "g/x", DropChoice::Move);
        assert_eq!(moved, DropOutcome::Joined);
        whole(&mut m);
        let theirs = m.output_root().join("textures/g/a_n.dds");
        let before = stamp(&theirs);
        share(&mut m, "g/u_n.png", "g/a");
        if run == "excluded" {
            group(&mut m, "out", &["g/x"]);
            m.set_group_excluded("out", true).unwrap();
        }
        if run == "set" {
            export_sets(&mut m, &["g/a"], "Export set g/a");
        } else {
            whole(&mut m);
        }
        let kept: Vec<_> = m.export.not_written.iter().map(|r| &r.entry.path).collect();
        assert_eq!(kept, [&theirs], "{run}: {}", notes(&m));
        // A job of the run may write the same bytes again; a set outside it is not touched at all.
        let now = stamp(&theirs);
        assert!(now.0 == before.0, "{run}: {}", notes(&m));
        assert!(run == "whole" || now.1 == before.1, "{run}");
    }
}

#[test]
fn clicking_an_also_file_follows_its_source_when_the_job_key_is_reused() {
    use egui_kittest::kittest::Queryable;
    use sdc_gui::model::Selection;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_settings(|c| c.names.vanilla = Some("pbr".into()));
    idle_long(&mut m);
    whole(&mut m);
    let key = "pbr/arm/steel.dds";
    let other = "pbr/arm/iron.png";
    let src = "pbr/arm/steel.png";
    let also = m
        .export
        .rows
        .iter()
        .find(|r| r.also && r.job_key == key)
        .unwrap();
    assert_eq!(Path::new(&also.path), m.item(src).unwrap().input);
    // A later plan gave this primary job key to iron. Files still shows the last export.
    for item in &mut m.items {
        if item.key == other {
            item.job_key = key.into();
        } else if item.key == src {
            item.job_key = "renamed.dds".into();
        }
    }
    m.selection = Selection::None;
    let mut h = files_harness(m);
    let label = format!("Also: {key}");
    let count = h.query_all_by_label(key).count();
    if let Some(row) = h.query_by_label(&label) {
        row.click();
    } else {
        h.query_all_by_label(key).nth(1).unwrap().click();
    }
    h.run();
    assert_eq!(
        (count, h.state().selection.clone()),
        (1, Selection::Item(src.into()))
    );
    h.get_by_label(&label);
    h.get_by_label(key).click();
    h.run();
    assert_eq!(h.state().selection, Selection::Item(other.into()));
}

fn files_harness(m: AppModel) -> egui_kittest::Harness<'static, AppModel> {
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1600.0, 1100.0))
        .build_ui_state(
            |ui, m: &mut AppModel| {
                sdc_gui::ui::drawer::files_tab(ui, m, &mut Default::default());
            },
            m,
        );
    h.run();
    h
}

fn click_also(mut m: AppModel, path: &Path) -> AppModel {
    use egui_kittest::kittest::Queryable;
    use sdc_gui::model::export::{Row, RowState};
    m.export.rows = vec![Row {
        job_key: "Vanilla/copy.dds".into(),
        path: path.to_string_lossy().into_owned(),
        state: RowState::UpToDate,
        warnings: vec![],
        also: true,
    }];
    m.export.revision += 1;
    m.selection = sdc_gui::model::Selection::None;
    let mut h = files_harness(m);
    h.get_by_label("Also: Vanilla/copy.dds").click();
    h.run();
    h.into_state()
}

#[test]
fn an_also_click_reveals_a_collapsed_helper() {
    let d = tempfile::tempdir().unwrap();
    let key = "y_opacity.png";
    let mut m = flat_fixture(d.path(), &["x.png", key], "");
    let path = m.item(key).unwrap().input.clone();
    assert!(m.item(key).unwrap().helper.is_some());
    m.filter.hide_helpers = true;
    let m = click_also(m, &path);
    assert_eq!(m.selection, sdc_gui::model::Selection::Item(key.into()));
    assert!(!m.filter.hide_helpers);
    assert_eq!(m.nav.reveal_item.as_deref(), Some(key));
}

#[test]
fn an_also_click_prefers_a_texture_sharing_a_helpers_source() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened_plain(d.path());
    let key = "landscape/rock01_rmaos";
    let path = m.item(key).unwrap().input.clone();
    assert!(m
        .items
        .iter()
        .any(|i| i.input == path && i.helper.is_some()));
    let m = click_also(m, &path);
    assert_eq!(m.selection, sdc_gui::model::Selection::Item(key.into()));
}

#[test]
fn an_also_click_on_a_failed_recipe_with_a_helpers_key_shows_the_recipes_set() {
    use sdc_gui::model::items::{ItemKind, ItemStatus};
    let d = tempfile::tempdir().unwrap();
    let mut m = flat_fixture(d.path(), &["x.png", "y_opacity.png"], "");
    let mut failed = m.item("y_opacity.png").unwrap().clone();
    let path = failed.input.clone();
    let set = m.item("x.png").unwrap().set_key.clone().unwrap();
    assert_ne!(failed.set_key.as_ref(), Some(&set));
    failed.helper = None;
    failed.kind = ItemKind::Image;
    failed.status = ItemStatus::Failed("recipe failed".into());
    failed.set_key = Some(set.clone());
    m.items.push(failed);
    m.invalidate_views();
    let m = click_also(m, &path);
    assert_eq!(m.selection, sdc_gui::model::Selection::Set(set));
}

#[test]
fn an_also_click_on_each_face_selects_the_same_cube() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let faces = ["px", "nx", "py", "ny", "pz", "nz"].map(|face| {
        let path = root.join(format!("a/chrome_e_{face}.png"));
        colour(&path, 120);
        path
    });
    let mut m = opened_as_the_app(root, d.path().join("export"));
    assert_eq!(m.items.len(), 1);
    let cube = m.items[0].key.clone();
    for face in faces {
        m = click_also(m, &face);
        assert_eq!(
            m.selection,
            sdc_gui::model::Selection::Item(cube.clone()),
            "{face:?}"
        );
    }
}
