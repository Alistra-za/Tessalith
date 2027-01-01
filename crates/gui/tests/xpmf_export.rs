//! Note GI (XPMF Task 6, design X2, X5): XPMF profiles in a full export, in Review's What will be written, as stale
//! rows (FC11).
use crate::support;
use engine::presets::AlsoTarget;
use sdc_gui::model::history::{record_key, sha256_of};
use sdc_gui::model::review::{DiskState, JsonKind};
use sdc_gui::model::xpmf_json::prepare;
use sdc_gui::model::AppModel;
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};
use support::idle_long;
use support::projects::xpmf::opened_pbr_dir_with;
pub(crate) use support::projects::xpmf::{opened, opened_pbr_dir, set_block, PBR_ID};

const ID: &str = "landscape/rock01";
const FILE: &str = "SKSE/Plugins/XPMF/tessalith_rock01.json";

fn export(m: &mut AppModel) {
    idle_long(m);
    support::export_through(m);
    idle_long(m);
}

fn profile_path(m: &AppModel) -> PathBuf {
    m.output_root().join(FILE)
}

fn notes(m: &AppModel) -> String {
    m.export.notes.join("\n")
}

fn xpmf_lines(m: &AppModel) -> Vec<sdc_gui::model::review::JsonLine> {
    m.review_json()
        .into_iter()
        .filter(|l| l.kind == JsonKind::Xpmf)
        .collect()
}

#[test]
fn export_writes_profile() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert!(
        prepare(&m).is_none(),
        "no block and no record: nothing to do"
    );
    set_block(&mut m, Some(json!({"shelterFade": 40})));
    export(&mut m);
    let f = profile_path(&m);
    let text = std::fs::read_to_string(&f).unwrap_or_else(|e| panic!("{e}; {}", notes(&m)));
    let doc: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["name"], json!(ID));
    assert_eq!(doc["shelterFade"], json!(40));
    assert_eq!(doc["editorIds"], json!(["MatoA", "MatoB"]));
    let shas = m.sets_doc.as_ref().unwrap().xpmf_shas();
    assert_eq!(
        shas.get(&record_key(&f)),
        sha256_of(&f).as_ref(),
        "{shas:?}"
    );
    let doc = m.sets_doc.as_ref().unwrap();
    let side: Json = serde_json::from_slice(&std::fs::read(doc.sidecar_path()).unwrap()).unwrap();
    assert_eq!(
        side["xpmf_sha256"][record_key(&f)].as_str(),
        sha256_of(&f).as_deref(),
        "{side}"
    );
    assert!(
        notes(&m).contains("XPMF profiles written: 1 file"),
        "{}",
        notes(&m)
    );
}

#[test]
fn review_lists_profile() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    set_block(&mut m, Some(json!({"shelterFade": 40})));
    idle_long(&mut m);
    let f = profile_path(&m);
    let l = xpmf_lines(&m);
    assert_eq!(l.len(), 1, "{:?}", m.review_json());
    assert_eq!((l[0].path.clone(), l[0].state), (f.clone(), DiskState::New));
    export(&mut m);
    set_block(&mut m, Some(json!({"shelterFade": 50})));
    idle_long(&mut m);
    assert_eq!(xpmf_lines(&m)[0].state, DiskState::Ours, "will be replaced");
    export(&mut m);
    let text = std::fs::read_to_string(&f).unwrap();
    assert!(
        text.contains("\"shelterFade\": 50"),
        "{text}; {}",
        notes(&m)
    );
    assert_eq!(xpmf_lines(&m)[0].state, DiskState::Ours);

    // Review Focus 2: a profile Tessalith did not write is listed as edited and kept by the export.
    let d2 = tempfile::tempdir().unwrap();
    let mut m = opened(d2.path());
    set_block(&mut m, Some(json!({})));
    idle_long(&mut m);
    let f = profile_path(&m);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, "{\"name\": \"theirs\"}").unwrap();
    // The cached lines key on the document: an edit reads the file again.
    set_block(&mut m, Some(json!({"shelterFade": 30})));
    idle_long(&mut m);
    assert_eq!(xpmf_lines(&m)[0].state, DiskState::Edited);
    export(&mut m);
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "{\"name\": \"theirs\"}"
    );
    assert!(
        m.export
            .notes
            .iter()
            .any(|n| n.contains("tessalith_rock01.json")
                && n.contains("kept as edited outside Tessalith")),
        "{}",
        notes(&m)
    );
    assert!(m.sets_doc.as_ref().unwrap().xpmf_shas().is_empty());
}

/// The Task 5 ruling: removing the last block leaves the old profile in place, and the export says so.
#[test]
fn an_orphaned_profile_is_left_in_place_with_a_note() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    set_block(&mut m, Some(json!({})));
    export(&mut m);
    let f = profile_path(&m);
    assert!(f.is_file(), "{}", notes(&m));
    set_block(&mut m, None);
    m.replan();
    idle_long(&mut m);
    assert!(
        prepare(&m).is_some(),
        "a record with no block still reports"
    );
    std::fs::write(&f, "{}\n").unwrap();
    m.replan();
    idle_long(&mut m);
    // The export leaves it in place and says so. The changed profile plans again, so this click ends in Review.
    export(&mut m);
    assert!(m.review.is_some(), "{}", notes(&m));
    m.export_from_review();
    idle_long(&mut m);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "{}\n");
    assert!(
        notes(&m).contains("no set writes this XPMF profile any more"),
        "{}",
        notes(&m)
    );
}

fn read_doc(p: &Path) -> Json {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{p:?}: {e}")))
        .unwrap()
}

/// Final review I1b (owner ruling, Note GI27): with Vanilla ticked, the Vanilla folder gets the Projected noise, the
/// Detail normal and a `pbr = false` copy of a PBR Landscape set's profile. The copy's default textures are the
/// Vanilla folder's files, typed values stay as typed, and `specularMult` is kept. No tick, no copy; a set left out of
/// Also gets none.
#[test]
fn also_vanilla_gets_a_pbr_false_copy_and_the_two_maps() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    m.sets_doc.as_mut().unwrap().set_xpmf(
        PBR_ID,
        json!({"pbr": true, "shelterFade": 40, "specularMult": 0.7, "detailNormalTexture": "textures/custom/detail.dds",
                "materialUVScale": 80, "detailUVScale": 20.5})
            .as_object()
            .cloned(),
    );
    idle_long(&mut m);
    assert!(prepare(&m).unwrap().vanilla.is_none(), "no tick, no copy");
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    assert!(m.also_on(), "{}", m.status_line);
    let p = prepare(&m).unwrap();
    assert_eq!(
        p.vanilla.as_ref().map(|v| v.files.len()),
        Some(1),
        "{:?}",
        p.notes
    );
    assert!(
        !p.notes.iter().any(|n| n.contains("Vanilla")),
        "the I1 note is gone: {:?}",
        p.notes
    );
    m.set_skip_also(PBR_ID, true);
    idle_long(&mut m);
    assert_eq!(
        prepare(&m).unwrap().vanilla.unwrap().files.len(),
        0,
        "a set left out of Also"
    );
    m.set_skip_also(PBR_ID, false);
    idle_long(&mut m);
    export(&mut m);
    let [pbr, van, _] = m.also_folders();
    let main = read_doc(&pbr.join(FILE));
    assert_eq!(main["pbr"], json!(true), "{}", notes(&m));
    assert!(main.get("specularMult").is_none());
    assert_eq!(main["materialUVScale"], json!(80));
    assert_eq!(main["detailUVScale"], json!(20.5));
    assert_eq!(
        main["diffuseTexture"],
        json!("textures/pbr/landscape/rock01.dds")
    );
    let copy = read_doc(&van.join(FILE));
    // A typed `pbr = true` is the PBR file's; the Vanilla copy is false whatever the block says.
    assert_eq!(copy["pbr"], json!(false));
    assert_eq!(copy["specularMult"], json!(0.7));
    assert_eq!(copy["shelterFade"], json!(40));
    assert_eq!(copy["materialUVScale"], json!(80));
    assert_eq!(copy["detailUVScale"], json!(20.5));
    assert_eq!(copy["editorIds"], json!(["MatoA", "MatoB"]), "{copy}");
    assert_eq!(copy["name"], main["name"]);
    // The defaults are the Vanilla folder's files; a typed texture stays as typed.
    assert_eq!(
        copy["diffuseTexture"],
        json!("textures/landscape/rock01.dds")
    );
    assert_eq!(
        copy["normalTexture"],
        json!("textures/landscape/rock01_n.dds")
    );
    assert_eq!(
        copy["noiseTexture"],
        json!("textures/landscape/rock01_noise.dds")
    );
    assert_eq!(
        copy["detailNormalTexture"],
        json!("textures/custom/detail.dds")
    );
    for t in ["rock01", "rock01_n", "rock01_noise", "rock01_detail"] {
        assert!(
            van.join(format!("textures/landscape/{t}.dds")).is_file(),
            "{t}: {}",
            notes(&m)
        );
    }
    let shas = m.sets_doc.as_ref().unwrap().xpmf_shas();
    assert_eq!(
        shas.get(&record_key(&van.join(FILE))),
        sha256_of(&van.join(FILE)).as_ref(),
        "{shas:?}"
    );
}

