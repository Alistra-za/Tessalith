//! Review E1: a `slotN` path a JSON set carries is part of its view (`SetView::linked`), and the albedo check counts it.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::codes::Code;
use engine::config::{GreenConvention, Subtype};
use engine::shader::Shader;
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::pbr_export::json_entries;
use sdc_gui::model::sets::*;
use sdc_gui::model::{Answer, AppModel, Selection};
use sdc_gui::pgp::writer::document;
use sdc_gui::ui::set_editor::OUTPUTS_COUNT_NOTE;
use serde_json::{json, Value};
use std::fmt::Write as _;
use support::*;

const LEAF: &str = "arch/leaf";

pub(crate) const E: &str = "textures/e/cape";
pub(crate) const B: &str = "textures/b/cape";

fn drift_rows(m: &AppModel, set: &str) -> Vec<sdc_gui::model::bottom::Problem> {
    use sdc_gui::model::bottom::{problems, At};
    problems(m)
        .iter()
        .filter(|p| {
            matches!(&p.at, At::Set { id, .. } if id == set) && p.text.starts_with("Shares the ")
        })
        .cloned()
        .collect()
}

#[test]
fn share_drift_warns_without_changing_the_written_share() {
    use sdc_gui::model::bottom::Level;
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        dir.path(),
        &[
            (B, &["", "_n"], ""),
            (E, &[""], "[sets.borrow]\nslot2 = \"textures/b/cape\""),
        ],
    );
    let other = r"textures\pbr\b\brick_n.dds";
    let before = fresh_document(&mut m, "before");
    let path = r"textures\pbr\b\cape_n.dds";
    let output = m.export_root().join(path);
    let bytes = std::fs::read(&output).unwrap();
    m.set_json_value(B, "slot2", Some(json!(other)));
    settle(&mut m);
    let after = fresh_document(&mut m, "after");
    assert_eq!(disk_set(&after, r"b\cape.dds")["slot2"], other);
    let borrower = disk_set(&after, r"e\cape.dds");
    assert_eq!(borrower, disk_set(&before, r"e\cape.dds"));
    assert_eq!(borrower["slot2"], path);
    assert_eq!(borrowed_normal(&m)[E], B);
    assert_eq!(
        m.item("textures/b/cape_n.png")
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .output,
        output
    );
    assert_eq!(std::fs::read(output).unwrap(), bytes);
    let rows = drift_rows(&m, E);
    assert_eq!(rows.len(), 1, "a different normal in the lender's entry");
    let p = &rows[0];
    assert_eq!(p.level, Level::Warning);
    assert!(!p.question && p.mark.is_some());
    assert!(
        p.text.contains("normal")
            && p.text.contains(B)
            && p.text.contains("cape_n.dds")
            && p.text.contains("brick_n.dds"),
        "{}",
        p.text
    );
    m.mark_intended(p.mark.clone().unwrap(), true, "share");
    assert!(drift_rows(&m, E)[0].intended);
    m.set_json_value(B, "slot2", Some(json!(r"textures\pbr\c\brick_n.dds")));
    settle(&mut m);
    assert!(!drift_rows(&m, E)[0].intended);
}

const FROM_B: &str = "[sets.borrow]\nslot2 = \"textures/b/cape\"";

#[test]
fn share_drift_checks_only_the_nearest_different_entry() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        dir.path(),
        &[
            (B, &["", "_n"], "lock_normal = true"),
            (MOSS, &[""], FROM_B),
            (E, &[""], "[sets.borrow]\nslot2 = 'ARCH/MOSS'"),
        ],
    );
    let one = |m: &AppModel, id: &str, answer: &str| {
        let rows = drift_rows(m, E);
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0].text.contains(id) && rows[0].text.contains(answer),
            "{}",
            rows[0].text
        );
        assert!(!rows[0].question);
    };
    one(&m, B, "keeps the mesh's original texture");
    m.set_json_value(MOSS, "slot2", Some(json!("")));
    settle(&mut m);
    one(&m, MOSS, "no texture");
    assert!(drift_rows(&m, MOSS).is_empty());
    let same = entry(&m, E)["slot2"]
        .as_str()
        .unwrap()
        .strip_prefix("textures\\")
        .unwrap()
        .to_ascii_uppercase();
    // A typed path follows its source and loses its spelling. Keep the literal from a hand-edited project.
    m.edit_docs("Same path", None, false, |_, s| {
        s.set_slot(MOSS, 2, Some(&same), None)
    });
    settle(&mut m);
    assert_eq!(entry(&m, MOSS)["slot2"], same);
    one(&m, B, "keeps the mesh's original texture");
    m.edit_docs("Same path under lock", None, false, |_, s| {
        s.set_slot(B, 2, Some(&same), None)
    });
    settle(&mut m);
    assert_eq!(entry(&m, B)["slot2"], same);
    assert!(
        drift_rows(&m, E).is_empty(),
        "an explicit equal path wins over the lock"
    );
}

#[test]
fn share_drift_needs_two_entries_in_the_run_and_no_borrower_command() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    use sdc_gui::model::set_groups::GroupTarget;
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        dir.path(),
        &[(B, &["", "_n"], "slot2 = ''"), (E, &[""], FROM_B)],
    );
    let check = |m: &mut AppModel, count| {
        settle(m);
        assert_eq!(drift_rows(m, E).len(), count);
    };
    check(&mut m, 1);
    for value in ["", r"textures\other.dds"] {
        m.set_json_value(E, "slot2", Some(json!(value)));
        check(&mut m, 0);
    }
    m.set_json_value(E, "slot2", None);
    m.set_pgp_lock(E, 2, true).unwrap();
    check(&mut m, 0);
    m.set_pgp_lock(E, 2, false).unwrap();
    for (id, group) in [(B, "Lender"), (E, "Borrower")] {
        m.add_cs_block(id, Kind::Txst);
        m.set_cs_statics(id, Statics::Never);
        check(&mut m, 0);
        m.set_cs_statics(id, Statics::Always);
        check(&mut m, 1);
        m.move_to_group(&[id.into()], GroupTarget::New(group.into()))
            .unwrap();
        m.set_group_excluded(group, true).unwrap();
        check(&mut m, 0);
        m.set_group_excluded(group, false).unwrap();
        check(&mut m, 1);
    }
    m.set_target(engine::config::Target::Vanilla);
    check(&mut m, 0);
}

#[test]
fn share_drift_skips_a_missing_share_or_broken_link() {
    let broken = "slot2 = 'gone.dds'\n[sets.slot_links]\n\
                  slot2 = { file = 'gone.png', path = 'gone.dds' }";
    for (tails, settings) in [(&[""][..], "slot2 = 'gone.dds'"), (&["", "_n"][..], broken)] {
        let dir = tempfile::tempdir().unwrap();
        let m = cape_project(dir.path(), &[(B, tails, settings), (E, &[""], FROM_B)]);
        if tails.len() == 1 {
            assert!(!borrowed_normal(&m).contains_key(E));
        } else {
            assert!(cape_view(&m, B).linked[&2].broken.is_some());
            assert_eq!(borrowed_normal(&m)[E], B);
        }
        assert!(drift_rows(&m, E).is_empty());
    }
}

#[test]
fn share_drift_excludes_a_record_fill() {
    let dir = tempfile::tempdir().unwrap();
    let lender = "slot2 = ''\n[sets.txst]\nplugin = 'a.esp'\nformid = '1'\nedid = 'B'\n\
                  slot2 = 'textures/b/cape_n.dds'";
    let borrower = "[sets.txst]\nplugin = 'a.esp'\nformid = '2'\nedid = 'E'\n\
                    slot2 = 'textures/b/cape_n.dds'";
    let m = cape_project(dir.path(), &[(B, &["_n"], lender), (E, &["_p"], borrower)]);
    assert_eq!(cape_view(&m, E).filled[&2], B);
    assert_eq!(entry(&m, B)["slot2"], "");
    assert!(entry(&m, E)["slot2"].is_string());
    assert!(drift_rows(&m, E).is_empty());
}

#[test]
fn share_drift_go_to_set_opens_the_lender() {
    use sdc_gui::model::bottom::ProblemsFilter;
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        dir.path(),
        &[(B, &["", "_n"], "slot2 = ''"), (E, &["", "_rmaos"], FROM_B)],
    );
    let borrower = cape_view(&m, E);
    m.select_set(&borrower.key);
    m.open_problems(Some(ProblemsFilter::Set(borrower.key)));
    let mut h = harness(m);
    h.run_steps(4);
    h.get_by_label(&format!("Go to {B}")).click();
    h.run_steps(6);
    assert_eq!(h.state().resolved_selection().view().unwrap().id, B);
}

#[test]
fn share_drift_does_not_ask_or_stop_sdc_export() {
    let pair = crate::export_parity::Pair::new(|dir| {
        let m = cape_project(dir, &[(B, &["", "_n"], "slot2 = ''"), (E, &[""], FROM_B)]);
        assert_eq!(drift_rows(&m, E).len(), 1);
        m
    });
    let result = pair.export(&["-o", "out"]);
    assert!(result.questions.is_empty(), "{:?}", result.questions);
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert!(pair.out("h").join("textures/pbr/b/cape_n.dds").is_file());
}

#[test]
fn share_drift_only_offers_the_map_the_owner_can_lend() {
    use sdc_gui::model::bottom::Fix;
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        dir.path(),
        &[
            (A, &["", "_f", "_cnr", "_sk", "_g"], ""),
            (B, &["", "_cnr", "_sk"], ""),
            (
                E,
                &[""],
                "[sets.borrow]\nslot7 = 'textures/b/cape'\nslot3 = 'textures/b/cape'",
            ),
        ],
    );
    for (key, tail, st) in [
        (A, "g", Subtype::PbrEmissive),
        (B, "sk", Subtype::SkinSk),
        (A, "sk", Subtype::SkinSk),
    ] {
        m.decide(&format!("{key}_{tail}.png"), Answer::Subtype(st));
    }
    settle(&mut m);
    for (tail, offer) in [("f", false), ("cnr", true)] {
        let path = member_game_path(&m, &format!("{A}_{tail}.png")).unwrap();
        m.set_slot_command(B, 7, SlotCommand::Path(path)).unwrap();
        settle(&mut m);
        let rows = drift_rows(&m, E);
        assert_eq!(rows.len(), 1);
        assert_eq!(matches!(rows[0].fix, Some(Fix::ShareInstead { .. })), offer);
    }
    let skin = member_game_path(&m, &format!("{A}_sk.png")).unwrap();
    m.set_slot_command(B, 3, SlotCommand::Path(skin)).unwrap();
    settle(&mut m);
    let rows = drift_rows(&m, E);
    assert_eq!(rows.len(), 2);
    let row = rows.iter().find(|r| r.text.contains("_sk.dds")).unwrap();
    assert!(
        matches!(row.fix, Some(Fix::GoToLender(..))),
        "slot 3 lends the emissive first"
    );
}

#[test]
fn share_drift_button_changes_the_bake_and_alpha_in_one_step_or_explains_a_refusal() {
    use sdc_gui::model::bottom::ProblemsFilter;
    let dir = tempfile::tempdir().unwrap();
    let pbr = dir.path().join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    for name in ["brick", "wall"] {
        for suffix in ["", "_rmaos"] {
            image::RgbImage::from_pixel(64, 64, image::Rgb([64, 128, 192]))
                .save(pbr.join(format!("{name}{suffix}.png")))
                .unwrap();
        }
    }
    crate::normal_alpha::bumpy_n(&pbr.join("brick_n.png"));
    let mut m = crate::normal_alpha::two_sets(dir.path());
    let (wall, iron, brick, steel) = ("pbr/wall", "pbr/iron", "pbr/brick", "armor/steel");
    let (old, new) = ("pbr/iron_n.png", "pbr/brick_n.png");
    m.edit_docs("Share", None, true, |_, s| {
        s.set_borrow(wall, 2, Some(iron));
        s.set_borrow(steel, 2, Some(wall));
    });
    settle(&mut m);
    let path = member_game_path(&m, new).unwrap();
    m.set_slot_command(iron, 2, SlotCommand::Path(path.clone()))
        .unwrap();
    settle(&mut m);
    let docs = |m: &AppModel| {
        (
            m.project.as_ref().unwrap().text(),
            m.sets_doc.as_ref().unwrap().text(),
        )
    };
    let before = docs(&m);
    assert_eq!(m.sets_doc.as_ref().unwrap().auto_data(), [old]);
    let steps = m.history.undo.len();
    m.open_problems(Some(ProblemsFilter::Set(cape_view(&m, wall).key)));
    let mut h = harness(m);
    let button = "Share brick_n.dds instead for slot 2 of pbr/wall";
    h.run_steps(4);
    h.get_by_label(button).click();
    h.step();
    let m = h.state_mut();
    settle(m);
    assert_eq!(m.history.undo.len(), steps + 1);
    assert_eq!(entry(m, wall)["slot2"], path);
    for id in [wall, steel] {
        assert_eq!(m.request().unwrap().borrowed_normal[id], brick);
    }
    assert_eq!(m.sets_doc.as_ref().unwrap().auto_data(), [new]);
    assert_eq!(
        m.project.as_ref().unwrap().file_value(new, "alpha.policy"),
        Some(json!("data"))
    );
    assert_eq!(
        m.project.as_ref().unwrap().file_value(old, "alpha.policy"),
        None
    );
    assert!(drift_rows(m, wall).is_empty());
    m.undo();
    settle(m);
    assert_eq!(docs(m), before);
    m.set_slot_lock(wall, 2, true).unwrap();
    settle(m);
    let pinned = docs(m);
    h.run_steps(4);
    h.get_by_label(button).click();
    h.run_steps(3);
    h.get_by_label("Can't do that");
    assert!(
        h.state().status_line.contains("locked"),
        "{}",
        h.state().status_line
    );
    assert_eq!(docs(h.state()), pinned);
}

#[test]
fn shared_roughness_shows_why_it_skipped_the_bake() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        dir.path(),
        &[
            (B, &["", "_n", "_roughness"], ""),
            (E, &["", "_n"], "[sets.borrow]\nslot6 = \"textures/b/cape\""),
        ],
    );
    let reason = |m: &AppModel| {
        sdc_gui::model::bottom::problems(m)
            .iter()
            .find(|p| {
                p.code == Some(Code::SetSharedRoughnessNormal)
                    && p.at == sdc_gui::model::bottom::At::Texture("textures/b/cape_rmaos".into())
            })
            .map(|p| p.shown().into_owned())
    };
    let row = reason(&m).expect("the producer has a Problems row");
    assert!(
        row.contains("roughness") && row.contains("different normal"),
        "{row}"
    );
    m.edit_docs("Use the same normal", None, true, |_, s| {
        s.set_borrow(E, 2, Some(B))
    });
    settle(&mut m);
    let baked = |m: &AppModel| {
        m.item("textures/b/cape_rmaos")
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .bake
            .is_some()
    };
    assert!(baked(&m));
    assert!(reason(&m).is_none());
    m.set_json_value(E, "slot2", Some(json!(r"textures\external\other_n.dds")));
    settle(&mut m);
    assert!(!baked(&m), "an external normal overrides the saved borrow");
    assert!(reason(&m).unwrap().contains("no verified normal map"));
    m.undo();
    settle(&mut m);
    assert!(baked(&m) && reason(&m).is_none());
    m.redo();
    settle(&mut m);
    assert!(!baked(&m) && reason(&m).unwrap().contains("no verified normal map"));
    m.set_slot_command(E, 2, SlotCommand::RemoveSlotKey)
        .unwrap();
    settle(&mut m);
    assert!(baked(&m));
    m.set_slot_command(E, 2, SlotCommand::Path(r"textures\other_n.dds".into()))
        .unwrap();
    settle(&mut m);
    assert!(!baked(&m) && reason(&m).unwrap().contains("no verified normal map"));
    m.set_json_values(
        E,
        vec![
            ("slot2".into(), None),
            ("specular_level".into(), Some(json!(0.06))),
        ],
    );
    settle(&mut m);
    assert!(baked(&m) && reason(&m).is_none());
}

#[test]
fn slot6_json_links_and_clears_preserve_bake_membership() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        dir.path(),
        &[
            (B, &["", "_n", "_roughness"], ""),
            (E, &["", "_n"], "[sets.borrow]\nslot6 = \"textures/b/cape\""),
        ],
    );
    let baked = |m: &AppModel| {
        m.item("textures/b/cape_rmaos")
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .bake
            .is_some()
    };
    assert!(!baked(&m), "the borrower has its own normal");
    for path in [r"textures\external\roughness.dds", ""] {
        m.set_json_value(E, "slot6", Some(json!(path)));
        settle(&mut m);
        assert!(
            !baked(&m),
            "the slot-6 borrow still counts with JSON path {path:?}"
        );
        let groups = m.request().unwrap().shared_roughness_groups;
        assert_eq!(groups.len(), 1);
        assert!(groups[0].users.contains_key(E));
    }
    m.edit_docs("Remove roughness borrow", None, true, |_, s| {
        s.set_borrow(E, 6, None)
    });
    settle(&mut m);
    assert!(baked(&m), "the producer has a private roughness map");
    m.set_json_value(E, "slot6", Some(json!(r"textures\pbr\b\cape_rmaos.dds")));
    settle(&mut m);
    assert_eq!(cape_view(&m, E).linked[&6].from.as_deref(), Some(B));
    assert!(baked(&m), "a JSON link alone does not share the bake");
    assert!(m.request().unwrap().shared_roughness_groups.is_empty());
}

#[test]
fn the_borrowed_slot_warning_follows_edits() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_packs(d.path(), true, false);
    let check = |m: &mut AppModel, n| {
        settle(m);
        assert_eq!(unused_rows(m).len(), n);
    };
    check(&mut m, 0);
    m.edit_docs("Borrow slot 6", None, true, |_, s| {
        s.set_borrow(E, 6, Some(B))
    });
    check(&mut m, 1);
    m.undo();
    check(&mut m, 0);
    m.redo();
    check(&mut m, 1);
    m.edit_docs("Remove share", None, true, |_, s| s.remove_share(E, AO));
    check(&mut m, 0);
    m.undo();
    check(&mut m, 1);
}
pub(crate) const A: &str = "textures/a/cape";
pub(crate) const AO: &str = "textures/a/cape_ao.png";

pub(crate) fn normal_borrow(dir: &std::path::Path) -> AppModel {
    let mut m = crate::sets_model::rock02_opened(dir, false, true);
    m.edit_docs("Borrow normal", None, true, |_, s| {
        s.set_borrow("landscape/rock01", 2, Some("landscape/rock02"));
    });
    settle(&mut m);
    m
}

#[test]
fn a_borrowed_slot_over_an_own_normal_warns() {
    let dir = tempfile::tempdir().unwrap();
    let m = normal_borrow(dir.path());
    let rows = unused_rows(&m);
    assert_eq!(rows.len(), 1, "one row for the displaced normal");
    for text in ["Slot 2", "landscape/rock02", "rock01_normal.png"] {
        assert!(rows[0].shown().contains(text), "{}", rows[0].shown());
    }
}

#[test]
fn a_borrowed_height_over_an_own_height_pack_warns() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        dir.path(),
        &[
            (B, &["", "_p"], ""),
            (
                E,
                &["", "_height"],
                "slot4 = false\n[sets.borrow]\nslot4 = \"textures/b/cape\"",
            ),
        ],
    );
    let p = m.item("textures/e/cape_p").expect("packed height");
    assert_eq!(p.status, sdc_gui::model::items::ItemStatus::Ready);
    let path = p.job.as_ref().unwrap().output.clone();
    let rows = unused_rows(&m);
    assert_eq!(rows.len(), 1, "one row for the displaced height");
    assert!(rows[0].shown().contains("Slot 4"));
    let doc = fresh_document(&mut m, "height");
    assert_eq!(
        disk_set(&doc, r"e\cape.dds")["slot4"],
        json!(r"textures\pbr\b\cape_p.dds")
    );
    assert!(path.is_file());
    assert_eq!(cape_view(&m, E).settings.get("slot4"), Some(&json!(false)));
}

#[test]
fn two_own_normals_under_one_borrow_name_one_file() {
    let dir = tempfile::tempdir().unwrap();
    let m = cape_project(
        dir.path(),
        &[
            (B, &["", "_n"], ""),
            ("textures/e/silk", &["_n"], ""),
            (
                E,
                &["", "_n"],
                "add = [\"textures/e/silk_n.png\"]\n[sets.borrow]\nslot2 = \"textures/b/cape\"",
            ),
        ],
    );
    let rows = unused_rows(&m);
    assert_eq!(rows.len(), 1, "one row for both displaced normals");
    assert!(
        rows[0].shown().contains("cape_n.dds"),
        "{}",
        rows[0].shown()
    );
    assert!(rows[0].shown().contains("and 1 more"));
    assert!(!rows[0].shown().contains("silk_n.dds"));
    assert!(rows[0].detail.as_deref().unwrap().contains("silk_n.dds"));
}

pub(crate) fn settle(m: &mut AppModel) {
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
}

pub(crate) fn cape_project(dir: &std::path::Path, sets: &[(&str, &[&str], &str)]) -> AppModel {
    let mut doc = String::new();
    let mut decisions = Vec::new();
    for &(id, tails, settings) in sets {
        let _ = write!(
            doc,
            "[[sets]]\nid = \"{id}\"\nshader = \"pbr\"\n{settings}\n"
        );
        for tail in tails {
            let key = format!("{id}{tail}.png");
            let path = dir.join(&key);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let normal = matches!(*tail, "_n" | "_normal");
            image::RgbImage::from_fn(64, 64, |x, _| {
                image::Rgb(if normal {
                    [128, 128, 255]
                } else {
                    [(4 * x) as u8; 3]
                })
            })
            .save(path)
            .unwrap();
            let subtype = match *tail {
                "" => Subtype::PbrAlbedo,
                "_n" | "_normal" => Subtype::PbrNormal,
                "_p" => Subtype::Height,
                "_cnr" => Subtype::CoatNormal,
                "_f" => Subtype::PbrFuzz,
                "_rmaos" => Subtype::Rmaos,
                _ => continue,
            };
            decisions.push((key, subtype));
        }
    }
    std::fs::write(dir.join("sdc-project.toml"), doc).unwrap();
    let mut m = opened_as_the_app(dir.to_owned(), dir.join("export"));
    for (key, subtype) in decisions {
        m.decide(&key, Answer::Subtype(subtype));
        if subtype == Subtype::PbrNormal {
            m.decide(&key, Answer::Green(GreenConvention::Directx));
        }
    }
    settle(&mut m);
    m
}

pub(crate) fn cape_packs(dir: &std::path::Path, share: bool, borrow: bool) -> AppModel {
    let mut settings = String::new();
    if share {
        let _ = writeln!(settings, "share = [\"{AO}\"]");
    }
    let _ = write!(settings, "[sets.borrow]\nslot2 = \"{B}\"\n");
    if borrow {
        let _ = writeln!(settings, "slot6 = \"{B}\"");
    }
    cape_project(
        dir,
        &[
            (A, &["", "_n", "_roughness", "_ao"], ""),
            (B, &["", "_n", "_roughness"], ""),
            (E, &[""], &settings),
        ],
    )
}

pub(crate) fn unused_rows(m: &AppModel) -> Vec<sdc_gui::model::bottom::Problem> {
    sdc_gui::model::bottom::problems(m)
        .iter()
        .filter(|p| p.code == Some(Code::SetSlotBorrowedUnused))
        .cloned()
        .collect()
}

pub(crate) fn cape_view(m: &AppModel, id: &str) -> SetView {
    views(m).iter().find(|v| v.id == id).unwrap().clone()
}

#[test]
fn borrowing_from_a_hidden_pack_owner_lends_the_resolved_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_packs(dir.path(), true, true);
    m.edit_docs("Borrow through e", None, true, |_, s| {
        s.set_borrow(A, 6, Some(E))
    });
    settle(&mut m);
    let a = cape_view(&m, A);
    assert!(
        matches!(&a.slots[&SlotKind::Rmaos], SlotFill::Borrowed { from, item }
        if from == B && item == "textures/b/cape_rmaos")
    );
    assert!(unused_rows(&m)
        .iter()
        .any(|r| matches!(&r.at, sdc_gui::model::bottom::At::Set { id, .. } if id == A)));
    let doc = fresh_document(&mut m, "lender");
    let slot = disk_set(&doc, r"a\cape.dds")["slot6"].as_str().unwrap();
    let output = &m
        .item("textures/b/cape_rmaos")
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .output;
    assert_eq!(m.export_root().join(slot), *output);
    assert!(output.is_file());
}

/// Notes PA4, PY7: the packed output of E comes from A's shared AO and has a name of its own, so a size on A's row is A's
/// alone.
#[test]
fn a_size_on_one_pack_leaves_the_one_that_shares_its_map() {
    use engine::config::ResizeMode;
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_packs(dir.path(), true, true);
    let [pack, other] = [A, E].map(|id| format!("{id}_rmaos"));
    let p = m.project.as_mut().unwrap();
    p.set_exact_file_value(&other, "resize", &json!("half"));
    for k in [&pack, &other] {
        p.set_exact_file_value(k, "resize_floor", &json!(8));
    }
    m.replan();
    settle(&mut m);
    m.set_own_size(&pack, ResizeMode::Quarter);
    settle(&mut m);
    assert!(m.row_owns(&pack).resize && m.row_owns(&other).resize);
    let outputs = [&pack, &other].map(|k| m.item(k).unwrap().job.as_ref().unwrap().output.clone());
    assert_ne!(outputs[0], outputs[1]);
    fresh_document(&mut m, "cape");
    for (o, want) in outputs.iter().zip([16, 32]) {
        let dds = engine::dds::read_dds(&std::fs::read(o).unwrap()).unwrap();
        assert_eq!((dds.width, dds.height), (want, want), "{o:?}");
    }
    let set = cape_view(&m, A).key;
    m.select_set(&set);
    let mut h = harness(m);
    h.run_steps(4);
    let size = h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "RMAOS size");
    assert!(!size.accesskit_node().is_disabled());
}

/// Note PY7: two sets that hold each other's roughness, and a borrower planned before both. Every slot 6 in the JSON names
/// the DDS written for the set it reads, from the map that set holds. The borrower's prefix `a` is the lender's too, as for
/// any earlier borrower. `e` needs no slot 6: its file is beside its diffuse, where PGPatcher looks.
#[test]
fn the_json_names_the_packed_files_of_sets_that_swap_a_map() {
    let dir = tempfile::tempdir().unwrap();
    let add = |id: &str| format!("add = [\"{id}_roughness.png\"]");
    let mut m = cape_project(
        dir.path(),
        &[
            (A, &[""], &format!("[sets.borrow]\nslot6 = \"{B}\"")),
            (B, &["", "_roughness"], &add(E)),
            (E, &["", "_roughness"], &add(B)),
        ],
    );
    let doc = fresh_document(&mut m, "cape");
    for (set, prefix, of, source) in [("a", "a", B, E), ("b", "a", B, E), ("e", "e", E, B)] {
        let entry = disk_set(&doc, &format!(r"{set}\cape.dds"));
        let slot6 = format!(r"textures\pbr\{prefix}\cape_rmaos.dds");
        let named = (set != "e").then(|| json!(slot6));
        assert_eq!(entry.get("slot6"), named.as_ref(), "{set}: {entry}");
        let i = m.item(&format!("{of}_rmaos")).unwrap();
        let job = i.job.as_ref().unwrap();
        let at = slot6.replace('\\', "/");
        assert!(job.output.ends_with(&at), "{set}: {:?}", job.output);
        assert!(job.output.is_file(), "{:?}", job.output);
        let from = format!("{source}_roughness.png");
        assert!(job.input.ends_with(&from), "{set}: {:?}", job.input);
    }
}

/// `B` packs a map of another set whose key a set `S` keeps, so its packed file is refused (Note PY7).
pub(crate) fn refused_pack(dir: &std::path::Path) -> AppModel {
    const S: &str = "textures/s/cape";
    let toml = "[inputs.\"textures/s/other.png\"]\nas = \"textures/b/cape.png\"\n";
    std::fs::write(dir.join("sdc.toml"), toml).unwrap();
    cape_project(
        dir,
        &[
            (S, &["", "_n", "_roughness"], ""),
            ("textures/s/other", &["", "_n"], ""),
            ("textures/s/stone", &["_roughness"], ""),
            (B, &[], "add = [\"textures/s/stone_roughness.png\"]"),
        ],
    )
}

