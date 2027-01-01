//! The JSON hashes are recorded at write time in `<project root>/_sdc/generated.json` (Note FC11). The stale-outputs
//! list these tests once shared a file with is gone (Note FM).
use crate::support;
use sdc_gui::model::review::{DiskState, JsonKind};
use sdc_gui::model::AppModel;
use support::idle_long;
use support::*;

const ROCK_SET: &str = "landscape/rock01";

/// Task 13: an export whose hash record meets a sidecar that is not JSON keeps the file and lists it as a `Sidecar`
/// row with the hashes it still has to record; Overwrite from the row writes valid JSON holding them, and the list
/// is not stale afterwards. Catches a write that replaces the unreadable file, and a row that drops its pending hashes.
#[test]
fn a_malformed_sidecar_is_listed_and_overwritten_from_its_row() {
    use engine::publish::{sha256_hex, NotWrittenReason};
    use sdc_gui::model::export::RowKind;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    idle_long(&mut m);
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    std::fs::write(&side, b"{not json").unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    assert!(m.export.summary.is_some(), "{:?}", m.review_gate());
    assert_eq!(std::fs::read(&side).unwrap(), b"{not json", "kept");
    let rows: Vec<_> = m
        .export
        .not_written
        .iter()
        .filter(|r| matches!(r.kind, RowKind::Sidecar { .. }))
        .collect();
    assert_eq!(rows.len(), 1, "{:?}", m.export.not_written);
    assert_eq!(rows[0].entry.path, side);
    assert_eq!(rows[0].entry.reason, NotWrittenReason::Unparsable);
    assert_eq!(
        rows[0].entry.disk_sha256.as_deref(),
        Some(sha256_hex(b"{not json").as_str())
    );
    assert!(
        m.export
            .notes
            .iter()
            .any(|n| n == sdc_gui::model::SIDECAR_KEPT),
        "{:?}",
        m.export.notes
    );
    for r in &mut m.export.not_written {
        r.selected = matches!(r.kind, RowKind::Sidecar { .. });
    }
    m.overwrite_not_written().unwrap();
    let written: serde_json::Value = serde_json::from_slice(&std::fs::read(&side).unwrap())
        .expect("the overwrite writes valid JSON");
    let json = pgp_json_path(&m);
    let key = sdc_gui::model::history::record_key(&json);
    assert!(
        written["pgp_json_sha256"].get(&key).is_some(),
        "the pending hash is recorded: {written}"
    );
    assert!(written.get("last_json_sha256").is_some(), "{written}");
    assert!(
        !m.export
            .not_written
            .iter()
            .any(|r| matches!(r.kind, RowKind::Sidecar { .. })),
        "the row is settled"
    );
    assert!(!m.not_written_stale(), "the write is not an edit");
}

/// Note PV: **Overwrite** on the sidecar's row writes at once, with no export that asks. Catches one that writes it while
/// a setting needs a choice, with other rows ticked too, or because the last plan was clean, and one that loses the rows.
#[test]
fn a_setting_that_needs_a_choice_keeps_the_sidecar_and_its_row() {
    use sdc_gui::model::export::RowKind;
    for (mixed, planned) in [(false, true), (false, false), (true, true), (true, false)] {
        let case = format!("mixed {mixed}, planned {planned}");
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened_plain(d.path());
        let user = d.path().join("user.toml");
        std::fs::write(&user, "").unwrap();
        m.user_config = Some(user.clone());
        m.replan();
        idle_long(&mut m);
        let side = m.sets_doc.as_ref().unwrap().sidecar_path();
        std::fs::create_dir_all(side.parent().unwrap()).unwrap();
        std::fs::write(&side, b"{not json").unwrap();
        export_through(&mut m);
        idle_long(&mut m);
        let jobs = m.items.iter().filter_map(|i| i.job.as_ref());
        let mut made = jobs.map(|j| j.output.clone()).filter(|p| p.is_file());
        let foreign = made.next().expect("guard: a texture was written");
        if mixed {
            // The sidecar's row stays on the list of the next export.
            std::fs::write(&foreign, b"theirs").unwrap();
            export_through(&mut m);
            idle_long(&mut m);
        }
        let rows = m.export.not_written.len();
        assert_eq!(rows, 1 + usize::from(mixed), "guard: {case}");
        for r in &mut m.export.not_written {
            r.selected = true;
        }
        std::fs::write(&user, "target = \"vanila\"\n").unwrap();
        if planned {
            m.replan();
            idle_long(&mut m);
        }
        assert!(m.overwrite_not_written().is_err(), "{case}");
        idle_long(&mut m);
        assert_eq!(std::fs::read(&side).unwrap(), b"{not json", "{case}");
        assert!(!mixed || std::fs::read(&foreign).unwrap() == b"theirs");
        assert_eq!(m.export.not_written.len(), rows, "{case}");
        let why = m.review_gate().unwrap_err();
        assert!(
            why.contains("vanila") && why.contains("user.toml"),
            "{case}: {why}"
        );

        std::fs::write(&user, "").unwrap();
        m.replan();
        idle_long(&mut m);
        m.overwrite_not_written().unwrap();
        idle_long(&mut m);
        let left = &m.export.not_written;
        let left = left
            .iter()
            .any(|r| matches!(r.kind, RowKind::Sidecar { .. }));
        assert!(!left, "{case}: the row still works");
    }
}

/// `_sdc` made a file, so `_sdc/generated.json` cannot be written while `sdc-project.toml` stays writable; returns it.
fn block_sidecar(m: &AppModel) -> std::path::PathBuf {
    let doc = m.sets_doc.as_ref().unwrap();
    assert!(!doc.read_only(), "guard: the document is writable");
    let folder = doc.sidecar_path().parent().unwrap().to_path_buf();
    assert!(!folder.exists(), "guard: no sidecar folder yet");
    std::fs::write(&folder, b"not a folder").unwrap();
    folder
}