/// The same for a set outside `textures/pbr`, whose files the PBR folder alone has there: the copy names the files the
/// Vanilla folder got.
#[test]
fn the_vanilla_copy_of_a_set_outside_pbr_names_the_vanilla_files() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    set_block(&mut m, Some(json!({})));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    for name in ["rock01", "stone"] {
        m.set_output_name(ID, (name != "rock01").then_some(name))
            .unwrap();
        export(&mut m);
        let [pbr, van, _] = m.also_folders();
        let main = read_doc(&pbr.join(FILE));
        let copy = read_doc(&van.join(FILE));
        for (key, tail) in [
            ("diffuseTexture", ""),
            ("normalTexture", "_n"),
            ("noiseTexture", "_noise"),
            ("detailNormalTexture", "_detail"),
        ] {
            let at = format!("textures/landscape/{name}{tail}.dds");
            assert_eq!(copy[key], json!(at), "{key}");
            assert!(van.join(&at).is_file(), "{at}: {}", notes(&m));
            assert_ne!(main[key], copy[key], "premise: {key}");
        }
    }
}

/// A set under `textures/pbr` keeps the spelling of its files in the copy.
#[test]
fn the_vanilla_copy_spells_the_files_as_the_main_one() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    let folder = d.path().join("textures/pbr/landscape");
    for f in std::fs::read_dir(&folder).unwrap().flatten() {
        let name = f.file_name().to_string_lossy().replace("rock01", "Rock01");
        std::fs::rename(f.path(), folder.join(name)).unwrap();
    }
    m.replan();
    idle_long(&mut m);
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_xpmf(PBR_ID, Some(Default::default()));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    let p = prepare(&m).unwrap();
    let main: Json = serde_json::from_str(&p.files[0].1).unwrap();
    let copy: Json = serde_json::from_str(&p.vanilla.unwrap().files[0].1).unwrap();
    for key in ["diffuseTexture", "normalTexture", "noiseTexture"] {
        let at = main[key].as_str().unwrap();
        assert!(at.contains("/Rock01"), "premise: {at}");
        assert_eq!(copy[key], json!(at.replace("/pbr/", "/")), "{key}");
    }
}

/// Without the tick an export writes no Vanilla folder and no copy.
#[test]
fn no_vanilla_copy_without_the_tick() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_xpmf(PBR_ID, json!({}).as_object().cloned());
    // As the card's edit does (Note SG).
    m.replan();
    export(&mut m);
    assert!(m.output_root().join(FILE).is_file(), "{}", notes(&m));
    assert!(!m.also_folders()[1].exists());
    assert!(!notes(&m).contains("Vanilla"), "{}", notes(&m));
}

/// I1b fix round 1, Important 1: a main profile the schema refuses keeps its record as `refused`; the Vanilla copy of a
/// set that qualifies does the same, so a recorded copy is not reported as an orphan (nor its record dropped).
#[test]
fn a_refused_profile_does_not_orphan_the_recorded_vanilla_copy() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_xpmf(PBR_ID, json!({"shelterFade": 500}).as_object().cloned());
    idle_long(&mut m);
    assert!(m.also_on(), "{}", m.status_line);
    let p = prepare(&m).unwrap();
    assert!(
        p.files.is_empty() && p.refused == [FILE.to_string()],
        "{p:?}"
    );
    let van = p.vanilla.as_ref().expect("the tick gives a Vanilla child");
    assert_eq!(van.refused, [FILE.to_string()]);
    let path = van.root.join(FILE);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "{}\n").unwrap();
    let rec: std::collections::BTreeMap<String, String> =
        [(record_key(&path), sha256_of(&path).unwrap())].into();
    let mut fin = sdc_gui::model::export::Finishing::default();
    let out =
        sdc_gui::model::xpmf_json::finish(&p, &rec, &Default::default(), &mut fin, &mut vec![]);
    let notes = fin.notes;
    assert!(
        !notes.iter().any(|n| n.contains("no set writes")),
        "{notes:?}"
    );
    assert!(out.contains_key(&record_key(&path)), "{out:?}");
}

/// I1b fix round 1, Minor 4: the copy is built only for a set the Vanilla derive keeps (`keeps_landscape`): a DDS member
/// is never re-encoded, so the derive skips the set (M9); a set left out of Also is skipped too. Neither gets a copy
/// (nor a "not exported" note about a Vanilla file that will never exist), and a recorded one is an orphan.
#[test]
fn a_set_the_vanilla_derive_skips_gets_no_copy() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir_with(d.path(), |r| {
        // A 4x4 A8R8G8B8 DDS beside the set (the `_p`): the derive step skips the set.
        let mut b: Vec<u8> = b"DDS ".to_vec();
        let mut u = |v: u32| b.extend_from_slice(&v.to_le_bytes());
        for v in [124, 0x100F, 4, 4, 16, 0, 0] {
            u(v);
        }
        for _ in 0..11 {
            u(0);
        }
        for v in [
            32,
            0x41,
            0,
            32,
            0x00ff_0000,
            0x0000_ff00,
            0x0000_00ff,
            0xff00_0000,
            0x1000,
            0,
            0,
            0,
            0,
        ] {
            u(v);
        }
        b.extend(std::iter::repeat_n(0x80u8, 64));
        std::fs::write(r.join("rock01_p.dds"), b).unwrap();
    });
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_xpmf(PBR_ID, json!({}).as_object().cloned());
    idle_long(&mut m);
    assert!(m.also_on(), "{}", m.status_line);
    let p = prepare(&m).unwrap();
    assert_eq!(
        p.files.len(),
        1,
        "the PBR file is still written: {:?}",
        p.notes
    );
    let van = p.vanilla.as_ref().unwrap();
    assert!(van.files.is_empty() && van.refused.is_empty(), "{van:?}");
}

