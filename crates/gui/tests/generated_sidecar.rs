//! The JSON hashes are recorded at write time in `<project root>/_sdc/generated.json` (Note FC11). The stale-outputs
//! list these tests once shared a file with is gone (Note FM).
mod support;
use sdc_gui::model::review::{DiskState, JsonKind};
use sdc_gui::model::AppModel;
use std::time::Duration;
use support::*;

const WAIT: Duration = Duration::from_secs(120);
const ROCK_SET: &str = "landscape/rock01";

fn idle(m: &mut AppModel) {
    assert!(m.wait_idle(WAIT), "the model did not settle");
}
/// Task 13: an export whose hash record meets a sidecar that is not JSON keeps the file and lists it as a `Sidecar`
/// row with the hashes it still has to record; Overwrite from the row writes valid JSON holding them, and the list
/// is not stale afterwards. Catches a write that replaces the unreadable file, and a row that drops its pending hashes.
#[test]
fn a_malformed_sidecar_is_listed_and_overwritten_from_its_row() {
    use engine::publish::{sha256_hex, NotWrittenReason};
    use sdc_gui::model::export::RowKind;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    idle(&mut m);
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    std::fs::write(&side, b"{not json").unwrap();
    export_through(&mut m);
    idle(&mut m);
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

/// BD2/P21, superseded: the JSON hash is recorded at write time, so discarding the unsaved edits after an export
/// does not make the next export ask about Tessalith's own JSON.
#[test]
fn json_hash_survives_a_discard() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    export_through(&mut m);
    idle(&mut m);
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
        idle(m);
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
    idle(&mut m);
    m.save().unwrap();
    idle(&mut m);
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
    idle(&mut m);
    let doc = m.sets_doc.as_ref().unwrap();
    assert_eq!(
        doc.cs_pbr_shas().get("a.json").map(String::as_str),
        Some("side")
    );
    assert!(!doc.is_dirty(), "open reconciles quietly");
    m.reload_documents();
    idle(&mut m);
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
    idle(&mut m);
    let saved = std::fs::read_to_string(&toml).unwrap();
    assert!(
        saved.contains("\"side\"") && !saved.contains("\"hand\""),
        "{saved}"
    );

    // A files-only Save must also persist a quiet sidecar difference.
    std::fs::write(&toml, saved.replace("\"side\"", "\"hand\"")).unwrap();
    m.reload_documents();
    idle(&mut m);
    m.set_alpha("landscape/rock01.png", engine::config::AlphaPolicy::Blend);
    assert!(!m.sets_doc.as_ref().unwrap().is_dirty());
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(&toml).unwrap(), saved);
}