/// The hash `_sdc/generated.json` records under `table` for `file`.
fn sidecar_record(m: &AppModel, table: &str, file: &std::path::Path) -> Option<String> {
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(side).ok()?).ok()?;
    let key = sdc_gui::model::history::record_key(file);
    v[table][&key].as_str().map(str::to_string)
}

/// FS-C54 (fs-t13 I1): a CS PBR record that reached only `sdc-project.toml` (the sidecar could not be written) is
/// written to `_sdc/generated.json` by the next export of the same unchanged file. Catches the finisher's "nothing
/// changed" shortcut, which compares with the document's copy and never asks the disk.
#[test]
fn a_cs_pbr_record_the_sidecar_missed_is_retried_by_the_next_export() {
    use sdc_gui::model::cs_pbr::Kind;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.add_cs_block(ROCK_SET, Kind::Txst);
    m.set_cs_edids(ROCK_SET, Kind::Txst, &["LandscapeRock01".into()]);
    idle_long(&mut m);
    let blocker = block_sidecar(&m);
    export_through(&mut m);
    idle_long(&mut m);
    let json = m
        .export_root()
        .join("PBRTextureSets")
        .join("LandscapeRock01.json");
    let sha = sdc_gui::model::history::sha256_of(&json).expect("the CS PBR JSON is written");
    let key = sdc_gui::model::history::record_key(&json);
    assert_eq!(
        m.sets_doc.as_ref().unwrap().cs_pbr_shas().get(&key),
        Some(&sha),
        "guard: the document holds the record"
    );
    std::fs::remove_file(&blocker).unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    assert_eq!(
        sdc_gui::model::history::sha256_of(&json).as_ref(),
        Some(&sha),
        "guard: the same file"
    );
    assert_eq!(
        sidecar_record(&m, "cs_pbr_sha256", &json),
        Some(sha),
        "{:?}",
        m.export.notes
    );
}

/// FS-C54: the same for the PGPatcher JSON's per-name record. Catches a record of only the hashes that changed, which
/// leaves out the JSON written again with the same bytes.
#[test]
fn a_pgpatcher_record_the_sidecar_missed_is_retried_by_the_next_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    let blocker = block_sidecar(&m);
    export_through(&mut m);
    idle_long(&mut m);
    let json = pgp_json_path(&m);
    let sha = sdc_gui::model::history::sha256_of(&json).expect("the PGPatcher JSON is written");
    let key = sdc_gui::model::history::record_key(&json);
    assert_eq!(
        m.sets_doc.as_ref().unwrap().pgp_json_shas().get(&key),
        Some(&sha),
        "guard: the document holds the record"
    );
    std::fs::remove_file(&blocker).unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    assert_eq!(
        sidecar_record(&m, "pgp_json_sha256", &json),
        Some(sha),
        "{:?}",
        m.export.notes
    );
}

/// FS-C54: the same for a borrowed-slot copy (Note BV3). Catches the copy writer's "nothing changed" shortcut.
#[test]
fn a_copy_record_the_sidecar_missed_is_retried_by_the_next_export() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _src, copy) = crate::pbr_export::vanilla_borrow(d.path());
    let blocker = block_sidecar(&m);
    export_through(&mut m);
    idle_long(&mut m);
    let sha = sdc_gui::model::history::sha256_of(&copy).expect("the copy is written");
    let key = sdc_gui::model::history::record_key(&copy);
    assert_eq!(
        m.sets_doc.as_ref().unwrap().copy_shas().get(&key),
        Some(&sha),
        "guard: the document holds the record"
    );
    std::fs::remove_file(&blocker).unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    assert_eq!(
        sidecar_record(&m, "copy_sha256", &copy),
        Some(sha),
        "{:?}",
        m.export.notes
    );
}

/// FS-C60: the copy finisher diffs a normalized table. A legacy `\`-separated copy key this instance still holds, which
/// another instance removed, is not put back by an export that records a different copy. Catches a delta taken from the
/// raw table, where the untouched legacy key looks new.
#[test]
fn an_export_does_not_restore_a_legacy_copy_key_another_instance_removed() {
    use sdc_gui::sets_doc::{HashTable, SetsDoc};
    use std::collections::{BTreeMap, BTreeSet};
    let d = tempfile::tempdir().unwrap();
    let (mut m, _src, copy) = crate::pbr_export::vanilla_borrow(d.path());
    // Absolute on every platform, with a `\` that `normalized_key` re-keys.
    let legacy = format!("{}\\old.dds", d.path().join("elsewhere").display());
    let stale = "a".repeat(64);
    let seeded = BTreeMap::from([(legacy.clone(), stale)]);
    m.sets_doc
        .as_mut()
        .unwrap()
        .record_table(HashTable::Copy, &seeded, &BTreeSet::new())
        .unwrap();
    assert!(
        m.sets_doc
            .as_ref()
            .unwrap()
            .copy_shas()
            .contains_key(&legacy),
        "guard: this instance holds the raw legacy key"
    );
    let mut other = SetsDoc::open(m.root.as_deref().unwrap());
    other
        .record_table(HashTable::Copy, &BTreeMap::new(), &BTreeSet::new())
        .unwrap();
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    let table = |side: &std::path::Path| -> serde_json::Value {
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(side).unwrap()).unwrap()
            ["copy_sha256"]
            .clone()
    };
    assert!(
        table(&side).get(&legacy).is_none(),
        "guard: the other instance removed it"
    );
    export_through(&mut m);
    idle_long(&mut m);
    assert!(
        sidecar_record(&m, "copy_sha256", &copy).is_some(),
        "guard: the copy is recorded: {:?}",
        m.export.notes
    );
    let after = table(&side);
    let normal = sdc_gui::model::history::normalized_key(&legacy);
    assert!(
        after.get(&legacy).is_none() && after.get(&normal).is_none(),
        "the removed legacy record stays removed: {after}"
    );
}