/// Note PY7: a set whose packed file is refused has no entry in the JSON, like any set with a failed file, and nor has one
/// that borrows it, also where the first map is shared in and an earlier DDS lies where the entry would look. The set that
/// keeps the key has its entry.
#[test]
fn a_set_with_a_refused_pack_is_not_in_the_json() {
    const S: &str = "textures/s/cape";
    const MAP: &str = "textures/s/stone_roughness.png";
    for shared in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let toml = "[inputs.\"textures/s/other.png\"]\nas = \"textures/b/cape.png\"\n";
        std::fs::write(dir.path().join("sdc.toml"), toml).unwrap();
        let key = if shared { "share" } else { "add" };
        let mut m = cape_project(
            dir.path(),
            &[
                (S, &["", "_n", "_roughness"], ""),
                ("textures/s/other", &["", "_n"], ""),
                ("textures/s/stone", &["_roughness"], ""),
                (B, &[], &format!("{key} = [\"{MAP}\"]")),
                (E, &["", "_n"], &format!("[sets.borrow]\nslot6 = \"{B}\"")),
            ],
        );
        let clash = |i: &&sdc_gui::model::items::TextureItem| matches!(&i.status, sdc_gui::model::items::ItemStatus::Error(c) if *c == [Code::InDuplicate]);
        let set = cape_view(&m, B).key;
        let refused = m.items.iter().find(clash).expect("premise: refused");
        assert_eq!(refused.set_key.as_ref(), Some(&set), "{shared}");
        let old = dir.path().join("export/textures/pbr/b/cape_rmaos.dds");
        for f in [&old, &refused.job.as_ref().unwrap().output.clone()] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b"earlier").unwrap();
        }
        let doc = fresh_document(&mut m, "cape");
        disk_set(&doc, r"s\cape.dds");
        for (set, text) in [(B, r"b\\cape"), (E, r"e\\cape")] {
            assert!(!doc.to_string().contains(text), "{shared}: {doc}");
            let left = m.export.omissions.iter().find(|o| o.set == set);
            assert!(left.expect("the set left out").failure, "{shared} {set}");
        }
    }
}

/// Note PY7: two packed files of one set, refused with the same first map: each has its Problems row, and a set that borrows
/// the second has no entry in the JSON.
#[test]
fn each_refused_pack_of_a_set_counts() {
    const S: &str = "textures/s/cape";
    const MAP: &str = "textures/s/stone_roughness.png";
    for key in ["add", "share"] {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!(
            "[inputs.\"textures/s/other.png\"]\nas = \"textures/b/cape.png\"\n[files.\"{MAP}\"]\nhelper.fills = [\"rmaos.r\", \"p.r\"]\n"
        );
        std::fs::write(dir.path().join("sdc.toml"), toml).unwrap();
        let mut m = cape_project(
            dir.path(),
            &[
                (S, &["", "_n", "_roughness", "_height"], ""),
                ("textures/s/other", &["", "_n"], ""),
                ("textures/s/stone", &["_roughness"], ""),
                (B, &[], &format!("{key} = [\"{MAP}\"]")),
                (E, &["", "_n"], &format!("[sets.borrow]\nslot4 = \"{B}\"")),
            ],
        );
        let doc = fresh_document(&mut m, "cape");
        disk_set(&doc, r"s\cape.dds");
        assert!(!doc.to_string().contains(r"e\\cape"), "{key}: {doc}");
        let left = m.export.omissions.iter().find(|o| o.set == E);
        assert!(left.expect("the borrower left out").failure, "{key}");
        let rows = sdc_gui::model::bottom::problems(&m);
        for file in ["cape_rmaos.dds", "cape_p.dds"] {
            let said = |p: &&sdc_gui::model::bottom::Problem| {
                let text = p.shown();
                text.contains("Failed:") && text.contains(&format!("textures/pbr/s/{file}"))
            };
            assert_eq!(
                rows.iter().filter(said).count(),
                1,
                "{key} {file}: {rows:?}"
            );
        }
    }
}

/// Note PY7: a PBR set whose map was moved in. A `rename` moves its file and not its key, and clearing it brings the name
/// back; a slot 6 written by hand stays as written.
#[test]
fn a_rename_and_a_literal_slot_6_act_on_a_moved_in_map() {
    let dir = tempfile::tempdir().unwrap();
    let add = format!("add = [\"{E}_roughness.png\"]");
    let sets: [(&str, &[&str], &str); 2] = [(B, &[""], &add), (E, &["", "_roughness"], "")];
    let mut m = cape_project(dir.path(), &sets);
    let at = |m: &AppModel, file: &str| {
        let job = m.item("textures/b/cape_rmaos").and_then(|i| i.job.clone());
        let output = job.unwrap().output;
        assert!(
            output.ends_with(format!("textures/pbr/b/{file}")),
            "{output:?}"
        );
    };
    at(&m, "cape_rmaos.dds");
    m.set_json_value(B, "rename", Some(json!("wall")));
    settle(&mut m);
    at(&m, "wall_rmaos.dds");
    m.set_json_value(B, "rename", None);
    settle(&mut m);
    at(&m, "cape_rmaos.dds");
    let literal = r"textures\x\other_rfaos.dds";
    m.set_json_value(B, "slot6", Some(json!(literal)));
    settle(&mut m);
    let doc = fresh_document(&mut m, "literal");
    assert_eq!(disk_set(&doc, r"b\cape.dds")["slot6"], json!(literal));
}

/// Note PY7: where `[inputs]` reads the diffuse as another file, the settled plan has the diffuse and the packed file under
/// that one name.
#[test]
fn an_aliased_diffuse_and_its_packed_file_go_together() {
    let dir = tempfile::tempdir().unwrap();
    let add = format!("add = [\"{B}.png\"]");
    let mut m = cape_project(dir.path(), &[(B, &["", "_roughness"], &add)]);
    m.edit_docs("alias", None, true, |p, _| {
        p.set_read_as("textures/b/cape.png", Some("textures/b/stone.png"))
    });
    settle(&mut m);
    for (key, file) in [
        ("textures/b/cape.png", "stone.dds"),
        ("textures/b/stone_rmaos", "stone_rmaos.dds"),
    ] {
        let i = m.item(key).unwrap_or_else(|| panic!("no {key}"));
        let output = &i.job.as_ref().unwrap().output;
        assert!(
            output.ends_with(format!("textures/pbr/b/{file}")),
            "{output:?}"
        );
    }
}

#[test]
fn a_borrowed_warning_targets_its_slot_when_the_fill_is_absent() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_packs(dir.path(), true, true);
    let warning = borrowed_unused(&m)[&cape_view(&m, E).key][0].clone();
    m.edit_docs("Remove borrow and share", None, true, |_, s| {
        s.set_borrow(E, 6, None);
        s.remove_share(E, AO);
    });
    settle(&mut m);
    assert!(!cape_view(&m, E).slots.contains_key(&SlotKind::Rmaos));
    inject_view_warnings(&mut m, E, vec![warning]);
    assert_eq!(
        unused_rows(&m)[0].target,
        Some(sdc_gui::model::nav::SlotTarget::Slot(SlotKind::Rmaos))
    );
}

#[test]
fn a_borrowed_slot_over_an_own_pack_warns() {
    use sdc_gui::model::{
        bottom::{set_ready, At, Level},
        items::ItemKind,
        nav::SlotTarget,
    };
    let baseline = tempfile::tempdir().unwrap();
    let base = cape_packs(baseline.path(), false, true);
    assert!(set_ready(&base, &cape_view(&base, E)));
    assert!(unused_rows(&base).is_empty());
    let dir = tempfile::tempdir().unwrap();
    let mut m = cape_packs(dir.path(), true, true);
    let e = cape_view(&m, E);
    for id in [A, B] {
        assert!(cape_view(&m, id).members.contains(&format!("{id}_rmaos")));
        assert_eq!(
            set_ready(&base, &cape_view(&base, id)),
            set_ready(&m, &cape_view(&m, id))
        );
    }
    assert!(
        matches!(e.slots.get(&SlotKind::Rmaos), Some(SlotFill::Borrowed { from, item }) if from == B && item == "textures/b/cape_rmaos")
    );
    let packed = |k: &&String| m.item(k).is_some_and(|i| i.kind == ItemKind::Packed);
    let own: Vec<_> = e.members.iter().filter(packed).collect();
    assert_eq!(own, [&format!("{E}_rmaos")], "its own pack is on its card");
    let rows = unused_rows(&m);
    assert_eq!(rows.len(), 1, "one row for the displaced pack");
    let row = &rows[0];
    assert_eq!(
        row.at,
        At::Set {
            key: e.key.clone(),
            id: E.into()
        }
    );
    assert_eq!(row.level, Level::Warning);
    assert_eq!(
        sdc_gui::model::code_text::row_class(Code::SetSlotBorrowedUnused),
        sdc_gui::model::code_text::RowClass::Problem
    );
    assert!(row.in_worklist());
    assert_eq!((&row.fix, &row.second_fix), (&None, &None));
    assert_eq!(row.target, Some(SlotTarget::Slot(SlotKind::Rmaos)));
    for part in ["Slot 6", B, "cape_rmaos.dds", AO, "shares"] {
        assert!(row.shown().contains(part), "{}", row.shown());
    }
    assert!(row
        .detail
        .as_deref()
        .unwrap()
        .contains("mark this row as intended"));
    assert!(!set_ready(&m, &e));
    assert!(sdc_gui::model::bottom::cached_set_reasons(&m, &e).iter().any(|reason|
        matches!(&reason.go, sdc_gui::model::bottom::ReasonGo::Row(p) if p.as_ref() == row)));
    let own: Vec<_> = m.producers[&e.key]
        .iter()
        .filter(|p| p.kind == Some(SlotKind::Rmaos))
        .collect();
    assert_eq!(own.len(), 1);
    assert!(own[0].ready);
    assert_eq!(own[0].sources, [AO]);
    let output = own[0].output.clone();
    let doc = fresh_document(&mut m, "cape");
    assert_eq!(
        disk_set(&doc, r"e\cape.dds")["slot6"],
        json!(r"textures\pbr\b\cape_rmaos.dds")
    );
    assert!(output.is_file(), "{output:?}");
    let owner = "textures/a/linen";
    m.rename_set(A, owner).unwrap();
    settle(&mut m);
    let rows = unused_rows(&m);
    assert_eq!(rows.len(), 1);
    let cause = format!("{AO}, which this set shares from {owner}");
    assert!(rows[0].shown().contains(&cause), "{}", rows[0].shown());
    let mut h = harness(m);
    h.run_steps(4);
    let badges: Vec<_> = h
        .query_all_by_label("⚠ 1")
        .map(|node| node.rect().center())
        .collect();
    assert!(
        badges.into_iter().any(|at| {
            h.hover_at(at);
            h.run_steps(4);
            h.query_by_label_contains("SET-SLOT-BORROWED-UNUSED")
                .is_some()
                && h.query_by_label_contains("Slot 6 uses textures/b/cape's file")
                    .is_some()
                && h.query_by_label_contains(&cause).is_some()
                && h.query_by_label_contains("mark this row as intended")
                    .is_some()
        }),
        "the card badge explains the displaced file"
    );
}

fn assert_command_refuses_borrow(
    m: &mut AppModel,
    item: &str,
    from: &str,
    set: &str,
    kind: SlotKind,
    why: String,
) {
    let state = |m: &AppModel| {
        let dest = set_views(m).into_iter().find(|v| v.id == set).unwrap();
        (
            dest,
            m.project.as_ref().unwrap().text(),
            m.sets_doc.as_ref().unwrap().text(),
            m.history.undo.len(),
        )
    };
    let before = state(m);
    assert_eq!(m.drop_borrow(item, from, set), Err(why.clone()));
    assert_eq!(m.status_line, why);
    let after = state(m);
    assert_eq!(slot_shown(&after.0, kind), slot_shown(&before.0, kind));
    assert_eq!(
        after, before,
        "no change to the card, membership, either document or Undo"
    );
}

fn link_destination(dir: &std::path::Path) -> AppModel {
    let (mut m, _) = shared_through_moss(dir);
    m.edit_docs("Remove the fixture borrow", None, true, |_, s| {
        s.set_borrow(MOSS, 2, None)
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let dest = set_views(&m).into_iter().find(|v| v.id == MOSS).unwrap();
    assert!(!dest.slots.contains_key(&SlotKind::Normal));
    m
}

#[test]
fn a_borrow_refuses_a_set_link() {
    let d = tempfile::tempdir().unwrap();
    let mut m = link_destination(d.path());
    let path = member_game_path(&m, "arch/wall_n.png").unwrap();
    assert_eq!(
        m.run_menu(MenuAction::SlotLink {
            set: MOSS.into(),
            n: 2,
            item: "arch/wall_n.png".into()
        }),
        None
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let v = set_views(&m).into_iter().find(|v| v.id == MOSS).unwrap();
    assert!(
        matches!(slot_shown(&v, SlotKind::Normal), SlotShown::Linked(l)
        if l.path == path && l.from.as_deref() == Some("arch/wall"))
    );
    assert_command_refuses_borrow(
        &mut m,
        "arch/wall_n.png",
        "arch/wall",
        MOSS,
        SlotKind::Normal,
        format!("{MOSS}'s Normal is linked to {path}: Unlink it first."),
    );
}

#[test]
fn a_borrow_refuses_a_path_link_without_a_member() {
    let d = tempfile::tempdir().unwrap();
    let mut m = link_destination(d.path());
    let path = r"textures\other\x_n.dds";
    m.set_slot_command(MOSS, 2, SlotCommand::Path(path.into()))
        .unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let v = set_views(&m).into_iter().find(|v| v.id == MOSS).unwrap();
    assert!(!v.slots.contains_key(&SlotKind::Normal));
    assert!(
        matches!(slot_shown(&v, SlotKind::Normal), SlotShown::Linked(l) if l.path == path && l.from.is_none())
    );
    assert_command_refuses_borrow(
        &mut m,
        "arch/wall_n.png",
        "arch/wall",
        MOSS,
        SlotKind::Normal,
        format!("{MOSS}'s Normal is linked to {path}: Unlink it first."),
    );
}

#[test]
fn a_borrow_refuses_a_clear_over_the_same_normal() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = shared_through_moss(d.path());
    // The menu's Clear would also remove the fixture borrow.
    m.edit_docs("Clear over borrow", None, false, |_, s| {
        s.set_value(MOSS, "slot2", Some(Value::from("")))
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let v = set_views(&m).into_iter().find(|v| v.id == MOSS).unwrap();
    assert!(
        matches!(v.slots.get(&SlotKind::Normal), Some(SlotFill::Borrowed { item, from })
        if item == "arch/wall_n.png" && from == "arch/wall")
    );
    assert!(matches!(
        slot_shown(&v, SlotKind::Normal),
        SlotShown::Cleared {
            item: "arch/wall_n.png"
        }
    ));
    assert_command_refuses_borrow(
        &mut m,
        "arch/wall_n.png",
        "arch/wall",
        MOSS,
        SlotKind::Normal,
        format!("{MOSS}'s Normal is cleared: use Use this file or Unlink first."),
    );
}

// Start with the actual post-Share membership, then remove only the fixture borrow.
// The writer/non-writer assertions exercise the production entry rule in both states.
fn created_slot1_refusal(cmd: SlotCommand, stored: &str, why: &str) {
    use sdc_gui::model::pbr_export::written_json_entries;
    const DEST: &str = "landscape/empty";
    const OWNER: &str = "landscape/rock01";
    const ALBEDO: &str = "landscape/rock01.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = key_less_json_sets(d.path());
    assert_eq!(m.target, engine::config::Target::Cs);
    let writes = |m: &AppModel| written_json_entries(m).iter().any(|(v, _)| v.id == DEST);
    assert!(writes(&m));
    let dest = |m: &AppModel| set_views(m).into_iter().find(|v| v.id == DEST).unwrap();
    assert!(dest(&m).created && dest(&m).pbr);
    assert_eq!(
        slot_shown(&dest(&m), SlotKind::Diffuse),
        SlotShown::Borrowed {
            item: ALBEDO,
            from: OWNER
        }
    );
    m.edit_docs("Remove fixture albedo borrow", None, true, |_, s| {
        s.set_borrow(DEST, 1, None)
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.set_slot_command(DEST, 1, cmd).unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let before = dest(&m);
    assert!(before.created && !writes(&m));
    assert_eq!(before.settings.get("slot1"), Some(&Value::from(stored)));
    assert_eq!(slot_shown(&before, SlotKind::Diffuse), SlotShown::Empty);
    assert_command_refuses_borrow(&mut m, ALBEDO, OWNER, DEST, SlotKind::Diffuse, why.into());
}

#[test]
fn a_borrow_refuses_a_slot1_path_activated_by_share() {
    let path = r"textures\other\x.dds";
    created_slot1_refusal(
        SlotCommand::Path(path.into()),
        path,
        r"landscape/empty's Diffuse is linked to textures\other\x.dds: Unlink it first.",
    );
}

#[test]
fn a_borrow_refuses_a_slot1_clear_activated_by_share() {
    created_slot1_refusal(
        SlotCommand::Clear,
        "",
        "landscape/empty's Diffuse is cleared: use Use this file or Unlink first.",
    );
}

#[test]
fn a_borrow_replace_refuses_when_the_same_file_becomes_owned() {
    const INCOMING: &str = "arch/leaf_n.png";
    const OLD: &str = "arch/wall_n.png";
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = shared_through_moss(d.path());
    let pending = m.drop_borrow(INCOMING, LEAF, MOSS);
    let Ok(BorrowOutcome::AskReplace { kind, existing }) = pending else {
        panic!("expected Replace: {pending:?}")
    };
    assert_eq!(
        existing,
        BorrowOccupant::Borrowed {
            item: OLD.into(),
            from: "arch/wall".into()
        }
    );
    m.edit_docs("Give moss the same normal", None, true, |_, s| {
        s.set_borrow(MOSS, 2, None);
        s.add_member(MOSS, OLD);
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let state = |m: &AppModel| {
        let moss = set_views(m).into_iter().find(|v| v.id == MOSS).unwrap();
        assert_eq!(
            slot_shown(&moss, SlotKind::Normal),
            SlotShown::Own { item: OLD }
        );
        (
            moss,
            m.project.as_ref().unwrap().text(),
            m.sets_doc.as_ref().unwrap().text(),
            m.history.undo.len(),
        )
    };
    let before = state(&m);
    let why = "The destination slot changed. Drag the chip again.";
    assert_eq!(
        m.replace_borrow(INCOMING, LEAF, MOSS, kind, &existing),
        Err(why.into())
    );
    assert_eq!(m.status_line, why);
    assert_eq!(
        state(&m),
        before,
        "keep the new owner, both post-change document texts and Undo"
    );
}

#[test]
fn a_borrow_refuses_a_link_on_the_other_slot_seven_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("moss_f.png", [200, 200, 200], Subtype::PbrFuzz),
            ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
        ],
    );
    let coat = "arch/lacq_cnr.png";
    let path = member_game_path(&m, coat).unwrap();
    assert_eq!(
        m.run_menu(MenuAction::SlotLink {
            set: LEAF.into(),
            n: 7,
            item: coat.into()
        }),
        None
    );
    let v = set_views(&m).into_iter().find(|v| v.id == LEAF).unwrap();
    assert!(matches!(slot_shown(&v, SlotKind::Coat), SlotShown::Linked(l) if l.path == path));
    assert_command_refuses_borrow(
        &mut m,
        "arch/moss_f.png",
        MOSS,
        LEAF,
        SlotKind::Coat,
        format!("{LEAF}'s Coat normal is linked to {path}: Unlink it first."),
    );
}
#[test]
fn a_borrow_refuses_a_coat_link_activated_by_sharing_fuzz() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("empty_m.png", [90, 90, 90], Subtype::Envmask),
            ("moss_f.png", [200, 200, 200], Subtype::PbrFuzz),
            ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
        ],
    );
    let dest = "arch/empty";
    let path = member_game_path(&m, "arch/lacq_cnr.png").unwrap();
    m.set_cs_statics(dest, sdc_gui::model::cs_pbr::Statics::Always);
    m.edit_docs("Share fuzz", None, true, |_, s| {
        s.set_borrow(dest, 7, Some(MOSS))
    });
    settle(&mut m);
    m.set_slot_command(dest, 7, SlotCommand::Path(path.clone()))
        .unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let dest_view = |m: &AppModel| set_views(m).into_iter().find(|v| v.id == dest).unwrap();
    assert!(
        matches!(slot_shown(&dest_view(&m), SlotKind::Coat), SlotShown::Linked(l) if l.path == path)
    );
    m.edit_docs("Remove fuzz", None, true, |_, s| {
        s.set_borrow(dest, 7, None)
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let v = dest_view(&m);
    assert!(!v.json && v.linked.is_empty());
    assert_command_refuses_borrow(
        &mut m,
        "arch/moss_f.png",
        MOSS,
        dest,
        SlotKind::Fuzz,
        format!("{dest}'s Coat normal is linked to {path}: Unlink it first."),
    );
}

const WALL_ALBEDO: &str = "arch/wall.png";
/// How far a row's cells sit from its slot label: the label is centred on the 56 px thumbnail, the Assign… button and
/// the file name at the top. Rows are 60 px apart.
const ROW_REACH: f32 = 28.0;

fn harness(m: AppModel) -> Harness<'static, AppModel> {
    harness_at(m, 1400.0)
}

fn harness_at(m: AppModel, width: f32) -> Harness<'static, AppModel> {
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(width, 1200.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m)
}

fn select_set(m: &mut AppModel, id_end: &str) {
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with(id_end))
        .unwrap_or_else(|| panic!("a set ending {id_end}"))
        .key
        .clone();
    m.select_set(&key);
}

fn needs_albedo(m: &AppModel) -> bool {
    views(m)
        .iter()
        .find(|v| v.id == LEAF)
        .unwrap()
        .set_warnings
        .iter()
        .any(|w| w.code == Code::ShaderMissingMap && w.data["map"] == "albedo")
}

#[test]
fn the_title_arrow_shows_only_when_files_go_there() {
    for (set, named, arrow) in [
        (LEAF, false, true),
        (LEAF, true, false),
        ("arch/wall", false, true),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = no_albedo_pair(d.path());
        if named {
            seed_output_name(&mut m, set, "own");
        }
        select_set(&mut m, set);
        let h = harness(m);
        assert_eq!(
            h.query_by_label_contains("→ textures").is_some(),
            arrow,
            "{set}, output name {named}: arrow only where files go"
        );
    }
}

#[test]
fn every_listed_output_exists_after_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let leaf = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    let listed = set_outputs(&leaf).to_vec();
    assert!(!listed.is_empty());
    // The harness is built after this, so StatCache's TTL never holds a stale "missing".
    export_through(&mut m);
    // The export runs on a worker: wait for it, or the files are not there yet.
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    for (_, _, p) in &listed {
        assert!(p.is_file(), "{} exists after export", p.display());
    }
    select_set(&mut m, LEAF);
    let mut h = harness(m);
    let n = listed.len();
    assert!(
        h.query_by_label_contains(&format!("{n}, all on disk"))
            .is_some(),
        "closed header summary"
    );
    h.get_by_label_contains("Output files").click();
    h.run();
    for (_, _, p) in &listed {
        assert!(h
            .query_by_label(&format!("Show {} in Explorer", p.display()))
            .is_some());
    }
}

/// The arrow exists because a PBR set's files go under the prefix: the listed path of `arch/wall` must be the file the
/// export wrote there.
#[test]
fn every_listed_output_of_the_pbr_set_exists_after_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let wall = views(&m)
        .iter()
        .find(|v| v.id == "arch/wall")
        .unwrap()
        .clone();
    assert!(wall.pbr, "premise: arch/wall is the PBR set");
    let listed = set_outputs(&wall).to_vec();
    assert!(!listed.is_empty());
    export_through(&mut m);
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    for (_, _, p) in &listed {
        assert!(p.is_file(), "{} exists after export", p.display());
    }
    select_set(&mut m, "arch/wall");
    let h = harness(m);
    assert!(h
        .query_by_label_contains(&format!("{}, all on disk", listed.len()))
        .is_some());
}

#[test]
fn a_member_that_fills_no_slot_is_listed_after_the_slot_files() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[("leaf_m.png", [10, 20, 30], Subtype::ComplexMaterial)],
    );
    let key = "arch/leaf_m.png";
    let item = m.item(key).expect("the _m file is an item");
    assert!(slot_of(item).is_none(), "premise: it fills no slot");
    let out = item
        .job
        .as_ref()
        .expect("premise: it has a job")
        .output
        .clone();
    let leaf = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert!(
        leaf.members.iter().any(|k| k == key),
        "premise: it is leaf's"
    );
    let listed = set_outputs(&leaf).to_vec();
    let at: Vec<usize> = listed
        .iter()
        .enumerate()
        .filter(|(_, (_, _, p))| *p == out)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(at, vec![listed.len() - 1], "once, after the slot files");
    assert_eq!(listed.last().unwrap().0, None);
    assert!(listed[..listed.len() - 1]
        .iter()
        .all(|(k, _, _)| k.is_some()));
    let paths: std::collections::BTreeSet<_> = listed.iter().map(|(_, _, p)| p).collect();
    assert_eq!(paths.len(), listed.len(), "each path once: {listed:?}");
    select_set(&mut m, LEAF);
    let mut h = harness(m);
    assert!(
        h.query_by_label_contains(&format!("{}, none on disk", listed.len()))
            .is_some(),
        "the count includes it"
    );
    // Final wave Group 2: the unslotted line is labelled with the name its row under the cards uses, and it gets
    // its Show in Explorer once the file exists.
    h.get_by_label_contains("Output files").click();
    h.run();
    h.get_by_label(OUTPUTS_COUNT_NOTE);
    let line = format!("leaf_m.png: {}", out.display());
    assert!(
        h.query_by_label(&line).is_some(),
        "the unslotted line {line:?}"
    );
    // Final wave Group 5: named by the whole path.
    let show = format!("Show {} in Explorer", out.display());
    assert!(h.query_by_label(&show).is_none(), "no file yet");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::write(&out, b"dds").unwrap();
    // StatCache's TTL would hold the "missing" read above.
    h.state().stats.borrow_mut().clear();
    h.run();
    let button = h.get_by_label(&show).rect();
    let right = h
        .get_by_label_contains(&format!("1 of {} on disk", listed.len()))
        .rect()
        .right();
    let scroll = sdc_gui::look::thin_scroll();
    assert!(
        button.right() + scroll.bar_width + scroll.bar_outer_margin <= right,
        "the output button clears the scroll bar: {button:?}, right {right}"
    );
}

#[test]
fn warm_output_strings_follow_the_disk_count_and_the_displayed_files() {
    use sdc_gui::ui::paint_counts::Work::{OutputLine, OutputSummary};
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    select_set(&mut m, "arch/wall");
    let v = views(&m);
    let files = set_outputs(v.iter().find(|v| v.id == "arch/wall").unwrap());
    let mut h = harness(m);
    h.run_steps(4);
    let closed = OutputSummary.count();
    assert!(closed > 0);
    assert_eq!(OutputLine.count(), 0, "closed group built its file lines");
    h.run_steps(4);
    assert_eq!(
        OutputSummary.count(),
        closed,
        "unchanged count rebuilt its summary"
    );
    h.get_by_label_contains("Output files").click();
    h.run_steps(4);
    assert_eq!(OutputLine.count(), files.len(), "each open line built once");
    let path = &files[0].2;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"dds").unwrap();
    h.state().stats.borrow_mut().clear();
    h.run_steps(4);
    h.get_by_label(&format!("1 of {} on disk", files.len()));
    assert_eq!(OutputSummary.count(), closed + 1);
    assert_eq!(
        OutputLine.count(),
        files.len(),
        "disk count changed the path strings"
    );
    let moved = path.with_file_name("renamed-output.dds");
    let m = h.state_mut();
    let item = m.items.iter_mut().find(|i| i.key == files[0].1).unwrap();
    item.job.as_mut().unwrap().output = moved.clone();
    m.invalidate_views();
    h.run_steps(4);
    h.get_by_label_contains(moved.to_str().unwrap());
    assert_eq!(
        OutputLine.count(),
        files.len() + 1,
        "only the renamed path needs a new line"
    );
}

#[test]
fn a_truncated_output_has_one_hover_with_the_absolute_path() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let path = m.export_root().join(format!(
        "textures/arch/{}wall.dds",
        "weathered_stone_".repeat(8)
    ));
    m.items
        .iter_mut()
        .find(|i| i.key == WALL_ALBEDO)
        .unwrap()
        .job
        .as_mut()
        .unwrap()
        .output = path.clone();
    m.invalidate_views();
    select_set(&mut m, "arch/wall");
    let mut h = harness_at(m, 1057.0);
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.run_steps(4);
    h.get_by_label_contains("Output files").scroll_to_me();
    h.run();
    h.get_by_label_contains("Output files").click();
    h.run_steps(4);
    h.get_by_label(OUTPUTS_COUNT_NOTE);
    let label = format!("Diffuse: {}", path.display());
    h.get_by_label(&label).scroll_to_me();
    h.run_steps(4);
    let line = h.get_by_label(&label);
    assert!(
        painted_cut(&h, line.rect()),
        "premise: the displayed path is elided"
    );
    line.hover();
    h.run_steps(4);
    h.get_by_label(&path.display().to_string());
    let relative = path.strip_prefix(h.state().export_root()).unwrap();
    let repeated = format!(
        "Diffuse: {}",
        relative.display().to_string().replace('/', "\\")
    );
    assert!(
        h.query_by_label(&repeated).is_none(),
        "only the absolute path appears on hover"
    );
}