/// Final review I2 for profiles (Note FM): with Also on, the profile written into the PBR folder is this export's, so the
/// walk of the folders does not note it as a file it did not write.
#[test]
fn the_profile_is_not_noted_as_unwritten() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    assert!(m.also_on(), "{}", m.status_line);
    set_block(&mut m, Some(json!({})));
    export(&mut m);
    let pbr = m.also_folders()[0].clone();
    assert!(pbr.join(FILE).is_file(), "{}", notes(&m));
    let name = pbr.file_name().unwrap().to_string_lossy().into_owned();
    let entry = format!("{name}/{FILE}");
    assert!(
        !m.export.notes.iter().any(|n| n.starts_with(&entry)),
        "{entry}: {:?}",
        m.export.notes
    );
}
/// End to end: a cancelled export, and one with a failed job, write no profile and record no hash.
#[test]
fn a_cancelled_or_failed_export_writes_no_profile() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    set_block(&mut m, Some(json!({})));
    idle_long(&mut m);
    let f = profile_path(&m);
    support::export_through(&mut m);
    assert!(m.export.running.is_some(), "the export started");
    m.cancel_export();
    idle_long(&mut m);
    let s = m.export.summary.as_ref().expect("a cancelled export ends");
    assert!(!s.cancelled.is_empty(), "the cancel came too late: {s:?}");
    assert!(!f.exists(), "{}", notes(&m));
    assert!(
        notes(&m).contains("XPMF profiles not written: the export did not finish"),
        "{}",
        notes(&m)
    );
    assert!(m.sets_doc.as_ref().unwrap().xpmf_shas().is_empty());
    // A failed job: a planned source that no longer decodes, with its size and mtime kept so the export does not
    // re-plan it first.
    let src = d.path().join("textures/landscape/rock01_roughness.png");
    let mtime = std::fs::metadata(&src).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&src).unwrap();
    bytes[..8].copy_from_slice(b"notapng!");
    std::fs::write(&src, &bytes).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&src)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    // Note SQ: the plan on screen does not know yet, so the first Export asks again.
    export(&mut m);
    assert_eq!(
        m.status_note.as_deref(),
        Some("The plan changed. Check the list and press Export again."),
        "the first press is refused"
    );
    export(&mut m);
    let s = m.export.summary.as_ref().unwrap();
    assert!(
        s.cancelled.is_empty() && s.failed > 0,
        "{s:?}; {}",
        notes(&m)
    );
    assert!(!f.exists(), "{}", notes(&m));
    assert!(
        notes(&m).contains("XPMF profiles not written: the export did not finish"),
        "{}",
        notes(&m)
    );
    assert!(m.sets_doc.as_ref().unwrap().xpmf_shas().is_empty());
}

/// A failed or cancelled export writes no profile (`finish_xpmf` on its own).
#[test]
fn failed_export_writes_no_profile() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    export(&mut m);
    set_block(&mut m, Some(json!({})));
    idle_long(&mut m);
    let f = profile_path(&m);
    for failed in [true, false] {
        let p = prepare(&m).unwrap();
        assert_eq!(p.files.len(), 1, "{:?}", p.notes);
        let s = m.export.summary.as_mut().unwrap();
        if failed {
            s.failed = 1;
        } else {
            s.failed = 0;
            s.cancelled.push("x.png".into());
        }
        m.export.notes.clear();
        m.finish_xpmf(Some(p));
        assert!(!f.exists());
        assert!(
            notes(&m).contains("XPMF profiles not written: the export did not finish"),
            "{}",
            notes(&m)
        );
    }
    assert!(m.sets_doc.as_ref().unwrap().xpmf_shas().is_empty());
}

/// Note FW1 (T24), the production flow: a real Also export where one Vanilla file fails (its folder is a file) still
/// writes the PBR folder's profile, because the XPMF profile answers to the PBR phase.
#[test]
fn a_failed_vanilla_file_still_writes_the_pbr_folders_profile() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    set_block_pbr(&mut m);
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    let [pbr, van, _] = m.also_folders();
    // Note HQ1: the Vanilla phase's output root is `<folder>\textures`, so the file's folder below it is the file.
    std::fs::create_dir_all(van.join("textures")).unwrap();
    std::fs::write(van.join("textures/landscape"), b"not a folder").unwrap();
    export(&mut m);
    let s = m.export.summary.as_ref().expect("the export ended");
    assert!(
        s.failed > 0,
        "the Vanilla file did not fail: {s:?}; {}",
        notes(&m)
    );
    assert!(pbr.join(FILE).is_file(), "{}", notes(&m));
}

/// Note FW1: a failed PBR phase (here fed to the model as the worker's `AlsoFinished` does) skips the profile and the
/// note names the phase; so does an engine error in it.
#[test]
fn a_failed_pbr_phase_skips_the_profile_and_names_it() {
    use engine::also::Phase::*;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    set_block(&mut m, Some(json!({"shelterFade": 40})));
    export(&mut m);
    let f = profile_path(&m);
    std::fs::remove_file(&f).unwrap();
    for error in [None, Some((Pbr, "boom".to_string(), 2))] {
        let phases = [Pbr, Vanilla]
            .into_iter()
            .map(|p| {
                let failed = u32::from(p == Pbr && error.is_none());
                (
                    p,
                    engine::api::BatchSummary {
                        failed,
                        ..Default::default()
                    },
                )
            })
            .collect();
        m.also_finished_with(engine::also::AlsoSummary {
            phases,
            copied: 0,
            sets: vec![],
            folders: Default::default(),
            notes: vec![],
            helper_lines: vec![],
            cancelled_after: None,
            error,
            unmade: vec![],
            not_run: vec![],
        });
        m.export.notes.clear();
        m.finish_xpmf(prepare(&m));
        assert!(!f.exists());
        assert!(
            notes(&m).contains("XPMF profiles not written: the PBR phase failed"),
            "{}",
            notes(&m)
        );
    }
}

fn set_block_pbr(m: &mut AppModel) {
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_xpmf(PBR_ID, json!({"shelterFade": 40}).as_object().cloned());
    idle_long(m);
}

/// "Skip vanilla/CM for this set": the Vanilla folder's profile is left out, the main one is not. Catches the copy
/// named by nothing.
#[test]
fn a_skipped_vanilla_copy_is_an_omission_of_its_own() {
    use engine::outcome::{FileKind, FileState, Omission};
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    let block = json!({"shelterFade": 40}).as_object().cloned();
    m.sets_doc.as_mut().unwrap().set_xpmf(PBR_ID, block);
    m.set_skip_also(PBR_ID, true);
    idle_long(&mut m);
    let xpmf = |m: &AppModel| -> (Vec<FileState>, Vec<Omission>) {
        let files = m.export.files.iter().filter(|f| f.kind == FileKind::Xpmf);
        let omissions = m.export.omissions.iter();
        let omissions = omissions.filter(|o| o.kind == FileKind::Xpmf);
        (
            files.map(|f| f.state).collect(),
            omissions.cloned().collect(),
        )
    };
    export(&mut m);
    assert_eq!(
        xpmf(&m),
        (vec![FileState::Created], vec![]),
        "no tick, no copy"
    );
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    export(&mut m);
    let [pbr, vanilla, _] = m.also_folders();
    assert!(pbr.join(FILE).is_file() && !vanilla.join(FILE).exists());
    let why = "Vanilla folder: skipped for this set";
    let skipped = Omission {
        failure: false,
        ..Omission::failure(FileKind::Xpmf, PBR_ID, why)
    };
    assert_eq!(xpmf(&m).1, [skipped]);
    assert_eq!(
        xpmf(&m).0.len(),
        1,
        "the main profile: {:?}",
        m.export.files
    );
}

/// The files under `dir`, with their bytes.
fn contents(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let files = walkdir::WalkDir::new(dir).into_iter().map(|e| e.unwrap());
    let files = files.filter(|e| e.file_type().is_file());
    files
        .map(|e| (e.path().to_owned(), std::fs::read(e.path()).unwrap()))
        .collect()
}