/// FS-C64: a stale legacy spelling of a copy's key (`\`-separated, holding the hash of the bytes now on disk) never
/// overrides the exact key's newer record, so the copy finisher keeps a copy edited outside Tessalith. Catches a
/// normalization in which the later-sorting legacy spelling wins and grants the replacement.
#[test]
fn a_stale_legacy_copy_spelling_never_grants_replacing_the_copy() {
    use engine::publish::sha256_hex;
    use sdc_gui::model::history::{normalized_key, record_key, sha256_of};
    use sdc_gui::sets_doc::HashTable;
    use std::collections::{BTreeMap, BTreeSet};
    let d = tempfile::tempdir().unwrap();
    let (mut m, _src, copy) = crate::pbr_export::vanilla_borrow(d.path());
    export_through(&mut m);
    idle_long(&mut m);
    let exact = record_key(&copy);
    let new = sha256_of(&copy).expect("the copy is written");
    assert_eq!(
        m.sets_doc.as_ref().unwrap().copy_shas().get(&exact),
        Some(&new),
        "guard: the exact key holds the copy's hash"
    );
    let (dir, name) = exact.rsplit_once('/').unwrap();
    let legacy = format!("{dir}\\{name}");
    assert_eq!(
        normalized_key(&legacy),
        exact,
        "guard: the spellings fold to one key"
    );
    let old = b"edited outside Tessalith".to_vec();
    std::fs::write(&copy, &old).unwrap();
    let both = BTreeMap::from([(exact.clone(), new), (legacy, sha256_hex(&old))]);
    m.sets_doc
        .as_mut()
        .unwrap()
        .record_table(HashTable::Copy, &both, &BTreeSet::new())
        .unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    assert_eq!(
        std::fs::read(&copy).unwrap(),
        old,
        "the copy is kept: {:?}",
        m.export.notes
    );
}

/// FS-C66: a malformed sidecar loaded, then repaired by Overwrite on its refusal row, with no reload. The next export
/// records a new CS PBR JSON (its text known before the run) into the repaired sidecar, so Review lists
/// `_sdc/generated.json` and the finisher writes it. Catches a refusal flag left from the load after the write that
/// made the sidecar valid, which keeps Review from counting the sidecar while the finisher writes it.
#[test]
fn a_sidecar_repaired_by_overwrite_is_listed_by_the_next_review() {
    use sdc_gui::model::cs_pbr::Kind;
    use sdc_gui::model::export::RowKind;
    use sdc_gui::model::review::HOVER_GENERATED;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_chosen_decided(d.path());
    m.set_shader(ROCK_SET, Some(engine::shader::Shader::Pbr.into()));
    m.save().unwrap();
    idle_long(&mut m);
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    std::fs::write(&side, b"{not json").unwrap();
    m.reload_documents();
    idle_long(&mut m);
    export_through(&mut m);
    idle_long(&mut m);
    assert_eq!(std::fs::read(&side).unwrap(), b"{not json", "guard: kept");
    for r in &mut m.export.not_written {
        r.selected = matches!(r.kind, RowKind::Sidecar { .. });
    }
    assert!(
        m.export.not_written.iter().any(|r| r.selected),
        "guard: a Sidecar row: {:?}",
        m.export.not_written
    );
    m.overwrite_not_written().unwrap();
    let repaired = std::fs::read(&side).unwrap();
    assert!(
        serde_json::from_slice::<serde_json::Value>(&repaired).is_ok_and(|v| v.is_object()),
        "guard: the Overwrite wrote a JSON object"
    );
    m.add_cs_block(ROCK_SET, Kind::Txst);
    m.set_cs_edids(ROCK_SET, Kind::Txst, &["LandscapeRock01".into()]);
    m.save().unwrap();
    idle_long(&mut m);
    m.header_export_clicked();
    assert!(m.review.is_some(), "guard: Review is open");
    idle_long(&mut m);
    let listed = m
        .review_writes()
        .also_updated
        .iter()
        .any(|e| e.hover == HOVER_GENERATED && e.path == side);
    m.export_from_review();
    idle_long(&mut m);
    let json = m
        .export_root()
        .join("PBRTextureSets")
        .join("LandscapeRock01.json");
    assert!(
        sidecar_record(&m, "cs_pbr_sha256", &json).is_some(),
        "guard: the finisher wrote the record: {:?}",
        m.export.notes
    );
    assert_ne!(
        std::fs::read(&side).unwrap(),
        repaired,
        "guard: the sidecar changed"
    );
    assert!(listed, "Review lists the sidecar the finisher writes");
}

/// A PBR project whose rock01 also writes a CS PBR JSON, saved: every record its export makes is known before the run.
fn cs_project(dir: &std::path::Path) -> AppModel {
    use sdc_gui::model::cs_pbr::Kind;
    let mut m = pbr_opened_chosen_decided(dir);
    m.set_shader(ROCK_SET, Some(engine::shader::Shader::Pbr.into()));
    m.add_cs_block(ROCK_SET, Kind::Txst);
    m.set_cs_edids(ROCK_SET, Kind::Txst, &["LandscapeRock01".into()]);
    m.save().unwrap();
    idle_long(&mut m);
    m
}

/// Selects the export's `Sidecar` rows; returns the first one's approved hash and pending changes.
fn select_sidecar_rows(m: &mut AppModel) -> (String, sdc_gui::sets_doc::SideChanges) {
    use sdc_gui::model::export::RowKind;
    let mut first = None;
    for r in &mut m.export.not_written {
        r.selected = matches!(r.kind, RowKind::Sidecar { .. });
        if let (RowKind::Sidecar { pending }, None) = (&r.kind, &first) {
            first = Some((r.entry.disk_sha256.clone().unwrap(), pending.clone()));
        }
    }
    first.unwrap_or_else(|| panic!("guard: a Sidecar row: {:?}", m.export.not_written))
}