/// The empty Output files group explains the count.
#[test]
fn a_set_that_writes_nothing_says_so() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.edit_docs("t", None, true, |_, s| s.create_set("arch/empty"));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let v = views(&m)
        .iter()
        .find(|v| v.id == "arch/empty")
        .expect("premise: the created set has a view")
        .clone();
    assert!(set_outputs(&v).is_empty(), "premise: no member writes");
    assert!(v.key.is_empty());
    m.select_target(sdc_gui::model::SetTarget::Id(v.id.clone()));
    let mut h = harness(m);
    let header = h.get_by_label_contains("Output files").rect();
    assert!(
        h.query_all_by_label("none")
            .any(|n| (n.rect().center().y - header.center().y).abs() < 4.0),
        "the header reads none"
    );
    h.get_by_label_contains("Output files").click();
    h.run();
    h.get_by_label("Nothing is written for this set.");
    assert!(h.query_by_label(OUTPUTS_COUNT_NOTE).is_none());
    // Final wave Group 6 (ledger 140): no row has a format combo, so the slot rows draw no heading line.
    let centre = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
    for l in ["Format", "Alpha"] {
        assert!(
            !h.query_all_by_label(l)
                .any(|n| centre.contains_rect(n.rect())),
            "no {l} heading"
        );
    }
}

#[test]
fn the_output_files_group_is_not_drawn_in_the_3d_view() {
    use sdc_gui::ui::set_editor::{draw, View};
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    select_set(&mut m, LEAF);
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            move |ui, m: &mut AppModel| {
                let active = m.resolved_selection();
                let view = View {
                    three_d: true,
                    ..Default::default()
                };
                draw(
                    ui,
                    m,
                    &active,
                    &mut Default::default(),
                    &mut Default::default(),
                    &mut Default::default(),
                    view,
                );
            },
            m,
        );
    // The viewport's share of the centre is pinned (`set_preview_layout`), so the header stays out of the 3D view.
    assert!(h.query_by_label_contains("Output files").is_none());
    assert!(
        h.query_by_label("Slot commands…").is_none(),
        "premise: the 3D path draws no slot rows"
    );
}

#[test]
fn a_set_with_some_files_written_says_k_of_n() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let leaf = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    let listed = set_outputs(&leaf).to_vec();
    assert!(listed.len() >= 2, "premise: leaf writes two files");
    export_through(&mut m);
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    std::fs::remove_file(&listed[0].2).unwrap();
    select_set(&mut m, LEAF);
    let n = listed.len();
    let h = harness(m);
    assert!(h
        .query_by_label_contains(&format!("{} of {n} on disk", n - 1))
        .is_some());
}

/// Final wave Group 6 (ledger 107): with a file on disk the closed group shows no Show in Explorer and the open one
/// does, so the closed assert fails if the group opens by default; with no file the open group shows none.
#[test]
fn show_in_explorer_waits_for_the_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let leaf = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    let (n, first) = (set_outputs(&leaf).len(), set_outputs(&leaf)[0].2.clone());
    assert!(n >= 2, "premise: leaf writes two files");
    std::fs::create_dir_all(first.parent().unwrap()).unwrap();
    std::fs::write(&first, b"dds").unwrap();
    select_set(&mut m, LEAF);
    let mut h = harness(m);
    let show = format!("Show {} in Explorer", first.display());
    assert!(
        h.query_by_label_contains(&format!("1 of {n} on disk"))
            .is_some(),
        "closed and not silent"
    );
    assert!(
        h.query_by_label(&show).is_none(),
        "closed by default, though the file is there"
    );
    h.get_by_label_contains("Output files").click();
    h.run();
    assert!(
        h.query_by_label(&show).is_some(),
        "open: the file on disk has its button"
    );
    assert_eq!(
        h.query_all_by_label_contains(" in Explorer").count(),
        1,
        "only the file that is there"
    );
}

#[test]
fn a_linked_slot_is_filled_in_the_view_and_clears_the_albedo_check() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    assert!(needs_albedo(&m), "fixture premise: arch/leaf needs albedo");
    let game = member_game_path(&m, WALL_ALBEDO).unwrap();
    assert_eq!(
        m.run_menu(MenuAction::SlotLink {
            set: LEAF.into(),
            n: 1,
            item: WALL_ALBEDO.into()
        }),
        None
    );
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert_eq!(
        v.linked[&1],
        SlotLink {
            path: game.clone(),
            from: Some("arch/wall".into()),
            from_short: Some("arch/wall".into()),
            item: Some(WALL_ALBEDO.into()),
            kind: Some(SlotKind::Diffuse),
            row: Some(SlotKind::Diffuse),
            title: "Diffuse",
            broken: None,
        }
    );
    assert!(slot_shown(&v, SlotKind::Diffuse).is_filled());
    assert!(!needs_albedo(&m), "the albedo check counts the link");
    m.undo();
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert!(v.linked.is_empty() && matches!(slot_shown(&v, SlotKind::Diffuse), SlotShown::Empty));
    assert!(needs_albedo(&m), "one Undo brings the check back");
}

#[test]
fn a_typed_path_is_a_link_without_a_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_slot_command(LEAF, 1, SlotCommand::Path(r"textures\other\x.dds".into()))
        .unwrap();
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert_eq!(
        (v.linked[&1].from.as_deref(), v.linked[&1].item.as_deref()),
        (None, None)
    );
    assert!(!needs_albedo(&m));
}

#[test]
fn a_coat_link_fills_coat_only() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal)],
    );
    let n = SlotKind::Coat.game_slot().unwrap(); // 7, shared with Fuzz (sets.rs l.79)
    assert_eq!(
        m.run_menu(MenuAction::SlotLink {
            set: LEAF.into(),
            n,
            item: "arch/lacq_cnr.png".into()
        }),
        None
    );
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert_eq!(v.linked[&n].kind, Some(SlotKind::Coat));
    assert!(slot_shown(&v, SlotKind::Coat).is_filled());
    assert!(
        matches!(slot_shown(&v, SlotKind::Fuzz), SlotShown::Empty),
        "one link fills one kind"
    );
}

#[test]
fn an_own_fuzz_under_a_coat_link_is_not_written() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("leaf_f.png", [200, 200, 200], Subtype::PbrFuzz),
            ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
        ],
    );
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert!(
        matches!(slot_shown(&v, SlotKind::Fuzz), SlotShown::Own { .. }),
        "premise: arch/leaf owns leaf_f.png"
    );
    m.run_menu(MenuAction::SlotLink {
        set: LEAF.into(),
        n: 7,
        item: "arch/lacq_cnr.png".into(),
    });
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert!(slot_shown(&v, SlotKind::Coat).is_filled());
    assert!(
        matches!(slot_shown(&v, SlotKind::Fuzz), SlotShown::Replaced { .. }),
        "slot 7 carries the coat link, so the own _f is not written"
    );
    assert!(!slot_shown(&v, SlotKind::Fuzz).is_filled());
}

#[test]
fn a_set_without_a_json_entry_shows_no_link() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path()); // landscape/leaf: a plain set, no PGPatcher entry
    let leaf = views(&m)
        .iter()
        .find(|v| v.id.ends_with("leaf"))
        .unwrap()
        .clone();
    assert!(
        !sdc_gui::model::pbr_export::json_entries(&m)
            .iter()
            .any(|(v, _)| v.id == leaf.id),
        "premise"
    );
    m.set_slot_command(
        &leaf.id,
        1,
        SlotCommand::Path(r"textures\other\x.dds".into()),
    )
    .unwrap();
    let v = views(&m).iter().find(|v| v.id == leaf.id).unwrap().clone();
    assert!(
        v.linked.is_empty(),
        "no file carries this slotN, so nothing reads filled"
    );
}

/// Guard (passes before the fix too): an explicit Clear is not a link.
#[test]
fn an_empty_slot_value_is_not_a_link() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_slot_command(LEAF, 1, SlotCommand::Clear).unwrap();
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert!(v.linked.is_empty() && needs_albedo(&m));
}

/// Guard: a re-plan between the link and its Undo leaves no stale view.
#[test]
fn undo_after_a_fast_replan_unlinks_the_slot() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.run_menu(MenuAction::SlotLink {
        set: LEAF.into(),
        n: 1,
        item: WALL_ALBEDO.into(),
    });
    m.decide("arch/wall_n.png", Answer::Green(GreenConvention::Opengl));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(!needs_albedo(&m));
    m.undo(); // the decision
    m.undo(); // the link
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(views(&m)
        .iter()
        .find(|v| v.id == LEAF)
        .unwrap()
        .linked
        .is_empty());
    assert!(needs_albedo(&m));
}

/// `job_key` in `view_reads`: when the source's output path moves, a stored path that follows no texture (an older
/// project's, Note RG3) no longer names that set. `slot_follow` has the path that does.
#[test]
fn a_moved_source_output_unresolves_a_path_that_follows_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let path = member_game_path(&m, WALL_ALBEDO).unwrap();
    m.edit_docs("An older project", None, false, |_, s| {
        s.set_value(LEAF, "slot1", Some(json!(path)))
    });
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert!(v.linked[&1].from.is_some(), "premise: resolved by its path");
    m.set_json_value("arch/wall", "rename", Some(serde_json::json!("stone"))); // re-plans (replans(), sets.rs l.2106)
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert_eq!(
        v.linked[&1].from, None,
        "the old path is no longer written by arch/wall"
    );
}

#[test]
fn picking_from_another_set_fills_the_diffuse_row_and_one_undo_empties_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let file = member_game_path(&m, WALL_ALBEDO)
        .unwrap()
        .rsplit('\\')
        .next()
        .unwrap()
        .to_string();
    select_set(&mut m, LEAF);
    let mut h = harness(m);
    // premise: Plan 3a's status line names the missing Diffuse before the pick
    assert!(
        h.query_by_label_contains("no Diffuse").is_some(),
        "premise: the Diffuse reason shows first"
    );
    // several empty rows have an Assign…: take the one on the Diffuse row
    let diffuse = slot_rect(&h, "Diffuse (slot 1)");
    h.query_all_by_label("Assign…")
        .find(|n| (n.rect().center().y - diffuse.center().y).abs() < ROW_REACH)
        .expect("Assign… on the Diffuse row")
        .click();
    h.run();
    h.get_by_label("From another set").hover();
    h.run();
    h.get_by_label("arch/wall — wall.png").click();
    h.run();
    let on_row = |h: &Harness<'static, AppModel>, label: &str| {
        h.query_all_by_label(label)
            .any(|n| (n.rect().center().y - diffuse.center().y).abs() < ROW_REACH)
    };
    assert!(on_row(&h, &file), "the Diffuse row's text contains {file}");
    assert!(h.query_by_label("Open set arch/wall (Diffuse)").is_some());
    assert!(h.query_by_label("Unlink Diffuse").is_some());
    // Plan 3a's status line drops the Diffuse reason
    assert!(h.query_by_label_contains("no Diffuse").is_none());
    assert!(h
        .state()
        .messages
        .entries()
        .any(|e| e.text == format!("Diffuse of arch/leaf: {file} (from set arch/wall)")));
    h.state_mut().undo();
    h.run();
    assert!(!on_row(&h, &file));
    assert!(on_row(&h, "Assign…"), "one Undo returns the row to empty");
}

#[test]
fn the_source_set_opens_from_the_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.run_menu(MenuAction::SlotLink {
        set: LEAF.into(),
        n: 1,
        item: WALL_ALBEDO.into(),
    });
    select_set(&mut m, LEAF);
    let mut h = harness(m);
    h.get_by_label("Open set arch/wall (Diffuse)").click();
    h.run();
    assert!(matches!(&h.state().selection, Selection::Set(k) if k.ends_with("arch/wall")));
}

#[test]
fn a_link_over_an_own_file_shows_the_link_and_unlink_restores_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_slot_command(
        "arch/wall",
        2,
        SlotCommand::Path(r"textures\other\x_n.dds".into()),
    )
    .unwrap();
    select_set(&mut m, "arch/wall");
    let mut h = harness(m);
    // scoped to the Normal row: the Textures column's tile is also named "wall_n.png"
    let normal = slot_rect(&h, "Normal");
    let on_row = |h: &Harness<'static, AppModel>, label: &str| {
        h.query_all_by_label(label).any(|n| {
            (n.rect().center().y - normal.center().y).abs() < ROW_REACH
                && n.rect().min.x > normal.max.x
        })
    };
    assert!(on_row(&h, "x_n.dds · set by path"));
    assert!(
        h.query_by_label("Normal format").is_none(),
        "a linked row has no format control: the file is the other set's"
    );
    assert!(
        !on_row(&h, "wall_n.png"),
        "the own file is not what the JSON carries"
    );
    h.get_by_label("Unlink Normal").click();
    h.run();
    assert!(!on_row(&h, "x_n.dds · set by path"));
    assert!(
        on_row(&h, "wall_n.png"),
        "the own file is back on the Normal row"
    );
    assert!(
        h.query_by_label("Normal format").is_some(),
        "premise: the own file's row has the format control the linked row lacked"
    );
}

/// Note RJ17: the own file a link hides is converted all the same, so its controls stand under the rows until the link
/// goes. Catches a list that asks which file fills the slot, not which one its row draws.
#[test]
fn the_own_file_under_a_link_has_its_controls_under_the_rows() {
    use eframe::egui::accesskit::Role;
    const WALL_N: &str = "arch/wall_n.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let link = SlotCommand::Path(r"textures\other\x_n.dds".into());
    m.set_slot_command("arch/wall", 2, link).unwrap();
    idle(&mut m);
    select_set(&mut m, "arch/wall");
    let mut h = harness(m);
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "wall_n.png size");
    h.get_by_role_and_label(Role::ComboBox, "wall_n.png format")
        .click();
    h.run();
    h.query_all_by_role(Role::Button)
        .find(|n| {
            let name = n.accesskit_node().label();
            name.is_some_and(|l| l.starts_with("RGB8 "))
        })
        .expect("RGB8 in the list")
        .click();
    h.run();
    idle(h.state_mut());
    h.run();
    let own = |m: &AppModel, k: &str| m.project.as_ref().unwrap().file_value(k, "format");
    assert_eq!(own(h.state(), WALL_N), Some(json!("rgb8")));
    assert_eq!(own(h.state(), "arch/wall.png"), None);
    h.get_by_label("Unlink Normal").click();
    h.run();
    idle(h.state_mut());
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Normal size");
    assert!(h.query_by_label("wall_n.png size").is_none());
}

/// Owner, 2026-12-16: a linked row shows a texture, so its title has no slot number, with or without a file of the set's
/// own under the link; a cleared row still shows its file. The empty row beside them has the number.
#[test]
fn linked_and_cleared_rows_show_no_slot_number() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    for (n, cmd) in [
        (1, SlotCommand::Path(r"textures\other\x.dds".into())),
        (2, SlotCommand::Clear),
        (3, SlotCommand::Path(r"textures\other\x_g.dds".into())),
        (8, SlotCommand::Path(r"textures\other\x_s.dds".into())),
    ] {
        m.set_slot_command("arch/wall", n, cmd).unwrap();
    }
    select_set(&mut m, "arch/wall");
    let h = harness(m);
    for (title, n) in [
        ("Diffuse", 1),
        ("Normal", 2),
        ("Emissive", 3),
        ("Subsurface / Coat diffuse", 8),
    ] {
        h.get_by_label(&format!("{title} thumbnail"));
        slot_rect(&h, title);
        let numbered = format!("{title} (slot {n})");
        assert!(h.query_by_label(&numbered).is_none(), "{numbered}");
    }
    h.get_by_label("Height (slot 4) thumbnail");
    slot_rect(&h, "Height (slot 4)");
}

/// Review SN1 (Note PA7): a linked slot 6 row is named by the file it shows, not by the set's own map or shader, in
/// both directions. Only the title follows the link: the set's own names and its planned files stay.
#[test]
fn a_linked_slot_6_row_is_named_by_its_source() {
    for (set, shader, item, title, own) in [
        // No file ending says RFAOS: the type does.
        (LEAF, Shader::Pbr, "arch/hide.png", "RFAOS", "RMAOS"),
        (
            "arch/pelt",
            Shader::AdvancedSkin,
            "arch/leaf_rmaos.png",
            "RMAOS",
            "RFAOS",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = no_albedo_pair_with(
            d.path(),
            &[
                ("hide.png", [90, 60, 30], Subtype::SkinRfaos),
                ("pelt.png", [90, 60, 30], Subtype::PbrAlbedo),
            ],
        );
        m.set_shader(set, Some(shader.into()));
        settle(&mut m);
        // Links are PGPatcher's: the skin set keeps its entry with a PBR albedo only (the pick made it a skin one).
        if shader == Shader::AdvancedSkin {
            m.decide("arch/pelt.png", Answer::Subtype(Subtype::PbrAlbedo));
            settle(&mut m);
        }
        let view = |m: &AppModel| views(m).iter().find(|v| v.id == set).unwrap().clone();
        let before = view(&m);
        assert_eq!(before.slot_text(SlotKind::Rmaos), own, "premise: {set}");
        m.run_menu(MenuAction::SlotLink {
            set: set.into(),
            n: 6,
            item: item.into(),
        });
        settle(&mut m);
        let v = view(&m);
        assert_eq!(v.linked[&6].item.as_deref(), Some(item), "premise: {set}");
        assert_eq!(v.slot_text(SlotKind::Rmaos), own, "{set}");
        assert_eq!(v.outputs, before.outputs, "{set}");
        select_set(&mut m, set);
        let h = harness(m);
        titled_row(&h, title);
        assert!(h.query_by_label(&format!("{own} thumbnail")).is_none());
        h.get_by_label(&format!("Unlink {own}"));
    }
}

#[test]
fn an_own_file_under_a_link_for_the_other_kind_still_converts() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("leaf_f.png", [200, 200, 200], Subtype::PbrFuzz),
            ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
        ],
    );
    m.run_menu(MenuAction::SlotLink {
        set: LEAF.into(),
        n: 7,
        item: "arch/lacq_cnr.png".into(),
    });
    select_set(&mut m, LEAF);
    let h = harness(m);
    assert!(
        h.query_by_label(
            "leaf_f.png still converts to DDS. The JSON uses the linked file for slot 7."
        )
        .is_some(),
        "the own file's line"
    );
    assert!(
        h.query_by_label("Unlink Coat normal / Fuzz (slot 7)")
            .is_some(),
        "the row shows the link"
    );
}

#[test]
fn a_shared_slot_row_belongs_to_the_links_kind() {
    // no own slot-7 or slot-3 file on arch/leaf: `slot_row` alone keeps the card's first kind
    for (n, item, unlink, title) in [
        (
            7,
            "arch/silk_f.png",
            "Unlink Coat normal / Fuzz (slot 7)",
            "Coat normal / Fuzz",
        ),
        (3, "arch/glow_g.png", "Unlink Emissive (slot 3)", "Emissive"),
        // A linked file is named as it is in its own set's row.
        (
            8,
            "arch/lacq_coat.png",
            "Unlink Subsurface / Coat diffuse (slot 8)",
            "Coat colour + strength",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = no_albedo_pair_with(
            d.path(),
            &[
                ("silk_f.png", [200, 200, 200], Subtype::PbrFuzz),
                ("glow_g.png", [255, 200, 0], Subtype::PbrEmissive),
                ("lacq_coat.png", [90, 60, 30], Subtype::PbrSubsurface),
            ],
        );
        m.run_menu(MenuAction::SlotLink {
            set: LEAF.into(),
            n,
            item: item.into(),
        });
        let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
        let cell = view_row(&v)
            .into_iter()
            .find(|c| c.kind.game_slot() == Some(n))
            .expect("the slot's row");
        assert!(
            slot_shown(&v, cell.kind).is_filled(),
            "slot {n}: the row's kind is the link's"
        );
        select_set(&mut m, LEAF);
        let h = harness(m);
        assert!(
            h.query_by_label(unlink).is_some(),
            "slot {n}: the row offers Unlink"
        );
        let row = slot_rect(&h, title);
        assert!(
            !h.query_all_by_label("Assign…")
                .any(|a| (a.rect().center().y - row.center().y).abs() < ROW_REACH),
            "slot {n}: no Assign… on a linked row"
        );
    }
}

#[test]
fn a_clear_over_an_own_file_says_so() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_slot_command("arch/wall", 2, SlotCommand::Clear)
        .unwrap();
    select_set(&mut m, "arch/wall");
    let mut h = harness(m);
    assert!(h
        .query_by_label("Left out of the JSON: you cleared this slot.")
        .is_some());
    h.get_by_label("Use wall_n.png for Normal").click();
    h.run();
    assert!(h
        .query_by_label("Left out of the JSON: you cleared this slot.")
        .is_none());
}

const MOSS: &str = "arch/moss";
const FERN: &str = "arch/fern";

/// Final wave Group 1: a chain of shared normals, `arch/fern` → `arch/moss` → `arch/wall`. Neither moss nor fern has
/// a normal of its own, so the old drop-the-borrow command passed fern's line on to wall. Returns the model and the
/// text of `sdc-project.toml` with the two borrow lines.
fn shared_through_moss(dir: &std::path::Path) -> (AppModel, String) {
    let mut m = no_albedo_pair_with(
        dir,
        &[
            ("moss.png", [60, 120, 60], Subtype::PbrAlbedo),
            ("fern.png", [40, 140, 40], Subtype::PbrAlbedo),
        ],
    );
    m.edit_docs("t", None, true, |_, s| {
        s.set_borrow(MOSS, 2, Some("arch/wall"));
        s.set_borrow(FERN, 2, Some(MOSS));
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(
        chain_borrows(&m),
        [Some("arch/wall".to_string()), Some(MOSS.to_string())],
        "premise: moss borrows wall's normal and fern shares through moss"
    );
    let text = m.sets_doc.as_ref().unwrap().text();
    (m, text)
}

/// What `sdc-project.toml` says moss and fern borrow for slot 2.
fn chain_borrows(m: &AppModel) -> Vec<Option<String>> {
    [MOSS, FERN]
        .iter()
        .map(|id| {
            m.sets_doc
                .as_ref()
                .unwrap()
                .entries()
                .iter()
                .find(|e| e.id == *id)
                .and_then(|e| e.borrow.get(&2).cloned())
        })
        .collect()
}

/// Clicks `button` on moss's editor and checks ruling 3b-W1: the borrow lines are byte-identical to `before`'s, one
/// Undo step, the row shows the shared file with no link or clear left, and the plan's borrowed normals are the
/// model's after the edit settles.
fn click_and_check_the_borrows_stay(mut m: AppModel, before: &str, button: &str) {
    select_set(&mut m, MOSS);
    let mut h = harness(m);
    let steps = h.state().history.undo.len();
    h.get_by_label(button).click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    let m = h.state();
    assert_eq!(
        chain_borrows(m),
        [Some("arch/wall".to_string()), Some(MOSS.to_string())],
        "{button}: both borrow lines stay"
    );
    assert_eq!(
        m.sets_doc.as_ref().unwrap().text(),
        before,
        "{button}: sdc-project.toml is back to its text before the slot2 key"
    );
    assert_eq!(m.history.undo.len(), steps + 1, "{button}: one Undo step");
    let v = views(m).iter().find(|v| v.id == MOSS).unwrap().clone();
    assert!(
        matches!(
            v.slots.get(&SlotKind::Normal),
            Some(SlotFill::Borrowed { from, .. }) if from == "arch/wall"
        ),
        "{button}: the row shows the shared file: {:?}",
        v.slots.get(&SlotKind::Normal)
    );
    assert!(
        !v.linked.contains_key(&2)
            && !matches!(slot_shown(&v, SlotKind::Normal), SlotShown::Cleared { .. }),
        "{button}: no link or clear is left on slot 2"
    );
    assert_eq!(
        m.request().unwrap().borrowed_normal,
        borrowed_normal(m),
        "{button}: the plan's borrowed normals are still the model's"
    );
}

/// Final wave Group 1 (ruling 3b-W1, Critical 3): **Unlink** over a link that sits over a borrow removes the stored
/// `slotN` and nothing else.
#[test]
fn unlink_over_a_borrow_keeps_the_borrow_and_the_sets_sharing_through() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, before) = shared_through_moss(d.path());
    m.set_slot_command(MOSS, 2, SlotCommand::Path(r"textures\other\x_n.dds".into()))
        .unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    click_and_check_the_borrows_stay(m, &before, "Unlink Normal");
}

/// Final wave Group 1 (ruling 3b-W1, Critical 3): **Use this file** over `slot2 = ""` on a borrowed normal removes the
/// stored `slotN` and nothing else, so the file the button names fills the slot again.
#[test]
fn use_this_file_over_a_borrow_keeps_the_borrow_and_the_sets_sharing_through() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, before) = shared_through_moss(d.path());
    // Written directly: the slot menu's Clear on a shared file drops the borrow (its purpose), so it cannot build this.
    m.edit_docs("clear", None, false, |_, s| {
        s.set_value(MOSS, "slot2", Some(Value::from("")))
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    click_and_check_the_borrows_stay(m, &before, "Use wall_n.png for Normal");
}

/// Final wave Group 5 (Q7): a linked row's file label and its "from set" link say in their AccessKit description what
/// their hovers say: the whole path PGPatcher reads, and what the link does.
#[test]
fn a_linked_rows_file_and_set_link_describe_their_hovers() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let game = member_game_path(&m, WALL_ALBEDO).unwrap();
    assert_eq!(
        m.run_menu(MenuAction::SlotLink {
            set: LEAF.into(),
            n: 1,
            item: WALL_ALBEDO.into(),
        }),
        None
    );
    select_set(&mut m, LEAF);
    let h = harness(m);
    let open = h.get_by_label("Open set arch/wall (Diffuse)");
    assert_eq!(
        open.accesskit_node().description().as_deref(),
        Some("Open the set this file comes from.")
    );
    let file = game.rsplit('\\').next().unwrap();
    let sentence = format!("PGPatcher reads {game} for this slot.");
    assert!(
        h.query_all_by_label(file)
            .any(|n| n.accesskit_node().description().as_deref() == Some(sentence.as_str())),
        "the file label {file:?} is described {sentence:?}"
    );
}

/// Final wave Group 8 (ledger 68): a linked row reads "file · from set X": the separator is painted between the file
/// name and the set link, not to the right of the link.
#[test]
fn a_linked_rows_separator_sits_between_the_file_and_the_set_link() {
    use eframe::egui::Shape;
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let game = member_game_path(&m, WALL_ALBEDO).unwrap();
    assert_eq!(
        m.run_menu(MenuAction::SlotLink {
            set: LEAF.into(),
            n: 1,
            item: WALL_ALBEDO.into(),
        }),
        None
    );
    select_set(&mut m, LEAF);
    let h = harness(m);
    let open = h.get_by_label("Open set arch/wall (Diffuse)").rect();
    let file = h
        .query_all_by_label(game.rsplit('\\').next().unwrap())
        .map(|n| n.rect())
        .find(|r| (r.center().y - open.center().y).abs() < 4.0)
        .expect("the file label on the link's row");
    fn dots(s: &Shape, out: &mut Vec<eframe::egui::Rect>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| dots(s, out)),
            Shape::Text(t) if t.galley.job.text == " · " => out.push(t.visual_bounding_rect()),
            _ => {}
        }
    }
    let mut found = vec![];
    for c in &h.output().shapes {
        dots(&c.shape, &mut found);
    }
    let dot = found
        .into_iter()
        .find(|r| (r.center().y - open.center().y).abs() < 4.0)
        .expect("a separator on the link's row");
    assert!(
        file.right() <= dot.left() && dot.right() <= open.left(),
        "file {file:?}, separator {dot:?}, link {open:?}: the separator is between them"
    );
}

