//! The set preview's model (P1-A Tasks 13–14): encodes, fingerprint and change classification, query keys,
//! PGPatcher simulation per shape, and the orchestration without a GPU.
use crate::support;
use engine::config::Subtype;
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::items::{ItemKind, ItemStatus};
use sdc_gui::model::pbr_export::json_entries;
use sdc_gui::model::preview::DEBOUNCE;
use sdc_gui::model::set_preview::*;
use sdc_gui::model::sets::{member_game_path, SetView, SlotKind};
use sdc_gui::model::viewport3d::FileSource;
use sdc_gui::model::AppModel;
use sdc_gui::pgp::writer::EntryInput;
use std::time::{Duration, Instant};
use support::*;

#[test]
fn preview_follow_polls_the_second_borrowers_fingerprint() {
    let d = tempfile::tempdir().unwrap();
    let (m, expected) = preview_borrower(d.path());
    let mut s = SetPreview::from_settings(None);
    s.shown = true;
    s.poll_at(&m, Instant::now());
    assert_eq!(
        s.fp.as_ref().map(|f| (f.label.as_str(), f.entry.as_ref())),
        Some(("landscape/other", Some(&expected))),
        "follow must deliver the second candidate"
    );
}

#[test]
fn an_enabled_material_layer_reuses_its_owner_between_checks() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.select_item("landscape/rock01.png");
    m.add_cs_block("landscape/rock01", sdc_gui::model::cs_pbr::Kind::Mato);
    let mut s = SetPreview::from_settings(None);
    s.set_mato_layer(true);
    let now = Instant::now();
    s.shown = true;
    s.poll_at(&m, now);
    assert!(s.mato_available() && s.mato_layer);
    let checks = s.checks;
    let reads = sdc_gui::model::sets::root_reads();
    s.shown = true;
    s.poll_at(&m, now);
    assert_eq!(s.checks, checks);
    assert_eq!(
        sdc_gui::model::sets::root_reads(),
        reads,
        "unchanged layer rebuilt its view key"
    );
}

fn preview_borrower(dir: &std::path::Path) -> (AppModel, EntryInput) {
    let mut m = key_less_json_sets(dir);
    let id = "landscape/other";
    m.set_json_value(id, "roughness_scale", Some(serde_json::json!(0.25)));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let entries = json_entries(&m);
    let candidate = |id: &str| entries.iter().find(|(v, _)| v.id == id).unwrap().1.clone();
    let expected = candidate(id);
    assert_ne!(candidate("landscape/empty"), expected);
    m.select_target(sdc_gui::model::SetTarget::Id(id.into()));
    (m, expected)
}

#[test]
fn the_second_key_less_set_supplies_its_own_candidate_to_the_preview() {
    let d = tempfile::tempdir().unwrap();
    let (m, expected) = preview_borrower(d.path());
    let id = "landscape/other";
    let fp = fingerprint(&m, sdc_gui::model::SetTarget::Id(id.into()));
    assert_eq!(
        fp.as_ref().map(|f| (f.label.as_str(), f.entry.as_ref())),
        Some((id, Some(&expected))),
        "second borrower's fingerprint"
    );
}

fn rock(m: &AppModel) -> (SetView, EntryInput) {
    json_entries(m)
        .into_iter()
        .find(|(v, _)| v.id == "landscape/rock01")
        .expect("the fixture's PBR set")
}

/// What `member_slots` serves for the set `arch/leaf`, built as the preview builds it.
fn leaf_slots(m: &AppModel) -> Vec<MemberSlot> {
    let (v, e) = rock_named(m, "arch/leaf");
    member_slots(m, &v, Some(&e))
}

#[test]
fn a_linked_slot_serves_the_linked_file_at_its_path() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let game = member_game_path(&m, "arch/wall.png").unwrap();
    m.run_menu(MenuAction::SlotLink {
        set: "arch/leaf".into(),
        n: 1,
        item: "arch/wall.png".into(),
    });
    let slots = leaf_slots(&m);
    let served = slots
        .iter()
        .find(|s| s.item == "arch/wall.png")
        .expect("the linked file is served");
    assert_eq!(served.paths, vec![canon(&game)]);
    m.undo();
    assert!(leaf_slots(&m).iter().all(|s| s.item != "arch/wall.png"));
}

#[test]
fn a_slot_7_link_serves_only_the_link() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("leaf_f.png", [200, 200, 200], Subtype::PbrFuzz),
            ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
        ],
    );
    let served = |m: &AppModel| {
        leaf_slots(m)
            .into_iter()
            .map(|s| s.item)
            .collect::<Vec<_>>()
    };
    assert!(
        served(&m).iter().any(|i| i == "arch/leaf_f.png"),
        "premise: the own _f is served"
    );
    m.run_menu(MenuAction::SlotLink {
        set: "arch/leaf".into(),
        n: 7,
        item: "arch/lacq_cnr.png".into(),
    });
    let s = served(&m);
    assert!(
        s.iter().any(|i| i == "arch/lacq_cnr.png"),
        "the link is served"
    );
    assert!(
        !s.iter().any(|i| i == "arch/leaf_f.png"),
        "the own _f is not in the JSON, so not served"
    );
}

#[test]
fn an_unresolved_typed_path_serves_only_the_local_prefix() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let normal = |m: &AppModel| {
        leaf_slots(m)
            .into_iter()
            .find(|s| s.kind == SlotKind::Normal)
            .unwrap()
    };
    let prefix = "textures/pbr/arch/leaf_n.dds";
    assert!(normal(&m).paths.iter().any(|p| p == prefix));
    let missing = r"textures\elsewhere\normal.dds";
    m.set_json_value("arch/leaf", "slot2", Some(serde_json::json!(missing)));
    let slots = leaf_slots(&m);
    assert!(
        slots.iter().all(|s| !s.paths.contains(&canon(missing))),
        "no local bytes for the typed path"
    );
    assert_eq!(
        normal(&m).paths,
        [prefix],
        "the own normal keeps only its prefix"
    );
}

#[test]
fn a_coat_link_skips_a_replaced_borrowed_fuzz() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[
            ("moss_f.png", [200, 200, 200], Subtype::PbrFuzz),
            ("lacq_cnr.png", [128, 128, 255], Subtype::CoatNormal),
        ],
    );
    m.edit_docs("Share fuzz", None, true, |_, s| {
        s.set_borrow("arch/leaf", 7, Some("arch/moss"))
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(
        leaf_slots(&m).iter().any(|s| s.item == "arch/moss_f.png"),
        "premise: borrowed fuzz is served"
    );
    m.run_menu(MenuAction::SlotLink {
        set: "arch/leaf".into(),
        n: 7,
        item: "arch/lacq_cnr.png".into(),
    });
    let slots = leaf_slots(&m);
    assert!(
        slots.iter().any(|s| s.item == "arch/lacq_cnr.png"),
        "linked coat is served"
    );
    assert!(
        slots.iter().all(|s| s.item != "arch/moss_f.png"),
        "replaced borrowed fuzz is skipped"
    );
}

#[test]
fn an_unresolved_link_uses_the_game_texture_in_the_preview_scene() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let key = rock_named(&m, "arch/wall").0.key;
    m.select_set(&key);
    let local = member_game_path(&m, "arch/leaf_n.png").unwrap();
    m.set_json_value("arch/wall", "slot2", Some(serde_json::json!(local)));
    let mut preview = SetPreview::from_settings(Some(bsa_db(d.path())));
    run(&mut preview, &m);
    let Some(Content::Builtin { textures, .. }) = preview.v3.content() else {
        panic!("expected the built-in preview");
    };
    assert!(matches!(
        textures.get(&canon(&local)),
        Some(FileSource::Memory { .. })
    ));

    let external = r"textures\clutter\vanilla_m.dds";
    m.set_json_value("arch/wall", "slot2", Some(serde_json::json!(external)));
    run(&mut preview, &m);
    let Some(Content::Builtin {
        material, textures, ..
    }) = preview.v3.content()
    else {
        panic!("expected the built-in preview after resync");
    };
    assert_eq!(material.slots[1].norm, canon(external));
    assert_eq!(
        textures.get(&canon(external)),
        Some(&FileSource::Bsa {
            archive: d.path().join("Skyrim - Textures0.bsa"),
            norm: canon(external),
        })
    );
    assert!(
        !textures.contains_key(&canon(&local)),
        "old linked bytes survived resync"
    );
}

#[test]
fn a_link_with_no_preview_row_contributes_no_local_bytes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let local = member_game_path(&m, "arch/wall_n.png").unwrap();
    m.set_json_value("arch/leaf", "slot5", Some(serde_json::json!(local)));
    let (v, entry) = rock_named(&m, "arch/leaf");
    assert_eq!(v.linked[&5].item.as_deref(), Some("arch/wall_n.png"));
    assert!(v.linked[&5].row.is_none());
    assert_eq!(entry.slots[&5], local);
    let mut enc = Encoder::default();
    enc.sync(&m, member_slots(&m, &v, Some(&entry)), Instant::now(), true);
    settle(&mut enc, &m);
    let sources = enc.memory_sources();
    assert!(
        !sources.contains_key(&canon(&local)),
        "rowless link served local bytes"
    );
    assert!(sources.contains_key("textures/pbr/arch/leaf_n.dds"));
}

fn no_shared_kind(slots: &[MemberSlot]) {
    let mut kinds: Vec<_> = slots.iter().map(|s| s.kind).collect();
    kinds.sort();
    let n = kinds.len();
    kinds.dedup();
    assert_eq!(kinds.len(), n, "two members share a kind: {slots:?}");
}

#[test]
fn a_link_to_another_slots_kind_leaves_the_own_file_of_that_kind_served() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let own = leaf_slots(&m)
        .into_iter()
        .find(|s| s.item == "arch/leaf_n.png")
        .expect("premise: the own _n is served");
    let game = member_game_path(&m, "arch/wall_n.png").unwrap();
    m.run_menu(MenuAction::SlotLink {
        set: "arch/leaf".into(),
        n: 7,
        item: "arch/wall_n.png".into(),
    });
    let slots = leaf_slots(&m);
    let still = slots.iter().find(|s| s.item == "arch/leaf_n.png");
    assert_eq!(
        still.map(|s| s.paths.clone()),
        Some(own.paths.clone()),
        "the own _n keeps its path"
    );
    let linked = slots.iter().find(|s| s.item == "arch/wall_n.png");
    assert_eq!(
        linked.map(|s| s.paths.clone()),
        Some(vec![canon(&game)]),
        "the link is served at its path"
    );
    no_shared_kind(&slots);
}

#[test]
fn a_link_on_the_own_files_slot_replaces_it_in_the_preview() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    let game = member_game_path(&m, "arch/wall_n.png").unwrap();
    m.run_menu(MenuAction::SlotLink {
        set: "arch/leaf".into(),
        n: 2,
        item: "arch/wall_n.png".into(),
    });
    let slots = leaf_slots(&m);
    let normals: Vec<_> = slots
        .iter()
        .filter(|s| s.kind == SlotKind::Normal)
        .collect();
    assert_eq!(normals.len(), 1, "{slots:?}");
    assert_eq!(normals[0].item, "arch/wall_n.png");
    assert_eq!(normals[0].paths, vec![canon(&game)]);
    assert!(slots.iter().all(|s| s.item != "arch/leaf_n.png"));
    no_shared_kind(&slots);
}

#[test]
fn syncing_an_unchanged_linked_set_twice_resets_no_member() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.run_menu(MenuAction::SlotLink {
        set: "arch/leaf".into(),
        n: 2,
        item: "arch/wall_n.png".into(),
    });
    let slots = leaf_slots(&m);
    let mut enc = Encoder::default();
    enc.sync(&m, slots.clone(), Instant::now(), true);
    settle(&mut enc, &m);
    let first = enc.members[&SlotKind::Normal].state.shown().unwrap().id;
    enc.set_mode(PreviewMode::Source, Instant::now());
    settle(&mut enc, &m);
    let source = enc.members[&SlotKind::Normal].state.shown().unwrap().id;
    assert_ne!(first, source, "the linked PNG has two distinct A/B encodes");
    enc.sync(&m, slots.clone(), Instant::now(), false);
    enc.sync(&m, slots, Instant::now(), false);
    assert!(matches!(&enc.members[&SlotKind::Normal].state, EncState::Fresh(e) if e.id == source));
    assert!(
        enc.has_alt(SlotKind::Normal),
        "unchanged sync keeps the other A/B copy"
    );
    enc.set_mode(PreviewMode::Encoded, Instant::now());
    assert!(
        enc.settled(),
        "an unchanged sync leaves every member settled"
    );
    let st = &enc.members[&SlotKind::Normal].state;
    assert!(matches!(st, EncState::Fresh(e) if e.id == first), "{st:?}");
}

fn settle(e: &mut Encoder, m: &AppModel) {
    let t = Instant::now();
    while !e.settled() && t.elapsed() < Duration::from_secs(60) {
        e.pump(m.session.as_ref(), Instant::now(), false);
        e.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(e.settled(), "the encodes did not finish");
}

#[test]
fn member_slots_serve_the_set_outputs_under_their_canonical_paths() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let (v, e) = rock(&m);
    let slots = member_slots(&m, &v, Some(&e));
    let path = |k: SlotKind| slots.iter().find(|s| s.kind == k).map(|s| s.paths.clone());
    assert_eq!(
        path(SlotKind::Diffuse),
        Some(vec!["textures/pbr/landscape/rock01.dds".to_string()])
    );
    assert_eq!(
        path(SlotKind::Normal),
        Some(vec!["textures/pbr/landscape/rock01_n.dds".to_string()])
    );
    // Without the PGPatcher entry (D3): the plain paths.
    let plain = member_slots(&m, &v, None);
    assert!(plain
        .iter()
        .any(|s| s.kind == SlotKind::Diffuse && s.paths == vec![plain_path(SlotKind::Diffuse)]));
}

#[test]
fn encodes_become_dds_bytes_served_as_memory_sources() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let (v, e) = rock(&m);
    let mut enc = Encoder::default();
    enc.sync(&m, member_slots(&m, &v, Some(&e)), Instant::now(), true);
    assert!(!enc.settled());
    settle(&mut enc, &m);
    let st = &enc.members[&SlotKind::Diffuse].state;
    let EncState::Fresh(out) = st else {
        panic!("{st:?}")
    };
    assert_eq!(&out.dds[..4], b"DDS ");
    let f = engine::dds::read_dds(&out.dds).unwrap();
    assert_eq!((f.width, f.height), (64, 64));
    match &enc.memory_sources()["textures/pbr/landscape/rock01.dds"] {
        FileSource::Memory { id, .. } => assert_eq!(*id, out.id),
        s => panic!("{s:?}"),
    }
    assert!(enc.produces("textures/pbr/landscape/rock01_n.dds"));
}

#[test]
fn a_changed_member_goes_stale_keeps_its_bytes_and_re_encodes_after_the_debounce() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let (v, e) = rock(&m);
    let mut enc = Encoder::default();
    let mut slots = member_slots(&m, &v, Some(&e));
    enc.sync(&m, slots.clone(), Instant::now(), true);
    settle(&mut enc, &m);
    let first = enc.members[&SlotKind::Diffuse].state.shown().unwrap().id;
    for s in &mut slots {
        if s.kind == SlotKind::Diffuse {
            s.sig.push_str(":edited");
        }
    }
    let now = Instant::now();
    enc.sync(&m, slots.clone(), now, false);
    let st = &enc.members[&SlotKind::Diffuse].state;
    assert!(
        matches!(st, EncState::Stale(Some(e)) if e.id == first),
        "{st:?}"
    );
    assert!(
        matches!(enc.members[&SlotKind::Normal].state, EncState::Fresh(_)),
        "an unchanged member keeps its bytes"
    );
    enc.pump(m.session.as_ref(), now, false);
    assert!(
        matches!(enc.members[&SlotKind::Diffuse].state, EncState::Stale(_)),
        "waits for the debounce"
    );
    enc.pump(m.session.as_ref(), now + DEBOUNCE, false);
    assert!(matches!(
        enc.members[&SlotKind::Diffuse].state,
        EncState::Encoding(Some(_))
    ));
    settle(&mut enc, &m);
    let second = enc.members[&SlotKind::Diffuse].state.shown().unwrap().id;
    assert_ne!(second, first);
    // A path-only change keeps the bytes and encodes nothing.
    for s in &mut slots {
        s.paths
            .push(format!("textures/extra/{:?}.dds", s.kind).to_lowercase());
    }
    enc.sync(&m, slots, Instant::now(), false);
    assert!(enc.settled());
    assert!(enc
        .memory_sources()
        .contains_key("textures/extra/diffuse.dds"));
    assert_eq!(
        enc.members[&SlotKind::Diffuse].state.shown().unwrap().id,
        second
    );
}