/// Review, then the export from it, with no reload: whether Review listed `_sdc/generated.json` as a definite
/// (unmarked) change, and whether the export changed its bytes.
fn review_and_export(m: &mut AppModel) -> (bool, bool) {
    use sdc_gui::model::review::HOVER_GENERATED;
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    m.header_export_clicked();
    assert!(m.review.is_some(), "guard: Review is open");
    idle_long(m);
    let definite = m
        .review_writes()
        .also_updated
        .iter()
        .any(|e| e.hover == HOVER_GENERATED && e.path == side && !e.marked);
    let before = std::fs::read(&side).ok();
    m.export_from_review();
    idle_long(m);
    (definite, std::fs::read(&side).ok() != before)
}

/// FS-C67 (1): an Overwrite approving malformed bytes whose publication fails leaves the sidecar refused, though the
/// flag was clear before (an export of this instance had since written a valid file). The next export's Review then
/// does not list a write the finisher refuses. Catches the approved-malformed branch that never sets the flag.
/// Windows only: a read-only file blocks the atomic replace there; on Unix the writable folder still allows it.
#[cfg(windows)]
#[test]
fn a_failed_repair_of_approved_malformed_bytes_keeps_the_refusal() {
    use sdc_gui::model::cs_pbr::Kind;
    let d = tempfile::tempdir().unwrap();
    let mut m = cs_project(d.path());
    export_through(&mut m);
    idle_long(&mut m);
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    let bad = b"{not json".to_vec();
    std::fs::write(&side, &bad).unwrap();
    // The CS PBR and PGPatcher records are refused: one row approving the malformed bytes.
    export_through(&mut m);
    idle_long(&mut m);
    select_sidecar_rows(&mut m);
    // A valid file again, and an export without the CS PBR JSON: its write clears the flag and settles only the
    // PGPatcher path, so the carried row keeps the CS PBR record and its approval of the malformed bytes.
    std::fs::write(&side, b"{}").unwrap();
    m.remove_cs_block(ROCK_SET, Kind::Txst);
    m.save().unwrap();
    idle_long(&mut m);
    export_through(&mut m);
    idle_long(&mut m);
    assert!(
        sidecar_record(&m, "pgp_json_sha256", &pgp_json_path(&m)).is_some(),
        "guard: the export wrote the sidecar: {:?}",
        m.export.notes
    );
    select_sidecar_rows(&mut m);
    // The approved bytes back, read-only, so the repair cannot be published.
    std::fs::write(&side, &bad).unwrap();
    let writable = std::fs::metadata(&side).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    std::fs::set_permissions(&side, read_only).unwrap();
    let ran = m.overwrite_not_written();
    let kept = std::fs::read(&side).unwrap();
    m.add_cs_block(ROCK_SET, Kind::Txst);
    m.set_cs_edids(ROCK_SET, Kind::Txst, &["LandscapeRock01".into()]);
    m.save().unwrap();
    idle_long(&mut m);
    let (definite, changed) = review_and_export(&mut m);
    std::fs::set_permissions(&side, writable).unwrap();
    assert_eq!(ran, Ok(()), "guard: the Overwrite ran");
    assert_eq!(kept, bad, "guard: the repair was not published");
    assert!(!changed, "guard: the finisher refused the sidecar");
    assert!(!definite, "Review lists no write the finisher refuses");
}

/// FS-C67 (2): an Overwrite whose read under the lock finds a valid object (another instance repaired the file with the
/// pending records) is refused as changed since approval, but this instance takes the map it read. The next export
/// re-asserts the same records, which the finisher finds there (`Unchanged`), so Review lists no sidecar write.
/// Catches a refusal that clears the flag and keeps the stale empty map.
#[test]
fn an_overwrite_refused_as_changed_adopts_the_valid_sidecar_it_read() {
    use sdc_gui::sets_doc::{SetsDoc, SideWrite};
    let d = tempfile::tempdir().unwrap();
    let mut m = cs_project(d.path());
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    std::fs::write(&side, b"{not json").unwrap();
    m.reload_documents();
    idle_long(&mut m);
    export_through(&mut m);
    idle_long(&mut m);
    let (approved, pending) = select_sidecar_rows(&mut m);
    let mut other = SetsDoc::open(side.parent().unwrap().parent().unwrap());
    assert!(
        matches!(
            other.overwrite_sidecar(&approved, &pending),
            Ok(SideWrite::Written)
        ),
        "guard: the other instance repaired it"
    );
    let repaired = std::fs::read(&side).unwrap();
    assert_eq!(
        m.overwrite_not_written(),
        Ok(()),
        "guard: the Overwrite ran"
    );
    assert_eq!(
        std::fs::read(&side).unwrap(),
        repaired,
        "guard: refused as changed"
    );
    let (definite, changed) = review_and_export(&mut m);
    assert!(!changed, "guard: the finisher found the records there");
    assert!(
        !definite,
        "Review lists no write the finisher does not make"
    );
}

/// BD2/P21, superseded: the JSON hash is recorded at write time, so discarding the unsaved edits after an export
/// does not make the next export ask about Tessalith's own JSON.
#[test]
fn json_hash_survives_a_discard() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    export_through(&mut m);
    idle_long(&mut m);
    let json = pgp_json_path(&m);
    assert!(json.is_file());
    // BD2: the hash record lived only in the unsaved document; strip it from sdc-project.toml, which is what a
    // discarded edit leaves on disk (deterministic: no race with the running export).
    let toml = d.path().join("textures/sdc-project.toml");
    let stripped: String = std::fs::read_to_string(&toml)
        .unwrap()
        .lines()
        .filter(|l| !l.contains("json_sha256"))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(&toml, stripped).unwrap();
    let state = |m: &mut AppModel| {
        m.reload_documents();
        idle_long(m);
        assert!(
            !m.sets_doc.as_ref().unwrap().is_dirty(),
            "reconciling the sidecar on open does not dirty the document"
        );
        m.review_json()
            .into_iter()
            .find(|l| l.kind == JsonKind::PgPatcher)
            .expect("the PGPatcher JSON line")
            .state
    };
    assert_eq!(
        state(&mut m),
        DiskState::Ours,
        "the next export does not ask"
    );
    // Control: the quiet reload wrote nothing back to the toml, so without the sidecar the record is gone and the
    // same JSON is no longer Tessalith's.
    assert!(!std::fs::read_to_string(&toml)
        .unwrap()
        .contains("json_sha256"));
    std::fs::remove_file(d.path().join("textures/_sdc/generated.json")).unwrap();
    assert_ne!(state(&mut m), DiskState::Ours);
}