/// Final wave Group 4 (Important 5): picking from another set the file a slot already links to writes nothing, so it
/// makes no Undo step and logs no Info line; the first pick logs one.
#[test]
fn re_picking_the_linked_file_writes_and_logs_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let pick = MenuAction::SlotLink {
        set: LEAF.into(),
        n: 1,
        item: WALL_ALBEDO.into(),
    };
    let (logged, steps) = (m.messages.entries().count(), m.history.undo.len());
    assert_eq!(m.run_menu(pick.clone()), None);
    assert_eq!(
        (m.messages.entries().count(), m.history.undo.len()),
        (logged + 1, steps + 1),
        "premise: the first pick links, logs once and is one step"
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let text = m.sets_doc.as_ref().unwrap().text();
    assert_eq!(m.run_menu(pick), None);
    assert_eq!(
        m.sets_doc.as_ref().unwrap().text(),
        text,
        "nothing is written"
    );
    assert_eq!(m.history.undo.len(), steps + 1, "no Undo step");
    assert_eq!(
        m.messages.entries().count(),
        logged + 1,
        "no second Info line: {:?}",
        m.messages
            .entries()
            .map(|e| e.text.clone())
            .collect::<Vec<_>>()
    );
}

/// Fix round 1 (I1 of the review): a link shows on the row of the slot it sits on, whatever kind the typed path's
/// file is. Unlink then acts on that slot.
#[test]
fn a_path_to_another_kind_on_slot_1_is_the_diffuse_rows_link() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let normal = member_game_path(&m, "arch/wall_n.png").unwrap();
    let file = normal.rsplit('\\').next().unwrap().to_string();
    m.set_slot_command(LEAF, 1, SlotCommand::Path(normal))
        .unwrap();
    select_set(&mut m, LEAF);
    let mut h = harness(m);
    let (diffuse, normal_row) = (slot_rect(&h, "Diffuse"), slot_rect(&h, "Normal"));
    let on = |h: &Harness<'static, AppModel>, row: egui::Rect, label: &str| {
        h.query_all_by_label(label)
            .any(|n| (n.rect().center().y - row.center().y).abs() < ROW_REACH)
    };
    assert!(on(&h, diffuse, &file), "the Diffuse row shows the file");
    assert!(
        h.query_by_label("Unlink Diffuse").is_some(),
        "the Diffuse row offers Unlink"
    );
    assert!(
        h.query_by_label("Unlink Normal").is_none(),
        "the Normal row is not Linked"
    );
    assert!(!on(&h, normal_row, &file));
    h.get_by_label("Unlink Diffuse").click();
    h.run();
    let v = views(h.state())
        .iter()
        .find(|v| v.id == LEAF)
        .unwrap()
        .clone();
    assert!(
        !v.linked.contains_key(&1),
        "Unlink cleared slot 1: {:?}",
        v.linked
    );
}

/// Fix round 1 (I2): the "from set" link stays inside the File cell beside a long file name, left of Unlink.
#[test]
fn a_long_linked_file_name_keeps_the_set_link_inside_its_cell() {
    use egui_kittest::kittest::NodeT;
    let long = "lacquer_with_a_very_long_name_that_cannot_fit_in_the_file_cell_beside_the_link_to_its_set_and_the_unlink_button_cnr.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &[(long, [128, 128, 255], Subtype::CoatNormal)]);
    m.run_menu(MenuAction::SlotLink {
        set: LEAF.into(),
        n: 7,
        item: format!("arch/{long}"),
    });
    select_set(&mut m, LEAF);
    const WIDTH: f32 = 1280.0;
    let mut h = harness_at(m, WIDTH);
    let unlink = h.get_by_label("Unlink Coat normal / Fuzz (slot 7)").rect();
    let link_name = "Open set arch/lacquer";
    let link = h
        .query_all_by_label_contains(link_name)
        .next()
        .expect("the set link");
    let link_rect = link.rect();
    let on_row = |r: &egui::Rect| (r.center().y - unlink.center().y).abs() < ROW_REACH;
    let file = h
        .query_all_by_label_contains(long.trim_end_matches(".png"))
        .map(|n| n.rect())
        .find(on_row)
        .expect("the file label on the linked row");
    // The restored window assert: nothing on the row reaches past the centre's right edge, Unlink and the Status dot
    // included.
    let full = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
    let margin = egui::Frame::central_panel(&h.ctx.global_style())
        .inner_margin
        .right as f32;
    let edge = full.intersect(h.ctx.content_rect()).right() - margin;
    assert!(
        unlink.max.x <= edge,
        "Unlink {unlink:?} passes the centre's edge {edge}"
    );
    // Final wave Group 6 (ledger 69): every control of the row right of the Sets column, a control that starts past
    // the edge included; the left bound is the Sets column's edge, not the centre rect the edge is taken from.
    let sets_right = sdc_gui::ui::panel_ids::panel_rect(&h.ctx, "sets")
        .expect("the Sets column")
        .right();
    let mut row_nodes = vec![];
    for role in [
        egui::accesskit::Role::Button,
        egui::accesskit::Role::Link,
        egui::accesskit::Role::Label,
        egui::accesskit::Role::Image,
        egui::accesskit::Role::GenericContainer,
    ] {
        row_nodes.extend(
            h.query_all_by_role(role)
                .filter(|n| n.accesskit_node().raw_bounds().is_some())
                .map(|n| n.rect())
                .filter(|r| on_row(r) && r.min.x >= sets_right && r.width() > 0.0),
        );
    }
    assert!(
        row_nodes.len() > 4,
        "found the row's controls {row_nodes:?}"
    );
    for r in &row_nodes {
        assert!(
            r.max.x <= edge,
            "row control {r:?} passes the centre's edge {edge}: Unlink {unlink:?}"
        );
    }
    // Both sides stay in the File cell, which ends where the Format cell (Unlink) starts: the file label, then the
    // link, and the link takes at most half of the cell.
    let cell_w = unlink.min.x - file.min.x;
    assert!(
        file.max.x <= link_rect.min.x + 0.5 && link_rect.max.x <= unlink.min.x,
        "file {file:?} then link {link_rect:?} inside the File cell ending at Unlink {unlink:?}"
    );
    assert!(
        link_rect.width() <= cell_w / 2.0 + 0.5 && file.width() >= link_rect.width(),
        "the link {link_rect:?} takes at most half of the {cell_w} px cell, the file {file:?} the rest"
    );
    // The accessible name keeps the full set name; the full visible text is on hover.
    let name = h
        .get_by_label_contains(link_name)
        .accesskit_node()
        .label()
        .expect("the link's name");
    let short = name
        .strip_prefix("Open set ")
        .and_then(|s| s.strip_suffix(" (Coat normal / Fuzz (slot 7))"))
        .unwrap_or_else(|| panic!("the name keeps the full set name and the slot: {name}"));
    assert!(short.len() > 60, "premise: a long set name, {short}");
    let full_text = format!("from set {short}");
    assert!(
        h.query_by_label(&full_text).is_none(),
        "premise: no tooltip yet"
    );
    h.get_by_label_contains(link_name).hover();
    h.run();
    assert!(
        h.query_all_by_label(&full_text).next().is_some(),
        "hovering the truncated link shows its full text"
    );
}

/// Fix round 1 (I3): a pinned slot refuses a slot command, so Unlink and Use this file are disabled, as the menu is.
#[test]
fn unlink_and_use_this_file_are_disabled_on_a_pinned_slot() {
    use egui_kittest::kittest::NodeT;
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.run_menu(MenuAction::SlotLink {
        set: LEAF.into(),
        n: 1,
        item: WALL_ALBEDO.into(),
    });
    m.set_slot_command("arch/wall", 2, SlotCommand::Clear)
        .unwrap();
    for (set, n) in [(LEAF, 1), ("arch/wall", 2)] {
        assert_eq!(
            m.run_menu(MenuAction::SlotLock {
                set: set.into(),
                n,
                on: true
            }),
            None
        );
    }
    select_set(&mut m, LEAF);
    let h = harness(m);
    assert!(h
        .get_by_label("Unlink Diffuse")
        .accesskit_node()
        .is_disabled());
    let mut m = h.into_state();
    select_set(&mut m, "arch/wall");
    let h = harness(m);
    assert!(h
        .get_by_label("Use wall_n.png for Normal")
        .accesskit_node()
        .is_disabled());
}

/// Fix round 1 (I1): a link is found by the game path `game_path_in` writes, whatever folder is opened. Opened at
/// `textures/arch`, the output key is `pbr/wall.dds` while the link is `textures\pbr\arch\wall.dds`.
#[test]
fn a_link_resolves_when_the_opened_folder_is_below_textures() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_at(
        d.path(),
        "arch",
        &[
            ("leaf_f.png", [200, 200, 200], Subtype::PbrFuzz),
            ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
        ],
    );
    assert_eq!(
        m.run_menu(MenuAction::SlotLink {
            set: "leaf".into(),
            n: 7,
            item: "lacq_cnr.png".into()
        }),
        None
    );
    let v = views(&m).iter().find(|v| v.id == "leaf").unwrap().clone();
    let l = &v.linked[&7];
    assert!(
        l.from.is_some() && l.item.as_deref() == Some("lacq_cnr.png"),
        "{l:?}"
    );
    assert_eq!(l.kind, Some(SlotKind::Coat), "{l:?}");
    assert!(matches!(
        slot_shown(&v, SlotKind::Coat),
        SlotShown::Linked(_)
    ));
    assert!(
        matches!(slot_shown(&v, SlotKind::Fuzz), SlotShown::Replaced { .. }),
        "the coat link is not shown on the Fuzz row"
    );
}

fn entry(m: &AppModel, id: &str) -> Value {
    let e = json_entries(m)
        .into_iter()
        .find(|(v, _)| v.id == id)
        .unwrap_or_else(|| panic!("no entry for {id}"))
        .1;
    document(std::slice::from_ref(&e)).to_value()["entries"][0].clone()
}

fn extra() -> Vec<(&'static str, [u8; 3], Subtype)> {
    vec![
        ("glow_g.png", [255, 200, 0], Subtype::PbrEmissive),
        ("bump_p.png", [128, 128, 128], Subtype::Height),
        ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
        ("silk_f.png", [200, 200, 200], Subtype::PbrFuzz),
        ("skin_s.png", [220, 120, 100], Subtype::PbrSubsurface),
    ]
}

fn link(m: &mut AppModel, n: u8, item: &str) {
    assert_eq!(
        m.run_menu(MenuAction::SlotLink {
            set: LEAF.into(),
            n,
            item: item.into()
        }),
        None
    );
}

/// The selected set's `control` is greyed, and hovering it says `reason` (the reason shows on hover only).
fn blocked_with_reason(m: AppModel, control: &str, reason: &str) {
    use egui_kittest::kittest::NodeT;
    let mut h = harness(m);
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.run();
    h.get_by_label(control).scroll_to_me();
    h.run();
    assert!(
        h.get_by_label(control).accesskit_node().is_disabled(),
        "{control} is greyed"
    );
    assert!(
        h.query_by_label_contains(reason).is_none(),
        "premise: on hover only"
    );
    h.get_by_label(control).hover();
    h.run();
    h.run();
    assert!(h.query_by_label_contains(reason).is_some(), "{reason}");
}

/// Whether the selected set's `control` is greyed.
fn greyed(m: AppModel, control: &str) -> (AppModel, bool) {
    use egui_kittest::kittest::NodeT;
    let mut h = harness(m);
    h.run();
    h.get_by_label(control).scroll_to_me();
    h.run();
    let off = h.get_by_label(control).accesskit_node().is_disabled();
    (h.into_state(), off)
}

#[test]
fn a_slot_linked_from_another_set_turns_its_feature_on() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    assert_eq!(
        entry(&m, LEAF).get("emissive"),
        None,
        "premise: no emissive before"
    );
    link(&mut m, 3, "arch/glow_g.png");
    assert_eq!(entry(&m, LEAF)["emissive"], json!(true));
    m.undo();
    assert_eq!(
        entry(&m, LEAF).get("emissive"),
        None,
        "one Undo takes the key away"
    );
}

#[test]
fn a_linked_height_turns_parallax_on() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    assert_eq!(
        entry(&m, LEAF).get("parallax"),
        None,
        "premise: no parallax before"
    );
    link(&mut m, 4, "arch/bump_p.png");
    assert_eq!(entry(&m, LEAF)["parallax"], json!(true));
}

#[test]
fn a_linked_coat_turns_multilayer_on_and_blocks_fuzz() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    link(&mut m, 7, "arch/lacq_cnr.png");
    let e = entry(&m, LEAF);
    assert_eq!(
        (e["multilayer"].clone(), e["coat_normal"].clone()),
        (json!(true), json!(true))
    );
    // The writer turns `fuzz_on` into the `fuzz` object, so that is the key that shows fuzz on.
    assert_eq!(e.get("fuzz"), None);
    select_set(&mut m, LEAF);
    blocked_with_reason(m, "Fuzz", "off: the set has a coat normal (_cnr)");
}

#[test]
fn a_linked_fuzz_turns_fuzz_on_and_blocks_the_coat_normal() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    select_set(&mut m, LEAF);
    // The coat normal's own row sits in the Multilayer group, which is not drawn while Multilayer is off, so the
    // block shows as the greyed Multilayer switch.
    let (mut m, off) = greyed(m, "Multilayer (coat)");
    assert!(!off, "premise: Multilayer is free before the link");
    link(&mut m, 7, "arch/silk_f.png");
    // The writer turns `fuzz_on` into the `fuzz` object, so that is the key that shows fuzz on.
    assert!(entry(&m, LEAF).get("fuzz").is_some());
    let (mut m, off) = greyed(m, "Multilayer (coat)");
    assert!(off, "a linked fuzz greys Multilayer");
    // Multilayer set by hand shows the Coat normal row, which the linked fuzz blocks with its own reason.
    m.set_json_value(LEAF, "multilayer", Some(json!(true)));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    blocked_with_reason(
        m,
        "Coat normal (_cnr)",
        "off: the set has a fuzz texture (_f)",
    );
}

#[test]
fn a_linked_subsurface_turns_subsurface_on() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    link(&mut m, 8, "arch/skin_s.png");
    assert_eq!(entry(&m, LEAF)["subsurface"], json!(true));
}

/// A link turns on the feature of the slot it fills, so two links to the other's kind keep both features.
#[test]
fn links_across_two_slots_keep_each_others_features() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    link(&mut m, 3, "arch/bump_p.png");
    link(&mut m, 4, "arch/glow_g.png");
    let e = entry(&m, LEAF);
    assert_eq!(e["emissive"], json!(true), "slot 3 is the emissive slot");
    assert_eq!(e["parallax"], json!(true), "slot 4 is the height slot");
}

/// A clear on one slot does not take away what a link on another slot gives.
#[test]
fn a_clear_on_one_slot_keeps_a_cross_slot_links_feature() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    link(&mut m, 3, "arch/bump_p.png");
    m.set_slot_command(LEAF, 4, SlotCommand::Clear).unwrap();
    let e = entry(&m, LEAF);
    assert_eq!(e["slot4"], json!(""), "premise: slot 4 is cleared");
    assert_eq!(e["emissive"], json!(true), "slot 3 still names its file");
    assert_eq!(e.get("parallax"), None, "slot 4 names none");
}

/// A link on game slot 5 fills no row, so it turns no feature on.
#[test]
fn a_link_on_a_slot_with_no_row_turns_no_feature_on() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    link(&mut m, 5, "arch/glow_g.png");
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert!(
        v.linked[&5].item.is_some() && v.linked[&5].row.is_none(),
        "premise: a link with an item and no row"
    );
    assert_eq!(entry(&m, LEAF).get("emissive"), None);
}

#[test]
fn a_typed_path_turns_no_feature_on() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    let before = entry(&m, LEAF);
    m.set_slot_command(LEAF, 3, SlotCommand::Path(r"textures\other\x_g.dds".into()))
        .unwrap();
    let after = entry(&m, LEAF);
    assert_eq!(after.get("emissive"), None);
    assert_eq!(
        after["slot3"],
        json!(r"textures\other\x_g.dds"),
        "the path itself is written"
    );
    assert_eq!(
        before
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| *k != "slot3")
            .count(),
        after
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| *k != "slot3")
            .count()
    );
}

#[test]
fn a_link_whose_source_set_goes_loses_its_feature_and_undo_brings_it_back() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    link(&mut m, 3, "arch/glow_g.png");
    assert_eq!(entry(&m, LEAF)["emissive"], json!(true));
    assert!(m.delete_set("arch/glow"));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(
        entry(&m, LEAF).get("emissive"),
        None,
        "no source set: the link no longer counts"
    );
    m.undo();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(
        entry(&m, LEAF)["emissive"],
        json!(true),
        "Undo restores the set and the key"
    );
}

#[test]
fn a_cleared_slot_turns_no_feature_on() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[("leaf_g.png", [255, 200, 0], Subtype::PbrEmissive)],
    );
    let v = views(&m).iter().find(|v| v.id == LEAF).unwrap().clone();
    assert!(
        matches!(v.slots.get(&SlotKind::Emissive), Some(SlotFill::Own { .. })),
        "premise: an own _g"
    );
    assert_eq!(
        entry(&m, LEAF)["emissive"],
        json!(true),
        "premise: the own _g turns emissive on"
    );
    m.set_slot_command(LEAF, 3, SlotCommand::Clear).unwrap();
    let e = entry(&m, LEAF);
    assert_eq!(e["slot3"], json!(""), "the JSON carries the clear command");
    assert_eq!(
        e.get("emissive"),
        None,
        "a cleared slot turns no feature on"
    );
    m.undo();
    assert_eq!(
        entry(&m, LEAF)["emissive"],
        json!(true),
        "one Undo brings the key back"
    );
}

// ---- Task 15a: Export reads the slots the editor shows ----

fn leaf(m: &AppModel) -> SetView {
    views(m).iter().find(|v| v.id == LEAF).unwrap().clone()
}

pub(crate) fn block_texts(m: &AppModel) -> Vec<String> {
    sdc_gui::model::pbr_export::export_blocks(m)
        .iter()
        .map(|i| i.text.clone())
        .collect()
}

/// Export the whole project as a user would; the entry whose `match1` is `match1` in the written JSON (`None`: no such
/// entry, or no JSON was written), and the export's notes.
fn exported_entry(m: &mut AppModel, match1: &str) -> (Option<Value>, String) {
    export_through(m);
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    let notes = m.export.notes.join("\n");
    let entry = std::fs::read_to_string(pgp_json_path(m))
        .ok()
        .and_then(|t| {
            let j: Value = serde_json::from_str(&t).unwrap();
            j["entries"]
                .as_array()?
                .iter()
                .find(|e| e["match1"] == match1)
                .cloned()
        });
    (entry, notes)
}

const LEAF_MATCH: &str = r"arch\leaf.dds";
const NO_HEIGHT: &str = "arch/leaf: parallax is on but the set has no height texture (_p)";

/// Each run has its own JSON name so a refused export cannot pass on an earlier file.
fn fresh_document(m: &mut AppModel, name: &str) -> Value {
    m.set_json_name(name);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let path = pgp_json_path(m);
    assert!(!path.exists(), "fresh export destination {path:?}");
    export_through(m);
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    let bytes = std::fs::read(&path)
        .unwrap_or_else(|e| panic!("{path:?}: {e}; {} {:?}", m.status_line, m.export.notes));
    serde_json::from_slice(&bytes).expect("written PGPatcher JSON")
}

fn disk_set<'a>(doc: &'a Value, match1: &str) -> &'a Value {
    doc["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["match1"] == match1)
        .unwrap_or_else(|| panic!("missing {match1} in {doc}"))
}

#[test]
fn linked_and_cleared_feature_defaults_change_the_json_on_disk() {
    for (n, file, subtype, feature) in [
        (3, "wall_g.png", Subtype::PbrEmissive, "emissive"),
        (4, "wall_p.png", Subtype::Height, "parallax"),
        (7, "wall_cnr.png", Subtype::CoatNormal, "multilayer"),
        (7, "wall_f.png", Subtype::PbrFuzz, "fuzz"),
        (8, "wall_s.png", Subtype::PbrSubsurface, "subsurface"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = no_albedo_pair_with(d.path(), &[(file, [128, 128, 255], subtype)]);
        let wall_match = r"arch\wall.dds";
        if subtype == Subtype::PbrFuzz {
            for set in ["arch/wall", LEAF] {
                m.set_json_value(set, "fuzz.weight", Some(json!(0.375)));
            }
        }
        let before = fresh_document(&mut m, "before");
        let own = disk_set(&before, wall_match);
        let enabled = own
            .get(feature)
            .unwrap_or_else(|| panic!("{file}: missing {feature} in {own}"));
        if feature == "fuzz" {
            assert_eq!(enabled["weight"], 0.375);
        } else {
            assert_eq!(enabled, &json!(true));
        }
        assert!(disk_set(&before, LEAF_MATCH).get(feature).is_none());
        let item = format!("arch/{file}");
        let path = member_game_path(&m, &item).unwrap();
        link(&mut m, n, &item);
        m.set_slot_command("arch/wall", n, SlotCommand::Clear)
            .unwrap();
        let after = fresh_document(&mut m, "after");
        let (linked, cleared) = (disk_set(&after, LEAF_MATCH), disk_set(&after, wall_match));
        let slot = format!("slot{n}");
        assert_eq!(linked[&slot], json!(path));
        assert_eq!(cleared[&slot], json!(""));
        assert_eq!(linked.get(feature), Some(enabled), "{file}: linked default");
        assert!(
            cleared.get(feature).is_none(),
            "{file}: cleared default in {cleared}"
        );
        if subtype == Subtype::CoatNormal {
            assert_eq!(linked["coat_normal"], true);
            assert!(cleared.get("coat_normal").is_none());
        }
    }
}

#[test]
fn explicit_off_and_a_stored_property_follow_feature_activation_on_disk() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[("glow_g.png", [255, 128, 0], Subtype::PbrEmissive)],
    );
    m.set_json_value(LEAF, "emissive_scale", Some(json!(2.5)));
    m.set_json_value(LEAF, "emissive", Some(json!(false)));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    link(&mut m, 3, "arch/glow_g.png");
    let off = fresh_document(&mut m, "explicit-off");
    let e = disk_set(&off, LEAF_MATCH);
    assert!(e["slot3"].is_string());
    assert!(e.get("emissive").is_none() && e.get("emissive_scale").is_none());
    assert_eq!(leaf(&m).settings["emissive"], false);
    m.set_json_value(LEAF, "emissive", None);
    let on = fresh_document(&mut m, "active");
    let e = disk_set(&on, LEAF_MATCH);
    assert_eq!(e["emissive"], true);
    assert_eq!(e["emissive_scale"], 2.5);
    m.set_slot_command(LEAF, 3, SlotCommand::Clear).unwrap();
    let clear = fresh_document(&mut m, "cleared");
    let e = disk_set(&clear, LEAF_MATCH);
    assert_eq!(e["slot3"], "");
    assert!(e.get("emissive").is_none() && e.get("emissive_scale").is_none());
    assert_eq!(leaf(&m).settings["emissive_scale"], 2.5);
    link(&mut m, 3, "arch/glow_g.png");
    assert_eq!(
        disk_set(&fresh_document(&mut m, "reactivated"), LEAF_MATCH)["emissive_scale"],
        2.5
    );
}

#[test]
fn a_linked_s_uses_the_subsurface_mode_of_its_destination_on_disk() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("textures/arch/plants")).unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("plants/fern.png", [20, 80, 20], Subtype::PbrAlbedo),
            ("skin_s.png", [200, 160, 150], Subtype::PbrSubsurface),
            ("glow_g.png", [255, 128, 0], Subtype::PbrEmissive),
        ],
    );
    let fern = "arch/plants/fern";
    let fern_match = r"arch\plants\fern.dds";
    let skin = "arch/skin_s.png";
    m.set_shader(fern, Some(engine::shader::Shader::PbrGrass.into()));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    for (set, n, item) in [
        (fern, 8, skin),
        (fern, 3, "arch/glow_g.png"),
        (LEAF, 8, skin),
    ] {
        assert_eq!(
            m.run_menu(MenuAction::SlotLink {
                set: set.into(),
                n,
                item: item.into()
            }),
            None
        );
    }
    let before = fresh_document(&mut m, "subsurface");
    let grass = disk_set(&before, fern_match);
    assert_eq!(
        grass["slot3"],
        member_game_path(&m, "arch/glow_g.png").unwrap()
    );
    assert_eq!(grass["slot8"], member_game_path(&m, skin).unwrap());
    assert_eq!(grass["subsurface_foliage"], true);
    assert!(grass.get("subsurface").is_none() && grass.get("emissive").is_none());
    let standard = disk_set(&before, LEAF_MATCH);
    assert_eq!(standard["subsurface"], true);
    assert!(standard.get("subsurface_foliage").is_none() && standard.get("coat_diffuse").is_none());
    m.set_json_value(LEAF, "multilayer", Some(json!(true)));
    m.set_slot_command(fern, 8, SlotCommand::Clear).unwrap();
    let after = fresh_document(&mut m, "coat");
    let coat = disk_set(&after, LEAF_MATCH);
    assert_eq!(coat["multilayer"], true);
    assert_eq!(coat["coat_diffuse"], true);
    assert!(coat.get("subsurface").is_none() && coat.get("subsurface_foliage").is_none());
    let grass = disk_set(&after, fern_match);
    assert_eq!(grass["slot8"], "");
    assert!(grass.get("subsurface_foliage").is_none());
}

#[test]
fn a_height_link_and_clear_change_the_scale_rows_for_both_landscapes() {
    use sdc_gui::model::bottom::{problems, At};
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("leaf.png", [80; 3], Subtype::PbrAlbedo),
            ("wall_p.png", [128; 3], Subtype::Height),
        ],
    );
    for id in [LEAF, "arch/wall"] {
        m.set_shader(id, Some(engine::shader::Shader::PbrLandscape.into()));
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    }
    m.set_json_value(LEAF, "displacement_scale", Some(json!(5.0)));
    let rows = |m: &mut AppModel| {
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        m.poll();
        let mut ids: Vec<_> = problems(m)
            .iter()
            .filter(|p| p.code == Some(Code::ChkParallaxScale))
            .map(|p| match &p.at {
                At::Set { id, .. } => id.clone(),
                at => panic!("scale warning at {at:?}"),
            })
            .collect();
        ids.sort();
        ids
    };
    assert!(rows(&mut m).is_empty(), "only wall owns a height");
    link(&mut m, 4, "arch/wall_p.png");
    let v = leaf(&m);
    assert!(v.json && v.linked[&4].item.as_deref() == Some("arch/wall_p.png"));
    assert_eq!(
        rows(&mut m),
        [LEAF, "arch/wall"],
        "linked height joins the comparison"
    );
    m.set_slot_command("arch/wall", 4, SlotCommand::Clear)
        .unwrap();
    assert!(
        rows(&mut m).is_empty(),
        "clearing the owned height removes both rows"
    );
    m.undo();
    assert_eq!(rows(&mut m), [LEAF, "arch/wall"], "Undo restores both rows");
}

/// R1 (a): Parallax set by hand on a set with no height of its own, and a height linked from another set: Export does
/// not refuse the set, and the written JSON carries the linked path and the key.
#[test]
fn export_takes_a_linked_height_for_parallax_set_by_hand() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    m.set_json_value(LEAF, "parallax", Some(json!(true)));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(
        block_texts(&m).iter().any(|b| b == NO_HEIGHT),
        "premise: {:?}",
        block_texts(&m)
    );
    link(&mut m, 4, "arch/bump_p.png");
    assert!(
        !block_texts(&m).iter().any(|b| b == NO_HEIGHT),
        "{:?}",
        block_texts(&m)
    );
    let path = member_game_path(&m, "arch/bump_p.png").unwrap();
    let (e, notes) = exported_entry(&mut m, LEAF_MATCH);
    let e = e.unwrap_or_else(|| panic!("no entry for arch/leaf: {notes}"));
    assert_eq!(
        (e["slot4"].clone(), e["parallax"].clone()),
        (json!(path), json!(true))
    );
}

/// R1 (a), a typed path no set writes: it fills the slot for the JSON and is never missing.
#[test]
fn export_takes_a_typed_height_path_for_parallax_set_by_hand() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_json_value(LEAF, "parallax", Some(json!(true)));
    m.set_slot_command(LEAF, 4, SlotCommand::Path(r"textures\other\x_p.dds".into()))
        .unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(
        !block_texts(&m).iter().any(|b| b == NO_HEIGHT),
        "{:?}",
        block_texts(&m)
    );
    let (e, notes) = exported_entry(&mut m, LEAF_MATCH);
    let e = e.unwrap_or_else(|| panic!("no entry for arch/leaf: {notes}"));
    assert_eq!(e["slot4"], json!(r"textures\other\x_p.dds"));
}