#[test]
fn nothing_encodes_while_an_export_runs() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let (v, e) = rock(&m);
    let mut enc = Encoder::default();
    enc.sync(&m, member_slots(&m, &v, Some(&e)), Instant::now(), true);
    enc.pump(m.session.as_ref(), Instant::now(), true);
    assert!(enc.paused);
    assert!(enc
        .members
        .values()
        .all(|x| matches!(x.state, EncState::NotEncoded)));
    assert!(!enc.busy(), "no repaint loop while paused");
    settle(&mut enc, &m);
    assert!(!enc.paused);
}

#[test]
fn blocked_items_never_encode_and_dds_inputs_use_their_own_bytes() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let mut item = m
        .items
        .iter()
        .find(|i| i.job.is_some() && i.status == ItemStatus::Ready)
        .unwrap()
        .clone();
    assert!(matches!(source_of(&item), Source::Job(_)));
    item.status = ItemStatus::Error(vec![]);
    assert!(matches!(source_of(&item), Source::Blocked(_)));
    item.status = ItemStatus::PackedInto("x".into());
    assert!(matches!(source_of(&item), Source::Blocked(_)));
    item.status = ItemStatus::Ready;
    item.kind = ItemKind::Dds;
    let input = item.input.clone();
    assert!(matches!(source_of(&item), Source::Dds(p) if p == input));
}

// ---- fix round 1: invalidation. Completions are injected so the order is under the test's control.

fn started() -> (
    tempfile::TempDir,
    AppModel,
    Encoder,
    Vec<sdc_gui::model::set_preview::MemberSlot>,
) {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let (v, e) = rock(&m);
    let mut enc = Encoder::default();
    enc.hold_workers(true);
    let slots = member_slots(&m, &v, Some(&e));
    (d, m, enc, slots)
}

#[test]
fn four_due_members_start_two_and_queue_two_until_stopped() {
    let (_d, m, mut enc, slots) = started();
    let now = Instant::now();
    let four = SlotKind::ALL
        .into_iter()
        .take(4)
        .map(|kind| {
            let mut slot = slots[0].clone();
            slot.kind = kind;
            slot
        })
        .collect();
    enc.sync(&m, four, now, true);
    enc.pump(m.session.as_ref(), now, false);
    assert!(kinds_of(&enc).iter().all(|&k| enc.token_of(k) != 0));
    enc.stop(now);
    enc.hold_workers(false);
    enc.pump(m.session.as_ref(), now, false);
    assert_eq!(
        kinds_of(&enc)
            .iter()
            .filter(|&&k| enc.token_of(k) != 0)
            .count(),
        2
    );
    assert!(enc
        .members
        .values()
        .all(|m| matches!(m.state, EncState::Encoding(_))));
    enc.stop(now);
    assert!(enc
        .members
        .values()
        .all(|m| matches!(m.state, EncState::Stale(_))));
}

fn fake() -> Result<(Vec<u8>, f64), String> {
    Ok((b"DDS fake".to_vec(), 1.0))
}

fn edit(slots: &mut [sdc_gui::model::set_preview::MemberSlot]) {
    for s in slots.iter_mut().filter(|s| s.kind == SlotKind::Diffuse) {
        s.sig.push_str(":edited");
    }
}

#[test]
fn a_completion_of_a_superseded_encode_never_lands_not_in_the_debounce_nor_late() {
    let (_d, m, mut enc, mut slots) = started();
    let t = Instant::now();
    enc.sync(&m, slots.clone(), t, true);
    enc.pump(m.session.as_ref(), t, false);
    let t1 = enc.token_of(SlotKind::Diffuse);
    assert!(matches!(
        enc.members[&SlotKind::Diffuse].state,
        EncState::Encoding(None)
    ));
    // Edit while encoding: the old completion arrives during the debounce.
    edit(&mut slots);
    enc.sync(&m, slots.clone(), t, false);
    enc.inject(SlotKind::Diffuse, t1, fake());
    assert!(!enc.poll());
    assert!(matches!(
        enc.members[&SlotKind::Diffuse].state,
        EncState::Stale(None)
    ));
    // The replacement encodes; the old completion arriving late changes nothing.
    enc.pump(m.session.as_ref(), t + DEBOUNCE, false);
    let t2 = enc.token_of(SlotKind::Diffuse);
    assert_ne!(t1, t2);
    enc.inject(SlotKind::Diffuse, t1, fake());
    assert!(!enc.poll());
    assert!(matches!(
        enc.members[&SlotKind::Diffuse].state,
        EncState::Encoding(None)
    ));
    enc.inject(SlotKind::Diffuse, t2, fake());
    assert!(enc.poll());
    let id = enc.members[&SlotKind::Diffuse].state.shown().unwrap().id;
    enc.inject(SlotKind::Diffuse, t1, Err("x".into()));
    assert!(!enc.poll());
    let st = &enc.members[&SlotKind::Diffuse].state;
    assert!(matches!(st, EncState::Fresh(e) if e.id == id), "{st:?}");
    // A completion for a finished encode (token spent) is dropped too.
    enc.inject(SlotKind::Diffuse, t2, fake());
    assert!(!enc.poll());
}

#[test]
fn a_member_that_becomes_blocked_while_encoding_stays_blocked() {
    let (_d, mut m, mut enc, slots) = started();
    let t = Instant::now();
    enc.sync(&m, slots.clone(), t, true);
    enc.pump(m.session.as_ref(), t, false);
    let t1 = enc.token_of(SlotKind::Diffuse);
    let key = slots
        .iter()
        .find(|s| s.kind == SlotKind::Diffuse)
        .unwrap()
        .item
        .clone();
    m.items.iter_mut().find(|i| i.key == key).unwrap().status = ItemStatus::Error(vec![]);
    m.invalidate_views();
    let (v, e) = rock(&m);
    enc.sync(&m, member_slots(&m, &v, Some(&e)), t, false);
    assert!(matches!(
        enc.members[&SlotKind::Diffuse].state,
        EncState::Blocked(_)
    ));
    enc.inject(SlotKind::Diffuse, t1, fake());
    enc.inject(SlotKind::Diffuse, t1, Err("late".into()));
    assert!(!enc.poll());
    assert!(matches!(
        enc.members[&SlotKind::Diffuse].state,
        EncState::Blocked(_)
    ));
}

#[test]
fn another_source_with_the_same_stamp_is_another_signature_and_ids_are_process_wide() {
    let (_d, m, mut a, slots) = started();
    a.hold_workers(false);
    let item = m
        .items
        .iter()
        .find(|i| i.job.is_some() && i.kind != ItemKind::Dds)
        .unwrap();
    let mut other = item.clone();
    other.job.as_mut().unwrap().input = std::path::PathBuf::from("elsewhere/other.png");
    assert_ne!(signature(item), signature(&other));
    let mut b = Encoder::default();
    a.sync(&m, slots.clone(), Instant::now(), true);
    b.sync(&m, slots, Instant::now(), true);
    settle(&mut a, &m);
    settle(&mut b, &m);
    let id = |e: &Encoder| e.members[&SlotKind::Diffuse].state.shown().unwrap().id;
    assert_ne!(id(&a), id(&b));
}

#[test]
fn the_member_signature_follows_the_fill_and_cube_face_inputs() {
    use engine::config::{CubeLayout, RawMap};
    use engine::cube::{CubeJob, CubeSource};
    use engine::helper::FillJob;
    use engine::pack::PackSource;
    let (_d, m, _enc, _slots) = started();
    let item = m
        .items
        .iter()
        .find(|i| i.job.is_some() && i.kind != ItemKind::Dds)
        .unwrap();
    let stamp = |n: u64| {
        Some(engine::policy::SourceStamp {
            size: n,
            mtime_ns: n,
        })
    };
    let mut base = item.clone();
    let job = base.job.as_mut().unwrap();
    job.fill = Some(FillJob {
        source: PackSource {
            path: "h.png".into(),
            role: RawMap::Roughness,
            stamp: stamp(1),
            read: None,
        },
        read: None,
        invert: false,
        assigned: true,
    });
    job.cube = Some(CubeJob {
        layout: CubeLayout::Faces,
        sources: (0..6)
            .map(|f| CubeSource {
                path: format!("f{f}.png").into(),
                stamp: stamp(10 + f as u64),
                face: Some(f),
            })
            .collect(),
    });
    let a = signature(&base);
    assert_eq!(
        a,
        signature(&base.clone()),
        "a re-plan with nothing changed"
    );
    let mut inverted = base.clone();
    inverted.job.as_mut().unwrap().fill.as_mut().unwrap().invert = true;
    assert_ne!(a, signature(&inverted), "fill invert");
    let mut face = base.clone();
    face.job.as_mut().unwrap().cube.as_mut().unwrap().sources[1].stamp = stamp(99);
    assert_ne!(a, signature(&face), "cube face 1 stamp");
}