/// Note FC11 (owner): the sidecar wins over a hand edit of the same key in sdc-project.toml. Reconciling on open is
/// quiet (no unsaved changes, Discard leaves a clean document); the next real Save writes the readable copy.
#[test]
fn the_sidecar_wins_and_reconcile_is_quiet() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    idle_long(&mut m);
    m.save().unwrap();
    idle_long(&mut m);
    let root = d.path().join("textures");
    let toml = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(
        &toml,
        format!("{text}\n[project.cs_pbr_sha256]\n\"a.json\" = \"hand\"\n"),
    )
    .unwrap();
    std::fs::create_dir_all(root.join("_sdc")).unwrap();
    std::fs::write(
        root.join("_sdc/generated.json"),
        r#"{"cs_pbr_sha256":{"a.json":"side"}}"#,
    )
    .unwrap();
    m.reload_documents();
    idle_long(&mut m);
    let doc = m.sets_doc.as_ref().unwrap();
    assert_eq!(
        doc.cs_pbr_shas().get("a.json").map(String::as_str),
        Some("side")
    );
    assert!(!doc.is_dirty(), "open reconciles quietly");
    m.reload_documents();
    idle_long(&mut m);
    assert!(
        !m.sets_doc.as_ref().unwrap().is_dirty(),
        "Discard leaves a clean document"
    );
    assert!(std::fs::read_to_string(&toml).unwrap().contains("hand"));
    // A real edit, then Save: the readable copy follows the sidecar.
    let order: Vec<String> = vec![ROCK_SET.into()];
    m.sets_doc.as_mut().unwrap().set_order(&order);
    assert!(m.sets_doc.as_ref().unwrap().is_dirty());
    m.save().unwrap();
    idle_long(&mut m);
    let saved = std::fs::read_to_string(&toml).unwrap();
    assert!(
        saved.contains("\"side\"") && !saved.contains("\"hand\""),
        "{saved}"
    );

    // A files-only Save must also persist a quiet sidecar difference.
    std::fs::write(&toml, saved.replace("\"side\"", "\"hand\"")).unwrap();
    m.reload_documents();
    idle_long(&mut m);
    m.set_alpha("landscape/rock01.png", engine::config::AlphaPolicy::Blend);
    assert!(!m.sets_doc.as_ref().unwrap().is_dirty());
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(&toml).unwrap(), saved);
}

/// The CS PBR JSON `cs_project` writes for `edid`.
fn cs_json(m: &AppModel, edid: &str) -> std::path::PathBuf {
    m.export_root()
        .join("PBRTextureSets")
        .join(format!("{edid}.json"))
}

/// A project whose `LandscapeRock01.json` (A) is recorded in `sdc-project.toml` only, bound to another EDID (B) now.
fn record_only_in_the_document(dir: &std::path::Path) -> AppModel {
    use sdc_gui::model::cs_pbr::Kind;
    let mut m = cs_project(dir);
    export_through(&mut m);
    idle_long(&mut m);
    assert!(cs_json(&m, "LandscapeRock01").is_file(), "guard: A written");
    m.set_cs_edids(ROCK_SET, Kind::Txst, &["Other01".into()]);
    m.save().unwrap();
    std::fs::remove_file(m.sets_doc.as_ref().unwrap().sidecar_path()).unwrap();
    reopen(&mut m);
    let key = sdc_gui::model::history::record_key(&cs_json(&m, "LandscapeRock01"));
    assert!(
        m.sets_doc
            .as_ref()
            .unwrap()
            .cs_pbr_shas()
            .contains_key(&key),
        "guard: the document alone records A"
    );
    m
}

fn reopen(m: &mut AppModel) {
    m.open_folder(m.root.clone().unwrap());
    idle_long(m);
}

/// Opens the folder afresh, binds A again with another value and exports: A is Tessalith's own, so it is replaced.
fn assert_a_is_replaced(m: &mut AppModel) {
    use sdc_gui::model::cs_pbr::Kind;
    reopen(m);
    let a = cs_json(m, "LandscapeRock01");
    let old = std::fs::read(&a).unwrap();
    m.set_cs_edids(ROCK_SET, Kind::Txst, &["LandscapeRock01".into()]);
    m.set_cs_value(
        ROCK_SET,
        Kind::Txst,
        "roughnessScale",
        Some(serde_json::json!(0.25)),
    );
    m.save().unwrap();
    idle_long(m);
    export_through(m);
    idle_long(m);
    assert!(
        m.export.not_written.is_empty(),
        "A is kept as another program's: {:?}",
        m.export.not_written
    );
    assert_ne!(std::fs::read(&a).unwrap(), old, "{:?}", m.export.notes);
}

/// Note PX: the first write of a sidecar table takes the document's records along. Catches a table made from the run's
/// own paths, which hides A at the next open, where the whole sidecar table wins.
#[test]
fn a_first_sidecar_table_keeps_the_documents_records() {
    let d = tempfile::tempdir().unwrap();
    let mut m = record_only_in_the_document(d.path());
    export_through(&mut m);
    idle_long(&mut m);
    assert!(
        sidecar_record(&m, "cs_pbr_sha256", &cs_json(&m, "Other01")).is_some(),
        "guard: the run made the table: {:?}",
        m.export.notes
    );
    assert_a_is_replaced(&mut m);
}