/// An export of one set runs no Also export, so the Vanilla folder may be the target mod: nothing in it changes, and
/// nothing is said of it. Catches a copy prepared by the tick alone, whose old textures let it be written.
#[test]
fn an_export_of_one_set_leaves_the_vanilla_folder_alone() {
    use engine::outcome::FileKind;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    let fade = |m: &mut AppModel, n: i32| {
        let block = json!({"shelterFade": n}).as_object().cloned();
        m.sets_doc.as_mut().unwrap().set_xpmf(PBR_ID, block);
    };
    fade(&mut m, 40);
    m.set_also_location(&d.path().join("mods"));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    export(&mut m);
    let [pbr, vanilla, _] = m.also_folders();
    let before = contents(&vanilla);
    assert!(before.contains_key(&vanilla.join(FILE)), "{}", notes(&m));
    let record = |m: &AppModel| {
        let shas = m.sets_doc.as_ref().unwrap().xpmf_shas();
        shas.get(&record_key(&vanilla.join(FILE))).cloned()
    };
    let sha = record(&m);
    assert!(sha.is_some(), "guard: recorded");
    m.set_also_tick(AlsoTarget::Vanilla, false);
    m.set_target_mod(Some(vanilla.clone())).unwrap();
    m.set_also_tick(AlsoTarget::Vanilla, true);
    for (n, skip) in [(50, false), (60, true)] {
        fade(&mut m, n);
        m.set_skip_also(PBR_ID, skip);
        idle_long(&mut m);
        let views = sdc_gui::model::sets::set_views(&m);
        let key = views.iter().find(|v| v.id == PBR_ID).unwrap().key.clone();
        m.export_sets([key].into(), "Export set".into());
        if m.review.is_some() {
            assert_eq!(
                xpmf_lines(&m).len(),
                1,
                "Review lists the main profile only"
            );
            m.export_from_review();
        }
        idle_long(&mut m);
        assert!(m.export.summary.is_some(), "{}", m.status_line);
        assert_eq!(
            read_doc(&pbr.join(FILE))["shelterFade"],
            json!(n),
            "{}",
            notes(&m)
        );
        assert_eq!(contents(&vanilla), before);
        assert_eq!(record(&m), sha);
        let inside = |f: &&engine::outcome::FileOutcome| f.path.starts_with(&vanilla);
        assert_eq!(m.export.files.iter().find(inside), None);
        let omitted = m.export.omissions.iter().find(|o| o.kind == FileKind::Xpmf);
        assert_eq!(omitted, None);
    }
}

fn dds_format(path: &Path) -> engine::dds::DdsPixelFormat {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    engine::dds::read_dds(&bytes).unwrap().format
}

/// Note SG: the projected-material shader reads an XPMF profile's normals with their stored blue, so the file a profile
/// names, by default or by a typed path, keeps BC7 by default, and the plan follows the profile, undo included.
#[test]
fn a_normal_an_xpmf_profile_names_keeps_bc7() {
    use engine::config::Format;
    let normal = "pbr/landscape/rock01_normal.png";
    let format = |m: &AppModel| m.item(normal).unwrap().job.as_ref().unwrap().profile.format;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    assert_eq!(format(&m), Format::Bc5, "no profile reads it");

    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    assert_eq!(format(&m), Format::Bc7, "the default normalTexture");
    export(&mut m);
    let doc: Json =
        serde_json::from_slice(&std::fs::read(profile_path(&m)).expect("the profile")).unwrap();
    let named = doc["normalTexture"]
        .as_str()
        .expect("normalTexture")
        .to_string();
    assert_eq!(
        dds_format(&m.output_root().join(&named)),
        engine::dds::DdsPixelFormat::Bc7 { srgb: false }
    );

    m.undo();
    idle_long(&mut m);
    // The block is gone and the profile it wrote stays on disk: what that names stays BC7 through the next export.
    assert_eq!(format(&m), Format::Bc7, "the profile left on disk");
    let dds = m.output_root().join(&named);
    let bc7 = engine::dds::DdsPixelFormat::Bc7 { srgb: false };
    export(&mut m);
    assert_eq!(dds_format(&dds), bc7, "second export");
    assert!(profile_path(&m).is_file());
    // A profile that can no longer be read still counts for the normals it was known to name.
    std::fs::write(profile_path(&m), "not json").unwrap();
    export(&mut m);
    assert_eq!(dds_format(&dds), bc7, "unreadable");

    std::fs::remove_file(profile_path(&m)).unwrap();
    export(&mut m);
    assert_eq!(
        dds_format(&dds),
        engine::dds::DdsPixelFormat::Bc5,
        "profile deleted"
    );
    assert_eq!(format(&m), Format::Bc5);

    // Typed: the default is off (""), and the same file is named as the detail normal.
    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    m.set_xpmf_value(PBR_ID, "normalTexture", Some(json!("")));
    idle_long(&mut m);
    assert_eq!(format(&m), Format::Bc5, "normalTexture is the game's own");
    m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!(named)));
    idle_long(&mut m);
    assert_eq!(format(&m), Format::Bc7, "a typed path");
}

/// Note SG (review C2): a profile that names another set's normal waits while that file is still BC5 and the set is
/// outside the run.
#[test]
fn a_profile_waits_for_a_lender_whose_file_is_still_bc5() {
    use engine::config::{GreenConvention, Subtype};
    use sdc_gui::model::Answer;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir_with(d.path(), |r| {
        for name in ["moss.png", "moss_normal.png"] {
            std::fs::copy(r.join("rock01_normal.png"), r.join(name)).unwrap();
        }
    });
    let moss = "pbr/landscape/moss_normal.png";
    m.decide(
        "pbr/landscape/moss.png",
        Answer::Subtype(Subtype::PbrAlbedo),
    );
    m.decide(moss, Answer::Subtype(Subtype::PbrNormal));
    m.decide(moss, Answer::Green(GreenConvention::Directx));
    idle_long(&mut m);
    export(&mut m);
    let dds = m.item(moss).unwrap().job.as_ref().unwrap().output.clone();
    assert_eq!(
        dds_format(&dds),
        engine::dds::DdsPixelFormat::Bc5,
        "premise"
    );
    let rel = dds.strip_prefix(m.output_root()).unwrap();
    let named = rel.to_string_lossy().replace('\\', "/");

    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!(named)));
    idle_long(&mut m);
    let key = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.id == PBR_ID)
        .unwrap()
        .key
        .clone();
    m.export_sets([key].into(), "Export rock01".into());
    if m.review.is_some() {
        m.export_from_review();
    }
    idle_long(&mut m);
    assert_eq!(dds_format(&dds), engine::dds::DdsPixelFormat::Bc5);
    assert!(!profile_path(&m).exists(), "held");
    let said = format!("{:?} {}", m.export.files, notes(&m));
    assert!(said.contains("export pbr/landscape/moss too"), "{said}");

    export(&mut m);
    assert_eq!(
        dds_format(&dds),
        engine::dds::DdsPixelFormat::Bc7 { srgb: false }
    );
    assert!(profile_path(&m).is_file(), "{}", notes(&m));
}

/// `mods/MyMod/textures/landscape/rock01` and its noise, opened at `mods`: a mod folder stands above `textures`.
fn in_a_mod_folder(dir: &Path, other: bool) -> (AppModel, String) {
    let textures = |name: &str| dir.join("mods").join(name).join("textures/landscape");
    let mine = textures("MyMod");
    support::colour(&mine.join("rock01.png"), 90);
    image::ImageBuffer::from_fn(64, 64, |x, y| image::Luma([((x + y) * 2) as u8]))
        .save(mine.join("rock01_noise.png"))
        .unwrap();
    if other {
        support::colour(&textures("Other").join("rock01.png"), 40);
    }
    let mut m = support::opened_as_the_app(dir.join("mods"), dir.join("export"));
    for name in ["MyMod", "Other"].into_iter().take(1 + usize::from(other)) {
        m.decide(
            &format!("{name}/textures/landscape/rock01.png"),
            sdc_gui::model::Answer::Subtype(engine::config::Subtype::Diffuse),
        );
    }
    idle_long(&mut m);
    let id = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.id.to_lowercase().starts_with("mymod/"))
        .expect("the set of MyMod")
        .id
        .clone();
    m.set_shader(&id, Some(engine::shader::Shader::Landscape.into()));
    idle_long(&mut m);
    let block = json!({"editorIds": ["MatoA"]});
    let block = block.as_object().unwrap().clone();
    m.sets_doc.as_mut().unwrap().set_xpmf(&id, Some(block));
    idle_long(&mut m);
    (m, id)
}