/// Note NR12: the route reads no shader pick, so a Landscape pick leaves the set's Default `pbr_normal` direction
/// weights and its profile alone, and the member's weighted bytes stay shown. A set edit sends no partial plan, so the
/// full plan is the one that lands the pick.
#[test]
fn a_shader_pick_leaves_the_a1_route_and_the_member() {
    use engine::encode::{route, Bc7Route};
    use engine::shader::Shader;
    const SET: &str = "landscape/rock01";
    let normal = |m: &AppModel| {
        fingerprint(m, sdc_gui::model::SetTarget::Id(SET.into()))
            .unwrap()
            .members
            .into_iter()
            .find(|s| s.kind == SlotKind::Normal)
            .expect("the normal member")
    };
    let job = |m: &AppModel| {
        let item = normal(m).item;
        m.item(&item).unwrap().job.clone().unwrap()
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    // Only BC7 takes the weights, and BC5 is the PBR default (Note SG).
    let item = normal(&m).item;
    m.set_field(&item, "format", serde_json::json!("bc7"));
    idle_long(&mut m);
    let before = job(&m);
    assert_eq!(
        route(&before),
        Bc7Route::Nm,
        "premise: the PBR pick weights it"
    );
    let mut enc = Encoder::default();
    enc.sync(&m, vec![normal(&m)], Instant::now(), true);
    settle(&mut enc, &m);
    let first = enc.members[&SlotKind::Normal].state.shown().unwrap().id;
    m.set_shader(SET, Some(Shader::Landscape.into()));
    assert!(!m.partial_pending, "a set edit sends no partial");
    // The pick makes the diffuse `landscape_diffuse` (Note PW), which moves the set out of `textures\pbr`: the PBR type
    // back by hand leaves the pick as the one change.
    m.decide(
        "landscape/rock01.png",
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::PbrAlbedo),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    let now = job(&m);
    assert_eq!(route(&now), Bc7Route::Nm, "the route reads no pick");
    assert_eq!(now.profile, before.profile, "premise");
    let t = Instant::now();
    enc.sync(&m, vec![normal(&m)], t, false);
    enc.pump(m.session.as_ref(), t + DEBOUNCE, false);
    assert!(
        !matches!(
            enc.members[&SlotKind::Normal].state,
            EncState::Stale(_) | EncState::Encoding(_)
        ),
        "the weighted bytes stay shown"
    );
    assert_eq!(
        enc.members[&SlotKind::Normal].state.shown().unwrap().id,
        first
    );
}

// ---- Task 14: fingerprint, classification, query keys, simulation, orchestration ----

use modscan::store::{MatchRow, TexKey};
use nif::material::MaterialState;
use render3d::builtin::Builtin;
use render3d::ShapeId;
use sdc_gui::model::viewport3d::Content;
use sdc_gui::pgp::writer::entry_node;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn default_block() -> Value {
    sdc_gui::pgp::writer::document(&[]).to_value()["default"].clone()
}

fn entry(pairs: &[(&str, Value)]) -> EntryInput {
    EntryInput {
        settings: pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
        slots: Default::default(),
        derived_match: r"x\rock".into(),
        section: false,
    }
}

fn value(pairs: &[(&str, Value)]) -> Value {
    entry_node(&entry(pairs)).to_value()
}

fn fp_of(entry: Option<EntryInput>, sig: &str) -> SetFingerprint {
    SetFingerprint {
        set_key: "k".into(),
        scans: 0,
        label: "x/rock".into(),
        landscape: false,
        grass: false,
        rebuilds_z: false,
        entry,
        prefix: Some(r"textures\pbr\x\rock".into()),
        rowless: vec![],
        members: vec![MemberSlot {
            kind: SlotKind::Diffuse,
            item: "x/rock.png".into(),
            job_key: "textures/pbr/x/rock.dds".into(),
            status: "Ready".into(),
            sig: sig.into(),
            paths: vec!["textures/pbr/x/rock.dds".into()],
        }],
    }
}

#[test]
fn a_material_key_is_json_only_and_a_texture_change_re_encodes() {
    let d = default_block();
    let a = fp_of(Some(entry(&[])), "s1");
    let rough = fp_of(Some(entry(&[("roughness_scale", json!(0.5))])), "s1");
    assert_eq!(
        classify(Some(&a), &rough, &d),
        Delta {
            material: true,
            ..Default::default()
        }
    );
    let tex = fp_of(Some(entry(&[])), "s2");
    assert_eq!(
        classify(Some(&a), &tex, &d),
        Delta {
            encode: true,
            ..Default::default()
        }
    );
    assert_eq!(classify(Some(&a), &a.clone(), &d), Delta::default());
}

#[test]
fn match_keys_requery_paths_reload_and_another_set_or_d3_is_everything() {
    let d = default_block();
    let a = fp_of(Some(entry(&[])), "s1");
    let moved = fp_of(Some(entry(&[("match1", json!(r"y\rock"))])), "s1");
    let dm = classify(Some(&a), &moved, &d);
    assert!(dm.requery && dm.reload && !dm.material, "{dm:?}");
    let mut slot = fp_of(Some(entry(&[])), "s1");
    slot.entry
        .as_mut()
        .unwrap()
        .slots
        .insert(3, r"effects\white.dds".into());
    assert_eq!(
        classify(Some(&a), &slot, &d),
        Delta {
            reload: true,
            ..Default::default()
        }
    );
    let mut other = a.clone();
    other.set_key = "other".into();
    assert_eq!(
        classify(Some(&a), &other, &d),
        Delta {
            set: true,
            ..Default::default()
        }
    );
    assert!(
        classify(Some(&a), &fp_of(None, "s1"), &d).set,
        "simulated → plain (D3)"
    );
    assert!(classify(None, &a, &d).set);
}

#[test]
fn the_fixture_fingerprint_follows_edits_and_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let key = rock(&m).0.key;
    let d = default_block();
    let before = fingerprint(&m, &key).unwrap();
    assert!(before.entry.is_some());
    m.set_json_value("landscape/rock01", "roughness_scale", Some(json!(0.25)));
    let after = fingerprint(&m, &key).unwrap();
    assert_eq!(
        classify(Some(&before), &after, &d),
        Delta {
            material: true,
            ..Default::default()
        }
    );
    m.set_target(engine::config::Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let d3 = fingerprint(&m, &key).unwrap();
    assert!(d3.entry.is_none(), "json_entries is CS-only");
    assert!(classify(Some(&after), &d3, &d).set);
}

#[test]
fn the_query_key_follows_the_match_mode() {
    let d = default_block();
    let key = |pairs: &[(&str, Value)]| tex_key(&value(pairs), &d).unwrap();
    let default_match1 = TexKey::Exact {
        slot: 0,
        path: r"x\rock.dds".into(),
    };
    assert_eq!(key(&[]), (default_match1.clone(), None));
    assert_eq!(
        key(&[
            ("match_diffuse", json!(r"y\z")),
            ("match_normal", json!(r"y\z"))
        ])
        .0,
        default_match1,
        "old keys are never written"
    );
    assert_eq!(
        key(&[("path_contains", json!("rock"))]).0,
        TexKey::Contains {
            slot: 0,
            frag: "rock".into()
        }
    );
    assert_eq!(
        key(&[("match1", json!("")), ("match3", json!(r"x\rock_g.dds"))]).0,
        TexKey::Exact {
            slot: 2,
            path: r"x\rock_g.dds".into()
        }
    );
    assert_eq!(
        key(&[("nif_filter", json!("armor"))]).1.as_deref(),
        Some("armor")
    );
}

#[test]
fn shapes_are_patched_skipped_or_left_alone() {
    let d = default_block();
    let e = value(&[]);
    let mut hit = MaterialState::builtin_default();
    hit.set_slot_raw(0, r"textures\x\rock.dds");
    let mut other = MaterialState::builtin_default();
    other.set_slot_raw(0, r"textures\x\stone.dds");
    let shapes = vec![
        (ShapeId(1), "Rock".into(), hit.clone()),
        (ShapeId(2), "Stone".into(), other.clone()),
    ];
    let rows = simulate_shapes(&e, &d, r"meshes\x\rock.nif", &shapes, &|_| true);
    assert!(
        matches!(rows[0].outcome, Outcome::Patched { .. }),
        "{:?}",
        rows[0]
    );
    assert_eq!(rows[0].material.slots[0].norm, "textures/pbr/x/rock.dds");
    assert!(rows[0].material.is_pbr());
    assert_eq!(rows[1].outcome, Outcome::NoMatch);
    assert_eq!(rows[1].material, other);
    // A patched slot that neither sdc nor the game provides: PGPatcher skips the shape; it keeps its source.
    let rows = simulate_shapes(&e, &d, r"meshes\x\rock.nif", &shapes, &|p| {
        !p.ends_with("_rmaos.dds")
    });
    let Outcome::Skip(why) = &rows[0].outcome else {
        panic!("{:?}", rows[0])
    };
    assert!(why.contains("rmaos"), "{why}");
    assert!(rows[0].text().contains("will be skipped"));
    assert_eq!(rows[0].material, hit);
}

#[test]
fn a_built_in_shape_stands_in_for_every_match_mode() {
    let d = default_block();
    let cases: [&[(&str, Value)]; 5] = [
        &[],
        &[("match1", json!("")), ("match2", json!(r"x\rock_n"))],
        &[("path_contains", json!("rock"))],
        &[("match1", json!(r"x\rock.dds"))],
        &[("nif_filter", json!(r"armor\iron"))],
    ];
    for pairs in cases {
        let e = value(pairs);
        let (src, nif) = builtin_source(&e, &d).unwrap_or_else(|| panic!("{pairs:?}"));
        let rows = simulate_shapes(&e, &d, &nif, &[(ShapeId(0), "b".into(), src)], &|_| true);
        assert!(
            matches!(rows[0].outcome, Outcome::Patched { .. }),
            "{pairs:?}: {:?}",
            rows[0]
        );
    }
}

#[test]
fn plain_textures_go_to_their_vanilla_slots() {
    let mut members = fp_of(None, "s").members;
    members.push(MemberSlot {
        kind: SlotKind::Normal,
        paths: vec![plain_path(SlotKind::Normal)],
        ..members[0].clone()
    });
    members[0].paths = vec![plain_path(SlotKind::Diffuse)];
    let m = plain_material(&members);
    assert_eq!(m.slots[0].norm, plain_path(SlotKind::Diffuse));
    assert_eq!(m.slots[1].norm, plain_path(SlotKind::Normal));
    assert!(!m.is_pbr());
}

fn row(copy: i64, load: i64, path: &str, block: u32, derived: bool) -> MatchRow {
    MatchRow {
        copy_id: copy,
        nif_path: path.into(),
        origin: "Mod".into(),
        shape_block: block,
        shape_name: Some(format!("S{block}").into()),
        le_mesh: false,
        skinned: false,
        derived,
        load_copy_id: load,
    }
}

#[test]
fn rows_group_by_nif_and_keep_only_shapes_pgpatcher_matches() {
    let rows = vec![
        row(1, 1, "meshes/a/rock.nif", 3, false),
        row(1, 1, "meshes/a/rock.nif", 4, false),
        row(2, 9, "meshes/armor/iron.nif", 0, true),
        row(5, 5, "meshes/b/gone.nif", 0, false),
    ];
    let check = |copy: i64, nif: &str, block: u32| {
        assert!(nif.starts_with(r"meshes\"), "PGPatcher form: {nif}");
        block != 4 && copy != 5
    };
    let c = group_rows(&rows, &check);
    assert_eq!(c.iter().map(|c| c.load_copy_id).collect::<Vec<_>>(), [1, 9]);
    assert_eq!(c[0].nif_path, r"meshes\a\rock.nif");
    assert_eq!(c[0].shapes, vec![(3, Some("S3".into()))]);
    assert!(c[1].derived && c[1].copy_id == 2);
}

/// GE10: `nif_filter` is left to `pgpsim::shape_matches`, so a FaceGeom mesh stays a candidate (PGPatcher 2.3.1
/// applies no filter there, GE2) and a normal mesh outside the filter is dropped.
#[test]
fn group_rows_leaves_nif_filter_to_the_shared_matcher() {
    let rows = vec![
        row(
            1,
            1,
            "meshes/actors/character/facegendata/facegeom/skyrim.esm/00000801.nif",
            0,
            false,
        ),
        row(2, 2, "meshes/landscape/rock.nif", 0, false),
        row(3, 3, "meshes/clutter/rock.nif", 0, false),
    ];
    let entry = pgpsim::prepare(
        &json!({"match_diffuse": "white", "nif_filter": "clutter"}),
        &Value::Null,
    );
    let mut m = pgpsim::MaterialState::builtin_default();
    m.set_slot_raw(0, r"textures\white.dds");
    let check = |_: i64, nif: &str, _: u32| pgpsim::shape_matches(&entry, nif, &m.slots);
    let c = group_rows(&rows, &check);
    assert_eq!(c.iter().map(|c| c.load_copy_id).collect::<Vec<_>>(), [1, 3]);
}

/// Polls like the app does (panel drawn, input every frame) until nothing is in flight.
fn run(s: &mut SetPreview, m: &AppModel) {
    let t = Instant::now();
    loop {
        s.shown = true;
        s.input = true;
        s.poll(m);
        if !s.busy() {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(90),
            "the preview did not settle"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn shown_ids(s: &SetPreview) -> Vec<u64> {
    s.enc
        .members
        .values()
        .filter_map(|x| x.state.shown().map(|e| e.id))
        .collect()
}

#[test]
fn without_a_scan_db_the_set_shows_patched_on_the_sphere_and_json_edits_encode_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    assert_eq!(s.candidates, Candidates::NoStore(NO_SCAN.into()));
    let Some(Content::Builtin {
        shape: Builtin::Sphere,
        material,
        textures,
        ..
    }) = s.v3.content().cloned()
    else {
        panic!("{:?}", s.v3.content())
    };
    assert!(material.is_pbr());
    assert!(textures.contains_key("textures/pbr/landscape/rock01.dds"));
    assert!(
        matches!(s.rows[0].outcome, Outcome::Patched { .. }),
        "{:?}",
        s.rows
    );
    let ids = shown_ids(&s);
    m.set_json_value("landscape/rock01", "roughness_scale", Some(json!(0.25)));
    run(&mut s, &m);
    let Some(Content::Builtin {
        material: after, ..
    }) = s.v3.content().cloned()
    else {
        panic!()
    };
    assert_ne!(material, after, "the material follows the edit");
    assert_eq!(shown_ids(&s), ids, "a JSON-only edit encodes nothing");
}

/// GE14: the Meshes view's whole-run crash lines (`MeshesModel::pg_crashes`) make the set preview red and unpatched,
/// whatever the edited entry matches; clearing them brings the patch back.
#[test]
fn a_crashing_json_makes_the_set_preview_red_and_unpatched() {
    let dir = tempfile::tempdir().unwrap();
    let m = pbr_opened_plain(dir.path());
    let key = rock(&m).0.key;
    let mut m = m;
    m.select_set(&key);
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    let line = r"In game: PGPatcher 2.3 crashes on this JSON: match_diffuse is not a string (PBRNifPatcher\z.json).";
    s.set_crashes(vec![line.to_string()]);
    run(&mut s, &m);
    let Some(Content::Builtin { material, .. }) = s.v3.content().cloned() else {
        panic!("{:?}", s.v3.content())
    };
    assert!(!material.is_pbr(), "no patched material");
    assert_eq!(s.rows[0].outcome, Outcome::Crash(line.to_string()));
    assert!(s.rows[0].text().contains(line));
    s.set_crashes(vec![]);
    run(&mut s, &m);
    assert!(matches!(s.rows[0].outcome, Outcome::Patched { .. }));
}

/// A scan DB with one winning NIF (not on disk) whose block 3 uses `slots`.
pub fn scan_db(dir: &Path, slots: &[&str]) -> PathBuf {
    scan_db_with(dir, slots, false)
}

pub fn scan_db_with(dir: &Path, slots: &[&str], le_mesh: bool) -> PathBuf {
    use modscan::store::{CopyResult, OriginSpec, Store, KIND_MOD};
    let p = dir.join("scan.db");
    let mut s = Store::open(&p).unwrap();
    s.begin_scan().unwrap();
    let o = s
        .upsert_origin(&OriginSpec {
            kind: KIND_MOD,
            name: "Rocks".into(),
            root: dir
                .join("mods")
                .join("Rocks")
                .to_string_lossy()
                .into_owned(),
            parent: None,
            priority: 0,
            derived_by: None,
            derived_state: None,
        })
        .unwrap();
    let scan = nif::scan::NifScan {
        bsver: 100,
        le_mesh,
        shapes: vec![lighting_shape(3, "Rock", slots)],
        problems: vec![],
        index3d: Default::default(),
        textures: vec![],
    };
    let path = "meshes/landscape/rocks/rock01.nif";
    let id = s
        .upsert_copy(path, o, 1, 1, CopyResult::Scanned(scan))
        .unwrap();
    let pid = s.path_ids(&[path]).unwrap()[0];
    s.set_winners(&[(pid, (id, 1))].into_iter().collect(), &Default::default())
        .unwrap();
    p
}

/// Part P's binding clarification: `exists` is asked for every non-empty slot, vanilla ones included. A texture the
/// game has only inside a BSA must count, or a shape that keeps a vanilla slot would be skipped.
#[test]
fn exists_accepts_sdc_outputs_and_any_vfs_winner_including_bsa_only_textures() {
    use modscan::store::{OriginSpec, Store, KIND_BSA};
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let db = scan_db(dir.path(), &[r"textures\landscape\rock01.dds"]);
    {
        let mut s = Store::open(&db).unwrap();
        let bsa = s
            .upsert_origin(&OriginSpec {
                kind: KIND_BSA,
                name: "Skyrim - Textures0.bsa".into(),
                root: dir
                    .path()
                    .join("Skyrim - Textures0.bsa")
                    .to_string_lossy()
                    .into_owned(),
                parent: None,
                priority: 0,
                derived_by: None,
                derived_state: None,
            })
            .unwrap();
        let pid = s.path_ids(&["textures/clutter/vanilla_m.dds"]).unwrap()[0];
        s.set_textures(&[(pid, (bsa, 1))].into_iter().collect())
            .unwrap();
    }
    let mut s = SetPreview::from_settings(Some(db));
    run(&mut s, &m);
    assert!(
        s.exists(r"textures\clutter\vanilla_m.dds"),
        "a BSA-only vanilla slot exists"
    );
    assert!(
        s.exists(r"Textures\Clutter\Vanilla_M.DDS"),
        "any case, PGPatcher form"
    );
    assert!(
        s.exists(r"textures\pbr\landscape\rock01_n.dds"),
        "sdc's own output"
    );
    assert!(!s.exists(r"textures\clutter\nothing.dds"));
}

/// A link on game slot 5, which has no row, to a file the project writes where the game has none yet: the shape is
/// patched as with a file in a row. A file that can't be encoded, and one that moves on, count as they are.
#[test]
fn a_linked_file_on_a_slot_without_a_row_is_there_for_the_preview() {
    use sdc_gui::model::sets::SlotCommand;
    const HELM: &str = "textures/armor/helm";
    const PLATE: &str = "textures/armor/plate";
    let dir = tempfile::tempdir().unwrap();
    let mut m = crate::slot_links::cape_project(
        dir.path(),
        &[(HELM, &["", "_n", "_rmaos"], ""), (PLATE, &["", "_n"], "")],
    );
    let file = format!("{PLATE}_n.png");
    let old = member_game_path(&m, &file).unwrap();
    m.set_slot_command(HELM, 5, SlotCommand::Path(old.clone()))
        .unwrap();
    m.set_json_value(PLATE, "rename", Some(json!("stone")));
    crate::slot_links::settle(&mut m);
    let now = member_game_path(&m, &file).unwrap();
    assert_ne!(now, old, "premise: it moved");
    m.select_target(sdc_gui::model::SetTarget::Id(HELM.into()));
    let db = scan_db(dir.path(), &[r"textures\other\rock.dds"]);
    let mut s = SetPreview::from_settings(Some(db));
    run(&mut s, &m);
    let entry = s.fp.as_ref().and_then(|f| f.entry.as_ref()).unwrap();
    assert_eq!(entry.slots.get(&5), Some(&now), "premise");
    assert!(s.exists(&now), "the project writes it");
    assert!(!s.exists(&old), "and no longer there");
    assert!(
        matches!(s.rows[0].outcome, Outcome::Patched { .. }),
        "{:?}",
        s.rows
    );
}

#[test]
fn a_scanned_mesh_is_listed_and_an_unreadable_one_falls_back_to_the_sphere() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let db = scan_db(dir.path(), &[r"textures\landscape\rock01.dds"]);
    let mut s = SetPreview::from_settings(Some(db));
    run(&mut s, &m);
    let Candidates::Ready(list) = &s.candidates else {
        panic!("{:?}", s.candidates)
    };
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].nif_path, r"meshes\landscape\rocks\rock01.nif");
    assert_eq!(list[0].shapes, vec![(3, Some("Rock".into()))]);
    // The NIF is not on disk: the sphere stands in and the reason is shown.
    assert!(matches!(
        s.v3.content(),
        Some(Content::Builtin {
            shape: Builtin::Sphere,
            ..
        })
    ));
    assert!(
        s.notices.iter().any(|n| n.contains("rock01.nif")),
        "{:?}",
        s.notices
    );
    // The choice is remembered per set, for the session.
    s.choose(MeshChoice::Builtin(Builtin::Cube));
    run(&mut s, &m);
    assert!(matches!(
        s.v3.content(),
        Some(Content::Builtin {
            shape: Builtin::Cube,
            ..
        })
    ));
    assert_eq!(
        s.choice.get(&sdc_gui::model::SetTarget::Key(key.clone())),
        Some(&MeshChoice::Builtin(Builtin::Cube))
    );
}

#[test]
fn every_built_in_is_named_and_the_default_preview_is_disabled_without_io() {
    assert_eq!(BUILTINS.len(), Builtin::ALL.len());
    for b in Builtin::ALL {
        assert!(BUILTINS.iter().any(|(x, _)| *x == b), "{b:?}");
        assert_ne!(builtin_name(b), "Built-in", "{b:?}");
    }
    assert_eq!(builtin_name(Builtin::MaterialBall), "Material ball");
    let s = SetPreview::default();
    assert!(!s.enabled && s.store_path.is_none() && !s.busy());
}

// ---- Task 14b: Encoded / Source mode

fn job_source(m: &AppModel) -> Source {
    let item = m
        .items
        .iter()
        .find(|i| i.job.is_some() && i.status == ItemStatus::Ready)
        .unwrap();
    source_of(item)
}

#[test]
fn default_mode_is_encoded() {
    assert_eq!(PreviewMode::default(), PreviewMode::Encoded);
    assert_eq!(Encoder::default().mode(), PreviewMode::Encoded);
    assert_eq!(SetPreview::default().mode(), PreviewMode::Encoded);
}

#[test]
fn f16_bits_rounds_clamps_and_survives_non_finite() {
    assert_eq!(f16_bits(0.0), 0);
    assert_eq!(f16_bits(1.0), 0x3C00);
    assert_eq!(f16_bits(0.5), 0x3800);
    assert_eq!(f16_bits(-2.0), 0xC000);
    assert_eq!(f16_bits(65504.0), 0x7BFF);
    assert_eq!(f16_bits(1.0e9), 0x7BFF);
    assert_eq!(f16_bits(f32::INFINITY), 0x7BFF);
    assert_eq!(f16_bits(f32::NAN), 0);
}

#[test]
fn source_mode_builds_an_uncompressed_dds() {
    use engine::dds::{read_dds, DdsPixelFormat};
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let session = m.session.as_ref().unwrap();
    let src = job_source(&m);
    let cancel = engine::api::CancelToken::default();
    let enc = encode(session, &src, 32, PreviewMode::Encoded, &cancel).unwrap();
    let raw = encode(session, &src, 32, PreviewMode::Source, &cancel).unwrap();
    assert_ne!(enc, raw);
    let (a, b) = (read_dds(&enc).unwrap(), read_dds(&raw).unwrap());
    assert!(
        matches!(b.format, DdsPixelFormat::Rgba8 { .. }),
        "{:?}",
        b.format
    );
    assert_eq!((b.width, b.height), (a.width, a.height));
    assert!(b.width <= 32);
    assert!(!b.levels.is_empty());
    assert_eq!(b.levels.len(), a.levels.len());
    // The GPU path takes it: render3d's loader on WARP.
    let gpu = render3d::device::Gpu::new_warp().unwrap();
    render3d::textures::load_dds(&gpu, &raw).unwrap();
    // HDR: a half-float DX10 file with the same parse.
    let px = |v: f32| engine::image::Rgba32F {
        width: 2,
        height: 1,
        px: vec![[v, 0.5, 0.0, 1.0]; 2],
    };
    let hdr = read_dds(&uncompressed_dds(&[px(2.0)], true, false).unwrap()).unwrap();
    assert_eq!(hdr.format, DdsPixelFormat::Rgba16f);
    assert_eq!(&hdr.data[..2], &0x4000u16.to_le_bytes());
    let srgb = read_dds(&uncompressed_dds(&[px(1.0)], false, true).unwrap()).unwrap();
    assert_eq!(srgb.format, DdsPixelFormat::Rgba8 { srgb: true });
    assert_eq!(srgb.data[..4], [255, 128, 0, 255]);
}

/// Source is the export's input uncompressed: its texels match the Encoded (BCn) texels up to compression error,
/// for colour (sRGB-encoded, not linear light) and normal maps (signed vectors stored as v * 0.5 + 0.5).
#[test]
fn source_mode_texels_match_the_encoded_texels() {
    use engine::dds::read_dds;
    use engine::decode::decode_level_rgba;
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let session = m.session.as_ref().unwrap();
    let cancel = engine::api::CancelToken::default();
    let mut checked = 0;
    for item in m
        .items
        .iter()
        .filter(|i| i.job.is_some() && i.status == ItemStatus::Ready)
    {
        let src = source_of(item);
        let texels = |mode| {
            let f = read_dds(&encode(session, &src, 32, mode, &cancel).unwrap()).unwrap();
            let (w, h, r) = f.levels[0].clone();
            decode_level_rgba(f.format, w, h, &f.data[r]).unwrap()
        };
        let (enc, raw) = (texels(PreviewMode::Encoded), texels(PreviewMode::Source));
        assert_eq!(enc.len(), raw.len());
        let diff: f32 = enc
            .iter()
            .zip(&raw)
            .map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).abs()).sum::<f32>() / 3.0)
            .sum::<f32>()
            / enc.len() as f32;
        assert!(diff < 0.03, "{}: mean RGB difference {diff}", item.key);
        checked += 1;
    }
    assert!(checked >= 2, "a colour and a normal map at least");
}