/// Note PX: the same through the drawer's Overwrite of a malformed sidecar, the other caller that makes tables.
#[test]
fn an_overwritten_sidecar_keeps_the_documents_records() {
    let d = tempfile::tempdir().unwrap();
    let mut m = record_only_in_the_document(d.path());
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    std::fs::write(&side, b"{not json").unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    select_sidecar_rows(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(
        sidecar_record(&m, "cs_pbr_sha256", &cs_json(&m, "Other01")).is_some(),
        "guard: the Overwrite made the table"
    );
    assert_a_is_replaced(&mut m);
}

/// Note PX: only a missing table starts from the document's, and the run's own changes come after it. `existing`: a
/// table another instance took a path from is not filled up again. `same change`: a path removed by the change that
/// makes the table stays removed, at the next open too. Catches a fill-up of any table, and a fill after the changes.
#[test]
fn a_removed_record_stays_removed() {
    use sdc_gui::sets_doc::{HashTable, SetsDoc};
    use std::collections::{BTreeMap, BTreeSet};
    let shas = |keys: &[&str]| -> BTreeMap<String, String> {
        keys.iter()
            .map(|k| (k.to_string(), format!("hash of {k}")))
            .collect()
    };
    let none = BTreeSet::new();
    let on_disk = |dir: &std::path::Path| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(dir.join("_sdc/generated.json")).unwrap()).unwrap()
    };

    let d = tempfile::tempdir().unwrap();
    let mut first = SetsDoc::open(d.path());
    first
        .record_table(HashTable::CsPbr, &shas(&["a", "c"]), &none)
        .unwrap();
    let mut other = SetsDoc::open(d.path());
    other
        .record_table(HashTable::CsPbr, &shas(&["c"]), &none)
        .unwrap();
    first
        .record_table(HashTable::CsPbr, &shas(&["a", "b", "c"]), &none)
        .unwrap();
    assert_eq!(
        on_disk(d.path())["cs_pbr_sha256"],
        serde_json::json!(shas(&["b", "c"])),
        "existing"
    );

    for (new, what) in [(&["b", "c"][..], "same change"), (&[][..], "all removed")] {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("sdc-project.toml"),
            "[project]\ncs_pbr_sha256 = { a = \"hash of a\", c = \"hash of c\" }\n",
        )
        .unwrap();
        let mut s = SetsDoc::open(d.path());
        s.record_table(HashTable::CsPbr, &shas(new), &none).unwrap();
        assert_eq!(
            on_disk(d.path())["cs_pbr_sha256"],
            serde_json::json!(shas(new)),
            "{what}"
        );
        // The document was not saved: its old copy still names `a`.
        assert_eq!(SetsDoc::open(d.path()).cs_pbr_shas(), shas(new), "{what}");
    }
}

/// Note PX: Review's copy of the records starts a missing table as the writer does, so it lists the sidecar the writer
/// makes for a removal alone. Catches a preview that applies the change to an empty table, where nothing changes.
#[test]
fn a_preview_starts_a_missing_table_from_the_document() {
    use sdc_gui::sets_doc::{HashTable, SetsDoc};
    use std::collections::{BTreeMap, BTreeSet};
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("sdc-project.toml"),
        "[project]\ncs_pbr_sha256 = { a = \"1\" }\n",
    )
    .unwrap();
    let mut s = SetsDoc::open(d.path());
    let gone = s.table_changes(HashTable::CsPbr, &BTreeMap::new(), &BTreeSet::new());
    let mut preview = s.record_preview();
    preview.record(&gone);
    assert!(preview.side_changed());
    s.record_changes(&gone).unwrap();
    assert!(s.sidecar_path().is_file(), "the writer writes it too");
}

/// Note PX: the drawer's Overwrite of a malformed sidecar after a run that only removed the last record: the refused
/// run took it out of the document in memory, which was then never saved. Catches a repair that writes no table, so
/// the next open reads the record from `sdc-project.toml` again.
#[test]
fn an_overwritten_sidecar_keeps_a_removal_of_the_last_record() {
    use sdc_gui::sets_doc::{HashTable, SetsDoc, SideWrite};
    use std::collections::{BTreeMap, BTreeSet};
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("sdc-project.toml"),
        "[project]\ncs_pbr_sha256 = { a = \"1\" }\n",
    )
    .unwrap();
    let mut s = SetsDoc::open(d.path());
    let side = s.sidecar_path();
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    std::fs::write(&side, b"{not json").unwrap();
    let refused = s
        .record_table(HashTable::CsPbr, &BTreeMap::new(), &BTreeSet::new())
        .unwrap();
    let SideWrite::Refused { pending, .. } = refused else {
        panic!("guard: {refused:?}");
    };
    let approved = engine::publish::sha256_hex(b"{not json");
    assert_eq!(
        s.overwrite_sidecar(&approved, &pending).unwrap(),
        SideWrite::Written
    );
    assert_eq!(SetsDoc::open(d.path()).cs_pbr_shas(), BTreeMap::new());
}