/// R1 (b): Parallax set by hand over an own height the user cleared: the JSON carries no height, so Export refuses the
/// set as it refuses any set with Parallax on and no height, and writes nothing.
#[test]
fn export_refuses_parallax_set_by_hand_over_a_cleared_height() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[("leaf_p.png", [128, 128, 128], Subtype::Height)],
    );
    m.set_json_value(LEAF, "parallax", Some(json!(true)));
    m.set_slot_command(LEAF, 4, SlotCommand::Clear).unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(
        matches!(
            leaf(&m).slots.get(&SlotKind::Height),
            Some(SlotFill::Own { .. })
        ),
        "premise: an own height"
    );
    assert!(
        block_texts(&m).iter().any(|b| b == NO_HEIGHT),
        "{:?}",
        block_texts(&m)
    );
    let (e, _) = exported_entry(&mut m, LEAF_MATCH);
    assert!(e.is_none(), "Export stopped: {e:?}");
    assert!(!pgp_json_path(&m).exists());
}

/// R1 (c): a set with both `_cnr` and `_f` whose slot 7 is linked: the JSON carries one file there, so there is no
/// clash, as the editor shows none.
#[test]
fn export_takes_a_linked_slot_7_over_an_own_cnr_and_f() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("leaf_cnr.png", [128, 128, 255], Subtype::CoatNormal),
            ("leaf_f.png", [200, 200, 200], Subtype::PbrFuzz),
            ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
        ],
    );
    let clash = "arch/leaf: _cnr and _f both use slot 7";
    assert!(
        block_texts(&m).iter().any(|b| b == clash),
        "premise: {:?}",
        block_texts(&m)
    );
    link(&mut m, 7, "arch/lacq_cnr.png");
    assert!(
        !block_texts(&m).iter().any(|b| b == clash),
        "{:?}",
        block_texts(&m)
    );
    let path = member_game_path(&m, "arch/lacq_cnr.png").unwrap();
    let (e, notes) = exported_entry(&mut m, LEAF_MATCH);
    let e = e.unwrap_or_else(|| panic!("no entry for arch/leaf: {notes}"));
    assert_eq!(e["slot7"], json!(path));
}

/// Ruling 3b-F10 (a), pinning 3b-F5: a typed path no set writes on slot 7 (`_cnr` + `_f`) or slot 3 (`_g` + `_sk`)
/// is the one path the JSON carries there, so the clash block goes and the written entry names the typed path.
#[test]
fn export_takes_a_typed_path_over_a_clashing_slot_7_or_3() {
    let cases = [
        (
            7u8,
            [
                ("leaf_cnr.png", Subtype::CoatNormal),
                ("leaf_f.png", Subtype::PbrFuzz),
            ],
            "arch/leaf: _cnr and _f both use slot 7",
        ),
        (
            3,
            [
                ("leaf_g.png", Subtype::PbrEmissive),
                ("leaf_sk.png", Subtype::SkinSk),
            ],
            "arch/leaf: _g and _sk both use slot 3",
        ),
    ];
    let typed = r"textures\other\typed.dds";
    for (n, files, clash) in cases {
        let d = tempfile::tempdir().unwrap();
        let extra: Vec<_> = files
            .iter()
            .map(|(f, s)| (*f, [128, 128, 255], *s))
            .collect();
        let mut m = no_albedo_pair_with(d.path(), &extra);
        assert!(
            block_texts(&m).iter().any(|b| b == clash),
            "premise (slot {n}): {:?}",
            block_texts(&m)
        );
        m.set_slot_command(LEAF, n, SlotCommand::Path(typed.into()))
            .unwrap();
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        assert!(
            !block_texts(&m).iter().any(|b| b == clash),
            "slot {n}: {:?}",
            block_texts(&m)
        );
        let (e, notes) = exported_entry(&mut m, LEAF_MATCH);
        let e = e.unwrap_or_else(|| panic!("slot {n}: no entry for arch/leaf: {notes}"));
        assert_eq!(e[format!("slot{n}")], json!(typed), "slot {n}");
    }
}

/// R1 (d): a clear over a fill that has no output path (a borrow from `arch/bump`, a set that is not PBR, so its
/// output has no explicit path): the JSON clears the slot, so nothing blocks on that path.
#[test]
fn export_takes_a_clear_over_a_fill_with_no_output_path() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    m.set_shader("arch/bump", Some(Shader::Default.into()));
    m.edit_docs("share", None, true, |_, s| {
        s.set_borrow(LEAF, 4, Some("arch/bump"))
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let no_path = "arch/leaf: slot4 borrows from arch/bump, which has no output path";
    assert!(
        block_texts(&m).iter().any(|b| b == no_path),
        "premise: {:?}",
        block_texts(&m)
    );
    // The menu's Clear drops a borrow (Note HC7); a `slot4 = ""` written over it (by hand, or kept from before the
    // borrow) clears the JSON's slot and keeps the borrow.
    m.set_json_value(LEAF, "slot4", Some(json!("")));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(
        matches!(
            leaf(&m).slots.get(&SlotKind::Height),
            Some(SlotFill::Borrowed { .. })
        ),
        "premise: the borrow stays"
    );
    assert!(
        !block_texts(&m).iter().any(|b| b.contains("slot4")),
        "{:?}",
        block_texts(&m)
    );
    let (e, notes) = exported_entry(&mut m, LEAF_MATCH);
    let e = e.unwrap_or_else(|| panic!("no entry for arch/leaf: {notes}"));
    assert_eq!(e["slot4"], json!(""));
}

/// R3: a link is looked up with PGPatcher's explicit-slot rule (`pgpsim` `slots.rs`: lower case, `textures\` put in
/// front unless it is there): `pbr\arch\wall.dds` names the file `textures\pbr\arch\wall.dds` names, and
/// `other\textures\pbr\arch\wall.dds` names another file.
#[test]
fn a_link_is_looked_up_with_the_games_slot_path_rule() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let game = member_game_path(&m, WALL_ALBEDO).unwrap();
    let bare = game
        .strip_prefix(r"textures\")
        .expect("premise: a textures path")
        .to_string();
    for (typed, from) in [
        (bare, Some("arch/wall")),
        (game.to_ascii_uppercase(), Some("arch/wall")),
        (format!(r"other\{game}"), None),
    ] {
        m.set_slot_command(LEAF, 1, SlotCommand::Path(typed.clone()))
            .unwrap();
        assert_eq!(leaf(&m).linked[&1].from.as_deref(), from, "{typed}");
    }
}

/// R3: every pick the From another set menu offers is shown as a link to its set and logs its Info line, a second
/// member of one kind included; an unslotted output named by hand is a link to its set too.
#[test]
fn every_pick_the_menu_offers_is_a_link_to_its_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("rock_n.png", [128, 128, 255], Subtype::PbrNormal),
            ("moss_n.png", [128, 128, 255], Subtype::PbrNormal),
            ("glass_m.png", [10, 20, 30], Subtype::ComplexMaterial),
        ],
    );
    for n in ["arch/rock_n.png", "arch/moss_n.png"] {
        m.decide(n, Answer::Green(GreenConvention::Directx));
    }
    m.edit_docs("two normals", None, true, |_, s| {
        s.add_member("arch/rock", "arch/moss_n.png")
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let rock = views(&m)
        .iter()
        .find(|v| v.id == "arch/rock")
        .unwrap()
        .clone();
    for k in ["arch/rock_n.png", "arch/moss_n.png"] {
        assert!(
            rock.members.iter().any(|x| x == k)
                && m.item(k).and_then(slot_of) == Some(SlotKind::Normal),
            "premise: arch/rock has two normals: {:?}",
            rock.members
        );
    }
    let picks: Vec<MenuAction> = m
        .slot_menu(LEAF, SlotKind::Normal)
        .into_iter()
        .filter(|e| matches!(e.action, MenuAction::SlotLink { .. }) && e.disabled.is_none())
        .map(|e| e.action)
        .collect();
    let picked = |item: &str| {
        picks
            .iter()
            .any(|a| matches!(a, MenuAction::SlotLink { item: i, .. } if i == item))
    };
    assert!(
        picked("arch/rock_n.png") && picked("arch/moss_n.png") && picked("arch/wall_n.png"),
        "premise: {picks:?}"
    );
    for a in picks {
        let MenuAction::SlotLink { item, .. } = &a else {
            unreachable!()
        };
        let set = views(&m)
            .iter()
            .find(|v| v.members.contains(item))
            .unwrap()
            .clone();
        let logged = m.messages.entries().count();
        assert_eq!(m.run_menu(a.clone()), None);
        match slot_shown(&leaf(&m), SlotKind::Normal) {
            SlotShown::Linked(l) => assert_eq!(l.from.as_deref(), Some(set.id.as_str()), "{item}"),
            other => panic!("{item}: {other:?}"),
        }
        let lines: Vec<String> = m.messages.entries().map(|e| e.text.clone()).collect();
        assert_eq!(lines.len(), logged + 1, "{item}: {lines:?}");
        assert!(
            lines[logged].ends_with(&format!("(from set {})", set.short)),
            "{item}: {lines:?}"
        );
        m.undo();
        // Ruling 3b-F21: the undo plans again, and the next pick waits for that plan.
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    }
    let glass = member_game_path(&m, "arch/glass_m.png").unwrap();
    m.set_slot_command(LEAF, 3, SlotCommand::Path(glass))
        .unwrap();
    let l = leaf(&m).linked[&3].clone();
    assert_eq!(
        (l.from.as_deref(), l.item.as_deref()),
        (Some("arch/glass"), Some("arch/glass_m.png")),
        "{l:?}"
    );
}

/// R4: a CS set whose statics are Never writes no PGPatcher entry, so a stored link or clear on it is no link and no
/// clear: no feature default, no missing-map row dropped, and an own file under `slotN = ""` shows as itself.
#[test]
fn a_set_the_statics_rule_drops_takes_no_link_and_no_clear() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    m.add_cs_block(LEAF, Kind::Txst);
    m.set_cs_statics(LEAF, Statics::Never);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(!m.pgp_entry_wanted(&leaf(&m)), "premise: no entry");
    assert!(needs_albedo(&m), "premise");
    link(&mut m, 1, WALL_ALBEDO);
    link(&mut m, 4, "arch/bump_p.png");
    m.set_slot_command(LEAF, 2, SlotCommand::Clear).unwrap();
    let v = leaf(&m);
    assert!(v.linked.is_empty(), "{:?}", v.linked);
    assert!(needs_albedo(&m), "the albedo row stays");
    assert_eq!(entry(&m, LEAF).get("parallax"), None, "no feature default");
    assert!(
        matches!(slot_shown(&v, SlotKind::Normal), SlotShown::Own { .. }),
        "{:?}",
        slot_shown(&v, SlotKind::Normal)
    );
    let never = fresh_document(&mut m, "never");
    disk_set(&never, r"arch\wall.dds");
    assert!(never["entries"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["match1"] != LEAF_MATCH));
    m.set_cs_statics(LEAF, Statics::Always);
    let always = fresh_document(&mut m, "always");
    let e = disk_set(&always, LEAF_MATCH);
    assert_eq!(e["slot4"], member_game_path(&m, "arch/bump_p.png").unwrap());
    assert_eq!(e["parallax"], true);
    assert_eq!(e["slot2"], "");
}

const REC_LEAF: &str = "textures/n/leaf";

/// Ruling 3b-F9: a PBR-picked no-albedo set `textures/n/leaf` (`_n` only) whose TXST record names the height
/// `textures/h/hgt_p.dds`, which the set `textures/h/hgt` writes, so the record borrows it into slot 4.
fn record_height_project(dir: &std::path::Path) -> AppModel {
    for f in ["textures/n/leaf_n.png", "textures/h/hgt_p.png"] {
        let p = dir.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([128u8, 128, 255]))
            .save(&p)
            .unwrap();
    }
    std::fs::write(
        dir.join("sdc-project.toml"),
        format!(
            "[[sets]]\nid = \"{REC_LEAF}\"\nshader = \"pbr\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\n\
             edid = \"L\"\nslot4 = \"textures/h/hgt_p.dds\"\n"
        ),
    )
    .unwrap();
    let mut m = opened_as_the_app(dir.to_path_buf(), dir.join("export"));
    m.decide("textures/h/hgt_p.png", Answer::Subtype(Subtype::Height));
    m.decide("textures/n/leaf_n.png", Answer::Subtype(Subtype::PbrNormal));
    m.decide(
        "textures/n/leaf_n.png",
        Answer::Green(GreenConvention::Directx),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m
}

/// Ruling 3b-F13 (withdrawing 3b-F9's record-fill clause): a stored `slot4` keeps the TXST record from filling slot 4
/// on every set, as on main a0e2610c, so on a set that writes no entry (statics Never) the record's borrowed height
/// goes and with it the Parallax default (that decision feeds the engine's inputs: JR14's one exception to R4). Once
/// the same set writes an entry, the command is what the JSON carries.
#[test]
fn a_stored_slot_command_keeps_a_record_fill_out_as_on_main() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    let typed = r"textures\other\x_p.dds";
    // Stored as the JSON editor stores them: the menu's Clear on a record fill turns the fill off instead (Note HG).
    for cmd in ["", typed] {
        let d = tempfile::tempdir().unwrap();
        let mut m = record_height_project(d.path());
        m.add_cs_block(REC_LEAF, Kind::Txst);
        m.set_cs_statics(REC_LEAF, Statics::Never);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let at = |m: &AppModel| set_views(m).into_iter().find(|v| v.id == REC_LEAF).unwrap();
        let v = at(&m);
        assert!(!m.pgp_entry_wanted(&v), "premise: no entry");
        assert!(
            matches!(v.slots.get(&SlotKind::Height), Some(SlotFill::Borrowed { from, .. }) if from == "textures/h/hgt"),
            "premise: the record borrows the height: {:?}",
            v.slots
        );
        let parallax = entry(&m, REC_LEAF).get("parallax").cloned();
        assert_eq!(parallax, Some(json!(true)), "premise: the default");
        m.set_json_value(REC_LEAF, "slot4", Some(json!(cmd)));
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let after = at(&m);
        // The whole maps, with only the record's slot-4 fill taken out: any other slot that went would fail here.
        let mut slots = v.slots.clone();
        assert!(slots.remove(&SlotKind::Height).is_some(), "premise");
        assert_eq!(
            after.slots, slots,
            "{cmd:?}: the record fill goes, as on main"
        );
        let mut filled = v.filled.clone();
        assert!(filled.remove(&4).is_some(), "premise: {:?}", v.filled);
        assert_eq!(after.filled, filled, "{cmd:?}: the record fills");
        assert_eq!(
            entry(&m, REC_LEAF).get("parallax"),
            None,
            "{cmd:?}: no height, no feature default"
        );
        // The same set writing an entry: the command is the JSON's slot 4.
        m.set_cs_statics(REC_LEAF, Statics::Always);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        assert!(m.pgp_entry_wanted(&at(&m)), "premise: an entry");
        assert_eq!(entry(&m, REC_LEAF)["slot4"], json!(cmd), "{cmd:?}");
    }
}

/// Ruling 3b-F9: the 3D preview simulates a set whose statics drop its entry from its candidate entry, which a stored
/// link or clear does not change (the editor shows the set's own files); once the set writes an entry, it does.
#[test]
fn the_preview_of_a_set_that_writes_no_entry_simulates_no_stored_slot_command() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    use sdc_gui::model::set_preview::fingerprint;
    for cmd in ["", r"textures\other\x_n.dds"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = no_albedo_pair(d.path());
        m.add_cs_block(LEAF, Kind::Txst);
        m.set_cs_statics(LEAF, Statics::Never);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let key = leaf(&m).key;
        let simulated = |m: &AppModel| {
            fingerprint(m, &key)
                .and_then(|f| f.entry)
                .expect("the preview simulates the candidate entry")
        };
        let before = simulated(&m);
        m.set_json_value(LEAF, "slot2", Some(json!(cmd)));
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        assert_eq!(simulated(&m), before, "{cmd:?}");
        m.set_cs_statics(LEAF, Statics::Always);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        assert_eq!(
            simulated(&m).slots.get(&2).map(String::as_str),
            Some(cmd),
            "{cmd:?}: an entry the set writes carries the command"
        );
    }
}

/// R4: on a target with no PGPatcher JSON a stored `slotN = ""` leaves the own file as it is: no dim chip, no "Left
/// out of the JSON" sentence.
#[test]
fn on_a_target_with_no_json_a_stored_clear_leaves_the_own_file_as_it_is() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_slot_command(LEAF, 2, SlotCommand::Clear).unwrap();
    assert!(
        matches!(
            slot_shown(&leaf(&m), SlotKind::Normal),
            SlotShown::Cleared { .. }
        ),
        "premise: cleared on cs"
    );
    m.set_target(engine::config::Target::Vanilla);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(
        matches!(
            slot_shown(&leaf(&m), SlotKind::Normal),
            SlotShown::Own { .. }
        ),
        "{:?}",
        slot_shown(&leaf(&m), SlotKind::Normal)
    );
    select_set(&mut m, LEAF);
    let h = harness(m);
    assert!(h.query_by_label_contains("Left out of the JSON").is_none());
}

/// R5: with slot 1 linked, the JSON names the linked albedo, so the mesh keeps nothing and the no-albedo Info row is
/// not raised.
#[test]
fn with_a_linked_slot_1_the_no_albedo_info_is_not_raised() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let keeps = |m: &AppModel| {
        sdc_gui::model::bottom::problems(m)
            .iter()
            .any(|p| p.text.starts_with("No albedo in this set"))
    };
    assert!(keeps(&m), "premise");
    link(&mut m, 1, WALL_ALBEDO);
    assert_eq!(
        entry(&m, LEAF)["slot1"],
        json!(member_game_path(&m, WALL_ALBEDO).unwrap()),
        "the JSON names the linked albedo"
    );
    assert!(!keeps(&m));
}

// ---- Task 15a fix round 1 (ruling 3b-F6): the planned-output index holds where each file is written ----

/// One layout of the index table: the project's PNGs (paths under the opened folder) and `sdc-project.toml`, the
/// producing output (its file name), the consumer's slot, the game location of the written DDS (`None`: under no
/// `textures` folder) and spellings that name no written file.
struct Layout {
    name: &'static str,
    files: &'static [&'static str],
    toml: &'static str,
    /// Files decided `pbr_albedo` after the folder is opened.
    albedos: &'static [&'static str],
    /// Other files decided by hand after the folder is opened: (file, sub-type).
    subtypes: &'static [(&'static str, Subtype)],
    out_name: &'static str,
    slot: u8,
    real: Option<&'static str>,
    invented: &'static [&'static str],
    /// JSON settings set after the folder is opened: (set id, key, value).
    json: &'static [(&'static str, &'static str, &'static str)],
}

const LAYOUTS: &[Layout] = &[
    Layout {
        name: "plain own output",
        files: &["textures/p/plain.png"],
        toml: "",
        albedos: &[],
        subtypes: &[],
        out_name: "plain.dds",
        slot: 1,
        real: Some(r"textures\p\plain.dds"),
        invented: &[],
        json: &[],
    },
    Layout {
        name: "packed output",
        files: &["textures/s/q_roughness.png", "textures/s/q_ao.png"],
        toml: "",
        albedos: &[],
        subtypes: &[],
        out_name: "q_rmaos.dds",
        slot: 6,
        real: Some(r"textures\pbr\s\q_rmaos.dds"),
        invented: &[r"textures\s\q_rmaos.dds"],
        json: &[],
    },
    Layout {
        name: "packed output mapped away, its set borrowing slot 6",
        // The lender is a PBR set, so the borrowed `_rmaos` has a path of its own (a borrow from a set that is not
        // PBR has none, and Export refuses it).
        files: &[
            "textures/s/q.png",
            "textures/s/q_roughness.png",
            "textures/s/q_ao.png",
            "textures/t/w_roughness.png",
            "textures/t/w_ao.png",
        ],
        toml: "[[sets]]\nid = \"textures/s/q\"\nshader = \"pbr\"\n[[sets]]\nid = \"textures/t/w\"\n[sets.borrow]\n\
               slot6 = \"textures/s/q\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"W\"\n\
               slot6 = \"textures/z/w_rmaos.dds\"\n",
        albedos: &["textures/s/q.png"],
        subtypes: &[],
        out_name: "w_rmaos.dds",
        slot: 6,
        real: Some(r"textures\z\w_rmaos.dds"),
        invented: &[r"textures\t\w_rmaos.dds"],
        json: &[],
    },
    Layout {
        name: "output mapped to another folder",
        files: &["textures/p/map.png"],
        toml: "[[sets]]\nid = \"textures/p/map\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"B\"\n\
               slot1 = \"textures/b/body.dds\"\n",
        albedos: &[],
        subtypes: &[],
        out_name: "body.dds",
        slot: 1,
        real: Some(r"textures\b\body.dds"),
        invented: &[r"textures\p\body.dds"],
        json: &[],
    },
    Layout {
        name: "output mapped under mod_a\\textures",
        files: &["mod_a/textures/m/x.png"],
        toml: "[[sets]]\nid = \"mod_a/textures/m/x\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"X\"\n\
               slot1 = \"textures/m2/y.dds\"\n",
        albedos: &[],
        subtypes: &[],
        out_name: "y.dds",
        slot: 1,
        real: Some(r"textures\m2\y.dds"),
        invented: &[r"textures\mod_a\textures\m2\y.dds", r"textures\m\y.dds"],
        json: &[],
    },
    Layout {
        name: "legacy output_name outside textures",
        files: &["arch/leaf.png"],
        toml: "[[sets]]\nid = \"arch/leaf\"\noutput_name = \"maple\"\n",
        albedos: &[],
        subtypes: &[],
        out_name: "maple.dds",
        slot: 1,
        real: None,
        invented: &[r"textures\arch\maple.dds"],
        json: &[],
    },
    Layout {
        name: "a folder whose Unicode lower case differs (I with a dot)",
        files: &["textures/\u{130}/plain.png"],
        toml: "",
        albedos: &[],
        subtypes: &[],
        out_name: "plain.dds",
        slot: 1,
        real: Some("textures\\\u{130}\\plain.dds"),
        invented: &["textures\\i\u{307}\\plain.dds"],
        json: &[],
    },
    Layout {
        name: "a PBR rename with an interior '.'",
        files: &["textures/k/rock.png"],
        toml: "[[sets]]\nid = \"textures/k/rock\"\nshader = \"pbr\"\n",
        albedos: &["textures/k/rock.png"],
        subtypes: &[],
        out_name: "wall.dds",
        slot: 1,
        real: Some(r"textures\stone\wall.dds"),
        invented: &[],
        json: &[("textures/k/rock", "rename", r"textures\stone\.\wall")],
    },
    Layout {
        name: "two textures folders: the first wins",
        files: &["mod_a/textures/a/textures/b.png"],
        toml: "",
        albedos: &[],
        subtypes: &[],
        out_name: "b.dds",
        slot: 1,
        real: Some(r"textures\a\textures\b.dds"),
        invented: &[r"textures\b.dds"],
        json: &[],
    },
    Layout {
        name: "a mapped fuzz map the engine renames (rock_fuzz to rock_f)",
        files: &["textures/r/rock_fuzz.png"],
        toml: "[[sets]]\nid = \"textures/r/rock\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"R\"\n\
               slot7 = \"textures/z/rock_fuzz.dds\"\n",
        albedos: &[],
        subtypes: &[("textures/r/rock_fuzz.png", Subtype::PbrFuzz)],
        out_name: "rock_f.dds",
        slot: 7,
        real: Some(r"textures\z\rock_f.dds"),
        invented: &[r"textures\z\rock_fuzz.dds"],
        json: &[],
    },
];

const CONSUMER: &str = "textures/c/con";

fn check_renamed_borrow(layout: &Layout, lender: &str, mod_root: &str, excluded: bool) {
    let d = tempfile::tempdir().unwrap();
    let mut m = layout_project(d.path(), layout);
    m.edit_docs("Borrow", None, true, |_, s| {
        s.set_borrow(CONSUMER, layout.slot, Some(lender))
    });
    m.set_group_excluded("Consumer", false).unwrap();
    let root = m.export_root().join(mod_root);
    let written = layout.real.unwrap();
    if excluded {
        m.move_to_group(
            &[lender.to_string()],
            sdc_gui::model::set_groups::GroupTarget::New("Lender".into()),
        )
        .unwrap();
        m.set_group_excluded("Lender", true).unwrap();
        bc1_dds(&root.join(written));
    }
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.export_group("Consumer");
    if m.review.is_some() {
        m.export_from_review();
    }
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    let path = pgp_json_path(&m);
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{e}: {:?}", m.export.notes));
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    let slot = disk_set(&doc, r"c\con.dds")[format!("slot{}", layout.slot)]
        .as_str()
        .unwrap();
    assert!(root.join(slot).is_file(), "JSON names missing file {slot}");
    assert_eq!(slot, written);
    if layout.slot == 7 {
        let own = disk_set(&doc, r"r\rock.dds")["slot7"].as_str().unwrap();
        assert!(
            root.join(own).is_file(),
            "lender's slot7 names missing file {own}"
        );
        assert_eq!(own, written);
    }
    if excluded {
        std::fs::rename(root.join(slot), root.join(layout.invented[0])).unwrap();
        m.set_json_name("missing");
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let (entry, notes) = exported_entry(&mut m, r"c\con.dds");
        assert!(entry.is_none(), "{entry:?}");
        assert!(
            notes.contains("not in JSON: textures/c/con (not exported yet)"),
            "{notes}"
        );
        assert!(
            notes.contains("not in JSON: textures/r/rock (not exported yet)"),
            "{notes}"
        );
    }
}

#[test]
fn renamed_borrow_writes_the_mapped_fuzz_jobs_filename() {
    let fuzz = LAYOUTS.iter().find(|l| l.out_name == "rock_f.dds").unwrap();
    check_renamed_borrow(fuzz, "textures/r/rock", "", false);
}

#[test]
fn renamed_borrow_checks_the_excluded_fuzz_jobs_exact_unicode_path() {
    let fuzz = LAYOUTS.iter().find(|l| l.out_name == "rock_f.dds").unwrap();
    let layout = Layout {
        toml: "[[sets]]\nid = \"textures/r/rock\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"R\"\n\
               slot7 = \"textures/İ/rock_fuzz.dds\"\n",
        real: Some(r"textures\İ\rock_f.dds"),
        invented: &[r"textures\İ\rock_fuzz.dds"],
        ..*fuzz
    };
    check_renamed_borrow(&layout, "textures/r/rock", "", true);
}

#[test]
fn renamed_borrow_writes_the_game_location_of_a_remapped_height() {
    let layout = Layout {
        files: &["mod_a/textures/r/rock_height.png"],
        toml: "[[sets]]\nid = \"mod_a/textures/r/rock\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"R\"\n\
               slot4 = \"textures/z/stone_p.dds\"\n",
        subtypes: &[("mod_a/textures/r/rock_height.png", Subtype::Height)],
        slot: 4,
        real: Some(r"textures\z\stone_p.dds"),
        ..LAYOUTS[0]
    };
    check_renamed_borrow(&layout, "mod_a/textures/r/rock", "mod_a", false);
}

#[test]
fn renamed_borrow_without_a_game_location_checks_the_path_the_game_reads() {
    let d = tempfile::tempdir().unwrap();
    let layout = Layout {
        files: &["arch/rock_p.png", "textures/n/leaf_g.png"],
        toml: "[[sets]]\nid = \"arch/rock\"\noutput_name = \"stone\"\n\
               [[sets]]\nid = \"textures/n/leaf\"\nshader = \"pbr\"\n[sets.borrow]\nslot4 = \"arch/rock\"\n",
        subtypes: &[("arch/rock_p.png", Subtype::Height), ("textures/n/leaf_g.png", Subtype::PbrEmissive)],
        ..LAYOUTS[0]
    };
    let mut m = layout_project(d.path(), &layout);
    m.set_group_excluded("Consumer", false).unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let (entry, notes) = exported_entry(&mut m, r"n\leaf.dds");
    assert!(
        m.export_root().join("arch/stone_p.dds").is_file(),
        "{notes}"
    );
    assert!(entry.is_none(), "file outside textures admitted {entry:?}");
    let textures = m.export_root().join("textures");
    bc1_dds(&textures.join("arch/stone_p.dds"));
    let (entry, notes) = exported_entry(&mut m, r"n\leaf.dds");
    let entry = entry.expect(&notes);
    assert!(textures.join(entry["slot4"].as_str().unwrap()).is_file());
}

#[test]
fn locked_boolean_slot_checks_the_derived_height_it_writes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = locked_height_project(d.path());
    let (entry, notes) = exported_entry(&mut m, r"n\leaf.dds");
    let root = m.export_root();
    assert!(root.join("arch/stone_p.dds").is_file(), "{notes}");
    assert!(
        entry.is_none(),
        "locked slot4 names a missing DDS: {entry:?}"
    );
    assert!(
        notes.contains("not in JSON: textures/n/leaf (not exported yet)"),
        "{notes}"
    );
    bc1_dds(&root.join("textures/arch/stone_p.dds"));
    let doc = fresh_document(&mut m, "present");
    let entry = disk_set(&doc, r"n\leaf.dds");
    assert_eq!(entry["lock_parallax"], true);
    let slot = entry["slot4"].as_str().unwrap();
    assert_eq!(slot, r"arch\stone_p.dds");
    assert!(root.join("textures").join(slot).is_file());
}