#[test]
fn switching_mode_marks_members_stale_and_reencodes() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let (v, e) = rock(&m);
    let mut enc = Encoder::default();
    enc.sync(&m, member_slots(&m, &v, Some(&e)), Instant::now(), true);
    settle(&mut enc, &m);
    let old = match &enc.members[&SlotKind::Diffuse].state {
        EncState::Fresh(x) => x.clone(),
        s => panic!("{s:?}"),
    };
    enc.set_mode(PreviewMode::Source, Instant::now());
    assert_eq!(enc.mode(), PreviewMode::Source);
    match &enc.members[&SlotKind::Diffuse].state {
        EncState::Stale(Some(x)) => assert_eq!(x.id, old.id),
        s => panic!("{s:?}"),
    }
    settle(&mut enc, &m);
    let EncState::Fresh(new) = &enc.members[&SlotKind::Diffuse].state else {
        panic!()
    };
    assert_ne!(new.dds, old.dds);
    let f = engine::dds::read_dds(&new.dds).unwrap();
    assert!(matches!(
        f.format,
        engine::dds::DdsPixelFormat::Rgba8 { .. }
    ));
}

#[test]
fn a_completion_from_the_old_mode_is_rejected() {
    let (_d, m, mut enc, slots) = started();
    let t = Instant::now();
    enc.sync(&m, slots, t, true);
    enc.pump(m.session.as_ref(), t, false);
    let t1 = enc.token_of(SlotKind::Diffuse);
    assert_ne!(t1, 0);
    enc.set_mode(PreviewMode::Source, t);
    assert_eq!(enc.token_of(SlotKind::Diffuse), 0);
    enc.inject_as(SlotKind::Diffuse, t1, PreviewMode::Encoded, fake());
    assert!(!enc.poll());
    enc.pump(m.session.as_ref(), t, false);
    let t2 = enc.token_of(SlotKind::Diffuse);
    assert_ne!(t2, t1);
    // Same token, but produced under the other mode: rejected and scheduled again under Source.
    enc.inject_as(SlotKind::Diffuse, t2, PreviewMode::Encoded, fake());
    assert!(enc.poll());
    assert!(matches!(
        enc.members[&SlotKind::Diffuse].state,
        EncState::Stale(None)
    ));
    enc.pump(m.session.as_ref(), Instant::now(), false);
    let t3 = enc.token_of(SlotKind::Diffuse);
    enc.inject(SlotKind::Diffuse, t3, fake());
    assert!(enc.poll());
    assert!(matches!(
        enc.members[&SlotKind::Diffuse].state,
        EncState::Fresh(_)
    ));
}

#[test]
fn dds_inputs_ignore_the_mode() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("x.dds");
    std::fs::write(&p, b"DDS raw").unwrap();
    let m = pbr_opened(d.path());
    let session = m.session.as_ref().unwrap();
    let src = Source::Dds(p);
    let cancel = engine::api::CancelToken::default();
    for mode in [PreviewMode::Encoded, PreviewMode::Source] {
        assert_eq!(
            encode(session, &src, 32, mode, &cancel).unwrap(),
            b"DDS raw"
        );
    }
    let blocked = Source::Blocked("no");
    assert!(encode(session, &blocked, 32, PreviewMode::Source, &cancel).is_err());
}

// ---- Task 14 fix round 1 ----

#[test]
fn a_no_op_mode_change_keeps_members_fresh() {
    let (_d, m, mut enc, slots) = started();
    enc.hold_workers(false);
    enc.sync(&m, slots, Instant::now(), true);
    settle(&mut enc, &m);
    let t = enc.token_of(SlotKind::Diffuse);
    enc.set_mode(PreviewMode::Encoded, Instant::now());
    assert!(matches!(
        enc.members[&SlotKind::Diffuse].state,
        EncState::Fresh(_)
    ));
    assert_eq!(enc.token_of(SlotKind::Diffuse), t);
}

fn bsa_db(dir: &Path) -> PathBuf {
    use modscan::store::{OriginSpec, Store, KIND_BSA};
    let db = scan_db(dir, &[r"textures\landscape\rock01.dds"]);
    let mut s = Store::open(&db).unwrap();
    let bsa = s
        .upsert_origin(&OriginSpec {
            kind: KIND_BSA,
            name: "Skyrim - Textures0.bsa".into(),
            root: dir
                .join("Skyrim - Textures0.bsa")
                .to_string_lossy()
                .into_owned(),
            parent: None,
            priority: 0,
            derived_by: None,
            derived_state: None,
        })
        .unwrap();
    let pid = s.path_ids(&["textures/clutter/vanilla_m.dds"]).unwrap()[0];
    s.set_textures(&[(pid, (bsa, 1))].into_iter().collect())
        .unwrap();
    db
}

/// A scan that finishes with the set still selected: the mesh list and the texture lookups are read again.
#[test]
fn a_finished_scan_queries_the_meshes_and_textures_again() {
    const VANILLA: &str = r"textures\clutter\vanilla_m.dds";
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    // The path bsa_db writes to; there is no file yet.
    let mut s = SetPreview::from_settings(Some(dir.path().join("scan.db")));
    run(&mut s, &m);
    assert_eq!(s.candidates, Candidates::NoStore(NO_SCAN.into()), "premise");
    assert!(!s.exists(VANILLA), "premise: the miss is cached");
    let ids = shown_ids(&s);

    bsa_db(dir.path());
    m.scan_finished(true, false);
    run(&mut s, &m);
    let Candidates::Ready(list) = &s.candidates else {
        panic!("{:?}", s.candidates)
    };
    assert_eq!(list.len(), 1);
    assert!(s.exists(VANILLA), "the old miss is forgotten");
    assert_eq!(shown_ids(&s), ids, "a scan encodes nothing again");
}

#[test]
fn a_shape_keeping_a_bsa_only_slot_is_patched_not_skipped_with_the_panels_exists() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let mut s = SetPreview::from_settings(Some(bsa_db(dir.path())));
    run(&mut s, &m);
    let d = default_block();
    let e = entry_node(&rock(&m).1).to_value();
    let mut src = MaterialState::builtin_default();
    src.set_slot_raw(0, r"textures\landscape\rock01.dds");
    src.set_slot_raw(5, r"textures\clutter\vanilla_m.dds");
    let shapes = [(ShapeId(1), "Rock".into(), src)];
    let rows = simulate_shapes(
        &e,
        &d,
        r"meshes\landscape\rocks\rock01.nif",
        &shapes,
        &|p| s.exists(p),
    );
    assert!(
        matches!(rows[0].outcome, Outcome::Patched { .. }),
        "{:?}",
        rows[0]
    );
}

#[test]
fn a_store_error_never_reads_as_a_missing_texture() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let bad = dir.path().join("scan.db");
    std::fs::write(&bad, b"this is not a database, just text to break sqlite").unwrap();
    let mut s = SetPreview::from_settings(Some(bad));
    run(&mut s, &m);
    assert!(
        s.exists(r"textures\clutter\vanilla_m.dds"),
        "unknown must not mean missing"
    );
    run(&mut s, &m);
    assert!(
        s.notices.iter().any(|n| n.contains("scan database")),
        "{:?}",
        s.notices
    );
}

#[test]
fn an_unchanged_frame_within_the_throttle_does_no_work() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    let checks = s.checks;
    let content = s.v3.content().cloned();
    let t = Instant::now();
    s.shown = true;
    s.poll_at(&m, t);
    s.shown = true;
    s.poll_at(&m, t + THROTTLE / 2);
    assert!(s.checks <= checks + 1, "at most the first poll was due");
    let after = s.checks;
    s.shown = true;
    s.poll_at(&m, t + THROTTLE / 2 + Duration::from_millis(1));
    assert_eq!(s.checks, after);
    s.shown = true;
    s.poll_at(&m, t + THROTTLE * 3);
    assert_eq!(s.checks, after + 1);
    assert!(!s.busy());
    assert!(s.v3.content() == content.as_ref(), "no scene was rebuilt");
}

#[test]
fn stale_query_and_nif_results_are_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let db = scan_db(dir.path(), &[r"textures\landscape\rock01.dds"]);
    let mut s = SetPreview::from_settings(Some(db));
    s.shown = true;
    s.input = true;
    s.poll(&m);
    s.inject_stale(0, "stale boom");
    run(&mut s, &m);
    s.inject_stale(0, "stale boom");
    run(&mut s, &m);
    assert!(
        matches!(s.candidates, Candidates::Ready(_)),
        "{:?}",
        s.candidates
    );
    assert!(
        !s.notices.iter().any(|n| n.contains("stale boom")),
        "{:?}",
        s.notices
    );
}

#[test]
fn a_vanished_set_clears_the_scene_and_settles() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    assert!(s.v3.content().is_some());
    m.select_set("no/such/set");
    run(&mut s, &m);
    assert!(s.fp.is_none() && s.v3.content().is_none() && s.rows.is_empty());
    let checks = s.checks;
    let t = Instant::now();
    s.shown = true;
    s.poll_at(&m, t);
    s.shown = true;
    s.poll_at(&m, t + THROTTLE / 2);
    assert!(s.checks <= checks + 1, "no per-frame re-evaluation");
}

#[test]
fn only_le_meshes_say_why_the_sphere_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let db = scan_db_with(dir.path(), &[r"textures\landscape\rock01.dds"], true);
    let mut s = SetPreview::from_settings(Some(db));
    run(&mut s, &m);
    assert!(matches!(
        s.v3.content(),
        Some(Content::Builtin {
            shape: Builtin::Sphere,
            ..
        })
    ));
    assert!(s.notices.iter().any(|n| n == LE_ONLY), "{:?}", s.notices);
}

// ---- final review fixes ----

#[test]
fn a_hidden_panel_with_a_debounced_encode_goes_idle_and_encodes_when_shown_again() {
    let dir = tempfile::tempdir().unwrap();
    let m = pbr_opened(dir.path());
    let (v, e) = rock(&m);
    let key = v.key.clone();
    let mut m = m;
    m.select_set(&key);
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    let before = shown_ids(&s);
    // An edit marks a member Stale, due DEBOUNCE ahead; the user switches view before then.
    let mut slots = member_slots(&m, &v, Some(&e));
    edit(&mut slots);
    let now = Instant::now();
    s.enc.sync(&m, slots, now, false);
    assert!(s.enc.busy());
    s.poll_at(&m, now);
    assert!(!s.busy(), "hidden: a waiting encode is not work");
    s.poll_at(&m, now + DEBOUNCE * 2);
    assert!(!s.busy(), "and stays idle after the due time");
    assert!(matches!(
        s.enc.members[&SlotKind::Diffuse].state,
        EncState::Stale(_)
    ));
    run(&mut s, &m);
    assert!(
        matches!(s.enc.members[&SlotKind::Diffuse].state, EncState::Fresh(_)),
        "shown again: it encodes"
    );
    assert_ne!(shown_ids(&s), before);
}

fn builtin_key(s: &SetPreview) -> u64 {
    match s.v3.content() {
        Some(Content::Builtin { key, .. }) => *key,
        c => panic!("{c:?}"),
    }
}

fn poll_once(s: &mut SetPreview, m: &AppModel) {
    s.shown = true;
    s.input = true;
    s.poll(m);
}

#[test]
fn a_material_edit_naming_a_new_slot_path_pushes_the_scene_instead_of_set_material() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    let cmds = s.v3.attach_test_thread();
    s.v3.request_frame(64, 64);
    let id = cmds
        .try_iter()
        .find_map(|c| match c {
            sdc_gui::model::viewport3d::V3Cmd::LoadBuiltin { id, .. } => Some(id),
            _ => None,
        })
        .expect("a LoadBuiltin");
    s.v3.handle(sdc_gui::model::viewport3d::V3Reply::Loaded {
        id,
        report: render3d::LoadReport {
            shapes: 1,
            ..Default::default()
        },
        bounds: Some(([0.0; 3], 1.0)),
    });
    let sets = |cmds: &std::sync::mpsc::Receiver<_>| {
        cmds.try_iter()
            .filter(|c| matches!(c, sdc_gui::model::viewport3d::V3Cmd::SetMaterial { .. }))
            .count()
    };
    // Control: a plain parameter edit is a SetMaterial on the loaded content.
    let k0 = builtin_key(&s);
    m.set_json_value("landscape/rock01", "roughness_scale", Some(json!(0.25)));
    poll_once(&mut s, &m);
    assert_eq!(sets(&cmds), 1);
    assert_eq!(builtin_key(&s), k0, "no scene push");
    // A material edit whose simulation names a texture the worker does not hold (`emissive` writes `<prefix>_g.dds`):
    // a full push. The edit stays a material-only change, not a path change (`slotN` would reload).
    let key = rock(&m).0.key;
    let before = fingerprint(&m, &key).unwrap();
    m.set_json_value("landscape/rock01", "emissive", Some(json!(true)));
    let after = fingerprint(&m, &key).unwrap();
    assert_eq!(
        classify(Some(&before), &after, &default_block()),
        Delta {
            material: true,
            ..Default::default()
        }
    );
    poll_once(&mut s, &m);
    poll_once(&mut s, &m);
    assert_eq!(sets(&cmds), 0, "no SetMaterial for a path the worker lacks");
    assert_ne!(builtin_key(&s), k0, "the scene was pushed");
}

// ---- P1-B Task 8b: A/B variants in the encoder ----

fn started_ab() -> (tempfile::TempDir, AppModel, Encoder) {
    let (d, m, mut enc, slots) = started();
    let t = Instant::now();
    enc.sync(&m, slots, t, true);
    enc.pump(m.session.as_ref(), t, false);
    for k in enc.members.keys().copied().collect::<Vec<_>>() {
        let tok = enc.token_of(k);
        assert_ne!(tok, 0);
        enc.inject(k, tok, fake());
    }
    assert!(enc.poll());
    assert!(enc.settled());
    (d, m, enc)
}

fn kinds_of(e: &Encoder) -> Vec<SlotKind> {
    e.members.keys().copied().collect()
}

#[test]
fn the_first_flip_keeps_the_old_bytes_for_the_way_back_and_the_second_flip_is_free() {
    let (_d, m, mut enc) = started_ab();
    assert!(!enc.ab_active());
    let old: Vec<u64> = enc
        .members
        .values()
        .map(|x| x.state.shown().unwrap().id)
        .collect();
    let t = Instant::now();
    enc.set_mode(PreviewMode::Source, t);
    assert!(enc.ab_active());
    for k in kinds_of(&enc) {
        assert!(enc.has_alt(k), "the old Fresh bytes are the other copy");
        assert!(
            matches!(enc.members[&k].state, EncState::Stale(Some(_))),
            "as before the change"
        );
    }
    // The re-encode of the new mode as today.
    enc.pump(m.session.as_ref(), t, false);
    for k in kinds_of(&enc) {
        let tok = enc.token_of(k);
        assert_ne!(tok, 0);
        enc.inject(k, tok, fake());
    }
    assert!(enc.poll());
    for k in kinds_of(&enc) {
        assert!(matches!(enc.members[&k].state, EncState::Fresh(_)));
        assert_eq!(
            enc.alt_token_of(k),
            0,
            "nothing to encode: the other copy exists"
        );
    }
    // Back: no encode, the old bytes are on show again, and the Source bytes are the other copy.
    let shown_source: Vec<u64> = enc
        .members
        .values()
        .map(|x| x.state.shown().unwrap().id)
        .collect();
    enc.set_mode(PreviewMode::Encoded, t);
    enc.pump(m.session.as_ref(), t, false);
    let back: Vec<u64> = enc
        .members
        .values()
        .map(|x| x.state.shown().unwrap().id)
        .collect();
    assert_eq!(back, old);
    for k in kinds_of(&enc) {
        assert_eq!(
            enc.token_of(k),
            0,
            "a flip with both variants starts no encode"
        );
        assert_eq!(enc.alt_token_of(k), 0);
        assert!(enc.has_alt(k));
        assert!(matches!(enc.members[&k].state, EncState::Fresh(_)));
    }
    enc.set_mode(PreviewMode::Source, t);
    let again: Vec<u64> = enc
        .members
        .values()
        .map(|x| x.state.shown().unwrap().id)
        .collect();
    assert_eq!(again, shown_source);
}