/// Note PX: two windows and a malformed sidecar. A removes the last record and saves; B then records `b`, which only
/// `sdc-project.toml` holds. Then the sidecar holds `side`. Returns A, its refused changes and B's records.
fn a_stale_window(
    dir: &std::path::Path,
    side: &str,
) -> (
    sdc_gui::sets_doc::SetsDoc,
    sdc_gui::sets_doc::SideChanges,
    std::collections::BTreeMap<String, String>,
) {
    use sdc_gui::sets_doc::{HashTable, SetsDoc, SideWrite};
    use std::collections::{BTreeMap, BTreeSet};
    std::fs::write(
        dir.join("sdc-project.toml"),
        "[project]\ncs_pbr_sha256 = { a = \"1\" }\n",
    )
    .unwrap();
    let none = BTreeSet::new();
    let mut a = SetsDoc::open(dir);
    let file = a.sidecar_path();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"{not json").unwrap();
    let refused = a
        .record_table(HashTable::CsPbr, &BTreeMap::new(), &none)
        .unwrap();
    let SideWrite::Refused { pending, .. } = refused else {
        panic!("guard: {refused:?}");
    };
    a.save(false).unwrap();
    let b_record = BTreeMap::from([("b".to_string(), "2".to_string())]);
    let mut b = SetsDoc::open(dir);
    b.record_table(HashTable::CsPbr, &b_record, &none).unwrap();
    b.save(false).unwrap();
    std::fs::write(&file, side).unwrap();
    (a, pending, b_record)
}

/// A new table would start from A's older document and hide `b` at the next open, in the Overwrite and in an export's
/// own record. Catches a writer that does not look at the file A read, and a check of malformed sidecars alone.
#[test]
fn a_stale_window_starts_no_sidecar_table() {
    use sdc_gui::sets_doc::{HashTable, SetsDoc, SideWrite};
    use std::collections::{BTreeMap, BTreeSet};
    for side in ["{not json", r#"{"copy_sha256":{"x":"1"}}"#] {
        let d = tempfile::tempdir().unwrap();
        let (mut a, pending, b_record) = a_stale_window(d.path(), side);
        let approved = engine::publish::sha256_hex(side.as_bytes());
        assert!(a.overwrite_sidecar(&approved, &pending).is_err(), "{side}");
        assert_eq!(std::fs::read(a.sidecar_path()).unwrap(), side.as_bytes());
        assert_eq!(SetsDoc::open(d.path()).cs_pbr_shas(), b_record, "{side}");
        a.reload();
        assert_eq!(
            a.overwrite_sidecar(&approved, &pending).unwrap(),
            SideWrite::Written
        );
        assert_eq!(SetsDoc::open(d.path()).cs_pbr_shas(), b_record, "{side}");
    }

    let d = tempfile::tempdir().unwrap();
    let side = r#"{"copy_sha256":{"x":"1"}}"#;
    let (mut a, _, b_record) = a_stale_window(d.path(), side);
    let c = BTreeMap::from([("c".to_string(), "3".to_string())]);
    assert!(a
        .record_table(HashTable::CsPbr, &c, &BTreeSet::new())
        .is_err());
    assert_eq!(std::fs::read(a.sidecar_path()).unwrap(), side.as_bytes());
    assert_eq!(SetsDoc::open(d.path()).cs_pbr_shas(), b_record);
}

/// A table that is there takes a stale window's paths: nothing of its document goes in. Catches a check of every write.
#[test]
fn a_stale_window_still_records_in_a_table_that_is_there() {
    use sdc_gui::sets_doc::{HashTable, SideWrite};
    use std::collections::{BTreeMap, BTreeSet};
    let d = tempfile::tempdir().unwrap();
    let (mut a, _, _) = a_stale_window(d.path(), r#"{"cs_pbr_sha256":{"b":"2"}}"#);
    let c = BTreeMap::from([("c".to_string(), "3".to_string())]);
    let wrote = a.record_table(HashTable::CsPbr, &c, &BTreeSet::new());
    assert_eq!(wrote.unwrap(), SideWrite::Written);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(a.sidecar_path()).unwrap())
            .unwrap()["cs_pbr_sha256"],
        serde_json::json!({ "b": "2", "c": "3" })
    );
}

/// The same refusal through the drawer: the question a Save asks about a changed file, and the row stays.
#[test]
fn a_sidecar_overwrite_asks_about_a_changed_project_file() {
    use sdc_gui::model::{Dialog, DocKind};
    let d = tempfile::tempdir().unwrap();
    let mut m = record_only_in_the_document(d.path());
    let doc = m.sets_doc.as_ref().unwrap();
    let (side, toml) = (doc.sidecar_path(), doc.path().to_path_buf());
    std::fs::write(&side, b"{not json").unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    select_sidecar_rows(&mut m);
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, format!("{text}# another window\n")).unwrap();
    m.overwrite_not_written().unwrap();
    assert!(
        matches!(m.dialog, Some(Dialog::ExternalChange(DocKind::Project))),
        "{:?}",
        m.dialog
    );
    assert_eq!(std::fs::read(&side).unwrap(), b"{not json");
    select_sidecar_rows(&mut m);
}

/// Note SH8: the row's retry, over a changed `sdc-project.toml` beside an unsaved rename, asks nothing and writes
/// nothing; the row stays.
#[test]
fn a_sidecar_overwrite_waits_beside_an_unsaved_rename_and_a_changed_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.save().unwrap();
    idle_long(&mut m);
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    std::fs::write(&side, b"{not json").unwrap();
    // A setting the export writes, so that it has a new JSON hash to record.
    m.edit_docs("level", None, false, |_, s| {
        s.set_value(
            "landscape/rock01",
            "specular_level",
            Some(serde_json::json!(0.7)),
        );
    });
    idle_long(&mut m);
    m.save().unwrap();
    export_through(&mut m);
    assert!(m.export.running.is_some(), "premise: the export runs");
    // During the run, or the export saves the rename. The leaf's set holds no setting.
    assert!(rename_inputs(
        &mut m,
        &[("landscape/leaf.png", "landscape/x.png")]
    ));
    idle_long(&mut m);
    select_sidecar_rows(&mut m);
    let rows = m.export.not_written.len();
    let root = m.root.clone().unwrap();
    let toml = root.join("sdc.toml");
    let ours = std::fs::read(&toml).unwrap();
    let mut other = sdc_gui::sets_doc::SetsDoc::open(&root);
    other.set_value(
        "landscape/leaf",
        "specular_level",
        Some(serde_json::json!(0.5)),
    );
    other.save(false).unwrap();
    let project = root.join("sdc-project.toml");
    let theirs = std::fs::read(&project).unwrap();
    m.overwrite_not_written().unwrap();
    assert_eq!(m.dialog, None);
    assert!(m.status_line.contains("next Save"), "{}", m.status_line);
    assert_eq!(m.export.not_written.len(), rows, "the row stays");
    assert_eq!(
        std::fs::read(&toml).unwrap(),
        ours,
        "sdc.toml is not written"
    );
    assert_eq!(std::fs::read(&project).unwrap(), theirs);
}