/// Note SZ: the profile names textures from `textures/`, not by their folder in the export.
#[test]
fn a_mod_folder_above_textures_is_not_in_the_profile() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = in_a_mod_folder(d.path(), false);
    export(&mut m);
    let dds = m.output_root().join("MyMod/textures/landscape/rock01.dds");
    assert!(dds.is_file(), "premise");
    let f = m
        .output_root()
        .join("SKSE/Plugins/XPMF/tessalith_rock01.json");
    assert!(f.is_file(), "{}", notes(&m));
    let doc = read_doc(&f);
    assert_eq!(doc["diffuseTexture"], "textures/landscape/rock01.dds");
    assert_eq!(doc["noiseTexture"], "textures/landscape/rock01_noise.dds");
}

/// Two mod folders have one game path. Catches a map by game path alone, which keeps the later folder's file.
#[test]
fn another_mods_file_at_the_same_game_path_does_not_stand_in() {
    let d = tempfile::tempdir().unwrap();
    let (m, _) = in_a_mod_folder(d.path(), true);
    let pending = prepare(&m).expect("a profile");
    let own = &pending.own_textures["SKSE/Plugins/XPMF/tessalith_rock01.json"];
    assert!(
        own.iter()
            .any(|t| t == "MyMod/textures/landscape/rock01.dds"),
        "{own:?}"
    );
    assert!(own.iter().all(|t| !t.starts_with("Other/")), "{own:?}");
}

/// An XPMF project with a second set, `pbr/landscape/moss`, and the path of the file its normal is written to.
pub(crate) fn with_moss(dir: &Path) -> (AppModel, PathBuf, String) {
    use engine::config::{GreenConvention, Subtype};
    use sdc_gui::model::Answer;
    let mut m = opened_pbr_dir_with(dir, |r| {
        for name in ["moss.png", "moss_normal.png"] {
            std::fs::copy(r.join("rock01_normal.png"), r.join(name)).unwrap();
        }
    });
    let moss = "pbr/landscape/moss_normal.png";
    m.decide(
        "pbr/landscape/moss.png",
        Answer::Subtype(Subtype::PbrAlbedo),
    );
    m.decide(moss, Answer::Subtype(Subtype::PbrNormal));
    m.decide(moss, Answer::Green(GreenConvention::Directx));
    idle_long(&mut m);
    let dds = m.item(moss).unwrap().job.as_ref().unwrap().output.clone();
    let rel = dds.strip_prefix(m.output_root()).unwrap();
    let named = rel.to_string_lossy().replace('\\', "/");
    (m, dds, named)
}

fn record_reader(m: &mut AppModel, path: &Path, pgp: bool, named: &str) {
    use sdc_gui::sets_doc::HashTable;
    let (table, doc) = if pgp {
        (
            HashTable::Pgp,
            json!([{"multilayer": true, "coat_normal": true, "slot7": named.replace('/', "\\")}]),
        )
    } else {
        (HashTable::Xpmf, json!({"normalTexture": named}))
    };
    std::fs::write(path, doc.to_string()).unwrap();
    let record = [(record_key(path), sha256_of(path).unwrap())].into();
    m.sets_doc
        .as_mut()
        .unwrap()
        .record_table(table, &record, &Default::default())
        .unwrap();
}

#[cfg(windows)]
#[test]
fn a_locked_first_read_stops_only_a_two_channel_normal() {
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::pbr_export::export_blocks;
    use std::os::windows::fs::OpenOptionsExt;
    for pgp in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, dds, named) = with_moss(d.path());
        m.defer_profile_answers = true;
        let path = d.path().join("reader.json");
        record_reader(&mut m, &path, pgp, &named);
        let lock = || {
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&path)
                .unwrap()
        };
        let held = lock();
        assert!(export_blocks(&m).is_empty());
        export(&mut m);
        assert!(
            !dds.exists(),
            "wrote {:?} despite locked reader",
            dds_format(&dds)
        );
        let blocks = export_blocks(&m);
        assert!(
            blocks
                .iter()
                .any(|b| b.text.contains("reader.json") && b.text.contains("try again")),
            "{blocks:?}"
        );
        m.close_review();
        m.set_format(
            "pbr/landscape/rock01_normal.png",
            Format::Bc7,
            ColorTag::Unorm,
        );
        idle_long(&mut m);
        export_only(&mut m, PBR_ID);
        assert!(
            m.item("pbr/landscape/rock01_normal.png")
                .unwrap()
                .job
                .as_ref()
                .unwrap()
                .output
                .exists(),
            "{}",
            m.status_line
        );
        drop(held);
        export(&mut m);
        let bc7 = engine::dds::DdsPixelFormat::Bc7 { srgb: false };
        assert_eq!(dds_format(&dds), bc7);
        std::fs::remove_file(&dds).unwrap();
        std::fs::write(
            &path,
            format!("{} ", std::fs::read_to_string(&path).unwrap()),
        )
        .unwrap();
        let _held = lock();
        export(&mut m);
        assert_eq!(dds_format(&dds), bc7, "last known answer");
    }
}

fn edited_reader(dir: &Path) -> (AppModel, PathBuf, PathBuf, String) {
    let (mut m, dds, named) = with_moss(dir);
    m.defer_profile_answers = true;
    let path = dir.join("reader.json");
    record_reader(&mut m, &path, false, "");
    m.save().unwrap();
    m.reload_documents();
    idle_long(&mut m);
    (m, dds, path, named)
}

fn edit_reader(path: &Path, named: &str) {
    std::fs::write(path, json!({"normalTexture": named}).to_string()).unwrap();
}

fn checks() -> u64 {
    sdc_gui::model::hot_calls(sdc_gui::model::Hot::ProfileChecks)
}

fn settled_export(entry: &str) {
    use crate::partial_export::{group, keys};
    use sdc_gui::ui::actions;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::ready_project(d.path(), &["a", "b", "c"]);
    m.defer_profile_answers = true;
    let reader = d.path().join("reader.json");
    record_reader(&mut m, &reader, false, "");
    group(&mut m, "Pair", &["g/a", "g/b"]);
    m.set_export_without_review(true);
    idle_long(&mut m);
    assert!(m.writes_without_review());
    let before = checks();
    match entry {
        "set" => m.export_sets(keys(&m, &["g/a"]), "Export set".into()),
        "group" => m.export_group("Pair"),
        "header" => m.header_export_clicked(),
        "action" => {
            assert!(actions::keys_text("export").is_empty());
            actions::run("export", &mut m, &Default::default());
        }
        "direct" => m.export_clicked(),
        _ => unreachable!(),
    }
    assert!(m.review.is_none(), "{entry} opened Review");
    assert!(m.export_queued() && m.export.running.is_none(), "{entry}");
    idle_long(&mut m);
    assert!(m.review.is_none(), "{entry}: {}", m.status_line);
    let wrote = |name| {
        m.output_root()
            .join(format!("textures/g/{name}.dds"))
            .is_file()
    };
    assert!(wrote("a"), "{entry}: {}", m.status_line);
    assert_eq!(wrote("b"), entry != "set", "{entry}");
    assert_eq!(wrote("c"), !matches!(entry, "set" | "group"), "{entry}");
    assert_eq!(
        checks() - before,
        2,
        "one check before and one after {entry}"
    );
}