#[test]
fn editing_all_members_drops_both_variants_and_the_other_one_encodes_after_the_shown_one_is_fresh()
{
    let (_d, m, mut enc) = started_ab();
    let t = Instant::now();
    enc.set_mode(PreviewMode::Source, t); // A/B in use; Encoded kept as the other copy
    edit_all(&mut enc, &m, t);
    for k in kinds_of(&enc) {
        assert!(!enc.has_alt(k), "the other copy predates the edit");
        assert_eq!(enc.alt_token_of(k), 0);
    }
    enc.pump(m.session.as_ref(), t, false);
    for k in kinds_of(&enc) {
        let tok = enc.token_of(k);
        assert_ne!(tok, 0);
        assert_eq!(enc.alt_token_of(k), 0, "the shown mode first");
        enc.inject(k, tok, fake());
    }
    assert!(enc.poll());
    enc.pump(m.session.as_ref(), t, false);
    for k in kinds_of(&enc) {
        assert_ne!(enc.alt_token_of(k), 0, "now the inactive mode encodes");
    }
    // Its result becomes the other copy; the shown bytes do not move and nothing is reported as changed.
    let shown: Vec<u64> = enc
        .members
        .values()
        .map(|x| x.state.shown().unwrap().id)
        .collect();
    for k in kinds_of(&enc) {
        let at = enc.alt_token_of(k);
        enc.inject_as(k, at, PreviewMode::Encoded, fake());
    }
    assert!(
        !enc.poll(),
        "an inactive copy is not a change of what is on show"
    );
    for k in kinds_of(&enc) {
        assert!(enc.has_alt(k));
        assert_eq!(enc.alt_token_of(k), 0);
    }
    assert_eq!(
        enc.members
            .values()
            .map(|x| x.state.shown().unwrap().id)
            .collect::<Vec<_>>(),
        shown
    );
    // A late result of the superseded other-mode encode never lands.
    let k = kinds_of(&enc)[0];
    enc.inject_as(k, 1, PreviewMode::Encoded, fake());
    assert!(!enc.poll());
}

#[test]
fn a_source_change_clears_the_other_variant_and_nothing_encodes_before_the_first_flip() {
    let (_d, m, mut enc, mut slots) = started();
    let t = Instant::now();
    enc.sync(&m, slots.clone(), t, true);
    enc.pump(m.session.as_ref(), t, false);
    for k in kinds_of(&enc) {
        let tok = enc.token_of(k);
        enc.inject(k, tok, fake());
    }
    assert!(enc.poll());
    enc.pump(m.session.as_ref(), t, false);
    for k in kinds_of(&enc) {
        assert_eq!(enc.alt_token_of(k), 0, "A/B is not in use: no doubled CPU");
    }
    enc.set_mode(PreviewMode::Source, t);
    assert!(kinds_of(&enc).iter().all(|k| enc.has_alt(*k)));
    edit(&mut slots);
    enc.sync(&m, slots, t, true);
    let diffuse = SlotKind::Diffuse;
    assert!(
        !enc.has_alt(diffuse),
        "the edited member's other copy is gone"
    );
    assert_eq!(enc.alt_token_of(diffuse), 0);
}

#[test]
fn a_flip_before_the_other_variant_exists_re_encodes_as_before() {
    let (_d, m, mut enc, slots) = started();
    let t = Instant::now();
    enc.sync(&m, slots, t, true);
    enc.pump(m.session.as_ref(), t, false);
    let t1 = enc.token_of(SlotKind::Diffuse); // still encoding the first mode
    enc.set_mode(PreviewMode::Source, t);
    assert!(!enc.has_alt(SlotKind::Diffuse), "nothing Fresh to keep");
    assert_eq!(
        enc.token_of(SlotKind::Diffuse),
        0,
        "the old encode is cancelled"
    );
    enc.pump(m.session.as_ref(), t, false);
    let t2 = enc.token_of(SlotKind::Diffuse);
    assert_ne!(t2, 0);
    assert_ne!(t2, t1);
}

// ---- P1-B Task 8c: swaps instead of scene pushes ----

use render3d::Variant;
use sdc_gui::model::viewport3d::{V3Cmd, V3Reply};

struct Live {
    _d: tempfile::TempDir,
    m: AppModel,
    s: SetPreview,
    cmds: std::sync::mpsc::Receiver<V3Cmd>,
}

fn kinds(s: &SetPreview) -> Vec<SlotKind> {
    s.enc.members.keys().copied().collect()
}

fn edit_all(enc: &mut Encoder, m: &AppModel, now: Instant) {
    let slots = enc
        .members
        .values()
        .map(|x| {
            let mut slot = x.slot.clone();
            slot.sig.push_str(":edited");
            slot
        })
        .collect();
    enc.sync(m, slots, now, true);
}

/// The workers are held: the test finishes every member's pending encode with a fake DDS.
fn finish(s: &mut SetPreview) {
    for k in kinds(s) {
        let t = s.enc.token_of(k);
        assert_ne!(t, 0, "{k:?} has an encode to finish");
        s.enc.inject(k, t, fake());
    }
}

/// A set preview on the built-in sphere, scene pushed, load sent and answered; encodes held.
fn live() -> Live {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let mut s = SetPreview::from_settings(None);
    s.enc.hold_workers(true);
    poll_once(&mut s, &m); // the pump hands every member a held encode
    let cmds = s.v3.attach_test_thread();
    finish(&mut s);
    poll_once(&mut s, &m); // Fresh → the scene is pushed
    s.v3.request_frame(64, 64);
    let id = cmds
        .try_iter()
        .find_map(|c| match c {
            V3Cmd::LoadBuiltin { id, .. } => Some(id),
            _ => None,
        })
        .expect("a LoadBuiltin");
    s.v3.handle(V3Reply::Loaded {
        id,
        report: render3d::LoadReport {
            shapes: 1,
            ..Default::default()
        },
        bounds: Some(([0.0; 3], 1.0)),
    });
    Live {
        _d: dir,
        m,
        s,
        cmds,
    }
}

fn drain(t: &Live) -> Vec<V3Cmd> {
    t.cmds.try_iter().collect()
}

fn n_paths(s: &SetPreview) -> usize {
    s.enc
        .members
        .values()
        .flat_map(|m| m.slot.paths.iter())
        .collect::<std::collections::HashSet<_>>()
        .len()
}

fn count(c: &[V3Cmd], f: impl Fn(&V3Cmd) -> bool) -> usize {
    c.iter().filter(|x| f(x)).count()
}

fn swaps(c: &[V3Cmd], v: Variant) -> usize {
    count(
        c,
        |x| matches!(x, V3Cmd::SwapTexture { variant, bytes, .. } if *variant == v && !bytes.is_empty()),
    )
}

fn drops(c: &[V3Cmd], v: Variant) -> usize {
    count(
        c,
        |x| matches!(x, V3Cmd::SwapTexture { variant, bytes, .. } if *variant == v && bytes.is_empty()),
    )
}

fn flips(c: &[V3Cmd], v: Variant) -> usize {
    count(
        c,
        |x| matches!(x, V3Cmd::SetTextureVariant { variant, .. } if *variant == v),
    )
}

fn loads(c: &[V3Cmd]) -> usize {
    count(c, |x| {
        matches!(
            x,
            V3Cmd::Load { .. } | V3Cmd::LoadParsed { .. } | V3Cmd::LoadBuiltin { .. }
        )
    })
}

#[test]
fn an_encode_completion_on_loaded_content_swaps_the_texture_and_pushes_no_scene() {
    let mut t = live();
    drain(&t);
    let key0 = builtin_key(&t.s);
    edit_all(&mut t.s.enc, &t.m, Instant::now());
    poll_once(&mut t.s, &t.m);
    assert!(
        drain(&t).is_empty(),
        "nothing to send while the encodes run"
    );
    finish(&mut t.s);
    poll_once(&mut t.s, &t.m);
    let c = drain(&t);
    assert_eq!(swaps(&c, Variant::Encoded), n_paths(&t.s));
    assert_eq!(loads(&c), 0, "no scene push");
    assert_eq!(flips(&c, Variant::Encoded), 0, "already the shown variant");
    assert_eq!(builtin_key(&t.s), key0);
    // Nothing changed since: nothing is sent again.
    poll_once(&mut t.s, &t.m);
    assert!(drain(&t).is_empty());
}

fn diffuse_item(s: &SetPreview) -> String {
    s.enc.members[&SlotKind::Diffuse].slot.item.clone()
}

/// Item 14: a member edit seen through the fingerprint (as the user makes it) re-encodes that member and swaps its
/// texture in; the loaded scene stays.
#[test]
fn a_member_format_edit_swaps_its_texture_and_pushes_no_scene() {
    use engine::config::{ColorTag, Format};
    let mut t = live();
    drain(&t);
    let key0 = builtin_key(&t.s);
    let item = diffuse_item(&t.s);
    let now_f =
        t.m.item(&item)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .format;
    let f = if now_f == Format::Bc7 {
        Format::Bc1
    } else {
        Format::Bc7
    };
    t.m.set_format(&item, f, ColorTag::Srgb);
    assert!(t.m.wait_idle(Duration::from_secs(60)));
    let now = Instant::now();
    t.s.shown = true;
    t.s.input = true;
    t.s.poll_at(&t.m, now); // the edit: Diffuse goes stale, due after the debounce
    assert!(
        matches!(
            t.s.enc.members[&SlotKind::Diffuse].state,
            EncState::Stale(Some(_))
        ),
        "{:?}",
        t.s.enc.members[&SlotKind::Diffuse].state
    );
    t.s.shown = true;
    t.s.poll_at(&t.m, now + DEBOUNCE);
    let tok = t.s.enc.token_of(SlotKind::Diffuse);
    assert_ne!(tok, 0, "the edited member encodes");
    t.s.enc.inject(SlotKind::Diffuse, tok, fake());
    t.s.shown = true;
    t.s.poll_at(&t.m, now + DEBOUNCE);
    t.s.shown = true;
    t.s.poll_at(&t.m, now + DEBOUNCE);
    t.s.v3.request_frame(64, 64); // a pushed scene's load goes out with the next frame request
    let c = drain(&t);
    assert_eq!(loads(&c), 0, "no scene push");
    assert!(
        swaps(&c, Variant::Encoded) > 0,
        "the new encode is swapped in"
    );
    assert_eq!(builtin_key(&t.s), key0);
}

/// Item 14 (Review Focus 3): a member that becomes Blocked has no bytes to swap; the scene is pushed so the game's
/// copy of its texture comes back.
#[test]
fn an_edit_that_blocks_a_member_pushes_the_scene() {
    let mut t = live();
    drain(&t);
    let item = diffuse_item(&t.s);
    t.m.items.iter_mut().find(|i| i.key == item).unwrap().status = ItemStatus::Error(vec![]);
    t.m.invalidate_views();
    poll_once(&mut t.s, &t.m);
    assert!(matches!(
        t.s.enc.members[&SlotKind::Diffuse].state,
        EncState::Blocked(_)
    ));
    poll_once(&mut t.s, &t.m);
    t.s.v3.request_frame(64, 64);
    assert!(loads(&drain(&t)) >= 1, "the scene was pushed");
}

/// Note HS5: a member that stops being Blocked pushes the scene too, so pgpsim re-simulates the rows.
#[test]
fn a_member_that_stops_being_blocked_pushes_the_scene_and_clears_the_skip() {
    let mut t = live();
    drain(&t);
    assert!(
        matches!(t.s.rows[0].outcome, Outcome::Patched { .. }),
        "{:?}",
        t.s.rows[0].outcome
    );
    let item = diffuse_item(&t.s);
    let old =
        t.m.items
            .iter()
            .find(|i| i.key == item)
            .unwrap()
            .status
            .clone();
    t.m.items.iter_mut().find(|i| i.key == item).unwrap().status = ItemStatus::Error(vec![]);
    t.m.invalidate_views();
    poll_once(&mut t.s, &t.m);
    assert!(matches!(
        t.s.enc.members[&SlotKind::Diffuse].state,
        EncState::Blocked(_)
    ));
    poll_once(&mut t.s, &t.m);
    t.s.v3.request_frame(64, 64);
    assert!(
        t.s.rows[0].text().contains("will be skipped"),
        "{}",
        t.s.rows[0].text()
    );
    drain(&t);
    t.m.items.iter_mut().find(|i| i.key == item).unwrap().status = old;
    t.m.invalidate_views();
    let now = Instant::now();
    t.s.shown = true;
    t.s.input = true;
    t.s.poll_at(&t.m, now);
    assert!(
        matches!(
            t.s.enc.members[&SlotKind::Diffuse].state,
            EncState::Stale(None)
        ),
        "{:?}",
        t.s.enc.members[&SlotKind::Diffuse].state
    );
    t.s.shown = true;
    t.s.poll_at(&t.m, now + DEBOUNCE);
    let tok = t.s.enc.token_of(SlotKind::Diffuse);
    assert_ne!(tok, 0, "the member encodes again");
    t.s.enc.inject(SlotKind::Diffuse, tok, fake());
    t.s.shown = true;
    t.s.poll_at(&t.m, now + DEBOUNCE);
    t.s.shown = true;
    t.s.poll_at(&t.m, now + DEBOUNCE);
    t.s.v3.request_frame(64, 64);
    let c = drain(&t);
    assert!(
        matches!(t.s.rows[0].outcome, Outcome::Patched { .. }),
        "{:?}",
        t.s.rows[0].outcome
    );
    assert!(
        !t.s.rows[0].text().contains("will be skipped"),
        "{}",
        t.s.rows[0].text()
    );
    assert!(loads(&c) >= 1, "the scene was pushed");
}

#[test]
fn a_failed_encode_still_pushes_the_scene_so_the_games_texture_comes_back() {
    let mut t = live();
    drain(&t);
    let key0 = builtin_key(&t.s);
    edit_all(&mut t.s.enc, &t.m, Instant::now());
    poll_once(&mut t.s, &t.m);
    for k in kinds(&t.s) {
        let tok = t.s.enc.token_of(k);
        t.s.enc.inject(k, tok, Err("boom".into()));
    }
    poll_once(&mut t.s, &t.m);
    poll_once(&mut t.s, &t.m);
    assert_ne!(builtin_key(&t.s), key0, "the scene was pushed");
}

#[test]
fn flipping_the_mode_with_both_variants_sends_only_a_variant_flip_and_starts_no_encode() {
    let mut t = live();
    drain(&t);
    let n = n_paths(&t.s);
    // First flip: today's re-encode of the new mode; the old bytes are kept as the other copy.
    t.s.set_mode(PreviewMode::Source);
    assert!(t.s.enc.ab_active());
    assert!(drain(&t).is_empty(), "nothing Fresh to send yet");
    poll_once(&mut t.s, &t.m);
    finish(&mut t.s);
    poll_once(&mut t.s, &t.m);
    let c = drain(&t);
    assert_eq!(swaps(&c, Variant::Source), n);
    assert_eq!(flips(&c, Variant::Source), n, "then show it");
    assert_eq!(
        swaps(&c, Variant::Encoded),
        0,
        "the renderer already holds the Encoded copy"
    );
    assert_eq!(loads(&c), 0);
    // Second flip: both variants exist.
    t.s.set_mode(PreviewMode::Encoded);
    let c = drain(&t);
    assert_eq!(c.len(), n, "only the flips");
    assert_eq!(flips(&c, Variant::Encoded), n);
    poll_once(&mut t.s, &t.m);
    assert!(drain(&t).is_empty());
    for k in kinds(&t.s) {
        assert_eq!(t.s.enc.token_of(k), 0, "no encode started");
        assert_eq!(t.s.enc.alt_token_of(k), 0);
    }
}

#[test]
fn a_source_change_voids_both_variants_and_the_inactive_one_follows_the_active() {
    let mut t = live();
    t.s.set_mode(PreviewMode::Source);
    poll_once(&mut t.s, &t.m);
    finish(&mut t.s);
    poll_once(&mut t.s, &t.m);
    drain(&t);
    let n = n_paths(&t.s);
    edit_all(&mut t.s.enc, &t.m, Instant::now()); // a settings change as the encoder sees it
    for k in kinds(&t.s) {
        assert!(!t.s.enc.has_alt(k));
    }
    poll_once(&mut t.s, &t.m); // the renderer's stale Encoded copy is dropped
    let c = drain(&t);
    assert_eq!(drops(&c, Variant::Encoded), n);
    finish(&mut t.s); // the shown (Source) mode
    poll_once(&mut t.s, &t.m);
    let c = drain(&t);
    assert_eq!(swaps(&c, Variant::Source), n);
    for k in kinds(&t.s) {
        assert_ne!(t.s.enc.alt_token_of(k), 0, "the inactive mode encodes now");
    }
    for k in kinds(&t.s) {
        let at = t.s.enc.alt_token_of(k);
        t.s.enc.inject_as(k, at, PreviewMode::Encoded, fake());
    }
    poll_once(&mut t.s, &t.m);
    let c = drain(&t);
    assert_eq!(
        swaps(&c, Variant::Encoded),
        n,
        "stored beside the shown one"
    );
    assert_eq!(flips(&c, Variant::Encoded), 0, "not shown");
    assert_eq!(loads(&c), 0);
}