#[test]
fn staging_textures_above_the_export_folder_is_outside_the_game_path() {
    let d = tempfile::tempdir().unwrap();
    let mut m = locked_height_project(&d.path().join("source"));
    let pack = d.path().join("textures/stage/Pack");
    m.set_export_folder(pack.clone());
    let doc = fresh_document(&mut m, "staged");
    let match1 = r"n\leaf.dds";
    assert!(pack.join("arch/stone_p.dds").is_file());
    assert!(
        doc["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["match1"] != match1),
        "staging folder admitted a missing game slot: {doc}"
    );
    bc1_dds(&pack.join("textures/arch/stone_p.dds"));
    let doc = fresh_document(&mut m, "installed");
    let slot = disk_set(&doc, match1)["slot4"].as_str().unwrap();
    assert_eq!(slot, r"arch\stone_p.dds");
    assert!(pack.join("textures").join(slot).is_file());
}

#[test]
fn excluded_legacy_lender_needs_its_physical_height_as_well_as_the_game_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = locked_height_project(d.path());
    m.move_to_group(
        &["arch/rock".into()],
        sdc_gui::model::set_groups::GroupTarget::New("Lender".into()),
    )
    .unwrap();
    m.set_group_excluded("Lender", true).unwrap();
    let root = m.export_root();
    bc1_dds(&root.join("textures/arch/stone_p.dds"));
    let physical = root.join("arch/stone_p.dds");
    let doc = fresh_document(&mut m, "excluded");
    assert!(!physical.exists());
    let match1 = r"n\leaf.dds";
    assert!(
        doc["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["match1"] != match1),
        "unrelated game file admitted the missing lender: {doc}"
    );
    bc1_dds(&physical);
    let doc = fresh_document(&mut m, "restored");
    let slot = disk_set(&doc, match1)["slot4"].as_str().unwrap();
    assert_eq!(slot, r"arch\stone_p.dds");
    assert!(root.join("textures").join(slot).is_file());
}

#[test]
fn renamed_albedo_keeps_the_interior_dot_in_its_published_slot() {
    let d = tempfile::tempdir().unwrap();
    let layout = LAYOUTS.iter().find(|l| l.out_name == "wall.dds").unwrap();
    let mut m = layout_project(d.path(), layout);
    let doc = fresh_document(&mut m, "renamed");
    let slot = disk_set(&doc, r"k\rock.dds")["slot1"].as_str().unwrap();
    assert!(m.export_root().join(slot).is_file());
    assert_eq!(slot, r"textures\stone\.\wall.dds");
}

#[test]
fn excluded_slot7_clash_checks_both_jobs_under_their_mod() {
    let d = tempfile::tempdir().unwrap();
    let id = "mod_a/textures/arch/lacq";
    let layout = Layout {
        files: &[
            "mod_a/textures/arch/lacq_cnr.png",
            "mod_a/textures/arch/lacq_f.png",
        ],
        // SA2: a stored name leaves the files where the set has them without one, the mod's folder under `textures\pbr`.
        toml: "[[sets]]\nid = \"mod_a/textures/arch/lacq\"\nshader = \"pbr\"\noutput_name = \"lacq\"\n",
        subtypes: &[
            ("mod_a/textures/arch/lacq_cnr.png", Subtype::CoatNormal),
            ("mod_a/textures/arch/lacq_f.png", Subtype::PbrFuzz),
        ],
        ..LAYOUTS[0]
    };
    let mut m = layout_project(d.path(), &layout);
    m.move_to_group(
        &[id.into()],
        sdc_gui::model::set_groups::GroupTarget::New("Clash".into()),
    )
    .unwrap();
    m.set_group_excluded("Clash", true).unwrap();
    m.set_group_excluded("Consumer", false).unwrap();
    let root = m.export_root();
    let folder = root.join("textures/pbr/mod_a/textures/arch");
    for name in ["lacq_f.dds", "lacq_cnr.dds"] {
        bc1_dds(&folder.join(name));
    }
    let doc = fresh_document(&mut m, "clash");
    let match1 = r"mod_a\textures\arch\lacq.dds";
    let slot = disk_set(&doc, match1)["slot7"].as_str().unwrap();
    assert_eq!(slot, r"textures\pbr\mod_a\textures\arch\lacq_f.dds");
    assert!(root.join(slot).is_file());
    // A file beside the source, where the set had it before, counts for nothing.
    bc1_dds(&root.join("mod_a/textures/arch/lacq_cnr.dds"));
    let coat = folder.join("lacq_cnr.dds");
    std::fs::rename(&coat, coat.with_extension("saved")).unwrap();
    let doc = fresh_document(&mut m, "missing_coat");
    assert!(doc["entries"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["match1"] != match1));
    assert!(m
        .export
        .notes
        .contains(&format!("not in JSON: {id} (not exported yet)")));
}

fn rock_height(root: &std::path::Path, input: &str, export: std::path::PathBuf) -> AppModel {
    let file = root.join(input);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    image::RgbImage::new(64, 64).save(file).unwrap();
    let mut m = opened_as_the_app(root.to_path_buf(), export);
    m.decide(input, Answer::Subtype(Subtype::Height));
    let id = views(&m)[0].id.clone();
    m.set_shader(&id, Some(engine::shader::Shader::Pbr.into()));
    m
}

/// Maps the set of `rock_height` to a record that names no height, so that file keeps its own place (HG5d).
fn map_without_a_height(m: &mut AppModel) {
    let map = sdc_gui::sets_doc::TxstMap {
        plugin: "a.esp".into(),
        formid: "1".into(),
        edid: "Rock".into(),
        slots: [(1, "textures/armor/rock.dds".into())].into(),
        base: None,
    };
    let id = views(m)[0].id.clone();
    m.map_record(&id, map).unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
}

#[test]
fn in_place_height_uses_its_job_beside_the_source() {
    use engine::events::{Reporter, VecSink};
    use sdc_gui::model::pbr_export::{finish, prepare, Finish};
    let d = tempfile::tempdir().unwrap();
    let data = d.path().join("Mod");
    let textures = data.join("textures");
    // The GUI's Export button refuses this layout. Exercise the finalizer with the engine's real rows.
    let mut m = rock_height(&textures, "armor/rock_p.png", textures.clone());
    map_without_a_height(&mut m);
    let pending = prepare(&m).unwrap();
    let sink = std::sync::Arc::new(VecSink::default());
    let reporter = Reporter::new(sink.clone(), "in-place");
    let session = session();
    let cancel = engine::api::CancelToken::default();
    let plan = session
        .plan(m.request().unwrap(), &reporter, &cancel)
        .unwrap();
    session.run(plan, &reporter, &cancel).unwrap();
    for event in sink.take() {
        m.export.on_event(event);
    }
    assert!(textures.join("armor/rock_p.dds").is_file());
    let mut fin = sdc_gui::model::export::Finishing::default();
    assert!(
        matches!(
            finish(&pending, &m.export.rows, None, None, &mut fin),
            Finish::Written(..)
        ),
        "{:?}",
        fin.notes
    );
    let doc: Value = serde_json::from_slice(&std::fs::read(pending.path).unwrap()).unwrap();
    let slot = disk_set(&doc, r"armor\rock.dds")["slot4"].as_str().unwrap();
    assert_eq!(slot, r"textures\armor\rock_p.dds");
    assert!(data.join(slot).is_file());
}

#[test]
fn a_height_from_a_folder_in_capitals_is_named_where_it_is_written() {
    let d = tempfile::tempdir().unwrap();
    let export = d.path().join("export");
    let mut m = rock_height(d.path(), "textures/Armor/rock_p.png", export.clone());
    let check = |m: &mut AppModel, name: &str, want: &str| {
        let doc = fresh_document(m, name);
        let slot = disk_set(&doc, r"armor\rock.dds")["slot4"].as_str().unwrap();
        assert!(export.join(slot).is_file(), "{name}");
        assert_eq!(slot, want, "{name}");
    };
    check(&mut m, "unmapped", r"textures\pbr\Armor\rock_p.dds");
    map_without_a_height(&mut m);
    check(&mut m, "mapped", r"textures\armor\rock_p.dds");
}

#[cfg(windows)]
#[test]
fn in_place_mapped_height_keeps_the_inner_textures_folder() {
    check_in_place_mapped_height("Mod", "ModAlias/textures");
}

#[cfg(windows)]
#[test]
fn in_place_mapped_height_through_a_junction_to_textures_uses_the_resolved_root() {
    check_in_place_mapped_height(r"Mod\textures", "ModAlias");
}

#[cfg(windows)]
fn check_in_place_mapped_height(junction_target: &str, export: &str) {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    let d = tempfile::tempdir().unwrap();
    let textures = d.path().join("Mod/textures");
    std::fs::create_dir_all(&textures).unwrap();
    let junction = std::process::Command::new("cmd")
        .current_dir(d.path())
        .args(["/C", "mklink", "/J", "ModAlias", junction_target])
        .output()
        .unwrap();
    assert!(junction.status.success(), "{junction:?}");
    std::fs::write(
        textures.join("sdc-project.toml"),
        "[[sets]]\nid = 'armor/rock'\nshader = 'pbr'\n[sets.txst]\n\
         plugin = 'a.esp'\nformid = '1'\nedid = 'R'\nslot4 = 'textures/armor/textures/stone_p.dds'\n",
    )
    .unwrap();
    let mut m = rock_height(&textures, "armor/rock_p.png", d.path().join(export));
    m.add_cs_block("armor/rock", Kind::Txst);
    m.set_cs_statics("armor/rock", Statics::Always);
    let doc = fresh_document(&mut m, "mapped");
    assert!(textures.join("armor/textures/stone_p.dds").is_file());
    let slot = disk_set(&doc, r"armor\rock.dds")["slot4"].as_str().unwrap();
    let rel = slot.strip_prefix(r"textures\").unwrap_or(slot);
    assert!(
        textures.join(rel).is_file(),
        "JSON names missing file {slot}"
    );
    assert_eq!(slot, r"armor\textures\stone_p.dds");
}

#[test]
fn owned_albedo_omits_the_slot_for_a_unicode_case_only_rename() {
    let d = tempfile::tempdir().unwrap();
    let layout = Layout {
        files: &["textures/k/rock.png"],
        albedos: &["textures/k/rock.png"],
        json: &[
            ("textures/k/rock", "match1", r"stone\É"),
            ("textures/k/rock", "rename", r"textures\pbr\stone\é"),
        ],
        ..LAYOUTS[0]
    };
    let mut m = layout_project(d.path(), &layout);
    let doc = fresh_document(&mut m, "lowercase");
    assert!(m.export_root().join(r"textures\pbr\stone\é.dds").is_file());
    let entry = disk_set(&doc, r"stone\É.dds");
    assert!(entry.get("slot1").is_none(), "{entry}");
    // The complete JSON written by main (68574cfc) for this match and rename.
    assert_eq!(
        sdc_gui::model::history::sha256_of(&pgp_json_path(&m)).as_deref(),
        Some("6693a7adf2314b937a4cdb3fcdac87c8226504b97cf584ea2265bd4dfc1c89aa")
    );
}

#[cfg(windows)]
mod mapped_slot_matrix {
    use super::*;
    use engine::events::{Reporter, VecSink};
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    use sdc_gui::model::pbr_export::{finish, prepare, Finish};
    use std::fs;

    #[test]
    fn separate() {
        check("separate");
    }

    #[test]
    fn in_place() {
        check("in_place");
    }

    #[test]
    fn parent_junction() {
        check("parent_junction");
    }

    #[test]
    fn payload_junction() {
        check("payload_junction");
    }

    fn check(layout: &str) {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("Mod");
        fs::create_dir(&data).unwrap();
        let textures = data.join("textures");
        let junction = |link, target| {
            let result = std::process::Command::new("cmd")
                .current_dir(d.path())
                .args(["/C", "mklink", "/J", link, target])
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
        };
        let export = match layout {
            "separate" => d.path().join("export"),
            "in_place" => textures.clone(),
            "parent_junction" => {
                junction("ModAlias", "Mod");
                d.path().join("ModAlias/textures")
            }
            "payload_junction" => {
                fs::create_dir(d.path().join("Payload")).unwrap();
                junction(r"Mod\textures", "Payload");
                d.path().join("Payload")
            }
            _ => unreachable!(),
        };
        let (input, prefix, installed) = if layout == "separate" {
            (&data, "textures/", export.join("textures"))
        } else {
            (&textures, "", textures.clone())
        };
        fs::create_dir_all(textures.join("armor")).unwrap();
        let owner = format!("{prefix}armor/rock");
        let borrow = format!("{prefix}armor/borrow");
        let pick = format!("{prefix}armor/pick");
        let height = format!("{owner}_p.png");
        for key in [&height, &format!("{borrow}.png"), &format!("{pick}.png")] {
            image::RgbImage::new(64, 64).save(input.join(key)).unwrap();
        }
        fs::write(input.join("sdc-project.toml"), format!(
            "[[sets]]\nid = '{owner}'\nshader = 'pbr'\n[sets.txst]\nplugin = 'a.esp'\nformid = '1'\nedid = 'R'\n\
             slot4 = 'textures/armor/textures/stone_p.dds'\n[[sets]]\nid = '{borrow}'\nshader = 'pbr'\n\
             [sets.borrow]\nslot4 = '{owner}'\n[[sets]]\nid = '{pick}'\nshader = 'pbr'\n"
        )).unwrap();
        let mut m = opened_as_the_app(input.clone(), export);
        m.decide(&height, Answer::Subtype(Subtype::Height));
        for id in [&borrow, &pick] {
            m.decide(&format!("{id}.png"), Answer::Subtype(Subtype::PbrAlbedo));
        }
        m.add_cs_block(&owner, Kind::Txst);
        m.set_cs_statics(&owner, Statics::Always);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let choice = m
            .slot_menu(&pick, SlotKind::Height)
            .into_iter()
            .find(|e| matches!(&e.action, MenuAction::SlotLink { item, .. } if item == &height))
            .unwrap();
        assert_eq!(choice.disabled, None);
        assert_eq!(m.run_menu(choice.action), None);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));

        // The same-folder GUI guard precedes the engine. Give the real finalizer the engine's run rows.
        let pending = prepare(&m).unwrap();
        let sink = std::sync::Arc::new(VecSink::default());
        let reporter = Reporter::new(sink.clone(), layout);
        let session = session();
        let cancel = engine::api::CancelToken::default();
        let plan = session
            .plan(m.request().unwrap(), &reporter, &cancel)
            .unwrap();
        session.run(plan, &reporter, &cancel).unwrap();
        for event in sink.take() {
            m.export.on_event(event);
        }
        let mut fin = sdc_gui::model::export::Finishing::default();
        assert!(
            matches!(
                finish(&pending, &m.export.rows, None, None, &mut fin),
                Finish::Written(..)
            ),
            "{:?}",
            fin.notes
        );
        let doc: Value = serde_json::from_slice(&fs::read(&pending.path).unwrap()).unwrap();
        let mut missing = Vec::new();
        for name in ["rock", "borrow", "pick"] {
            let slot = disk_set(&doc, &format!(r"armor\{name}.dds"))["slot4"]
                .as_str()
                .unwrap();
            let lower = slot.to_ascii_lowercase();
            let rel = lower.strip_prefix(r"textures\").unwrap_or(&lower);
            if let Err(err) = fs::File::open(installed.join(rel)) {
                missing.push(format!("{name}: {slot} ({err})"));
            }
        }
        assert!(
            missing.is_empty(),
            "{layout}: opening published slot4: {missing:?}"
        );
        assert_eq!(
            views(&m).iter().find(|v| v.id == pick).unwrap().linked[&4]
                .item
                .as_deref(),
            Some(height.as_str())
        );
        // A successful height row must not vouch for a different string in the pending document.
        if layout == "separate" {
            for (id, name) in [(&owner, "rock"), (&borrow, "borrow"), (&pick, "pick")] {
                let mut bad = pending.clone();
                bad.path = pending.path.with_file_name(format!("bad-{name}.json"));
                let (_, _, entry) = bad
                    .entries
                    .iter_mut()
                    .find(|(set, _, _)| set == id)
                    .unwrap();
                entry.slots.insert(4, r"textures\stone_p.dds".into());
                let mut fin = sdc_gui::model::export::Finishing::default();
                assert!(
                    matches!(
                        finish(&bad, &m.export.rows, None, None, &mut fin),
                        Finish::Written(..)
                    ),
                    "{:?}",
                    fin.notes
                );
                let doc: Value = serde_json::from_slice(&fs::read(bad.path).unwrap()).unwrap();
                assert!(
                    doc["entries"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|entry| entry["match1"] != format!(r"armor\{name}.dds")),
                    "{name}: successful row admitted a different slot4: {doc}"
                );
                assert!(
                    fin.notes
                        .contains(&format!("not in JSON: {id} (not exported yet)")),
                    "{:?}",
                    fin.notes
                );
            }
        }
    }
}

#[test]
fn unlink_replans_the_record_normal_before_export() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    let d = tempfile::tempdir().unwrap();
    let layout = Layout {
        files: &["textures/n/leaf_p.png", "textures/r/rock_n.png"],
        toml: "[[sets]]\nid = \"textures/n/leaf\"\nshader = \"pbr\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"L\"\n\
               slot2 = \"textures/r/rock_n.dds\"\n[[sets]]\nid = \"textures/r/rock\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"2\"\nedid = \"R\"\n\
               slot2 = \"textures/r/rock_n.dds\"\n",
        subtypes: &[("textures/n/leaf_p.png", Subtype::Height), ("textures/r/rock_n.png", Subtype::Normal)],
        ..LAYOUTS[0]
    };
    let mut m = layout_project(d.path(), &layout);
    m.decide(
        "textures/r/rock_n.png",
        Answer::Green(GreenConvention::Directx),
    );
    settle(&mut m);
    m.set_slot_command(
        REC_LEAF,
        2,
        SlotCommand::Path(r"textures\other\x_n.dds".into()),
    )
    .unwrap();
    m.add_cs_block(REC_LEAF, Kind::Txst);
    m.set_cs_statics(REC_LEAF, Statics::Always);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.inputs_settled() && !borrowed_normal(&m).contains_key(REC_LEAF));
    select_set(&mut m, REC_LEAF);
    let mut h = harness(m);
    h.get_by_label("Unlink Normal").click();
    h.step();
    let m = h.state_mut();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(borrowed_normal(m)[REC_LEAF], "textures/r/rock");
    assert!(m.inputs_settled(), "Unlink left the installed plan stale");
    let (entry, notes) = exported_entry(m, r"n\leaf.dds");
    assert_eq!(entry.expect(&notes)["slot2"], r"textures\r\rock_n.dds");
}

/// `layout` opened as the app opens a folder, with a PBR consumer `textures/c/con` (an albedo) in an excluded group,
/// so it writes an entry but no file and blocks nothing.
fn layout_project(dir: &std::path::Path, layout: &Layout) -> AppModel {
    for f in layout.files.iter().chain(&["textures/c/con.png"]) {
        let p = dir.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 4) as u8, 90u8])
        })
        .save(&p)
        .unwrap();
    }
    let toml = format!(
        "{}[[sets]]\nid = \"{CONSUMER}\"\nshader = \"pbr\"\n",
        layout.toml
    );
    std::fs::write(dir.join("sdc-project.toml"), toml).unwrap();
    let mut m = opened_as_the_app(dir.to_path_buf(), dir.join("export"));
    for f in layout.albedos.iter().chain(&["textures/c/con.png"]) {
        m.decide(f, Answer::Subtype(Subtype::PbrAlbedo));
    }
    for (f, s) in layout.subtypes {
        m.decide(f, Answer::Subtype(*s));
    }
    for (set, key, value) in layout.json {
        m.set_json_value(set, key, Some(json!(value)));
    }
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let ids = vec![CONSUMER.to_string()];
    m.move_to_group(
        &ids,
        sdc_gui::model::set_groups::GroupTarget::New("Consumer".into()),
    )
    .expect("grouped");
    m.set_group_excluded("Consumer", true).unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m
}

pub(crate) fn locked_height_project(dir: &std::path::Path) -> AppModel {
    let layout = Layout {
        files: &["arch/rock_p.png", "textures/n/leaf_g.png"],
        toml: "[[sets]]\nid = \"arch/rock\"\noutput_name = \"stone\"\n\
               [[sets]]\nid = \"textures/n/leaf\"\nshader = \"pbr\"\nlock_parallax = true\nslot4 = false\n\
               [sets.borrow]\nslot4 = \"arch/rock\"\n",
        subtypes: &[("arch/rock_p.png", Subtype::Height), ("textures/n/leaf_g.png", Subtype::PbrEmissive)],
        ..LAYOUTS[0]
    };
    let mut m = layout_project(dir, &layout);
    m.set_group_excluded("Consumer", false).unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m
}

#[test]
fn a_link_uses_the_first_writer_in_display_order_when_game_paths_coincide() {
    let d = tempfile::tempdir().unwrap();
    let files = &["east/textures/p/plain.png", "west/textures/p/plain.png"];
    let layout = Layout {
        files,
        ..LAYOUTS[0]
    };
    let mut m = layout_project(d.path(), &layout);
    let game = r"textures\p\plain.dds";
    for item in files {
        assert_eq!(member_game_path(&m, item).unwrap(), game);
    }
    assert_ne!(
        m.item(files[0]).unwrap().job.as_ref().unwrap().output,
        m.item(files[1]).unwrap().job.as_ref().unwrap().output,
        "distinct DDS files provide the same game path"
    );
    m.set_slot_command(CONSUMER, 1, SlotCommand::Path(game.into()))
        .unwrap();
    for item in files {
        let first = item.trim_end_matches(".png");
        let order = vec![first.to_string()];
        m.edit_docs("Order sets", None, true, |_, s| s.set_order(&order));
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let v = views(&m);
        let link = &v.iter().find(|v| v.id == CONSUMER).unwrap().linked[&1];
        assert_eq!(
            (link.from.as_deref(), link.item.as_deref()),
            (Some(first), Some(*item))
        );
    }
}