#[test]
fn a_deferred_reader_keeps_export_set_out_of_review() {
    settled_export("set");
}

#[test]
fn a_deferred_reader_keeps_export_group_out_of_review() {
    settled_export("group");
}

#[test]
fn a_deferred_reader_checks_each_whole_export_once_before_writing() {
    for entry in ["header", "action", "direct"] {
        settled_export(entry);
    }
}

#[test]
fn a_deferred_reader_resumes_review_even_beside_a_scan_read() {
    for scan in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, dds, _, _) = edited_reader(d.path());
        m.open_review();
        idle_long(&mut m);
        let _read = scan.then(|| support::scan_read_pending(&mut m));
        let before = checks();
        m.export_from_review();
        assert!(m.export_queued() && m.export.running.is_none());
        idle_long(&mut m);
        assert!(dds.is_file(), "scan {scan}: {}", m.status_line);
        assert_eq!(checks() - before, 2, "a queued Continue never checks twice");
    }
}

fn overwrite_moss(queued: bool) {
    use crate::not_written::{nif_row, tick_all};
    let d = tempfile::tempdir().unwrap();
    let (mut m, dds, path, named) = edited_reader(d.path());
    std::fs::create_dir_all(dds.parent().unwrap()).unwrap();
    std::fs::write(&dds, b"foreign").unwrap();
    if queued {
        m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    }
    m.open_review();
    idle_long(&mut m);
    m.export_from_review();
    idle_long(&mut m);
    assert_eq!(std::fs::read(&dds).unwrap(), b"foreign");
    assert!(m.export.not_written.iter().any(|r| r.entry.path == dds));
    tick_all(&mut m);
    let before = checks();
    if queued {
        assert!(m.take_nif_export_due());
        m.overwrite_not_written().unwrap();
        assert_eq!(m.export.queued_overwrite(), Some(1));
        edit_reader(&path, &named);
        m.nif_export_result(Default::default());
        m.set_nif_review_rows(vec![]);
    } else {
        edit_reader(&path, &named);
        m.overwrite_not_written().unwrap();
        assert!(m.export_queued());
    }
    idle_long(&mut m);
    assert_eq!(
        dds_format(&dds),
        engine::dds::DdsPixelFormat::Bc7 { srgb: false }
    );
    assert_eq!(checks() - before, 2, "one check at start and one at finish");
}

#[test]
fn a_deferred_reader_checks_an_immediate_overwrite() {
    overwrite_moss(false);
}

#[test]
fn a_deferred_reader_checks_overwrite_after_the_last_nif() {
    overwrite_moss(true);
}

#[test]
fn a_deferred_reader_shares_the_end_check_with_an_immediately_ready_overwrite() {
    use crate::not_written::{output, tick_all};
    use crate::overwrite_early::{hold, until};
    let d = tempfile::tempdir().unwrap();
    let mut m = support::ready_project(d.path(), &["a", "b"]);
    m.defer_profile_answers = true;
    record_reader(&mut m, &d.path().join("reader.json"), false, "");
    m.export_clicked();
    idle_long(&mut m);
    let a = output(&m, "a");
    std::fs::write(&a, b"foreign").unwrap();
    support::colour(&d.path().join("textures/g/b.png"), 200);
    m.replan();
    idle_long(&mut m);
    let held = hold(&output(&m, "b"));
    m.export_clicked();
    until(&mut m, "a is listed", |m| !m.export.not_written.is_empty());
    assert!(m.export.running.is_some());
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    let before = checks();
    drop(held);
    idle_long(&mut m);
    assert!(crate::not_written::is_dds(&a));
    assert_eq!(
        checks() - before,
        2,
        "one shared check and the retry's end check"
    );
}

/// TR3: an **Overwrite** clicked while an **Export set** still waits for its reader check replaces that click.
#[test]
fn an_overwrite_replaces_a_waiting_export_click() {
    use crate::not_written::{is_dds, output, tick_all};
    let d = tempfile::tempdir().unwrap();
    let mut m = support::ready_project(d.path(), &["a", "b"]);
    m.defer_profile_answers = true;
    record_reader(&mut m, &d.path().join("reader.json"), false, "");
    m.set_export_without_review(true);
    idle_long(&mut m);
    m.export_clicked();
    idle_long(&mut m);
    let a = output(&m, "a");
    std::fs::write(&a, b"foreign").unwrap();
    m.export_clicked();
    idle_long(&mut m);
    assert!(!m.export.not_written.is_empty(), "{}", m.status_line);
    tick_all(&mut m);
    m.export_sets(
        crate::partial_export::keys(&m, &["g/b"]),
        "Export set".into(),
    );
    assert!(m.export_queued() && m.export.running.is_none());
    m.overwrite_not_written().unwrap();
    idle_long(&mut m);
    assert!(is_dds(&a), "{}", m.status_line);
    assert!(m.review.is_none(), "the older click opened Review");
}

#[cfg(windows)]
#[test]
fn an_unread_reader_has_a_whole_command_fix() {
    use crate::command_run::{request, run};
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let (m, _, path, _) = edited_reader(d.path());
    let _held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap();
    let result = run(&request(m.root.as_ref().unwrap()));
    let issue = result
        .blocks
        .iter()
        .find(|i| i.text.contains("reader.json"))
        .unwrap_or_else(|| panic!("{:?}", result.blocks));
    assert_eq!(issue.fix, "Make the file readable and try again.");
    assert_eq!(json!(issue)["fix"], "Make the file readable and try again.");
}

#[test]
fn an_external_project_reload_replaces_the_recorded_readers() {
    use sdc_gui::model::DocKind;
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, named) = with_moss(d.path());
    m.defer_profile_answers = true;
    m.save().unwrap();
    let path = d.path().join("reader.json");
    edit_reader(&path, &named);
    let file = m.sets_doc.as_ref().unwrap().path().to_owned();
    let key = record_key(&path);
    std::fs::write(&file, format!("[project.xpmf_sha256]\n'{key}' = 'a'\n")).unwrap();
    assert_eq!(moss_format(&m), engine::config::Format::Bc5);
    m.resolve_external_change(DocKind::Project, false);
    idle_long(&mut m);
    assert_eq!(moss_format(&m), engine::config::Format::Bc7);
    std::fs::write(file, "[project]\n").unwrap();
    m.resolve_external_change(DocKind::Project, false);
    idle_long(&mut m);
    assert_eq!(moss_format(&m), engine::config::Format::Bc5);
}

fn moss_format(m: &AppModel) -> engine::config::Format {
    m.item("pbr/landscape/moss_normal.png")
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .profile
        .format
}

#[test]
fn a_return_reads_an_edited_profile_once() {
    use engine::config::Format;
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, path, named) = edited_reader(d.path());
    assert_eq!(moss_format(&m), Format::Bc5);
    edit_reader(&path, &named);
    let before = m.generation();
    m.check_sources_on_focus(&eframe::egui::Context::default());
    m.source_looks.settle();
    idle_long(&mut m);
    assert_eq!(moss_format(&m), Format::Bc7);
    assert_eq!(m.generation(), before + 1);
}

#[test]
fn opening_review_reads_an_edited_profile() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, path, named) = edited_reader(d.path());
    edit_reader(&path, &named);
    m.open_review();
    idle_long(&mut m);
    assert_eq!(moss_format(&m), engine::config::Format::Bc7);
}