#[test]
fn a_flip_before_the_other_variant_exists_falls_back_to_the_re_encode() {
    let mut t = live();
    drain(&t);
    edit_all(&mut t.s.enc, &t.m, Instant::now()); // everything stale: no Fresh bytes to keep
    t.s.set_mode(PreviewMode::Source);
    poll_once(&mut t.s, &t.m);
    for k in kinds(&t.s) {
        assert_ne!(t.s.enc.token_of(k), 0, "encoded as before the A/B");
        assert!(!t.s.enc.has_alt(k));
    }
    assert!(drain(&t)
        .iter()
        .all(|c| !matches!(c, V3Cmd::SetTextureVariant { .. })));
}

#[test]
fn members_sharing_a_path_with_one_other_copy_do_not_swap_and_drop_every_frame() {
    let mut t = live();
    let ks = kinds(&t.s);
    let shared = t.s.enc.members[&ks[0]].slot.paths.clone();
    t.s.enc.members.get_mut(&ks[1]).unwrap().slot.paths = shared;
    edit_all(&mut t.s.enc, &t.m, Instant::now()); // no other copies anywhere
    t.s.set_mode(PreviewMode::Source);
    poll_once(&mut t.s, &t.m);
    finish(&mut t.s);
    poll_once(&mut t.s, &t.m);
    poll_once(&mut t.s, &t.m); // the other-mode encodes are started
    let at = t.s.enc.alt_token_of(ks[0]);
    assert_ne!(at, 0);
    t.s.enc.inject_as(ks[0], at, PreviewMode::Encoded, fake());
    for _ in 0..3 {
        poll_once(&mut t.s, &t.m);
    }
    drain(&t);
    for _ in 0..5 {
        poll_once(&mut t.s, &t.m);
    }
    let c = drain(&t);
    assert!(
        c.is_empty(),
        "nothing changed: no swap or drop is sent again ({} cmds)",
        c.len()
    );
}

#[test]
fn the_set_preview_tags_its_viewport() {
    assert_eq!(SetPreview::from_settings(None).v3.panel, "set_preview");
}

/// Note AO9 (owner, 2026-10-15): the Mesh list puts loose meshes before BSA ones, and ground models (`gnd` in the
/// name, a stem ending `_go`) and `1stperson` meshes last; within a tier the query's order stays. Auto takes the first.
#[test]
fn mesh_candidates_prefer_loose_then_leave_ground_and_first_person_last() {
    let c = |id: i64, nif: &str| Candidate {
        load_copy_id: id,
        copy_id: id,
        nif_path: nif.into(),
        origin: "m".into(),
        le_mesh: false,
        derived: false,
        shapes: vec![(0, None)],
    };
    let mut list = vec![
        c(1, r"meshes\armor\bootsgnd.nif"),
        c(2, r"meshes\armor\1stpersonboots.nif"),
        c(3, r"meshes\armor\boots_1.nif"),
        c(4, r"meshes\armor\ct77vampirethighboots_go.nif"),
        c(5, r"meshes\armor\dragonboots.nif"),
        c(6, r"meshes\armor\boots_0.nif"),
        c(7, r"meshes\armor\gone_1.nif"),
    ];
    // 3 and 7 come from a BSA.
    order_candidates(&mut list, |c| {
        c.load_copy_id == 3 || c.load_copy_id == 7 || c.load_copy_id == 2
    });
    let ids: Vec<i64> = list.iter().map(|c| c.load_copy_id).collect();
    // loose normal (5 "dragon" is no ground model, 6), bsa normal (3, 7 "gone" is not `_go`), loose ground/1st (1, 4),
    // bsa ground/1st (2).
    assert_eq!(ids, vec![5, 6, 3, 7, 1, 4, 2]);
    // Auto draws the first usable one: a loose, non-ground mesh.
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    s.candidates = Candidates::Ready(list);
    assert_eq!(s.choice(), MeshChoice::Auto);
    assert!(matches!(s.pick(), Pick::Nif(c) if c.load_copy_id == 5));
    assert!(is_ground_or_first_person(r"meshes\a\Boots_GO.NIF"));
    assert!(!is_ground_or_first_person(r"meshes\a\dragon.nif"));
    assert!(!is_ground_or_first_person(r"meshes\a\gone.nif"));
}

/// Review fix: `gnd` and `_go` are whole tokens (or the stem's end), not any substring.
#[test]
fn ground_models_are_whole_tokens() {
    for (p, ground) in [
        (r"meshes\a\bootsgnd.nif", true),
        (r"meshes\a\boots_gnd.nif", true),
        (r"meshes\a\gnd_boots.nif", true),
        (r"meshes\a\boots-gnd-1.nif", true),
        (r"meshes\a\boots gnd.nif", true),
        (r"meshes\a\boots2gnd3.nif", true),
        (r"meshes\a\boots_go.nif", true),
        (r"meshes\a\1stpersonboots.nif", true),
        (r"meshes\a\signdoor.nif", false),
        (r"meshes\a\designdetail.nif", false),
        (r"meshes\a\dragon.nif", false),
        (r"meshes\a\gone_1.nif", false),
        (r"meshes\a\boots_gone.nif", false),
    ] {
        assert_eq!(is_ground_or_first_person(p), ground, "{p}");
    }
}

/// Design §7 (ruling R1): a texture-set block locks the plane; tiling multiplies the pgpsim `uv_scale` (2 at 2x = 4).
#[test]
fn a_texture_set_block_locks_the_plane_and_tiling_multiplies_after_pgpsim() {
    use sdc_gui::model::cs_pbr::Kind;
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    m.set_json_value("landscape/rock01", "uv_scale", Some(json!(2.0)));
    m.add_cs_block("landscape/rock01", Kind::Txst);
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    let uv = |s: &SetPreview| match s.v3.content() {
        Some(Content::Builtin {
            shape: Builtin::Plane,
            material,
            ..
        }) => material.params.uv_scale,
        c => panic!("{c:?}"),
    };
    assert_eq!(uv(&s), [2.0, 2.0]);
    s.choose(MeshChoice::Builtin(Builtin::Cube));
    run(&mut s, &m);
    assert_eq!(uv(&s), [2.0, 2.0], "the plane stays");
    s.set_tiling(2.2);
    assert_eq!(s.tiling, 2.0, "steps of 0.5");
    assert_eq!(s.rows[0].material.params.uv_scale, [4.0, 4.0]);
    run(&mut s, &m);
    assert_eq!(uv(&s), [4.0, 4.0]);
}

fn rock_named(m: &AppModel, id: &str) -> (SetView, EntryInput) {
    json_entries(m)
        .into_iter()
        .find(|(v, _)| v.id == id)
        .unwrap_or_else(|| panic!("no PGPatcher entry for {id}"))
}

/// The JSON entry of set `id`, as the export writes it.
fn entry_of(m: &AppModel, id: &str) -> (SetView, serde_json::Value) {
    let (v, e) = rock_named(m, id);
    (v, sdc_gui::pgp::writer::entry_node(&e).to_value())
}

fn idle_for(m: &mut AppModel) {
    assert!(
        m.wait_idle(Duration::from_secs(120)),
        "planning did not finish"
    );
}

/// The owner's `teeth_albedo2.png` named `textures/arch/mouth/teeth_02` kept `match_diffuse = arch\mouth\teeth_albedo2`,
/// which no mesh uses: the match key follows the name the albedo is read as (its `[inputs]` alias), not its file
/// name on disk, so the meshes that use the input name are found and patched.
#[test]
fn an_input_name_moves_the_match_key_and_the_meshes_follow() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    m.set_input_name("landscape/rock01", "textures/landscape/rock02")
        .unwrap();
    idle_for(&mut m);
    let (v, e) = entry_of(&m, "landscape/rock02");
    assert_eq!(
        e["match1"],
        serde_json::json!(r"landscape\rock02.dds"),
        "{e}"
    );
    // The outputs under `textures\pbr\` move with the match key, as the alias moves every other output (AA1).
    let (_, input) = rock_named(&m, "landscape/rock02");
    let slots = member_slots(&m, &v, Some(&input));
    assert_eq!(
        slots
            .iter()
            .find(|s| s.kind == SlotKind::Diffuse)
            .map(|s| s.paths.clone()),
        Some(vec!["textures/pbr/landscape/rock02.dds".to_string()])
    );
    m.select_set(&v.key);
    let db = scan_db(dir.path(), &[r"textures\landscape\rock02.dds"]);
    let mut s = SetPreview::from_settings(Some(db));
    run(&mut s, &m);
    let Candidates::Ready(list) = &s.candidates else {
        panic!("{:?}", s.candidates)
    };
    assert_eq!(list.len(), 1, "the mesh that uses the input name");
}

/// A renamed input-named set matches the input name exactly in `match1` (IZ1).
#[test]
fn a_rename_of_an_input_named_set_matches_the_input_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    m.set_input_name("landscape/rock01", "textures/landscape/rock02")
        .unwrap();
    idle_for(&mut m);
    m.set_json_value(
        "landscape/rock02",
        "rename",
        Some(serde_json::json!("boulder")),
    );
    idle_for(&mut m);
    let (_, e) = entry_of(&m, "landscape/rock02");
    assert_eq!(
        e["match1"],
        serde_json::json!(r"landscape\rock02.dds"),
        "{e}"
    );
    assert!(
        e.get("rename").is_none() && e.get("match_diffuse").is_none(),
        "{e}"
    );
}

/// A renamed set keeps its id when its albedo gets an input name, so no key of the views changes: the view must
/// still be rebuilt for the new match key.
#[test]
fn an_input_name_on_a_renamed_set_moves_its_match_key() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    m.rename_set("landscape/rock01", "landscape/boulder")
        .unwrap();
    idle_for(&mut m);
    let _ = sdc_gui::model::sets::views(&m);
    m.set_input_name("landscape/boulder", "textures/landscape/rock02")
        .unwrap();
    idle_for(&mut m);
    let (_, e) = entry_of(&m, "landscape/boulder");
    assert_eq!(
        e["match1"],
        serde_json::json!(r"landscape\rock02.dds"),
        "{e}"
    );
}

/// A created set keeps its id under any input name and no item key changes, so only `sets::view_reads` (the diffuse's
/// game path) tells the fast re-plan that its view, and its match key, changed (Note JH2).
#[test]
fn an_input_name_in_a_created_set_rebuilds_its_view() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    let id = m.drop_new_set("landscape/rock01.png").unwrap();
    idle_for(&mut m);
    let (_, e) = entry_of(&m, &id);
    assert_eq!(
        e["match1"],
        serde_json::json!(r"landscape\rock01.dds"),
        "{e}"
    );
    m.set_input_name(&id, "textures/landscape/rock02").unwrap();
    idle_for(&mut m);
    let (_, e) = entry_of(&m, &id);
    assert_eq!(
        e["match1"],
        serde_json::json!(r"landscape\rock02.dds"),
        "{e}"
    );
}

/// JH1: an alias the engine refuses (another extension, IN-ALIAS-INVALID) leaves the file planned under its real
/// name, so the match key keeps the name on disk.
#[test]
fn a_refused_alias_leaves_the_match_key_on_the_file_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(dir.path());
    m.edit_docs("t", None, true, |p, _| {
        p.set_read_as("landscape/rock01.png", Some("landscape/rock02.tga"))
    });
    idle_for(&mut m);
    // Save and open the folder again, so the views are built fresh from the saved alias.
    m.save().unwrap();
    let root = m.root.clone().expect("an opened folder");
    m.open_folder(root);
    idle_for(&mut m);
    assert_eq!(
        m.read_as_of("landscape/rock01.png").as_deref(),
        Some("landscape/rock02.tga")
    );
    let (_, e) = entry_of(&m, "landscape/rock01");
    assert_eq!(
        e["match1"],
        serde_json::json!(r"landscape\rock01.dds"),
        "{e}"
    );
}

// ---- Note TU1: a plain stand-in for a shader that rebuilds blue needs a fallback ----

/// The normal the pushed built-in scene serves: its memory id and every texel of every mip.
fn served_normal(s: &SetPreview) -> (u64, Vec<[u8; 4]>) {
    let Some(Content::Builtin {
        material, textures, ..
    }) = s.v3.content()
    else {
        panic!("{:?}", s.v3.content())
    };
    let path = &material.slots[1].norm;
    let Some(FileSource::Memory { id, bytes }) = textures.get(path) else {
        panic!("{path}: {:?}", textures.get(path))
    };
    (*id, texels(bytes))
}

fn texels(dds: &[u8]) -> Vec<[u8; 4]> {
    let f = engine::dds::read_dds(dds).unwrap();
    assert!(f.levels.len() > 2, "a whole mip chain");
    let px = f.levels.iter().flat_map(|(w, h, r)| {
        engine::decode::decode_level_rgba(f.format, *w, *h, &f.data[r.clone()]).unwrap()
    });
    px.map(|p| p.map(|c| (c * 255.0).round() as u8)).collect()
}

/// The stored normals of `tilted_pair`. The wall's is (0.6, 0.4): z = sqrt(1 - 0.36 - 0.16) = 0.693, stored as
/// 0.5 + 0.5 * 0.693 = 0.846, code 216. The leaf's is (0, 0.8): z = 0.6, code 204.
const WALL: [u8; 4] = [204, 179, 216, 255];
const LEAF: [u8; 4] = [128, 230, 204, 255];

fn near(got: &[[u8; 4]], want: [u8; 4]) -> bool {
    got.iter()
        .all(|p| p.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3))
}

/// `no_albedo_pair` with the normals tilted (`WALL`, `LEAF`) and written as `format`.
fn tilted_pair(dir: &Path, format: engine::config::Format) -> AppModel {
    let mut m = no_albedo_pair(dir);
    for (n, [r, g, b, _]) in [("wall_n.png", WALL), ("leaf_n.png", LEAF)] {
        image::RgbImage::from_pixel(64, 64, image::Rgb([r, g, b]))
            .save(dir.join("textures/arch").join(n))
            .unwrap();
        m.set_format(
            &format!("arch/{n}"),
            format,
            engine::config::ColorTag::Unorm,
        );
    }
    m.replan();
    idle_for(&mut m);
    m
}

fn select(m: &mut AppModel, id: &str) {
    m.select_target(sdc_gui::model::SetTarget::Id(id.into()));
}

/// A failed PGPatcher run leaves the built-in plain. Match the normal itself so the patched
/// and unpatched materials both name the same texture.
fn wall_by_normal(dir: &Path, format: engine::config::Format) -> AppModel {
    let mut m = tilted_pair(dir, format);
    m.set_json_values(
        "arch/wall",
        vec![
            ("match1".into(), Some(json!(""))),
            ("match2".into(), Some(json!(r"pbr\arch\wall_n"))),
        ],
    );
    idle_for(&mut m);
    select(&mut m, "arch/wall");
    m
}

#[test]
fn a_plain_stand_in_reuses_source_encoded_on_a_patched_shape() {
    let d = tempfile::tempdir().unwrap();
    let m = wall_by_normal(d.path(), engine::config::Format::Bc5);
    let mut s = SetPreview::from_settings(None);
    s.set_crashes(vec!["bad JSON".into()]);
    let cmds = s.v3.attach_test_thread();
    let mut t = Live { _d: d, m, s, cmds };
    poll_once(&mut t.s, &t.m);
    let path = t.s.enc.members[&SlotKind::Normal].slot.paths[0].clone();
    let mut drawn = Drawn::default();
    settled(&mut t, &path, &mut drawn);
    assert!(!t.s.rows[0].material.is_pbr());
    assert!(near(&served_normal(&t.s).1, WALL));

    t.s.set_crashes(vec![]);
    settled(&mut t, &path, &mut drawn);
    assert!(t.s.rows[0].material.is_pbr());
    t.s.set_mode(PreviewMode::Source);
    settled(&mut t, &path, &mut drawn);
    let source = |d: &Drawn| texels(d.held[Variant::Source as usize].as_ref().unwrap());
    assert_eq!(source(&drawn)[0][2], 0);
    t.s.set_mode(PreviewMode::Encoded);
    settled(&mut t, &path, &mut drawn);

    t.s.set_crashes(vec!["bad JSON".into()]);
    settled(&mut t, &path, &mut drawn);
    assert!(!t.s.rows[0].material.is_pbr());
    t.s.set_mode(PreviewMode::Source);
    assert!(t.s.enc.settled());
    settled(&mut t, &path, &mut drawn);
    assert_eq!(drawn.active, Variant::Source);
    let px = source(&drawn);
    assert!(near(&px, WALL), "Source on the plain shape: {:?}", px[0]);
}