/// Every `.dds` under `root`, `/`-separated and relative to it.
fn dds_under(root: &std::path::Path) -> Vec<String> {
    let mut out = vec![];
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        let entries = std::fs::read_dir(&d).unwrap_or_else(|e| panic!("{}: {e}", d.display()));
        for e in entries {
            let p = e.unwrap_or_else(|e| panic!("{}: {e}", d.display())).path();
            if p.is_dir() {
                todo.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dds")) {
                out.push(
                    p.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    out
}

/// The game location of `rel` (a path under the export folder): from its first `textures` folder on, lower case,
/// backslashes; `None` under no `textures` folder.
fn game_location(rel: &str) -> Option<String> {
    let parts: Vec<String> = rel
        .split(['/', '\\'])
        .map(str::to_ascii_lowercase)
        .collect();
    let i = parts.iter().position(|c| c == "textures")?;
    Some(parts[i..].join("\\"))
}

/// Ruling 3b-F6: for each layout, after a real export into a fresh folder, every index key names a DDS the export
/// wrote at that game location, every written DDS that has a game location is a key, and a consumer whose slot names
/// the real path gets the producing job as a dependency while one naming an invented spelling gets an external path.
#[test]
fn the_output_index_holds_where_each_file_is_written() {
    use sdc_gui::model::txst_map::written_output_index;
    for layout in LAYOUTS {
        let d = tempfile::tempdir().unwrap();
        let mut m = layout_project(d.path(), layout);
        let case = layout.name;
        let producer = m
            .items
            .iter()
            .find(|i| {
                i.job
                    .as_ref()
                    .is_some_and(|j| j.output.file_name().is_some_and(|n| n == layout.out_name))
            })
            .unwrap_or_else(|| panic!("{case}: premise: an item writes {}", layout.out_name))
            .clone();
        let set = views(&m)
            .iter()
            .find(|v| v.members.contains(&producer.key))
            .unwrap_or_else(|| panic!("{case}: premise: the producer has a set"))
            .id
            .clone();
        export_through(&mut m);
        assert!(m.wait_idle(std::time::Duration::from_secs(120)));
        let notes = m.export.notes.join("\n");
        assert!(
            m.export_root().is_dir(),
            "{case}: premise: the export ran: {notes} {:?} {}",
            block_texts(&m),
            m.status_line
        );
        let written = dds_under(&m.export_root());
        assert!(
            written.iter().any(|f| f.ends_with(layout.out_name)),
            "{case}: premise: the export wrote {}: {written:?} {notes}",
            layout.out_name
        );
        let index = written_output_index(&m);
        let keys: Vec<&str> = index.iter().map(|(k, _, _)| k.as_str()).collect();
        // The consumer is left out of this run, so its own planned output is a key with no file yet; the export at
        // the end includes it and checks every key.
        for (k, _, _) in index.iter().filter(|(_, s, _)| s != CONSUMER) {
            assert!(
                written
                    .iter()
                    .any(|f| game_location(f).as_deref() == Some(k.as_str())),
                "{case}: key {k} names no written DDS: {written:?}"
            );
        }
        for f in &written {
            if let Some(g) = game_location(f) {
                assert!(
                    keys.contains(&g.as_str()),
                    "{case}: {f} is no key: {keys:?}"
                );
            }
        }
        let con = |m: &AppModel| views(m).iter().find(|v| v.id == CONSUMER).unwrap().clone();
        let deps = |m: &AppModel| {
            sdc_gui::model::pbr_export::prepare(m)
                .and_then(|p| p.entries.into_iter().find(|(id, _, _)| id == CONSUMER))
                .map(|(_, deps, _)| deps.into_iter().map(|d| d.job_key).collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let key = format!("slot{}", layout.slot);
        if let Some(real) = layout.real {
            // Ruling 3b-F16: with the plan current, From another set offers the written file's path.
            assert_eq!(
                member_game_path(&m, &producer.key).map(|p| p.to_ascii_lowercase()),
                Ok(real.to_ascii_lowercase()),
                "{case}: the picker's path"
            );
            m.set_json_value(CONSUMER, &key, Some(json!(real)));
            let l = con(&m).linked[&layout.slot].clone();
            assert_eq!(l.from.as_deref(), Some(set.as_str()), "{case}: {real}");
            assert!(
                deps(&m).contains(&producer.job_key),
                "{case}: {:?}",
                deps(&m)
            );
        } else {
            let entry = m
                .slot_menu(CONSUMER, SlotKind::Diffuse)
                .into_iter()
                .find(|e| matches!(&e.action, MenuAction::SlotLink { item, .. } if *item == producer.key))
                .unwrap_or_else(|| panic!("{case}: the picker lists {}", producer.key));
            assert!(entry.disabled.is_some(), "{case}: {entry:?}");
        }
        for wrong in layout.invented {
            m.set_json_value(CONSUMER, &key, Some(json!(wrong)));
            let l = con(&m).linked[&layout.slot].clone();
            assert_eq!(l.from, None, "{case}: {wrong} is external");
            assert!(!deps(&m).contains(&producer.job_key), "{case}: {wrong}");
        }
        // Ruling 3b-F11: with the consumer in the run as well, every index key names a written DDS.
        m.set_json_value(CONSUMER, &key, None);
        m.set_group_excluded("Consumer", false).unwrap();
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        export_through(&mut m);
        assert!(m.wait_idle(std::time::Duration::from_secs(120)));
        let written = dds_under(&m.export_root());
        let index = written_output_index(&m);
        assert!(
            index.iter().any(|(_, s, _)| s == CONSUMER),
            "{case}: premise: the consumer's output is a key: {index:?}"
        );
        for (k, _, _) in &index {
            assert!(
                written
                    .iter()
                    .any(|f| game_location(f).as_deref() == Some(k.as_str())),
                "{case}: with the consumer exported, key {k} names no written DDS: {written:?} {}",
                m.export.notes.join("\n")
            );
        }
    }
}

/// Note RG6: what an earlier export left is evidence that a path has its file, wherever that export wrote it: straight
/// under the export folder, or under a mod's own `textures` folder. Also when the project writes nothing there now.
#[test]
fn a_file_an_earlier_export_left_is_not_reported_missing() {
    for (name, folder) in [
        ("output mapped to another folder", ""),
        (r"output mapped under mod_a\textures", "mod_a"),
    ] {
        let layout = LAYOUTS.iter().find(|l| l.name == name).unwrap();
        let d = tempfile::tempdir().unwrap();
        let mut m = layout_project(d.path(), layout);
        export_through(&mut m);
        assert!(m.wait_idle(std::time::Duration::from_secs(120)));
        let real = layout.real.unwrap();
        let left = m.export_root().join(folder).join(real);
        assert!(left.is_file(), "{name}: premise: {}", left.display());
        // The next project of this folder writes that name somewhere else, straight under the export folder.
        let export = m.export_root();
        drop(m);
        std::fs::remove_file(d.path().join(layout.files[0])).unwrap();
        let new = Layout {
            files: &["textures/k/new.png"],
            toml: "",
            ..*layout
        };
        let stem = layout.out_name.trim_end_matches(".dds");
        let mut m = layout_project(d.path(), &new);
        assert_eq!(m.export_root(), export, "{name}: premise");
        m.edit_docs("Name", None, true, |_, s| {
            s.set_output_name("textures/k/new", Some(stem))
        });
        settle(&mut m);
        m.set_slot_command(CONSUMER, 8, SlotCommand::Path(real.into()))
            .unwrap();
        settle(&mut m);
        crate::slot_follow::scan(&mut m, d.path(), true, &[]);
        let rows = crate::slot_follow::no_file_rows(&m);
        assert_eq!(rows, [""; 0], "{name}: the file is there");
        // Its own export keeps the file, and what it says of the folder.
        export_through(&mut m);
        assert!(m.wait_idle(std::time::Duration::from_secs(120)));
        assert!(left.is_file(), "{name}: premise: an export leaves it");
        let rows = crate::slot_follow::no_file_rows(&m);
        assert_eq!(rows, [""; 0], "{name}: after another export");
        std::fs::remove_file(&left).unwrap();
        crate::slot_follow::scan(
            &mut m,
            d.path(),
            true,
            &[("textures/z/z.dds", d.path(), true)],
        );
        let rows = crate::slot_follow::no_file_rows(&m);
        assert_eq!(rows.len(), 1, "{name}: gone: {rows:?}");
        let asks = sdc_gui::model::pbr_export::export_asks(&m);
        assert!(asks.is_empty(), "{name}: its group is excluded: {asks:?}");
    }
}

/// Ruling 3b-F14: the slot menu's From another set list builds the export inputs once per call, as main did, never
/// once per listed member: three heights in three sets cost one build, and a menu drawn again costs one more.
#[test]
fn the_slot_menu_builds_the_export_inputs_once_per_call() {
    use sdc_gui::model::sets::engine_input_builds;
    let d = tempfile::tempdir().unwrap();
    let m = no_albedo_pair_with(
        d.path(),
        &[
            ("a_p.png", [128, 128, 128], Subtype::Height),
            ("b_p.png", [128, 128, 128], Subtype::Height),
            ("c_p.png", [128, 128, 128], Subtype::Height),
        ],
    );
    let links = |m: &AppModel| {
        m.slot_menu(LEAF, SlotKind::Height)
            .into_iter()
            .filter(|e| matches!(e.action, MenuAction::SlotLink { .. }))
            .count()
    };
    // The views are built (and cached) before counting.
    let _ = views(&m);
    let before = engine_input_builds();
    assert!(links(&m) >= 3, "premise: three members listed");
    let once = engine_input_builds() - before;
    assert!(once <= 1, "one menu built the export inputs {once} times");
    let before = engine_input_builds();
    let _ = links(&m);
    assert!(
        engine_input_builds() - before <= 1,
        "a second frame: {}",
        engine_input_builds() - before
    );
}

/// `no_albedo_pair_with` three extra heights (with `more`, six and two diffuses), with the Vanilla tick on: a CS
/// project whose mirrored members are read under the PBR folder.
fn ticked_heights(dir: &std::path::Path, more: bool) -> AppModel {
    const ALL: [(&str, [u8; 3], Subtype); 8] = [
        ("a_p.png", [128, 128, 128], Subtype::Height),
        ("b_p.png", [128, 128, 128], Subtype::Height),
        ("c_p.png", [128, 128, 128], Subtype::Height),
        ("d_p.png", [128, 128, 128], Subtype::Height),
        ("e_p.png", [128, 128, 128], Subtype::Height),
        ("f_p.png", [128, 128, 128], Subtype::Height),
        ("g.png", [128, 128, 128], Subtype::Diffuse),
        ("h.png", [128, 128, 128], Subtype::Diffuse),
    ];
    let mut m = no_albedo_pair_with(dir, if more { &ALL[..] } else { &ALL[..3] });
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.also_root().is_some(), "premise: a tick on cs");
    let _ = views(&m);
    m
}

/// The (export configuration, export folder) reads `f` makes on this thread (ruling 3b-F21).
fn reads_of(f: impl FnOnce()) -> (u64, u64) {
    let (c0, e0) = sdc_gui::model::sets::root_reads();
    f();
    let (c1, e1) = sdc_gui::model::sets::root_reads();
    (c1 - c0, e1 - e0)
}

fn height_links(m: &AppModel) -> usize {
    m.slot_menu(LEAF, SlotKind::Height)
        .into_iter()
        .filter(|e| matches!(e.action, MenuAction::SlotLink { .. }))
        .count()
}

/// Ruling 3b-F24: a slot menu kept open on a settled plan, with nothing changing, builds the export inputs behind its
/// settled check once in total, not once per frame (46d55327's menu built them on every frame).
#[test]
fn an_open_slot_menu_builds_the_settled_check_once() {
    use sdc_gui::model::sets::engine_input_builds;
    let d = tempfile::tempdir().unwrap();
    let m = no_albedo_pair_with(
        d.path(),
        &[
            ("a_p.png", [128, 128, 128], Subtype::Height),
            ("b_p.png", [128, 128, 128], Subtype::Height),
            ("c_p.png", [128, 128, 128], Subtype::Height),
        ],
    );
    let _ = views(&m);
    let before = engine_input_builds();
    for _ in 0..20 {
        assert!(height_links(&m) >= 3, "premise: three heights listed");
    }
    let builds = engine_input_builds() - before;
    assert!(
        builds <= 1,
        "twenty frames of an open menu built the export inputs {builds} times"
    );
}

/// Ruling 3b-F24: the rows' settled check is built again after a change of each field of its key, once, and then
/// served from the cache: one row per field (`PickKey`). A frame served from the cache builds no export inputs.
#[test]
fn the_settled_check_is_built_again_after_each_change_of_its_key() {
    use sdc_gui::model::sets::{engine_input_builds, settled_check_builds};
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("a_p.png", [128, 128, 128], Subtype::Height),
            ("b_p.png", [128, 128, 128], Subtype::Height),
            ("c_p.png", [128, 128, 128], Subtype::Height),
        ],
    );
    // Five frames of an open menu: how many settled checks they built.
    let frames = |m: &AppModel| {
        let before = settled_check_builds();
        for _ in 0..5 {
            assert!(height_links(m) >= 3, "premise: three heights listed");
        }
        settled_check_builds() - before
    };
    assert_eq!(frames(&m), 1, "the first open");
    let inputs = engine_input_builds();
    assert_eq!(frames(&m), 0, "nothing changed");
    assert_eq!(
        engine_input_builds(),
        inputs,
        "a cached frame builds no inputs"
    );
    // The sets-document revision: a JSON key that plans nothing.
    m.set_json_value(LEAF, "emissive", Some(json!(true)));
    assert!(!m.full_plan_pending(), "premise: no plan");
    assert_eq!(frames(&m), 1, "the sets document");
    // `evidence_rev`.
    m.set_tree_anim([("textures/arch/leaf".to_string(), true)].into());
    assert_eq!(frames(&m), 1, "the scan evidence");
    // `mesh_rev`: a scan-database read with other mesh votes.
    assert!(m.put_mesh_votes([("textures/arch/x".to_string(), vec![])].into()));
    assert_eq!(frames(&m), 1, "the mesh evidence");
    // The generation and the stored last inputs: a plan runs and lands.
    m.set_json_value(LEAF, "rename", Some(json!(r"textures\arch\leaf2")));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(frames(&m), 1, "a landed plan");
    // `plan_failed`: the next plan fails for good.
    m.hold_plan_results = true;
    m.set_json_value(LEAF, "rename", Some(json!(r"textures\arch\leaf3")));
    m.handle_held(WorkerMsg::Planned {
        generation: m.generation(),
        result: Err(PlanFailure {
            message: "the plan failed".into(),
            exit_code: 3,
        }),
    });
    m.dialog = None;
    assert!(!m.full_plan_pending(), "premise: no plan");
    assert_eq!(frames(&m), 1, "a failed plan");
    // `sdc.toml`'s revision.
    make_unusable(&mut m);
    assert_eq!(frames(&m), 1, "sdc.toml");
}

/// Ruling 3b-F24: the click checks the plan again from scratch, never through the rows' cache. A change the cache key
/// does not see (the grass evidence written straight into the model, which only a test can do) leaves the rows as
/// they were, and the click still refuses the pick and stores nothing.
#[test]
fn the_click_checks_the_plan_again_without_the_rows_cache() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &[("a_p.png", [128, 128, 128], Subtype::Height)]);
    let pick = MenuAction::SlotLink {
        set: LEAF.into(),
        n: 4,
        item: "arch/a_p.png".into(),
    };
    let row = |m: &AppModel| {
        m.slot_menu(LEAF, SlotKind::Height)
            .into_iter()
            .find(|e| e.action == pick)
            .expect("the menu lists arch/a_p.png")
    };
    assert_eq!(row(&m).disabled, None, "premise: settled");
    m.gras_diffuses.insert("textures/arch/x.dds".to_string());
    assert_eq!(
        row(&m).disabled,
        None,
        "premise: the rows' cache does not see a direct write"
    );
    assert!(m.run_menu(pick.clone()).is_some(), "the click checks again");
    assert_eq!(
        views(&m)
            .iter()
            .find(|v| v.id == LEAF)
            .and_then(|v| v.settings.get("slot4").cloned()),
        None,
        "nothing is stored"
    );
}

/// Rulings 3b-F21 and 3b-F24: with an Also tick on CS (where the output folder is made of the export configuration and
/// the export folder), a warm menu reads neither and works out no path: its rows are kept until something they depend
/// on changes. Warm views add no root read, whatever the number of listed members or items. The uncached
/// settled check reads the same on a bigger project, and the link index reads them once beside its views. While a plan
/// is out the list adds no read beyond the views lookups and builds no export inputs.
#[test]
fn the_menu_and_the_index_read_the_folders_once_whatever_the_members() {
    use sdc_gui::model::sets::engine_input_builds;
    let d = tempfile::tempdir().unwrap();
    let mut m = ticked_heights(d.path(), false);
    let fuzz = |m: &AppModel| m.slot_menu(LEAF, SlotKind::Fuzz);
    assert!(
        !fuzz(&m)
            .iter()
            .any(|e| matches!(e.action, MenuAction::SlotLink { .. })),
        "premise: no other set has a fuzz map"
    );
    let none_listed = reads_of(|| {
        fuzz(&m);
    });
    let settled = reads_of(|| {
        assert_eq!(m.pick_waits(), None, "premise: settled");
    });
    // The first frame fills the rows' cache (ruling 3b-F24); the next is the warm call.
    let _ = height_links(&m);
    let mut listed = 0;
    let menu = reads_of(|| listed = height_links(&m));
    assert!(listed >= 3, "premise: three heights listed");
    assert_eq!(menu, none_listed, "nothing more for other sets' files");
    assert_eq!(menu, (0, 0), "a warm menu reads no folder");
    let paths = || sdc_gui::model::sets::SLOT_PATHS.with(std::cell::Cell::get);
    let before = paths();
    assert!(height_links(&m) >= 3);
    assert_eq!(paths(), before, "and works out no path");
    let views_alone = reads_of(|| {
        let _ = views(&m);
    });
    assert_eq!(views_alone, (0, 0), "warm views reuse their root inputs");
    let index = reads_of(|| {
        let _ = sdc_gui::model::txst_map::written_output_index(&m);
    });
    assert_eq!(index, (views_alone.0 + 1, views_alone.1 + 1), "the index");
    // Twice the members and more items: the same reads.
    let d2 = tempfile::tempdir().unwrap();
    let big = ticked_heights(d2.path(), true);
    assert!(big.items.len() > m.items.len() + 4, "premise: more items");
    let _ = height_links(&big);
    let mut big_listed = 0;
    let big_menu = reads_of(|| big_listed = height_links(&big));
    assert!(big_listed >= 6, "premise: six heights listed");
    assert_eq!(
        reads_of(|| {
            let _ = big.pick_waits();
        }),
        settled,
        "the settled check reads nothing per item"
    );
    assert_eq!(big_menu, menu, "nothing per listed member or item");
    // A plan out: every row is off, and the list reads no member path or folder and builds no export inputs.
    m.hold_plan_results = true;
    m.set_json_value(LEAF, "rename", Some(json!(r"textures\arch\leaf2")));
    assert!(m.full_plan_pending(), "premise: a plan is out");
    let _ = views(&m);
    let none_listed = reads_of(|| {
        fuzz(&m);
    });
    let builds = engine_input_builds();
    let pending = reads_of(|| {
        let rows = m.slot_menu(LEAF, SlotKind::Height);
        let links: Vec<_> = rows
            .iter()
            .filter(|e| matches!(e.action, MenuAction::SlotLink { .. }))
            .collect();
        assert!(links.len() >= 3, "premise: listed");
        assert!(links
            .iter()
            .all(|e| e.disabled.as_deref() == Some(PICK_PLANNING)));
    });
    assert_eq!(
        pending, none_listed,
        "while planning the list adds no read beyond the views lookups"
    );
    assert_eq!(
        engine_input_builds(),
        builds,
        "no export inputs while planning"
    );
}

/// Ruling 3b-F16: a stored path (one that follows no texture, Note RG3) resolved against a mapped output is not carried
/// across the plan that moves the output back.
/// `textures/İ/plain` is mapped to `textures\i\u{307}\plain.dds` (the same job key once Unicode-lowercased) and the
/// consumer names that file; after the mapping is removed and the new plan lands, the file is written at
/// `textures\İ\plain.dds`, so the consumer's slot names no written file: an external path, with no dependency.
#[test]
fn a_link_is_recomputed_when_the_plan_moves_its_output_back() {
    let layout = Layout {
        name: "mapped to the combining-dot spelling",
        files: &["textures/\u{130}/plain.png"],
        toml: "[[sets]]\nid = \"textures/\u{130}/plain\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\n\
               edid = \"P\"\nslot1 = \"textures/i\u{307}/plain.dds\"\n",
        albedos: &[],
        subtypes: &[],
        out_name: "plain.dds",
        slot: 1,
        real: None,
        invented: &[],
        json: &[],
    };
    let old = "textures\\i\u{307}\\plain.dds";
    let d = tempfile::tempdir().unwrap();
    let mut m = layout_project(d.path(), &layout);
    let producer = m
        .items
        .iter()
        .find(|i| i.key.ends_with("plain.png"))
        .expect("premise: the producer")
        .clone();
    assert!(
        producer
            .job
            .as_ref()
            .is_some_and(|j| j.output.to_string_lossy().contains("i\u{307}")),
        "premise: the mapped output: {:?}",
        producer.job.as_ref().map(|j| &j.output)
    );
    m.edit_docs("An older project", None, false, |_, s| {
        s.set_value(CONSUMER, "slot1", Some(json!(old)))
    });
    let link =
        |m: &AppModel| views(m).iter().find(|v| v.id == CONSUMER).unwrap().linked[&1].clone();
    assert!(
        link(&m).from.is_some(),
        "premise: linked to the mapped output"
    );
    m.unmap_record("textures/\u{130}/plain").unwrap();
    // The views are built while the new plan is out, so they read the old output.
    let _ = views(&m);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let moved = m.item(&producer.key).unwrap().clone();
    assert_eq!(moved.job_key, producer.job_key, "premise: the same job key");
    assert!(
        moved
            .job
            .as_ref()
            .is_some_and(|j| j.output.to_string_lossy().contains("\u{130}")),
        "premise: the output moved back: {:?}",
        moved.job.as_ref().map(|j| &j.output)
    );
    let l = link(&m);
    assert_eq!(l.from, None, "the link is recomputed: {l:?}");
}

/// Ruling 3b-F18 (amends 3b-F3): main a0e2610c refused this project with a collision of an output with itself, and
/// HEAD exports it. `w` borrows slot 6 from the PBR set `q` and maps its own packed output to its default path
/// `textures\t\w_rmaos.dds`, with no slot command anywhere. The pack is found by membership (since 2cf3a2e5), so no
/// collision is reported and the export writes the PGPatcher JSON.
#[test]
fn a_pack_displaced_by_a_borrow_and_mapped_to_its_default_path_is_no_collision() {
    let layout = Layout {
        name: "w maps its own pack to its default path",
        files: &[
            "textures/s/q.png",
            "textures/s/q_roughness.png",
            "textures/s/q_ao.png",
            "textures/t/w_roughness.png",
            "textures/t/w_ao.png",
        ],
        toml: "[[sets]]\nid = \"textures/s/q\"\nshader = \"pbr\"\n[[sets]]\nid = \"textures/t/w\"\n[sets.borrow]\n\
               slot6 = \"textures/s/q\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"W\"\n\
               slot6 = \"textures/t/w_rmaos.dds\"\n",
        albedos: &["textures/s/q.png"],
        subtypes: &[],
        out_name: "w_rmaos.dds",
        slot: 6,
        real: None,
        invented: &[],
        json: &[],
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = layout_project(d.path(), &layout);
    let settings = |m: &AppModel| -> Vec<String> {
        views(m)
            .iter()
            .flat_map(|v| v.settings.keys().filter(|k| k.starts_with("slot")).cloned())
            .collect()
    };
    assert!(
        settings(&m).is_empty(),
        "premise: no slot command: {:?}",
        settings(&m)
    );
    assert!(
        block_texts(&m)
            .iter()
            .all(|b| !b.contains("both write") && !b.contains("the same file")),
        "{:?}",
        block_texts(&m)
    );
    export_through(&mut m);
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    let notes = m.export.notes.join("\n");
    assert!(pgp_json_path(&m).is_file(), "the JSON is written: {notes}");
    assert!(
        m.export_root().join("textures/t/w_rmaos.dds").is_file(),
        "{notes}"
    );
}

/// Note NS15 (reverses the own-first of JN1): the excluded consumer borrows slot 6 from `w`, which borrows it from `q`
/// and still has its own pack under a legacy name. `w` lends what its own entry names, `q`'s pack, so the exported
/// `slot6` of the consumer is `w`'s, and the file it names is on disk.
#[test]
fn an_excluded_borrower_reads_the_pack_its_lenders_entry_names() {
    let layout = LAYOUTS
        .iter()
        .find(|l| l.out_name == "w_rmaos.dds")
        .unwrap();
    let d = tempfile::tempdir().unwrap();
    let mut m = layout_project(d.path(), layout);
    // Export the consumer's albedo before giving it the borrow and leaving it out.
    m.export_group("Consumer");
    if m.review.is_some() {
        m.export_from_review();
    }
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.edit_docs("Legacy name and borrow", None, true, |_, s| {
        s.set_txst("textures/t/w", None);
        s.set_output_name("textures/t/w", Some("w"));
        s.set_borrow(CONSUMER, 6, Some("textures/t/w"));
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let (entry, notes) = exported_entry(&mut m, r"c\con.dds");
    let entry = entry.unwrap_or_else(|| panic!("consumer missing: {notes}"));
    let pack = m.item("textures/s/q_rmaos").and_then(|i| i.job.clone());
    let pack = pack.expect("q's pack has a job").output;
    let named = entry["slot6"].as_str().expect("slot6 is written");
    let file = m.export_root().join(named.replace('\\', "/"));
    assert!(file.is_file(), "{named}: {notes}");
    assert_eq!(
        file.canonicalize().unwrap(),
        pack.canonicalize().unwrap(),
        "the excluded consumer names q's pack"
    );
    let all = views(&m);
    let rmaos = |id: &str| {
        all.iter()
            .find(|v| v.id == id)
            .and_then(|v| v.slots.get(&SlotKind::Rmaos).cloned())
    };
    assert!(matches!(
        rmaos("textures/t/w"),
        Some(SlotFill::Borrowed { from, .. }) if from == "textures/s/q"
    ));
    assert_eq!(rmaos(CONSUMER), rmaos("textures/t/w"));
    // Without the lender's own borrow, its own pack is what both name.
    m.edit_docs("The lender stops borrowing", None, true, |_, s| {
        s.set_borrow("textures/t/w", 6, None);
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let all = views(&m);
    let rmaos = |id: &str| {
        all.iter()
            .find(|v| v.id == id)
            .and_then(|v| v.slots.get(&SlotKind::Rmaos).cloned())
    };
    assert!(matches!(
        rmaos(CONSUMER),
        Some(SlotFill::Borrowed { from, .. }) if from == "textures/t/w"
    ));
}

// ---- Task 15a fix round 4 (ruling 3b-F21): a member pick stores only a settled path ----

/// The reason a From another set row gives while the plan is out (ruling 3b-F21).
const PICK_PLANNING: &str = "Planning: pick a file once the plan has finished";

/// The consumer's stored `slot{n}`, if any.
fn stored_slot(m: &AppModel, n: u8) -> Option<Value> {
    views(m)
        .iter()
        .find(|v| v.id == CONSUMER)
        .and_then(|v| v.settings.get(&format!("slot{n}")).cloned())
}

/// The consumer's From another set row for `item` on the card of `kind`.
fn pick_row(m: &AppModel, kind: SlotKind, item: &str) -> sdc_gui::model::bulk::MenuEntry {
    m.slot_menu(CONSUMER, kind)
        .into_iter()
        .find(|e| matches!(&e.action, MenuAction::SlotLink { item: i, .. } if i == item))
        .unwrap_or_else(|| panic!("the menu lists {item}"))
}

/// The item that writes `out_name`.
fn writer_of(m: &AppModel, out_name: &str) -> String {
    m.items
        .iter()
        .find(|i| {
            i.job
                .as_ref()
                .is_some_and(|j| j.output.file_name().is_some_and(|n| n == out_name))
        })
        .unwrap_or_else(|| panic!("premise: an item writes {out_name}"))
        .key
        .clone()
}

/// Let the held plan messages through and every plan land.
fn land(m: &mut AppModel) {
    m.hold_plan_results = false;
    for x in m.take_held() {
        m.sender().send(x).unwrap();
    }
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
}

/// The CS `arch/leaf.png` with the legacy `output_name = "maple"` and a TXST mapping of slot 1 to
/// `textures\z\body.dds`, which the settled plan writes.
const MAPLE: Layout = Layout {
    name: "maple mapped to body",
    files: &["arch/leaf.png"],
    toml: "[[sets]]\nid = \"arch/leaf\"\noutput_name = \"maple\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\n\
           edid = \"L\"\nslot1 = \"textures/z/body.dds\"\n",
    albedos: &[],
    subtypes: &[],
    out_name: "body.dds",
    slot: 1,
    real: Some(r"textures\z\body.dds"),
    invented: &[],
    json: &[],
};

#[test]
fn a_fresh_scoped_export_after_a_terminal_remap_failure_is_refused() {
    use sdc_gui::model::Dialog;
    use sdc_gui::worker::{PlanFailure, WorkerMsg};

    let d = tempfile::tempdir().unwrap();
    let mut m = layout_project(d.path(), &MAPLE);
    let path = r"textures\z\new.dds";
    m.set_json_value(CONSUMER, "slot1", Some(json!(path)));
    let mut map = views(&m)
        .iter()
        .find(|v| v.id == "arch/leaf")
        .unwrap()
        .txst
        .clone()
        .unwrap();
    map.slots.insert(1, path.into());
    m.hold_plan_results = true;
    m.map_record("arch/leaf", map).unwrap();
    m.handle_held(WorkerMsg::Planned {
        generation: m.generation(),
        result: Err(PlanFailure {
            message: "remap failed".into(),
            exit_code: 3,
        }),
    });
    m.dialog = None;
    assert!(m.inputs_settled() && !m.full_plan_pending());
    assert_eq!(writer_of(&m, "body.dds"), "arch/leaf.png");
    m.export_group("Consumer");
    assert!(
        matches!(&m.dialog, Some(Dialog::Error(why)) if why.contains("plan failed")),
        "the fresh export must explain the failed plan: {:?}",
        m.dialog
    );
    assert!(m.export.running.is_none() && m.review.is_none() && !m.export_queued());
    assert!(!pgp_json_path(&m).exists());
    m.dialog = None;
    m.open_review();
    m.export_from_review();
    assert!(matches!(&m.dialog, Some(Dialog::Error(why)) if why.contains("plan failed")));
    assert!(m.export.running.is_none() && !m.export_queued());
}

#[test]
fn a_queued_group_export_includes_the_mirrored_host_at_the_new_root() {
    let d = tempfile::tempdir().unwrap();
    let mut m = layout_project(d.path(), &LAYOUTS[0]);
    let path = r"textures\p\plain.dds";
    m.set_json_value(CONSUMER, "slot1", Some(json!(path)));
    let fresh = d.path().join("fresh");
    m.set_export_folder(fresh.clone());
    m.export_group("Consumer");
    assert!(m.review.is_some(), "a pending scoped export opens Review");
    m.export_from_review();
    assert!(
        !m.export_queued(),
        "Note NW8: Review's Export during the plan queues nothing"
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    if m.review.is_some() {
        m.export_from_review();
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    }
    assert!(
        fresh.join("textures/p/plain.dds").is_file(),
        "the queued export missed the mirrored host: {:?}",
        m.export.notes
    );
    let doc: Value = serde_json::from_slice(&std::fs::read(pgp_json_path(&m)).unwrap()).unwrap();
    assert!(doc["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["match1"] == r"c\con.dds" && e["slot1"] == path));
}

/// Ruling 3b-F21: while another set's edit is planning, the mapped fuzz member's row is off with the planning reason
/// and a pick stores nothing (f8fbe807 offered and stored the asked-for `textures\z\rock_fuzz.dds`, a file the export
/// never writes). Once the plan lands the pick stores `textures\z\rock_f.dds`, the file the producer writes.
#[test]
fn a_member_pick_waits_for_the_plan_and_then_stores_the_written_path() {
    let layout = LAYOUTS
        .iter()
        .find(|l| l.out_name == "rock_f.dds")
        .expect("the fuzz layout");
    let d = tempfile::tempdir().unwrap();
    let mut m = layout_project(d.path(), layout);
    let producer = writer_of(&m, "rock_f.dds");
    let pick = MenuAction::SlotLink {
        set: CONSUMER.into(),
        n: 7,
        item: producer.clone(),
    };
    m.hold_plan_results = true;
    // Another set's edit that plans again: the consumer's rename.
    m.set_json_value(CONSUMER, "rename", Some(json!(r"textures\c\con2")));
    assert!(m.full_plan_pending(), "premise: a plan is out");
    assert_eq!(
        pick_row(&m, SlotKind::Fuzz, &producer).disabled.as_deref(),
        Some(PICK_PLANNING)
    );
    assert_eq!(m.run_menu(pick.clone()), Some(PICK_PLANNING.to_string()));
    assert_eq!(stored_slot(&m, 7), None, "nothing is stored while planning");
    land(&mut m);
    assert_eq!(pick_row(&m, SlotKind::Fuzz, &producer).disabled, None);
    assert_eq!(m.run_menu(pick), None);
    assert_eq!(
        stored_slot(&m, 7).and_then(|v| v.as_str().map(str::to_ascii_lowercase)),
        Some(r"textures\z\rock_f.dds".to_string())
    );
}

/// Ruling 3b-F21: with the TXST mapping removed and `output_name = "maple"` kept, the pending plan asks for
/// `arch/maple.dds`, which has no game location. Before the plan lands the row is off with the planning reason and a
/// pick stores nothing (f8fbe807 fell back to the old `textures\z\body.dds` and stored it); after it lands the row is
/// off with the no-game-location reason and a pick still stores nothing.
#[test]
fn a_removed_mapping_offers_no_old_path_before_or_after_the_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = layout_project(d.path(), &MAPLE);
    let producer = writer_of(&m, "body.dds");
    let pick = MenuAction::SlotLink {
        set: CONSUMER.into(),
        n: 1,
        item: producer.clone(),
    };
    assert_eq!(
        pick_row(&m, SlotKind::Diffuse, &producer).disabled,
        None,
        "premise: the mapped output is offered"
    );
    m.hold_plan_results = true;
    m.unmap_record("arch/leaf").unwrap();
    assert!(m.full_plan_pending(), "premise: a plan is out");
    assert_eq!(
        pick_row(&m, SlotKind::Diffuse, &producer)
            .disabled
            .as_deref(),
        Some(PICK_PLANNING)
    );
    assert_eq!(m.run_menu(pick.clone()), Some(PICK_PLANNING.to_string()));
    assert_eq!(stored_slot(&m, 1), None, "nothing is stored while planning");
    land(&mut m);
    assert!(
        m.item(&producer)
            .and_then(|i| i.job.as_ref())
            .is_some_and(|j| j.output.ends_with("arch/maple.dds")),
        "premise: the output is arch/maple.dds"
    );
    const NO_PATH: &str = "no game path (not under a textures folder)";
    assert_eq!(
        pick_row(&m, SlotKind::Diffuse, &producer)
            .disabled
            .as_deref(),
        Some(NO_PATH)
    );
    assert_eq!(m.run_menu(pick), Some(NO_PATH.to_string()));
    assert_eq!(stored_slot(&m, 1), None, "nothing is stored after the plan");
}

/// Ruling 3b-F21: a replan that fails for good leaves the items of the plan before it, so a pick then would store the
/// path that plan wrote. The row is off and the pick is refused, nothing stored (f8fbe807 stored the stale
/// `textures\z\body.dds`).
#[test]
fn a_member_pick_after_a_failed_replan_is_refused() {
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    let d = tempfile::tempdir().unwrap();
    let mut m = layout_project(d.path(), &MAPLE);
    let producer = writer_of(&m, "body.dds");
    let pick = MenuAction::SlotLink {
        set: CONSUMER.into(),
        n: 1,
        item: producer.clone(),
    };
    m.hold_plan_results = true;
    m.unmap_record("arch/leaf").unwrap();
    m.handle_held(WorkerMsg::Planned {
        generation: m.generation(),
        result: Err(PlanFailure {
            message: "the plan failed".into(),
            exit_code: 3,
        }),
    });
    // The user closes the error.
    m.dialog = None;
    // No plan is out and the request inputs still match. Only the terminal failure makes these jobs stale.
    assert!(!m.full_plan_pending(), "premise: no plan is out");
    assert!(m.inputs_settled(), "premise: Export's inputs check passes");
    // Ruling 3b-F25: no plan is running, so the reason says the plan must run again.
    const FAILED: &str = "The plan must run again first: pick a file once a new plan has finished";
    assert_eq!(
        pick_row(&m, SlotKind::Diffuse, &producer)
            .disabled
            .as_deref(),
        Some(FAILED)
    );
    assert_eq!(m.run_menu(pick), Some(FAILED.to_string()), "refused");
    assert_eq!(stored_slot(&m, 1), None, "nothing is stored");
}

/// Note NS14: a hand-written `slot5` has no card (slot 5 is the cubemap), so no slot row shows it. The editor draws a
/// line for it with Unlink, and one Undo brings the link back.
#[test]
fn a_link_on_slot_5_shows_a_row_with_unlink() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_json_value(LEAF, "slot5", Some(json!(r"textures\cube\x.dds")));
    settle(&mut m);
    select_set(&mut m, "arch/leaf");
    let mut h = harness(m);
    h.run();
    h.get_by_label("Slot 5 (Cubemap): x.dds · linked");
    h.get_by_label("Unlink slot 5 (Cubemap)").click();
    h.run();
    assert_eq!(slot5(h.state()), None, "Unlink removes the key");
    assert!(h.query_by_label_contains("Slot 5 (Cubemap)").is_none());
    h.state_mut().undo();
    settle(h.state_mut());
    h.run();
    assert_eq!(
        slot5(h.state()),
        Some(json!(r"textures\cube\x.dds")),
        "one Undo restores it"
    );
    h.get_by_label("Slot 5 (Cubemap): x.dds · linked");
}

/// Note NS14, JR14: a set whose statics drop its entry has no `linked`, and its stored link still shows, with the reason
/// it matters. A clear shows as "(cleared)" with Restore. A set that writes its entry gives no such sentence.
#[test]
fn a_statics_never_set_shows_its_stored_link_and_why_it_matters() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    const WHY: &str = "This set writes no entry.";
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &extra());
    m.set_json_value(LEAF, "slot5", Some(json!(r"textures\cube\x.dds")));
    settle(&mut m);
    select_set(&mut m, "arch/leaf");
    let mut h = harness(m);
    h.run();
    h.get_by_label("Slot 5 (Cubemap): x.dds · linked");
    assert!(h.query_by_label(WHY).is_none(), "an entry is written");
    h.state_mut().add_cs_block(LEAF, Kind::Txst);
    h.state_mut().set_cs_statics(LEAF, Statics::Never);
    settle(h.state_mut());
    h.run();
    assert!(
        !h.state().pgp_entry_wanted(&leaf(h.state())),
        "premise: no entry"
    );
    assert!(
        leaf(h.state()).linked.is_empty(),
        "premise: no link in the view"
    );
    h.get_by_label("Slot 5 (Cubemap): x.dds · linked");
    h.get_by_label(WHY);
    h.state_mut().set_json_value(LEAF, "slot5", Some(json!("")));
    settle(h.state_mut());
    h.run();
    h.get_by_label("Slot 5 (Cubemap): (cleared)");
    h.get_by_label("Restore slot 5 (Cubemap)").click();
    h.run();
    assert_eq!(slot5(h.state()), None, "Restore removes the clear");
}

fn slot5(m: &AppModel) -> Option<Value> {
    leaf(m).settings.get("slot5").cloned()
}

// ---- Task A15 fix round 1 (Note NS14): every stored slot command a card does not show gets its row ----

/// The stored `slotN` of set `id`.
fn stored_of(m: &AppModel, id: &str, n: u8) -> Option<Value> {
    views(m)
        .iter()
        .find(|v| v.id == id)
        .and_then(|v| v.settings.get(&format!("slot{n}")).cloned())
}

/// I1: a set with no PGPatcher JSON settings takes a `slot5` from the Slot commands dialog too, so it gets the row.
#[test]
fn a_vanilla_set_with_a_stored_slot_5_gets_its_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let leaf = views(&m)
        .iter()
        .find(|v| v.id.ends_with("leaf"))
        .unwrap()
        .id
        .clone();
    m.set_slot_command(&leaf, 5, SlotCommand::Path(r"textures\cube\x.dds".into()))
        .unwrap();
    settle(&mut m);
    select_set(&mut m, "leaf");
    let mut h = harness(m);
    h.run();
    assert!(h.query_by_label_contains("x.dds · linked").is_some());
    h.get_by_label_contains("Unlink slot 5").click();
    h.run();
    assert_eq!(stored_of(h.state(), &leaf, 5), None);
}

/// I2 and the second-row guard: a card that shows the link takes the stored command, so it gets no second row; once
/// the statics drop the entry the card shows its own file instead, and the row appears.
#[test]
fn a_card_that_shows_the_link_gets_no_second_row_and_one_that_does_not_gets_one() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_slot_command(
        "arch/wall",
        2,
        SlotCommand::Path(r"textures\other\x_n.dds".into()),
    )
    .unwrap();
    settle(&mut m);
    select_set(&mut m, "arch/wall");
    let mut h = harness(m);
    h.run();
    h.get_by_label("Unlink Normal");
    assert!(
        h.query_by_label_contains("Slot 2 (").is_none(),
        "the Normal card shows the link"
    );
    h.state_mut().add_cs_block("arch/wall", Kind::Txst);
    h.state_mut().set_cs_statics("arch/wall", Statics::Never);
    settle(h.state_mut());
    h.run();
    assert!(h.query_by_label("Unlink Normal").is_none(), "premise");
    h.get_by_label("Slot 2 (Normal): x_n.dds · linked");
    h.get_by_label_contains("Unlink slot 2");
}

/// I2: a clear on a card with nothing in it is shown by no card, so it gets a row with Restore, and one Undo takes
/// the Restore back.
#[test]
fn a_clear_on_an_empty_card_gets_a_row_with_restore() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_slot_command("arch/wall", 4, SlotCommand::Clear)
        .unwrap();
    settle(&mut m);
    select_set(&mut m, "arch/wall");
    let mut h = harness(m);
    h.run();
    h.get_by_label_contains("Slot 4 (");
    h.get_by_label_contains("(cleared)");
    h.get_by_label_contains("Restore slot 4").click();
    h.run();
    assert_eq!(stored_of(h.state(), "arch/wall", 4), None);
    h.state_mut().undo();
    settle(h.state_mut());
    assert_eq!(stored_of(h.state(), "arch/wall", 4), Some(json!("")));
}

/// I3: a long file name truncates inside the panel and Unlink stays on screen.
#[test]
fn a_long_link_name_keeps_unlink_inside_the_panel() {
    let long = "x".repeat(200);
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_json_value(
        "arch/wall",
        "slot5",
        Some(json!(format!(r"textures\cube\{long}.dds"))),
    );
    settle(&mut m);
    select_set(&mut m, "arch/wall");
    let mut h = harness_at(m, 900.0);
    h.run();
    let unlink = h.get_by_label_contains("Unlink slot 5").rect();
    let full = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
    let margin = egui::Frame::central_panel(&h.ctx.global_style())
        .inner_margin
        .right as f32;
    let edge = full.intersect(h.ctx.content_rect()).right() - margin;
    assert!(unlink.max.x <= edge, "Unlink {unlink:?} passes {edge}");
    let label = h
        .query_all_by_label_contains("Slot 5 (")
        .next()
        .expect("the row's label")
        .rect();
    assert!(
        label.max.x <= unlink.min.x,
        "label {label:?} over {unlink:?}"
    );
}

/// Unlink and Restore keep the gutter the slot grid and the shared-helper rows keep, so the editor's scroll bar never
/// takes a click on them.
#[test]
fn unlink_and_restore_keep_clear_of_the_scroll_bar() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_slot_command("arch/wall", 4, SlotCommand::Clear)
        .unwrap();
    m.set_json_value("arch/wall", "slot5", Some(json!(r"textures\cube\x.dds")));
    settle(&mut m);
    select_set(&mut m, "arch/wall");
    let mut h = harness_at(m, 900.0);
    h.run();
    let full = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
    let style = h.ctx.global_style();
    let margin = egui::Frame::central_panel(&style).inner_margin.right as f32;
    let bar = sdc_gui::look::thin_scroll();
    let gutter = bar.bar_width + bar.bar_outer_margin + style.spacing.item_spacing.x;
    let edge = full.intersect(h.ctx.content_rect()).right() - margin - gutter;
    for label in ["Unlink slot 5", "Restore slot 4"] {
        let r = h.get_by_label_contains(label).rect();
        assert!(
            r.max.x <= edge,
            "{label} {r:?} is in the gutter from {edge}"
        );
    }
}