#[test]
fn a_review_press_over_an_edited_profile_waits_for_another_press() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, dds, path, named) = edited_reader(d.path());
    m.open_review();
    idle_long(&mut m);
    edit_reader(&path, &named);
    m.export_from_review();
    idle_long(&mut m);
    assert!(!dds.exists(), "wrote the old plan");
    assert_eq!(moss_format(&m), engine::config::Format::Bc7);
    m.export_from_review();
    idle_long(&mut m);
    assert_eq!(
        dds_format(&dds),
        engine::dds::DdsPixelFormat::Bc7 { srgb: false }
    );
}

#[test]
fn a_header_write_reads_an_edited_profile() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, dds, path, named) = edited_reader(d.path());
    m.set_export_without_review(true);
    idle_long(&mut m);
    edit_reader(&path, &named);
    m.header_export_clicked();
    idle_long(&mut m);
    assert_eq!(moss_format(&m), engine::config::Format::Bc7);
    if m.review.is_some() {
        m.export_from_review();
        idle_long(&mut m);
    }
    assert_eq!(
        dds_format(&dds),
        engine::dds::DdsPixelFormat::Bc7 { srgb: false }
    );
}

fn export_only(m: &mut AppModel, id: &str) {
    let views = sdc_gui::model::sets::views(m);
    let key = views.iter().find(|v| v.id == id).unwrap().key.clone();
    m.export_sets([key].into(), "Export one".into());
    if m.review.is_some() {
        m.export_from_review();
    }
    idle_long(m);
}

pub(crate) fn without_textures(dir: &Path) -> AppModel {
    use engine::config::{GreenConvention, Subtype};
    use sdc_gui::model::cs_pbr::Kind;
    use sdc_gui::model::Answer;
    let root = dir.join("project");
    support::colour(&root.join("data/rock01.png"), 90);
    support::colour(&root.join("moss.png"), 60);
    support::flat_png(&root, "moss_normal.png", [128, 128, 255]);
    let mut m = support::opened_as_the_app(root, dir.join("export"));
    m.decide("data/rock01.png", Answer::Subtype(Subtype::Diffuse));
    m.decide("moss.png", Answer::Subtype(Subtype::Diffuse));
    m.decide("moss_normal.png", Answer::Subtype(Subtype::PbrNormal));
    m.decide("moss_normal.png", Answer::Green(GreenConvention::Directx));
    idle_long(&mut m);
    m.set_shader("moss", Some(engine::shader::Shader::Landscape.into()));
    m.set_shader(
        "data/rock01",
        Some(engine::shader::Shader::Landscape.into()),
    );
    idle_long(&mut m);
    m.add_cs_block("data/rock01", Kind::Mato);
    m.set_cs_edids("data/rock01", Kind::Mato, &["SnowMat1P".into()]);
    m.set_xpmf_on("data/rock01", true);
    idle_long(&mut m);
    m
}

#[test]
fn without_textures_the_sets_own_output_wins_a_folded_name_clash() {
    let d = tempfile::tempdir().unwrap();
    support::colour(&d.path().join("project/rock01.png"), 30);
    let mut m = without_textures(d.path());
    m.decide(
        "rock01.png",
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::Diffuse),
    );
    idle_long(&mut m);
    let pending = prepare(&m).unwrap();
    assert_eq!(pending.own_textures[FILE], ["data/rock01.dds"]);
    export_only(&mut m, "data/rock01");
    assert!(!m.output_root().join("rock01.dds").exists());
    assert!(m.output_root().join("data/rock01.dds").is_file());
    assert_eq!(
        read_doc(&profile_path(&m))["diffuseTexture"],
        "data/rock01.dds"
    );
}

#[test]
fn without_textures_a_profile_waits_for_a_missing_dds() {
    check_flat_lender(false);
}

#[test]
fn without_textures_a_profile_waits_for_a_lent_bc5_normal() {
    check_flat_lender(true);
}

fn check_flat_lender(on_disk: bool) {
    let d = tempfile::tempdir().unwrap();
    let mut m = without_textures(d.path());
    let dds = m.output_root().join("moss_n.dds");
    let moss = m.item("moss_normal.png").unwrap().job.as_ref().unwrap();
    assert_eq!(moss.output, dds);
    assert_eq!(moss.profile.subtype, engine::config::Subtype::PbrNormal);
    let why = if on_disk {
        let (mut other, bc5, _) = with_moss(&d.path().join("other"));
        export(&mut other);
        std::fs::create_dir_all(m.output_root()).unwrap();
        std::fs::copy(bc5, &dds).unwrap();
        assert_eq!(dds_format(&dds), engine::dds::DdsPixelFormat::Bc5);
        "moss_n.dds is still BC5: export moss too"
    } else {
        "moss_n.dds was not exported"
    };
    m.set_xpmf_value(
        "data/rock01",
        "detailNormalTexture",
        Some(json!("moss_n.dds")),
    );
    idle_long(&mut m);
    export_only(&mut m, "data/rock01");
    assert_eq!(dds.is_file(), on_disk);
    assert!(m.output_root().join("data/rock01.dds").is_file());
    assert!(!profile_path(&m).exists(), "profile written despite {why}");
    let said = format!("{:?} {}", m.export.files, notes(&m));
    assert!(said.contains(why), "{said}");
}

fn spellings(named: &str) -> Vec<String> {
    let stem = named
        .strip_prefix("textures/")
        .unwrap()
        .strip_suffix(".dds")
        .unwrap();
    let stem = stem.to_ascii_uppercase().replacen('/', "\\", 1);
    ["", "TeXtUrEs/", "DaTa\\", "DATA/Textures\\"]
        .into_iter()
        .flat_map(|prefix| ["", ".DdS"].map(|ext| format!("{prefix}{stem}{ext}")))
        .collect()
}

#[test]
fn xpmf_spellings_keep_live_and_recorded_normals_bc7() {
    use engine::dds::DdsPixelFormat;
    let d = tempfile::tempdir().unwrap();
    let (mut m, dds, named) = with_moss(d.path());
    let bc7 = DdsPixelFormat::Bc7 { srgb: false };
    for path in spellings(&named) {
        m.set_xpmf_on(PBR_ID, true);
        idle_long(&mut m);
        m.set_xpmf_value(PBR_ID, "normalTexture", Some(json!(path)));
        export(&mut m);
        let active = dds_format(&dds);
        assert_eq!(read_doc(&profile_path(&m))["normalTexture"], path);
        m.set_xpmf_on(PBR_ID, false);
        idle_long(&mut m);
        export_only(&mut m, "pbr/landscape/moss");
        assert_eq!(
            [active, dds_format(&dds)],
            [bc7, bc7],
            "active and recorded {path}"
        );
        std::fs::remove_file(profile_path(&m)).unwrap();
        export(&mut m);
        assert_eq!(dds_format(&dds), DdsPixelFormat::Bc5);
    }
}

#[test]
fn xpmf_spellings_wait_for_missing_lenders() {
    check_lender(false);
}

#[test]
fn xpmf_spellings_wait_for_bc5_lenders() {
    check_lender(true);
}

fn check_lender(on_disk: bool) {
    let d = tempfile::tempdir().unwrap();
    let (mut m, dds, named) = with_moss(d.path());
    let why = if on_disk {
        export(&mut m);
        assert_eq!(dds_format(&dds), engine::dds::DdsPixelFormat::Bc5);
        "export pbr/landscape/moss too"
    } else {
        "was not exported"
    };
    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    for path in spellings(&named) {
        m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!(path)));
        idle_long(&mut m);
        export_only(&mut m, PBR_ID);
        assert!(!profile_path(&m).exists(), "{path}");
        let said = format!("{:?} {}", m.export.files, notes(&m));
        assert!(said.contains(why), "{path}: {said}");
        assert_eq!(dds.is_file(), on_disk);
    }
    m.set_xpmf_value(
        PBR_ID,
        "detailNormalTexture",
        Some(json!("Data/other/moss_n")),
    );
    idle_long(&mut m);
    export_only(&mut m, PBR_ID);
    assert!(profile_path(&m).is_file(), "{}", notes(&m));
    assert_eq!(dds.is_file(), on_disk);
    let moss = m.item("pbr/landscape/moss_normal.png").unwrap();
    assert_eq!(
        moss.job.as_ref().unwrap().profile.format,
        engine::config::Format::Bc5
    );
}