#[test]
fn a_plain_stand_in_can_replace_a_patched_shape_during_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = wall_by_normal(d.path(), engine::config::Format::Rg8);
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    assert!(s.rows[0].material.is_pbr());
    let old = builtin_key(&s);
    m.export.running = Some(Default::default());
    s.set_crashes(vec!["bad JSON".into()]);
    poll_once(&mut s, &m);
    assert!(s.enc.paused);
    assert_ne!(builtin_key(&s), old, "still showing the patched shape");
    assert!(!s.rows[0].material.is_pbr());
    assert!(s.enc.settled());
    assert!(near(&served_normal(&s).1, WALL));
}

#[test]
fn only_plain_stand_ins_for_two_channel_sets_need_blue_supplied() {
    use engine::config::Format;
    use engine::shader::Shader;
    let mut wrong = vec![];
    for format in [Format::Bc5, Format::Rg8] {
        for case in ["own", "borrowed", "linked", "linked twice", "advanced skin"] {
            let d = tempfile::tempdir().unwrap();
            let mut m = tilted_pair(d.path(), format);
            let item = match case {
                "borrowed" => {
                    m.edit_docs("t", None, true, |_, s| {
                        s.set_borrow("arch/wall", 2, Some("arch/leaf"))
                    });
                    "arch/leaf_n.png"
                }
                "linked" => {
                    let path = member_game_path(&m, "arch/leaf_n.png").unwrap();
                    m.set_json_value("arch/wall", "slot2", Some(json!(path)));
                    "arch/leaf_n.png"
                }
                // The same path is served by two slots (review 8-1).
                "linked twice" => {
                    let path = member_game_path(&m, "arch/wall_n.png").unwrap();
                    m.set_json_value("arch/wall", "slot4", Some(json!(path)));
                    "arch/wall_n.png"
                }
                "advanced skin" => {
                    m.set_shader("arch/wall", Some(Shader::AdvancedSkin.into()));
                    "arch/wall_n.png"
                }
                _ => "arch/wall_n.png",
            };
            idle_for(&mut m);
            select(&mut m, "arch/wall");
            let mut s = SetPreview::from_settings(None);
            for mode in [PreviewMode::Encoded, PreviewMode::Source] {
                s.set_mode(mode);
                run(&mut s, &m);
                let slot = &s.enc.members[&SlotKind::Normal].slot;
                assert_eq!(slot.item, item, "premise, {case}");
                let job = m.item(item).unwrap().job.as_ref().unwrap();
                assert_eq!(job.profile.format, format, "premise, {case}");
                if case == "linked twice" {
                    let second = &s.enc.members[&SlotKind::Height].slot;
                    assert_eq!(second.item, item, "premise, {case}");
                }
                let mut want = if item == "arch/leaf_n.png" {
                    LEAF
                } else {
                    WALL
                };
                let Some(Content::Builtin { material, .. }) = s.v3.content() else {
                    panic!("expected a built-in shape")
                };
                assert_eq!(material.is_pbr(), case != "advanced skin", "{case}");
                if material.is_pbr() {
                    want[2] = 0;
                } else {
                    assert_eq!(material.shader_type, 0);
                }
                let e = s.enc.members[&SlotKind::Normal].state.shown().unwrap();
                assert!(e.rebuilt.is_some(), "{case}, {mode:?}");
                let (_, px) = served_normal(&s);
                if !near(&px, want) {
                    wrong.push((format, case, mode, px[0]));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "wrong normal: {wrong:?}");
}

/// The same tilted normal on a sphere. Plain shading is a negative control for the CS defines,
/// and the plain Advanced Skin stand-in needs the preview's fallback (Note TU1).
#[test]
#[ignore = "needs a D3D11 device; run render tests alone"]
fn render_two_channel_set_normals() {
    use engine::config::Format;
    use render3d::{scene::Scene, Renderer, ShaderSource, ShapeStatus};
    let normal = |format, skin| {
        let d = tempfile::tempdir().unwrap();
        let mut m = tilted_pair(d.path(), format);
        if skin {
            m.set_shader(
                "arch/wall",
                Some(engine::shader::Shader::AdvancedSkin.into()),
            );
            idle_for(&mut m);
        }
        select(&mut m, "arch/wall");
        let mut s = SetPreview::from_settings(None);
        run(&mut s, &m);
        let Some(Content::Builtin {
            material, textures, ..
        }) = s.v3.content()
        else {
            panic!("expected a built-in shape")
        };
        let FileSource::Memory { bytes, .. } = &textures[&material.slots[1].norm] else {
            panic!("expected a preview encode")
        };
        bytes.clone()
    };
    let bc5 = normal(Format::Bc5, false);
    let bc7 = normal(Format::Bc7, false);
    let fallback = normal(Format::Bc5, true);
    assert_eq!(
        engine::dds::read_dds(&bc5).unwrap().format,
        engine::dds::DdsPixelFormat::Bc5
    );
    assert_eq!(
        engine::dds::read_dds(&bc7).unwrap().format,
        engine::dds::DdsPixelFormat::Bc7 { srgb: false }
    );
    assert!(near(&texels(&bc7), WALL));
    let flat = uncompressed_dds(
        &[engine::image::Rgba32F::new(4, 4, [0.5, 0.5, 1.0, 1.0])],
        false,
        false,
    )
    .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut r = Renderer::with_source(ShaderSource::Bundled, cache.path().to_owned()).unwrap();
    r.set_features_on(true);
    println!("adapter {} warp={}", r.gpu().adapter, r.gpu().warp);
    for (name, ty, pbr) in [
        ("pbr", 0, true),
        ("face", 4, false),
        ("body", 5, false),
        ("plain", 0, false),
    ] {
        let mut draw = |tag: &str, dds: &[u8]| {
            let mut m = MaterialState::builtin_default();
            m.shader_type = ty;
            m.params.glossiness = 1.0;
            if pbr {
                m.slsf2 |= nif::material::SLSF2_TRUE_PBR;
            }
            let path = format!("textures/{tag}_n.dds");
            m.set_slot_raw(1, &path.replace('/', "\\"));
            let grey = uncompressed_dds(
                &[engine::image::Rgba32F::new(4, 4, [0.9, 0.0, 1.0, 0.04])],
                false,
                false,
            )
            .unwrap();
            m.set_slot_raw(5, r"textures\grey_rmaos.dds");
            let rep = r.load_builtin(Builtin::Sphere, m, &|p| {
                if p == path {
                    Some(dds.to_vec())
                } else {
                    (p == "textures/grey_rmaos.dds").then(|| grey.clone())
                }
            });
            assert!(
                rep.errors.is_empty()
                    && rep.compile_errors.is_empty()
                    && !rep.missing_textures.contains(&path),
                "{rep:?}"
            );
            assert_eq!(r.shapes()[0].status, ShapeStatus::Drawing);
            r.render(&Scene::neutral(), 128, 128).unwrap()
        };
        let reference = draw("bc7", &bc7);
        let error = |frame: Vec<u8>| {
            let sum: u64 = frame
                .iter()
                .zip(&reference)
                .enumerate()
                .filter(|(i, _)| i % 4 != 3)
                .map(|(_, (a, b))| u64::from(a.abs_diff(*b)))
                .sum();
            sum as f64 / (128.0 * 128.0 * 3.0)
        };
        let raw = error(draw("bc5", &bc5));
        let rebuilt = error(draw("fallback", &fallback));
        let control = error(draw("flat", &flat));
        println!(
            "{name} RGB MAE against BC7: BC5 {raw:.4}, fallback {rebuilt:.4}, flat {control:.4}"
        );
        assert!(control > rebuilt + 2.0);
        assert!(rebuilt < 2.0);
        if name == "plain" {
            assert!(raw > rebuilt + 2.0);
        } else {
            assert!(raw < 2.0);
        }
    }
}

/// The borrowing set's own pick decides, not the lender's: a Default set reads the stored blue of a PBR set's normal.
#[test]
fn a_regular_set_reads_the_stored_blue_of_a_borrowed_pbr_normal() {
    use engine::config::{Format, Subtype};
    use engine::shader::Shader;
    let d = tempfile::tempdir().unwrap();
    let mut m = tilted_pair(d.path(), Format::Bc5);
    m.decide(
        "arch/wall.png",
        sdc_gui::model::Answer::Subtype(Subtype::Diffuse),
    );
    m.set_shader("arch/wall", Some(Shader::Default.into()));
    m.edit_docs("t", None, true, |_, s| {
        s.set_borrow("arch/wall", 2, Some("arch/leaf"))
    });
    idle_for(&mut m);
    select(&mut m, "arch/wall");
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    let e = s.enc.members[&SlotKind::Normal]
        .state
        .shown()
        .unwrap()
        .clone();
    assert_eq!(
        s.enc.members[&SlotKind::Normal].slot.item,
        "arch/leaf_n.png",
        "premise"
    );
    assert!(e.rebuilt.is_some());
    let (id, px) = served_normal(&s);
    assert_eq!((id, px[0][2]), (e.id, 0));
}

/// A set of its own with no member has no pick: the borrowed normal is served as stored.
#[test]
fn a_set_with_no_pick_reads_the_stored_blue() {
    let d = tempfile::tempdir().unwrap();
    let mut m = tilted_pair(d.path(), engine::config::Format::Bc5);
    let id = "arch/empty";
    m.edit_docs("t", None, true, |_, s| {
        s.create_set(id);
        s.set_borrow(id, 1, Some("arch/wall"));
        s.set_borrow(id, 2, Some("arch/leaf"));
    });
    idle_for(&mut m);
    let views = sdc_gui::model::sets::views(&m);
    let v = views.iter().find(|v| v.id == id).unwrap();
    assert!(v.shader.is_none(), "premise: no pick, {:?}", v.shader);
    select(&mut m, id);
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    assert!(!s.fp.as_ref().unwrap().rebuilds_z);
    let member = &s.enc.members[&SlotKind::Normal];
    let e = member.state.shown().unwrap();
    assert!(e.rebuilt.is_some());
    let Some(Content::Builtin { textures, .. }) = s.v3.content() else {
        panic!("{:?}", s.v3.content())
    };
    assert!(!member.slot.paths.is_empty(), "premise");
    for p in &member.slot.paths {
        let Some(FileSource::Memory { id, bytes }) = textures.get(p) else {
            panic!("{p}: {:?}", textures.get(p))
        };
        assert_eq!((*id, texels(bytes)[0][2]), (e.id, 0), "{p}");
    }
}

/// What the renderer holds for one path: its bytes per variant, the variant it draws, and the one the next load's bytes
/// count as. By the rules of `Renderer::replace_texture`, `set_texture_variant` and `set_load_variant`.
#[derive(Default)]
struct Drawn {
    held: [Option<std::sync::Arc<Vec<u8>>>; 2],
    active: Variant,
    load: Variant,
}

impl Drawn {
    /// Any command but a load; another path's leave it alone.
    fn take(&mut self, path: &str, c: V3Cmd) {
        match c {
            V3Cmd::SwapTexture {
                path: p,
                bytes,
                variant,
            } if p == path => {
                let dropped = bytes.is_empty();
                self.held[variant as usize] = (!dropped).then_some(bytes);
                if !dropped && self.held[variant.other() as usize].is_none() {
                    self.active = variant;
                } else if dropped && self.active == variant {
                    self.active = variant.other();
                }
            }
            // Refused for a copy that has not arrived.
            V3Cmd::SetTextureVariant { path: p, variant }
                if p == path && self.held[variant as usize].is_some() =>
            {
                self.active = variant;
            }
            V3Cmd::SetLoadVariant(variant) => self.load = variant,
            _ => {}
        }
    }
}

/// Polls `t` as the app does, answering every scene load, until its encodes are done and sent. `drawn` follows `path`;
/// a pushed scene carries the copy of the shown mode.
fn settled(t: &mut Live, path: &str, drawn: &mut Drawn) {
    let start = Instant::now();
    let mut quiet = 0;
    while quiet < 3 {
        assert!(start.elapsed() < Duration::from_secs(90), "did not settle");
        poll_once(&mut t.s, &t.m);
        t.s.v3.request_frame(64, 64);
        let cmds = drain(t);
        quiet = if cmds.is_empty() && !t.s.enc.busy() {
            quiet + 1
        } else {
            0
        };
        for c in cmds {
            match c {
                V3Cmd::LoadBuiltin { id, textures, .. } => {
                    t.s.v3.handle(V3Reply::Loaded {
                        id,
                        report: Default::default(),
                        bounds: None,
                    });
                    let Some(FileSource::Memory { bytes, .. }) = textures.get(path) else {
                        panic!("{path}: {:?}", textures.get(path))
                    };
                    let load = drawn.load;
                    assert_eq!(load, variant_of(t.s.enc.mode()), "the load's variant");
                    drawn.held = [None, None];
                    drawn.held[load as usize] = Some(bytes.clone());
                    drawn.active = load;
                }
                c => drawn.take(path, c),
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The plain Advanced Skin stand-in needs the fallback after a fast re-plan and a full plan alike.
#[test]
fn a_format_change_drops_and_restores_the_rebuilt_copies() {
    use engine::config::{ColorTag, Format};
    use sdc_gui::worker::WorkerMsg;
    const N: &str = "arch/wall_n.png";
    for fast in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = tilted_pair(d.path(), Format::Bc5);
        m.set_shader(
            "arch/wall",
            Some(engine::shader::Shader::AdvancedSkin.into()),
        );
        idle_for(&mut m);
        select(&mut m, "arch/wall");
        let mut s = SetPreview::from_settings(None);
        let cmds = s.v3.attach_test_thread();
        let mut t = Live { _d: d, m, s, cmds };
        poll_once(&mut t.s, &t.m);
        let path = t.s.enc.members[&SlotKind::Normal].slot.paths[0].clone();
        let mut drawn = Drawn::default();
        settled(&mut t, &path, &mut drawn);
        for mode in [PreviewMode::Source, PreviewMode::Encoded] {
            t.s.set_mode(mode);
            settled(&mut t, &path, &mut drawn);
            assert_eq!(drawn.active, variant_of(mode), "the first {mode:?}");
        }
        for (format, rebuilt) in [
            (Format::Bc5, true),
            (Format::Bc7, false),
            (Format::Bc5, true),
        ] {
            let now = t.m.item(N).unwrap().job.as_ref().unwrap().profile.format;
            if now != format {
                t.m.hold_plan_results = true;
                t.m.set_format(N, format, ColorTag::Unorm);
                // A partial of the fixture's own edits can land late, under load.
                let edit = t.m.edit_seq;
                let start = Instant::now();
                let msg = loop {
                    t.m.poll();
                    let now = t.m.generation();
                    let hit = t.m.take_held().into_iter().find(|x| match x {
                        WorkerMsg::Partial { seq, .. } => fast && *seq == edit,
                        WorkerMsg::Planned { generation, .. } => !fast && *generation == now,
                        _ => false,
                    });
                    if let Some(msg) = hit {
                        break msg;
                    }
                    assert!(start.elapsed() < Duration::from_secs(60), "fast: {fast}");
                    std::thread::sleep(Duration::from_millis(5));
                };
                t.m.handle_held(msg);
                settled(&mut t, &path, &mut drawn);
            }
            let job = t.m.item(N).unwrap().job.as_ref().unwrap();
            assert_eq!(job.profile.format, format, "premise, fast: {fast}");
            assert!(
                drawn.held.iter().all(Option::is_some),
                "both copies are sent before a flip, {format:?}, fast: {fast}"
            );
            for mode in [PreviewMode::Source, PreviewMode::Encoded] {
                t.s.set_mode(mode);
                let what = format!("{mode:?}, {format:?}, fast: {fast}");
                for c in drain(&t) {
                    assert!(
                        !matches!(&c, V3Cmd::SwapTexture { path: p, .. } if *p == path),
                        "a flip only shows the other copy, {what}"
                    );
                    drawn.take(&path, c);
                }
                let shown = variant_of(mode);
                assert_eq!(drawn.active, shown, "{what}");
                let e = t.s.enc.members[&SlotKind::Normal].state.shown().unwrap();
                assert_eq!(e.rebuilt.is_some(), rebuilt, "{what}");
                let want = e.rebuilt.as_ref().map_or(&e.dds, |(_, dds)| dds);
                let got = drawn.held[shown as usize]
                    .as_ref()
                    .unwrap_or_else(|| panic!("nothing sent, {what}"));
                assert!(std::sync::Arc::ptr_eq(got, want), "{what}");
                assert!(near(&texels(got), WALL), "{what}: {:?}", texels(got)[0]);
            }
        }
    }
}

#[test]
fn other_formats_are_passed_on_unchanged() {
    use engine::config::Format;
    let d = tempfile::tempdir().unwrap();
    let mut m = tilted_pair(d.path(), Format::Rgba8);
    select(&mut m, "arch/wall");
    let mut s = SetPreview::from_settings(None);
    run(&mut s, &m);
    let normal = |s: &SetPreview| {
        s.enc.members[&SlotKind::Normal]
            .state
            .shown()
            .unwrap()
            .clone()
    };
    let e = normal(&s);
    assert!(e.rebuilt.is_none(), "RGBA8 stores its blue");
    assert_eq!(served_normal(&s).0, e.id);
    m.set_format(
        "arch/wall_n.png",
        Format::Bc7,
        engine::config::ColorTag::Unorm,
    );
    idle_for(&mut m);
    run(&mut s, &m);
    let e = normal(&s);
    assert!(e.rebuilt.is_none(), "BC7 stores its blue");
    assert_eq!(served_normal(&s).0, e.id);
    // A model-space normal is read as stored, whatever its format.
    let i = m
        .items
        .iter()
        .position(|i| i.key == "arch/wall_n.png")
        .unwrap();
    let profile = &mut m.items[i].job.as_mut().unwrap().profile;
    (profile.subtype, profile.format) = (Subtype::Msn, Format::Bc5);
    m.invalidate_views();
    run(&mut s, &m);
    let e = normal(&s);
    let f = engine::dds::read_dds(&e.dds).unwrap();
    assert_eq!(f.format, engine::dds::DdsPixelFormat::Bc5, "premise");
    assert!(e.rebuilt.is_none(), "a model-space normal");
    // A DDS input: its own bytes, whatever its format.
    let file = d.path().join("kept_n.dds");
    let level = |w: u32| engine::image::Rgba32F::new(w, w, [0.8, 0.5, 0.0, 1.0]);
    std::fs::write(
        &file,
        uncompressed_dds(&[level(4), level(2), level(1)], false, false).unwrap(),
    )
    .unwrap();
    let item = &mut m.items[i];
    item.kind = ItemKind::Dds;
    item.input = file;
    item.job.as_mut().unwrap().profile.subtype = Subtype::PbrNormal;
    m.invalidate_views();
    run(&mut s, &m);
    let e = normal(&s);
    assert_eq!(engine::dds::read_dds(&e.dds).unwrap().width, 4, "premise");
    assert!(e.rebuilt.is_none(), "a DDS input is passed on");
}

/// A pick-only change of a set without a PGPatcher entry: equal members, so only `rebuilds_z` tells them apart.
#[test]
fn a_pick_that_reads_blue_another_way_reloads_the_scene() {
    let d = default_block();
    let a = fp_of(None, "s1");
    let mut b = a.clone();
    b.rebuilds_z = true;
    assert_eq!(
        classify(Some(&a), &b, &d),
        Delta {
            reload: true,
            ..Default::default()
        }
    );
}

/// Note PC6: the set preview encodes each member with the engine's route, so a set-level edit that flips a member's
/// `data_alpha` moves the shown bytes: a Max `_rmaos` with a varying alpha takes the signed estimate as data and the
/// stock one as a cutout, and goes back. Catches a member encode that keeps the route of the job before the edit.
#[test]
fn an_edit_that_flips_data_alpha_moves_the_members_route_and_bytes() {
    use engine::encode::{route, Bc7Route};
    use serde_json::json;
    const RM: &str = "test/wall_rmaos.png";
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("textures/test");
    std::fs::create_dir_all(&dir).unwrap();
    image::RgbImage::from_fn(64, 64, |_, _| image::Rgb([90, 90, 90]))
        .save(dir.join("wall.png"))
        .unwrap();
    // Two opposed lines in R and G, and an alpha that varies.
    image::RgbaImage::from_fn(64, 64, |x, y| {
        let k = (7 * x + 5 * y) % 16;
        let [r, g, b] = if (x + 2 * y) % 10 < 5 {
            [20 + 8 * k, 170 - 8 * k, 60]
        } else {
            [110 + 8 * k, 250 - 8 * k, 150 + 2 * k]
        };
        image::Rgba([
            r as u8,
            g as u8,
            b as u8,
            (40 + (3 * x + 2 * y) % 180) as u8,
        ])
    })
    .save(dir.join("wall_rmaos.png"))
    .unwrap();
    let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    m.set_shader("test/wall", Some(engine::shader::Shader::Pbr.into()));
    for (field, value) in [
        ("subtype", "rmaos"),
        ("encoder.effort", "max"),
        ("alpha.policy", "data"),
    ] {
        m.set_field(RM, field, json!(value));
    }
    assert!(m.wait_idle(Duration::from_secs(60)));
    // One encoder for all three observations: its member has to follow each edit, as the app's does.
    let mut enc = Encoder::default();
    let mut shown = |m: &AppModel| {
        let job = m.item(RM).unwrap().job.clone().unwrap();
        let (v, e) = rock_named(m, "test/wall");
        enc.sync(m, member_slots(m, &v, Some(&e)), Instant::now(), true);
        settle(&mut enc, m);
        let st = &enc.members[&SlotKind::Rmaos].state;
        let EncState::Fresh(out) = st else {
            panic!("{st:?}")
        };
        let dds = engine::dds::read_dds(&out.dds).unwrap();
        // The engine's own preview of the same job writes the same top level.
        let preview = engine::session::Session::new()
            .unwrap()
            .preview(&job, u32::MAX, &engine::api::CancelToken::default())
            .unwrap();
        assert!(
            dds.data[dds.levels[0].2.clone()] == preview.levels[0][..],
            "the member shows the engine's preview"
        );
        (route(&job), dds.data)
    };
    let (r0, data) = shown(&m);
    assert_eq!(r0, Bc7Route::PdmSigned, "data");
    m.set_field(RM, "alpha.policy", json!("cutout"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let (r1, cutout) = shown(&m);
    assert_eq!(r1, Bc7Route::Pdm, "cutout");
    assert_ne!(cutout, data, "the shown bytes follow the route");
    m.set_field(RM, "alpha.policy", json!("data"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(shown(&m), (Bc7Route::PdmSigned, data), "and back");
}

// ---- Note PP: a normal that holds a hair flow in blue and alpha is served as the normal it is ----

/// Catches the flow served as blue, and a rule that follows the shader pick (a Hair set reads stored blue) or the slot
/// the bytes are borrowed into. Every fixture's stored blue and alpha differ from `WALL`'s.
#[test]
fn a_packed_normal_previews_with_blue_rebuilt() {
    const ROLE: &str = "[files.\"x_flow.png\"]\nhelper.role = \"hairflow\"\n";
    let flow = |dir: &Path, px: [u8; 3]| {
        image::RgbImage::from_pixel(64, 64, image::Rgb(px))
            .save(dir.join("x_flow.png"))
            .unwrap();
    };
    let normal = |dir: &Path, case: &str, [r, g, b, _]: [u8; 4]| match case {
        "by hand" => image::RgbaImage::from_pixel(64, 64, image::Rgba([r, g, 20, 200]))
            .save(dir.join("x_n.png"))
            .unwrap(),
        "a DDS" => {
            let px = [r, g, b, 255].map(|c| f32::from(c) / 255.0);
            let level = engine::image::Rgba32F::new(64, 64, px);
            let dds = uncompressed_dds(&[level], false, false).unwrap();
            std::fs::write(dir.join("x_n.dds"), dds).unwrap();
        }
        _ => image::RgbImage::from_pixel(64, 64, image::Rgb([r, g, b]))
            .save(dir.join("x_n.png"))
            .unwrap(),
    };
    let (mut wrong, mut stale) = (vec![], vec![]);
    for case in ["packed", "by hand", "a DDS", "borrowed"] {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let (mut item, mut toml) = ("x_n.png", ROLE.to_string());
        if case != "by hand" {
            flow(dir, [20, 200, 0]);
        }
        match case {
            "by hand" => toml = "[files.\"x_n.png\"]\nsubtype = \"hair_normal_flow\"\n".into(),
            "a DDS" => {
                item = "x_n.dds";
                toml.push_str("[files.\"x_n.dds\"]\nreencode = true\n");
            }
            _ => {}
        }
        normal(dir, case, WALL);
        let mut m = flat_fixture(dir, &["x.png", "y.png"], &toml);
        let id_of = |m: &AppModel, k: &str| {
            let views = sdc_gui::model::sets::views(m);
            let v = views.iter().find(|v| v.members.iter().any(|x| x == k));
            v.unwrap().id.clone()
        };
        let mut set = id_of(&m, "x.png");
        if case == "borrowed" {
            let (from, to) = (set, id_of(&m, "y.png"));
            m.edit_docs("t", None, true, |_, s| s.set_borrow(&to, 2, Some(&from)));
            idle_for(&mut m);
            set = to;
        }
        let job = m.item(item).unwrap().job.as_ref().unwrap();
        assert_eq!(job.profile.subtype, Subtype::HairNormalFlow, "{case}");
        assert_eq!(job.fill.is_some(), case != "by hand", "{case}");
        // By key: the first reload turns a selected id into one, and the preview then encodes every member again whatever
        // the signatures say.
        let views = sdc_gui::model::sets::views(&m);
        let v = views.iter().find(|v| v.id == set).unwrap();
        m.select_target(sdc_gui::model::SetTarget::view(v));
        let chosen = m.selection.clone();
        let sig = |s: &SetPreview| s.enc.members[&SlotKind::Normal].slot.sig.clone();
        let mut s = SetPreview::from_settings(None);
        for mode in [PreviewMode::Encoded, PreviewMode::Source] {
            s.set_mode(mode);
            run(&mut s, &m);
            assert_eq!(s.enc.members[&SlotKind::Normal].slot.item, item, "{case}");
            let (_, px) = served_normal(&s);
            if !near(&px, WALL) {
                wrong.push((case, mode, px[0]));
            }
        }
        let was = sig(&s);
        normal(dir, case, LEAF);
        m.reload_changed();
        idle_for(&mut m);
        run(&mut s, &m);
        assert_eq!(m.selection, chosen, "premise, {case}");
        let (_, px) = served_normal(&s);
        if !near(&px, LEAF) || sig(&s) == was {
            stale.push((case, sig(&s) == was, px[0]));
        }
        if case == "by hand" {
            continue;
        }
        // A reload alone makes a new memory id, so the signature is what says that the flow's change is seen.
        let was = (served_normal(&s).0, sig(&s));
        flow(dir, [200, 30, 0]);
        m.reload_changed();
        idle_for(&mut m);
        run(&mut s, &m);
        assert_ne!(served_normal(&s).0, was.0, "{case}: an edited flow");
        assert_ne!(sig(&s), was.1, "{case}: an edited flow");
    }
    assert!(wrong.is_empty(), "the flow is served as blue: {wrong:?}");
    assert!(stale.is_empty(), "an edited normal: {stale:?}");
}

/// The bytes decide, not the slot that serves them: another set's JSON can name the packed normal in any slot.
#[test]
fn a_packed_normal_linked_into_another_slot_has_its_blue_rebuilt() {
    const LEAF_N: &str = "arch/leaf_n.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = tilted_pair(d.path(), engine::config::Format::Bc7);
    let [r, g, _, _] = LEAF;
    image::RgbaImage::from_pixel(64, 64, image::Rgba([r, g, 20, 200]))
        .save(d.path().join("textures").join(LEAF_N))
        .unwrap();
    m.decide(
        LEAF_N,
        sdc_gui::model::Answer::Subtype(Subtype::HairNormalFlow),
    );
    m.reload_changed();
    idle_for(&mut m);
    let path = member_game_path(&m, LEAF_N).unwrap();
    m.set_json_value("arch/wall", "slot4", Some(json!(path)));
    idle_for(&mut m);
    let job = m.item(LEAF_N).unwrap().job.as_ref().unwrap();
    assert_eq!(job.profile.subtype, Subtype::HairNormalFlow, "premise");
    select(&mut m, "arch/wall");
    let mut s = SetPreview::from_settings(None);
    for mode in [PreviewMode::Encoded, PreviewMode::Source] {
        s.set_mode(mode);
        run(&mut s, &m);
        let slot = &s.enc.members[&SlotKind::Height].slot;
        assert_eq!(slot.item, LEAF_N, "premise");
        assert!(!slot.paths.is_empty(), "premise");
        let Some(Content::Builtin { textures, .. }) = s.v3.content() else {
            panic!("{:?}", s.v3.content())
        };
        for p in &slot.paths {
            let Some(FileSource::Memory { bytes, .. }) = textures.get(p) else {
                panic!("{p}: {:?}", textures.get(p))
            };
            let px = texels(bytes);
            assert!(near(&px, LEAF), "{mode:?}: {:?}", px[0]);
        }
    }
}

/// A file dated before 1970 has no `SourceStamp`; another of its size still is another source.
#[test]
fn replacing_a_file_dated_before_1970_changes_the_signature() {
    use std::time::UNIX_EPOCH;
    let d = tempfile::tempdir().unwrap();
    let mut m = textures_fixture(d.path(), &["wall.png"], "");
    let path = d.path().join("textures/wall.png");
    let dated = |m: &mut AppModel, years: u64| {
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH - Duration::from_secs(years * 31_536_000))
            .unwrap();
        m.replan();
        idle(m);
        signature(m.item("wall.png").unwrap())
    };
    let first = dated(&mut m, 9);
    assert!(
        m.item("wall.png")
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .source
            .is_none(),
        "premise: no stamp"
    );
    assert_ne!(dated(&mut m, 8), first);
}

/// I5: a hair flow is a source of the normal it is packed into; one dated before 1970 has no `SourceStamp` either.
#[test]
fn replacing_a_flow_map_dated_before_1970_changes_the_signature() {
    use std::time::UNIX_EPOCH;
    let d = tempfile::tempdir().unwrap();
    let flow = d.path().join("x_flow.png");
    image::RgbImage::from_pixel(64, 64, image::Rgb([20, 200, 0]))
        .save(&flow)
        .unwrap();
    let toml = "[files.\"x_flow.png\"]\nhelper.role = \"hairflow\"\n";
    let mut m = flat_fixture(d.path(), &["x.png", "x_n.png"], toml);
    let dated = |m: &mut AppModel, years: u64| {
        std::fs::File::options()
            .write(true)
            .open(&flow)
            .unwrap()
            .set_modified(UNIX_EPOCH - Duration::from_secs(years * 31_536_000))
            .unwrap();
        m.replan();
        idle(m);
        signature(m.item("x_n.png").unwrap())
    };
    let first = dated(&mut m, 9);
    let job = m.item("x_n.png").unwrap().job.as_ref().unwrap();
    assert!(job.fill.is_some(), "premise: the flow is packed in");
    assert_ne!(dated(&mut m, 8), first);
}

/// A scan can reuse the same copy id even though the mesh changed.
#[test]
fn answers_from_before_a_scan_change_nothing_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(dir.path());
    let key = rock(&m).0.key;
    m.select_set(&key);
    let mut s = SetPreview::from_settings(Some(bsa_db(dir.path())));
    s.hold_mesh_reads = true;
    let mesh = Candidate {
        load_copy_id: 17,
        copy_id: 17,
        nif_path: r"meshes\landscape\rocks\rock01.nif".into(),
        origin: "rocks".into(),
        le_mesh: false,
        derived: false,
        shapes: vec![],
    };
    s.enc.hold_workers(true);
    poll_once(&mut s, &m);
    finish(&mut s);
    let old_query = s.pending_mesh_reads().0.unwrap();
    m.scan_finished(true, false);
    poll_once(&mut s, &m);
    s.answer_query(s.pending_mesh_reads().0.unwrap(), vec![mesh.clone()]);
    poll_once(&mut s, &m);
    let (old_read, copy) = s.pending_mesh_reads().1.unwrap();
    let ids = shown_ids(&s);
    m.scan_finished(true, false);
    poll_once(&mut s, &m);
    let query = s.pending_mesh_reads().0.unwrap();
    s.answer_query(old_query, vec![]);
    poll_once(&mut s, &m);
    assert_eq!(s.pending_mesh_reads(), (Some(query), None));
    assert_eq!(s.candidates, Candidates::Querying);

    s.answer_query(query, vec![mesh.clone()]);
    poll_once(&mut s, &m);
    let (read, selected) = s.pending_mesh_reads().1.unwrap();
    assert_eq!(selected, copy);
    assert_ne!(read, old_read);
    s.answer_mesh(old_read, Err("stale boom".into()));
    poll_once(&mut s, &m);
    assert_eq!(s.pick(), Pick::Nif(mesh.clone()));
    assert_eq!(s.pending_mesh_reads(), (None, Some((read, copy))));
    assert!(!s.notices.iter().any(|n| n.contains("stale boom")));

    s.answer_mesh(
        read,
        Ok(LoadedNif {
            load_copy_id: copy,
            nif_path: mesh.nif_path.clone(),
            parsed: Default::default(),
            vfs: Default::default(),
        }),
    );
    poll_once(&mut s, &m);
    assert!(!s.busy());
    assert_eq!(s.pick(), Pick::Nif(mesh));
    assert!(matches!(s.v3.content(), Some(Content::Parsed { .. })));
    assert_eq!(shown_ids(&s), ids);
}