/// I4: the row's widgets follow the set and the slot, so after Unlink on slot 3 a second Enter does not reach the
/// slot 5 row that moved into its place.
#[test]
fn unlink_by_keyboard_does_not_move_focus_to_the_next_slots_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(E, &["", "_n"], "")]);
    m.set_shader(E, Some(engine::shader::Shader::PbrGrass.into()));
    settle(&mut m);
    for n in [3, 5] {
        m.set_json_value(
            E,
            &format!("slot{n}"),
            Some(json!(format!(r"textures\cube\s{n}.dds"))),
        );
    }
    settle(&mut m);
    select_set(&mut m, "cape");
    let mut h = harness(m);
    h.run();
    h.get_by_label_contains("Unlink slot 3").focus();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(stored_of(h.state(), E, 3), None, "slot 3 is unlinked");
    assert!(stored_of(h.state(), E, 5).is_some());
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(
        stored_of(h.state(), E, 5).is_some(),
        "a second Enter leaves slot 5 alone"
    );
}

/// The no-entry sentence claims a record is kept from filling the slot only when a record maps that slot and the
/// record-fill pass runs for the set (it skips a set with a PBR albedo on CS), and the hover on the path says PGPatcher
/// reads it only when an entry is written.
#[test]
fn the_no_entry_sentence_names_a_record_only_when_one_could_fill_the_slot() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    const PLAIN: &str = "This set writes no entry.";
    const RECORD: &str = "This set writes no entry; the link keeps a record from filling slot 5.";
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    for set in ["arch/wall", LEAF] {
        m.set_json_value(set, "slot5", Some(json!(r"textures\cube\x.dds")));
        m.add_cs_block(set, Kind::Txst);
        m.set_cs_statics(set, Statics::Never);
        m.edit_docs("Map a record", None, true, |_, s| {
            let map = sdc_gui::sets_doc::TxstMap {
                plugin: "a.esp".into(),
                formid: "1".into(),
                edid: "W".into(),
                slots: std::collections::BTreeMap::from([(5, "textures/cube/x.dds".to_string())]),
                base: None,
            };
            s.set_txst(set, Some(&map));
        });
        settle(&mut m);
    }
    let wall = cape_view(&m, "arch/wall");
    assert!(wall.txst.is_some() && !m.pgp_written(&wall), "premise");
    select_set(&mut m, "arch/wall");
    let mut h = harness(m);
    h.run();
    h.get_by_label(PLAIN);
    assert!(
        h.query_by_label_contains("keeps a record from").is_none(),
        "a PBR albedo on CS skips the record fill"
    );
    select_set(h.state_mut(), "arch/leaf");
    h.run();
    h.get_by_label(RECORD);
}

/// The record is not what the stored link keeps out when the fill pass would skip the slot anyway: a borrow line, a
/// pin, a fill turned off, or a file in the slot.
#[test]
fn the_no_entry_sentence_names_no_record_for_a_slot_the_fill_pass_skips() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    use sdc_gui::sets_doc::SetsDoc;
    const PLAIN: &str = "This set writes no entry.";
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.add_cs_block(LEAF, Kind::Txst);
    m.set_cs_statics(LEAF, Statics::Never);
    let map = |s: &mut SetsDoc, n: u8| {
        let map = sdc_gui::sets_doc::TxstMap {
            plugin: "a.esp".into(),
            formid: "1".into(),
            edid: "L".into(),
            slots: std::collections::BTreeMap::from([(n, "textures/other/x.dds".to_string())]),
            base: None,
        };
        s.set_txst(LEAF, Some(&map));
        s.set_value(
            LEAF,
            &format!("slot{n}"),
            Some(json!(r"textures\cube\x.dds")),
        );
    };
    m.edit_docs("Map slot 5", None, true, move |_, s| map(s, 5));
    settle(&mut m);
    select_set(&mut m, "arch/leaf");
    let mut h = harness(m);
    h.run();
    h.get_by_label("This set writes no entry; the link keeps a record from filling slot 5.");
    type Edit = fn(&mut SetsDoc);
    let skips: [(&str, Edit); 3] = [
        ("borrow line", |s| s.set_borrow(LEAF, 5, Some("arch/wall"))),
        ("pin", |s| s.set_lock(LEAF, 5, true)),
        ("no_fill", |s| s.set_no_fill(LEAF, 5, true)),
    ];
    let mut wrong = vec![];
    for (what, edit) in skips {
        h.state_mut()
            .edit_docs(what, None, true, move |_, s| edit(s));
        settle(h.state_mut());
        h.run();
        if h.query_by_label(PLAIN).is_none() {
            wrong.push(what);
        }
        h.state_mut().undo();
        settle(h.state_mut());
    }
    h.state_mut()
        .edit_docs("Map slot 2", None, true, move |_, s| {
            s.set_value(LEAF, "slot5", None);
            map(s, 2);
        });
    settle(h.state_mut());
    h.run();
    assert!(
        matches!(
            leaf(h.state()).slots.get(&SlotKind::Normal),
            Some(SlotFill::Own { .. })
        ),
        "premise: leaf owns a normal"
    );
    h.get_by_label("Slot 2 (Normal): x.dds · linked");
    if h.query_by_label(PLAIN).is_none() {
        wrong.push("own file");
    }
    assert!(wrong.is_empty(), "a record is named for: {wrong:?}");
}

/// The slot row titled `title`: its thumbnail, and its own label beside it. `slot_rect` alone also finds a set's chip
/// of that name.
fn titled_row(h: &Harness<'static, AppModel>, title: &str) {
    let row = h.get_by_label(&format!("{title} thumbnail")).rect();
    let on_row = h
        .query_all_by_role_and_label(egui::accesskit::Role::Label, title)
        .any(|n| (n.rect().center().y - row.center().y).abs() < ROW_REACH);
    assert!(on_row, "no label {title:?} on its thumbnail's row");
}

/// Reviews SN6, SN6a (Note PA7): a Diffuse row linked to a Complex grass texture is named as that texture is in its own
/// set's row, and follows it: to "Diffuse" when its set leaves the shader, and on a partial plan when the file fills no
/// slot any more, so the set names the row itself.
#[test]
fn a_linked_diffuse_row_is_named_complex_grass_by_its_source() {
    const TUFT: &str = "arch/tuft.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &[("tuft.png", [60, 120, 40], Subtype::Diffuse)]);
    m.set_shader("arch/tuft", Some(Shader::ComplexGrass.into()));
    settle(&mut m);
    let view = |m: &AppModel, id: &str| views(m).iter().find(|v| v.id == id).unwrap().clone();
    assert_eq!(
        view(&m, "arch/tuft").row_title(SlotKind::Diffuse, &SlotShown::Own { item: TUFT }),
        "Complex grass",
        "premise"
    );
    m.run_menu(MenuAction::SlotLink {
        set: LEAF.into(),
        n: 1,
        item: TUFT.into(),
    });
    settle(&mut m);
    assert_eq!(
        view(&m, LEAF).linked[&1].item.as_deref(),
        Some(TUFT),
        "premise"
    );
    let title = |m: &AppModel| view(m, LEAF).linked[&1].title;
    for (shader, name) in [
        (Shader::Default, "Diffuse"),
        (Shader::ComplexGrass, "Complex grass"),
    ] {
        m.set_shader("arch/tuft", Some(shader.into()));
        settle(&mut m);
        assert_eq!(title(&m), name, "after a full plan");
    }
    // The type by hand ends the pick's entry, so the next edit leaves `sdc-project.toml` and gets a partial plan.
    m.decide(TUFT, Answer::Subtype(Subtype::ComplexGrass));
    settle(&mut m);
    let (partial, _) = held_edit(&mut m, |m| {
        m.decide(TUFT, Answer::Subtype(Subtype::Envmask))
    });
    assert_eq!(title(&m), "Complex grass", "premise: nothing landed");
    m.handle_held(partial);
    assert!(
        !m.plan_wait() && m.full_plan_pending(),
        "premise: only the partial landed"
    );
    assert_eq!(title(&m), "Diffuse", "after the partial");
    m.hold_plan_results = false;
    m.undo();
    settle(&mut m);
    select_set(&mut m, LEAF);
    let h = harness(m);
    titled_row(&h, "Complex grass");
    h.get_by_label("Unlink Diffuse");
}

/// Review SN8 (Note PA7): a path no set writes is named by the set. Slot 3 of an Advanced Skin set is "Skin", where the
/// row's own kind can be Emissive.
#[test]
fn a_typed_slot_3_path_in_a_skin_set_is_named_skin() {
    const PELT: &str = "arch/pelt";
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &[("pelt.png", [90, 60, 30], Subtype::PbrAlbedo)]);
    m.set_shader(PELT, Some(Shader::AdvancedSkin.into()));
    settle(&mut m);
    // Slot commands are PGPatcher's: the set keeps its entry with a PBR albedo only (the pick made it a skin one).
    m.decide("arch/pelt.png", Answer::Subtype(Subtype::PbrAlbedo));
    settle(&mut m);
    m.set_slot_command(
        PELT,
        3,
        SlotCommand::Path(r"textures\other\x_sk.dds".into()),
    )
    .unwrap();
    settle(&mut m);
    let v = views(&m).iter().find(|v| v.id == PELT).unwrap().clone();
    assert_eq!(v.linked[&3].item, None, "premise: no set writes it");
    select_set(&mut m, PELT);
    titled_row(&harness(m), "Skin");
}

/// Note SG: the coat shader reads the coat normal's stored blue, so a `_n` that slot 7 takes keeps BC7 by default: a
/// typed path to another set's or the set's own, and a link made or undone later.
#[test]
fn a_normal_a_coat_slot_takes_keeps_bc7() {
    use engine::config::Format;
    let format = |m: &AppModel, id: &str| {
        let key = format!("{id}_n.png");
        m.item(&key).unwrap().job.as_ref().unwrap().profile.format
    };
    for (from, lender) in [
        (B, r"textures\pbr\b\cape_n.dds"),
        (E, r"textures\pbr\e\cape_n.dds"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let settings = format!("slot7 = '{lender}'");
        let mut m = cape_project(
            d.path(),
            &[(B, &["", "_n"], ""), (E, &["", "_n"], &settings)],
        );
        assert_eq!(format(&m, from), Format::Bc7, "{from}");
        let other = if from == B { E } else { B };
        assert_eq!(format(&m, other), Format::Bc5, "{other} is not on slot 7");
        let doc = fresh_document(&mut m, "coat");
        let named = disk_set(&doc, r"e\cape.dds")["slot7"]
            .as_str()
            .expect("slot7");
        let bytes = std::fs::read(m.export_root().join(named.replace('\\', "/"))).unwrap();
        assert_eq!(
            engine::dds::read_dds(&bytes).unwrap().format,
            engine::dds::DdsPixelFormat::Bc7 { srgb: false },
            "{named}"
        );
    }

    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(B, &["", "_n"], ""), (E, &["", "_n"], "")]);
    assert_eq!(format(&m, B), Format::Bc5);
    m.set_slot_command(E, 7, SlotCommand::Path(r"textures\pbr\b\cape_n.dds".into()))
        .unwrap();
    settle(&mut m);
    assert_eq!(format(&m, B), Format::Bc7, "linked");
    // A coat the entry does not switch on reads nothing.
    m.set_json_value(E, "multilayer", Some(json!(false)));
    settle(&mut m);
    assert_eq!(format(&m, B), Format::Bc5, "multilayer off");
    m.undo();
    settle(&mut m);
    // Slot 7 that fuzz uses is no coat normal.
    m.set_json_value(E, "fuzz_on", Some(json!(true)));
    settle(&mut m);
    assert_eq!(format(&m, B), Format::Bc5, "fuzz takes slot 7");
    m.undo();
    settle(&mut m);
    m.undo();
    settle(&mut m);
    assert_eq!(format(&m, B), Format::Bc5, "undone");
}

/// Note SG (review C2): a lender outside the run keeps the DDS an earlier export wrote. While that is still BC5 and a
/// coat slot would read it, chosen or not, the entry waits and names the set to export.
#[test]
fn a_coat_entry_waits_for_a_lender_whose_file_is_still_bc5() {
    use engine::config::{ColorTag, Format};
    use engine::dds::DdsPixelFormat;
    let link = r"textures\pbr\b\cape_n.dds";
    let format = |m: &AppModel| {
        let lender = m.export_root().join(link.replace('\\', "/"));
        let bytes = std::fs::read(lender).unwrap();
        engine::dds::read_dds(&bytes).unwrap().format
    };
    let coat = |doc: &Value| {
        let entries = doc["entries"].as_array().unwrap();
        let cape = entries.iter().find(|e| e["match1"] == r"e\cape.dds");
        cape.map(|e| e["slot7"].clone())
    };
    let held = |m: &AppModel| {
        let notes = m.export.notes.join("\n");
        assert!(notes.contains("export textures/b/cape too"), "{notes}");
    };
    for chosen in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = cape_project(d.path(), &[(B, &["", "_n"], ""), (E, &["", "_n"], "")]);
        m.move_to_group(
            &[B.to_string()],
            sdc_gui::model::set_groups::GroupTarget::New("Lender".into()),
        )
        .unwrap();
        if chosen {
            m.set_format(&format!("{B}_n.png"), Format::Bc5, ColorTag::Unorm);
            settle(&mut m);
        }
        fresh_document(&mut m, "first");
        assert_eq!(format(&m), DdsPixelFormat::Bc5, "premise");
        m.set_group_excluded("Lender", true).unwrap();
        m.set_slot_command(E, 7, SlotCommand::Path(link.into()))
            .unwrap();
        settle(&mut m);
        let doc = fresh_document(&mut m, "excluded");
        assert_eq!(format(&m), DdsPixelFormat::Bc5, "not in the run");
        assert_eq!(coat(&doc), None, "chosen {chosen}: {doc}");
        held(&m);
        // The one set, by name: the excluded lender is not brought in.
        m.set_json_name("one");
        settle(&mut m);
        let key = cape_view(&m, E).key;
        m.export_sets([key].into(), "Export cape".into());
        if m.review.is_some() {
            m.export_from_review();
        }
        settle(&mut m);
        held(&m);
        if chosen {
            continue;
        }
        m.set_group_excluded("Lender", false).unwrap();
        let doc = fresh_document(&mut m, "lender");
        assert_eq!(coat(&doc), Some(json!(link)));
        assert_eq!(format(&m), DdsPixelFormat::Bc7 { srgb: false });
    }
}

/// Note SG: an edited PGPatcher JSON is kept, so the coat normal it names keeps its blue after the link is gone.
#[test]
fn a_coat_entry_in_a_kept_json_keeps_its_normal_bc7() {
    for active in [true, false] {
        kept_json(active, None);
    }
}

#[test]
fn xpmf_spellings_do_not_apply_to_recorded_coat_slots() {
    for path in [
        r"Data\textures\pbr\b\cape_n.dds",
        r"pbr\b\cape_n",
        "textures/pbr/b/cape_n.dds",
    ] {
        kept_json(true, Some(path));
    }
}

fn kept_json(active: bool, other_path: Option<&str>) {
    use engine::config::Format;
    let format = |m: &AppModel| {
        let key = format!("{B}_n.png");
        m.item(&key).unwrap().job.as_ref().unwrap().profile.format
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(B, &["", "_n"], ""), (E, &["", "_n"], "")]);
    m.set_slot_command(E, 7, SlotCommand::Path(r"textures\pbr\b\cape_n.dds".into()))
        .unwrap();
    settle(&mut m);
    fresh_document(&mut m, "kept");
    let path = pgp_json_path(&m);
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for e in doc["entries"].as_array_mut().unwrap() {
        if e.get("slot7").is_some() {
            e["multilayer"] = json!(active);
            if let Some(other) = other_path {
                e["slot7"] = json!(other);
            }
        }
    }
    let text = serde_json::to_vec(&doc).unwrap();
    std::fs::write(&path, &text).unwrap();
    m.set_slot_command(E, 7, SlotCommand::RemoveSlotKey)
        .unwrap();
    settle(&mut m);
    export_through(&mut m);
    settle(&mut m);
    assert_eq!(std::fs::read(&path).unwrap(), text, "premise: kept");
    let want = if active && other_path.is_none() {
        Format::Bc7
    } else {
        Format::Bc5
    };
    assert_eq!(format(&m), want, "multilayer {active}, path {other_path:?}");
}

/// Note SG: the export that takes a coat link out of the JSON still keeps the normal it named; the next one is free.
#[test]
fn a_removed_coat_frees_the_normal_at_the_second_export() {
    use engine::dds::DdsPixelFormat;
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(B, &["", "_n"], ""), (E, &["", "_n"], "")]);
    let link = r"textures\pbr\b\cape_n.dds";
    m.set_slot_command(E, 7, SlotCommand::Path(link.into()))
        .unwrap();
    settle(&mut m);
    fresh_document(&mut m, "coat");
    let file = m.export_root().join(link.replace('\\', "/"));
    let format = || {
        engine::dds::read_dds(&std::fs::read(&file).unwrap())
            .unwrap()
            .format
    };
    assert_eq!(format(), DdsPixelFormat::Bc7 { srgb: false }, "premise");
    m.set_slot_command(E, 7, SlotCommand::RemoveSlotKey)
        .unwrap();
    settle(&mut m);
    export_through(&mut m);
    settle(&mut m);
    assert_eq!(
        format(),
        DdsPixelFormat::Bc7 { srgb: false },
        "the old JSON"
    );
    export_through(&mut m);
    settle(&mut m);
    assert_eq!(format(), DdsPixelFormat::Bc5);
}

/// Note SG: a lender whose file can't be read may hold no blue, so the coat entry that names it waits.
#[test]
fn a_coat_entry_waits_while_a_lenders_file_cannot_be_read() {
    use std::os::windows::fs::OpenOptionsExt;
    let link = r"textures\pbr\b\cape_n.dds";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(B, &["", "_n"], ""), (E, &["", "_n"], "")]);
    m.move_to_group(
        &[B.to_string()],
        sdc_gui::model::set_groups::GroupTarget::New("Lender".into()),
    )
    .unwrap();
    fresh_document(&mut m, "first");
    m.set_group_excluded("Lender", true).unwrap();
    m.set_slot_command(E, 7, SlotCommand::Path(link.into()))
        .unwrap();
    settle(&mut m);
    let file = m.export_root().join(link.replace('\\', "/"));
    let mut alone = std::fs::OpenOptions::new();
    let held = alone.read(true).share_mode(0).open(&file).unwrap();
    let doc = fresh_document(&mut m, "held");
    drop(held);
    let entries = doc["entries"].as_array().unwrap();
    assert!(entries.iter().all(|e| e.get("slot7").is_none()), "{doc}");
    let notes = m.export.notes.join("\n");
    assert!(notes.contains("can't be read now"), "{notes}");
}