/// Note SG: a profile on disk is read until an export has replaced it, and a scope change plans nothing.
#[test]
fn a_scoped_export_keeps_what_a_left_profile_names_bc7() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, dds, named) = with_moss(d.path());
    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!(named)));
    idle_long(&mut m);
    export(&mut m);
    let bc7 = engine::dds::DdsPixelFormat::Bc7 { srgb: false };
    assert_eq!(dds_format(&dds), bc7, "premise");
    m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!("")));
    idle_long(&mut m);
    std::fs::remove_file(&dds).unwrap();
    let planned = m.generation();
    let views = sdc_gui::model::sets::views(&m);
    let moss = views.iter().find(|v| v.id == "pbr/landscape/moss").unwrap();
    m.export_sets([moss.key.clone()].into(), "Export moss".into());
    assert_eq!(m.generation(), planned, "a scope change plans nothing");
    assert!(m.review.is_some() && !dds.is_file(), "Review first");
    m.export_from_review();
    idle_long(&mut m);
    assert!(std::fs::read_to_string(profile_path(&m))
        .unwrap()
        .contains(&named));
    assert_eq!(dds_format(&dds), bc7, "{}", m.status_line);
}

/// Note SG: a profile whose replacement waits for another set stays, and so does the blue of what it names.
#[test]
fn a_profile_that_waits_keeps_the_normal_it_names_bc7() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, moss, named) = with_moss(d.path());
    let rock = m.item("pbr/landscape/rock01_normal.png").unwrap();
    let rock = rock.job.as_ref().unwrap().output.clone();
    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    export(&mut m);
    let bc7 = engine::dds::DdsPixelFormat::Bc7 { srgb: false };
    assert_eq!(dds_format(&rock), bc7, "premise");
    assert_eq!(
        dds_format(&moss),
        engine::dds::DdsPixelFormat::Bc5,
        "premise"
    );
    let old = std::fs::read(profile_path(&m)).unwrap();
    m.set_xpmf_value(PBR_ID, "normalTexture", Some(json!(named)));
    idle_long(&mut m);
    std::fs::remove_file(&rock).unwrap();
    export_only(&mut m, PBR_ID);
    assert_eq!(std::fs::read(profile_path(&m)).unwrap(), old, "it waits");
    assert_eq!(dds_format(&rock), bc7);
}

/// Note SG: the export that removes a reader still keeps its normal, and says why a chosen BC5 waits; the next one is
/// free.
#[test]
fn a_removed_reader_frees_the_normal_at_the_second_export() {
    use engine::config::{ColorTag, Format};
    let bc7 = engine::dds::DdsPixelFormat::Bc7 { srgb: false };
    let bc5 = engine::dds::DdsPixelFormat::Bc5;
    for chosen in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, dds, named) = with_moss(d.path());
        m.set_xpmf_on(PBR_ID, true);
        idle_long(&mut m);
        m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!(named)));
        idle_long(&mut m);
        export(&mut m);
        assert_eq!(dds_format(&dds), bc7, "premise");
        m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!("")));
        idle_long(&mut m);
        if chosen {
            m.set_format(
                "pbr/landscape/moss_normal.png",
                Format::Bc5,
                ColorTag::Unorm,
            );
            idle_long(&mut m);
            let job = m.item("pbr/landscape/moss_normal.png").unwrap();
            let said = format!("{:?}", job.job.as_ref().unwrap().warnings);
            assert!(said.contains("export once more"), "{said}");
        }
        export(&mut m);
        assert_eq!(
            dds_format(&dds),
            bc7,
            "chosen {chosen}: the old profile was on disk"
        );
        export(&mut m);
        assert_eq!(dds_format(&dds), bc5, "chosen {chosen}: {}", notes(&m));
    }
}

/// Note SG: a two-channel file kept where the run would write its normal holds the profile that names it.
#[test]
fn a_profile_waits_for_a_kept_two_channel_normal_of_the_run() {
    use engine::config::{ColorTag, Format};
    let d = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let (mut theirs, foreign, _) = with_moss(other.path());
    theirs.set_format(
        "pbr/landscape/moss_normal.png",
        Format::Bc5,
        ColorTag::Unorm,
    );
    idle_long(&mut theirs);
    export(&mut theirs);
    let (mut m, dds, named) = with_moss(d.path());
    std::fs::create_dir_all(dds.parent().unwrap()).unwrap();
    std::fs::copy(&foreign, &dds).unwrap();
    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!(named)));
    idle_long(&mut m);
    export(&mut m);
    assert_eq!(dds_format(&dds), engine::dds::DdsPixelFormat::Bc5, "kept");
    assert!(!profile_path(&m).exists(), "{}", notes(&m));
}

/// Note SG: a scope that moves no reader of a normal it writes starts no plan.
#[test]
fn a_scope_change_that_moves_no_reader_plans_nothing() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, dds, _) = with_moss(d.path());
    // rock01's profile names its own normal, which an export of moss alone does not write.
    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    m.move_to_group(
        &[PBR_ID.to_string()],
        sdc_gui::model::set_groups::GroupTarget::New("Rock".into()),
    )
    .unwrap();
    idle_long(&mut m);
    let planned = m.generation();
    m.set_group_excluded("Rock", true).unwrap();
    idle_long(&mut m);
    assert_eq!(m.generation(), planned, "an excluded set's own normal");
    m.set_group_excluded("Rock", false).unwrap();
    idle_long(&mut m);
    for round in ["before a profile is on disk", "after"] {
        let planned = m.generation();
        export_only(&mut m, "pbr/landscape/moss");
        assert_eq!(m.generation(), planned, "{round}");
        assert!(dds.is_file(), "{round}: {}", m.status_line);
        export(&mut m);
    }
}

/// Note SG: a lender's chosen BC5 left on disk holds the profile that would read it.
#[test]
fn a_profile_waits_for_a_lenders_chosen_bc5() {
    use engine::config::{ColorTag, Format};
    let d = tempfile::tempdir().unwrap();
    let (mut m, dds, named) = with_moss(d.path());
    m.set_format(
        "pbr/landscape/moss_normal.png",
        Format::Bc5,
        ColorTag::Unorm,
    );
    idle_long(&mut m);
    export(&mut m);
    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!(named)));
    idle_long(&mut m);
    export_only(&mut m, PBR_ID);
    assert_eq!(dds_format(&dds), engine::dds::DdsPixelFormat::Bc5);
    assert!(!profile_path(&m).exists(), "held");
    let said = format!("{:?} {}", m.export.files, notes(&m));
    assert!(said.contains("export pbr/landscape/moss too"), "{said}");
}

/// Note SG: a normal that can't be read may hold no blue, so the profile that names it waits.
#[test]
fn a_profile_waits_while_a_lenders_file_cannot_be_read() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let (mut m, dds, named) = with_moss(d.path());
    export(&mut m);
    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!(named)));
    idle_long(&mut m);
    let mut alone = std::fs::OpenOptions::new();
    let held = alone.read(true).share_mode(0).open(&dds).unwrap();
    export_only(&mut m, PBR_ID);
    drop(held);
    assert!(!profile_path(&m).exists(), "held");
    let said = format!("{:?} {}", m.export.files, notes(&m));
    assert!(said.contains("can't be read now"), "{said}");
}