/// Note RS1: a record that neither file takes is said not to be recorded and waits on its row. Catches the note that says
/// `sdc-project.toml` has it, or will have it with the next Save.
#[test]
fn a_hash_neither_file_took_is_not_said_to_be_recorded() {
    use sdc_gui::model::export::RowKind;
    for (whole, dirty) in [(true, false), (true, true), (false, false), (false, true)] {
        let case = format!("whole {whole}, dirty {dirty}");
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened_plain(d.path());
        m.save().unwrap();
        let key = sdc_gui::model::history::record_key(&pgp_json_path(&m));
        let theirs = if whole {
            "pgp_json_sha256 = 7 # mine".to_string()
        } else {
            format!("pgp_json_sha256 = {{ '{key}' = 7 }} # mine")
        };
        let file = m.sets_doc.as_ref().unwrap().path().to_path_buf();
        let saved = std::fs::read_to_string(&file).unwrap();
        let text = match saved.contains("[project]\n") {
            true => saved.replacen("[project]\n", &format!("[project]\n{theirs}\n"), 1),
            false => format!("[project]\n{theirs}\n\n{saved}"),
        };
        std::fs::write(&file, text).unwrap();
        m.reload_documents();
        idle_long(&mut m);
        let side = m.sets_doc.as_ref().unwrap().sidecar_path();
        std::fs::create_dir_all(side.parent().unwrap()).unwrap();
        std::fs::write(&side, b"{not json").unwrap();
        if dirty {
            m.set_json_value(ROCK_SET, "smooth_angle", Some(serde_json::json!(60.0)));
            idle_long(&mut m);
        }
        export_through(&mut m);
        idle_long(&mut m);
        assert!(m.export.summary.is_some(), "{case}: {:?}", m.review_gate());
        assert!(pgp_json_path(&m).is_file(), "guard: {case}");
        let notes = &m.export.notes;
        assert!(
            !notes
                .iter()
                .any(|n| n == sdc_gui::model::SIDECAR_KEPT || n.starts_with("hash recorded")),
            "{case}: {notes:?}"
        );
        let says = |n: &&String| {
            n.starts_with("hash not recorded") && n.contains("\"project.pgp_json_sha256")
        };
        assert_eq!(notes.iter().filter(says).count(), 1, "{case}: {notes:?}");
        let doc = m.sets_doc.as_ref().unwrap();
        assert!(doc.text().contains(&theirs), "{case}: {}", doc.text());

        for r in &mut m.export.not_written {
            r.selected = matches!(r.kind, RowKind::Sidecar { .. });
        }
        m.overwrite_not_written().unwrap();
        idle_long(&mut m);
        let json = pgp_json_path(&m);
        assert!(
            sidecar_record(&m, "pgp_json_sha256", &json).is_some(),
            "{case}: the record waited"
        );
    }
}

/// The same where `_sdc/generated.json` can't be written at all.
#[test]
fn a_hash_no_file_could_take_waits_on_a_row() {
    use sdc_gui::model::export::RowKind;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.edit_docs("an edit", None, false, |_, s| s.set_json_name(Some("n")));
    m.save().unwrap();
    let file = m.sets_doc.as_ref().unwrap().path().to_path_buf();
    let saved = std::fs::read_to_string(&file).unwrap();
    let text = saved.replacen("[project]\n", "[project]\npgp_json_sha256 = 7\n", 1);
    assert_ne!(text, saved, "guard");
    std::fs::write(&file, text).unwrap();
    m.reload_documents();
    idle_long(&mut m);
    block_sidecar(&m);
    export_through(&mut m);
    idle_long(&mut m);
    let notes = &m.export.notes;
    let says = |n: &String| n.starts_with("hash not recorded") && n.contains("pgp_json_sha256");
    assert!(notes.iter().any(says), "{notes:?}");
    let waits = |r: &&sdc_gui::model::export::NotWrittenRow| matches!(&r.kind, RowKind::Sidecar { pending } if pending.tables.contains_key("pgp_json_sha256"));
    assert_eq!(m.export.not_written.iter().filter(waits).count(), 1);
}

/// Note SJ: the row's Overwrite looks at the folders as they are now, not at what an earlier export's guard found.
#[test]
fn an_overwrite_after_a_refused_export_and_a_repair_writes_the_row() {
    use sdc_gui::model::export::RowKind;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    idle_long(&mut m);
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    std::fs::write(&side, b"{not json").unwrap();
    export_through(&mut m);
    idle_long(&mut m);

    let target = d.path().join("elsewhere/target");
    std::fs::create_dir_all(target.join("inside")).unwrap();
    m.set_target_mod(Some(target.clone())).unwrap();
    idle_long(&mut m);
    let link = pgp_json_path(&m).parent().unwrap().to_path_buf();
    std::fs::remove_dir_all(&link).unwrap();
    crate::command_check::dir_link(&link, &target.join("inside"));
    export_through(&mut m);
    idle_long(&mut m);
    assert!(m.export.error.is_some(), "guard: refused");
    std::fs::remove_dir(&link).unwrap();

    for r in &mut m.export.not_written {
        r.selected = matches!(r.kind, RowKind::Sidecar { .. });
    }
    m.overwrite_not_written().unwrap();
    serde_json::from_slice::<serde_json::Value>(&std::fs::read(&side).unwrap())
        .expect("the overwrite writes valid JSON");
}
