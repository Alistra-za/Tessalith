//! Note PX: what an export says about each JSON file and borrowed copy, beside the notes and rows of the window. Every
//! test runs a whole export and looks at the file on disk too.
use crate::support;
use engine::config::Target;
use engine::outcome::{FileKind, FileOutcome, FileState, Omission};
use sdc_gui::model::cs_pbr::Kind;
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::AppModel;
use serde_json::json;
use std::path::{Path, PathBuf};
use support::*;

/// One kind of file, and a project whose export writes one.
pub(crate) struct Case {
    pub(crate) kind: FileKind,
    pub(crate) set: Option<&'static str>,
    pub(crate) open: fn(&Path) -> AppModel,
    pub(crate) path: fn(&AppModel) -> PathBuf,
    /// An edit that gives the file another text.
    pub(crate) change: fn(&mut AppModel),
}

const ROCK: &str = "landscape/rock01";

fn cm(dir: &Path) -> AppModel {
    let mut m = crate::cm_json::fixture(dir, Target::Cs);
    m.set_cm_export("m/iron", true);
    m
}

fn xpmf(dir: &Path) -> AppModel {
    let mut m = crate::xpmf_export::opened(dir);
    crate::xpmf_export::set_block(&mut m, Some(json!({"shelterFade": 40})));
    m
}

pub(crate) const CASES: [Case; 7] = [
    Case {
        kind: FileKind::PgPatcher,
        set: None,
        open: pbr_ready,
        path: pgp_json_path,
        change: |m| m.set_json_value(ROCK, "specular_level", Some(json!(0.06))),
    },
    Case {
        kind: FileKind::CsPbr,
        set: Some(ROCK),
        open: crate::cs_pbr_export::with_blocks,
        path: |m| m.export_root().join("PBRTextureSets/LandscapeRock01.json"),
        change: |m| m.set_cs_value(ROCK, Kind::Txst, "specularLevel", Some(json!(0.03))),
    },
    Case {
        kind: FileKind::ComplexMaterial,
        set: Some("m/iron"),
        open: cm,
        path: |m| m.export_root().join("m/iron_m.json"),
        change: |m| m.set_cm_value("m/iron", "glossiness", Some(json!(50.0))),
    },
    Case {
        kind: FileKind::Xpmf,
        set: Some(ROCK),
        open: xpmf,
        path: |m| {
            m.export_root()
                .join("SKSE/Plugins/XPMF/tessalith_rock01.json")
        },
        change: |m| crate::xpmf_export::set_block(m, Some(json!({"shelterFade": 50}))),
    },
    Case {
        kind: FileKind::CsSkin,
        set: Some("textures/x/h"),
        open: |d| crate::cs_skin_json::skin_project(d, "textures/x", &["h"]),
        path: |m| m.export_root().join("textures/x/h.csskin.json"),
        change: |m| m.set_skin_value("textures/x/h", "Roughness", Some(json!(0.5))),
    },
    Case {
        kind: FileKind::Hair,
        set: Some("hair/x"),
        open: |d| crate::hair_json::project(d, false),
        path: |m| m.export_root().join("textures/hair/x_n.json"),
        change: |m| crate::hair_json::pack(m, "hair/x_flow.png", true),
    },
    Case {
        kind: FileKind::Copy,
        set: Some("landscape/leaf-2"),
        open: |d| crate::pbr_export::vanilla_borrow(d).0,
        path: |m| m.export_root().join("textures/landscape/leaf_n.dds"),
        change: |m| {
            let src = m.root.as_ref().unwrap().join("landscape/rock01_normal.png");
            image::ImageBuffer::from_pixel(64, 64, image::Rgb([100u8, 140, 240]))
                .save(src)
                .unwrap();
            m.replan();
        },
    },
];

pub(crate) fn export(m: &mut AppModel) {
    idle_long(m);
    export_through(m);
    assert!(
        m.export.running.is_some(),
        "{} {:?}",
        m.status_line,
        m.dialog
    );
    idle_long(m);
}

fn cancel(m: &AppModel) {
    m.export.running.as_ref().unwrap().cancel();
}

/// The run's manifest is a folder, so the run ends with an error.
fn break_manifest(m: &AppModel) {
    let root =
        engine::discover::effective_output_root(m.root.as_ref().unwrap(), &m.output_root(), &[]);
    let manifest = root.join("_sdc/manifest.jsonl");
    let _ = std::fs::remove_file(&manifest);
    std::fs::create_dir_all(manifest).unwrap();
}

/// What the window says about the last export: its notes, the rows of Not written, the Messages entries after `earlier`.
fn words(m: &AppModel, earlier: usize, dir: &Path) -> String {
    let notes = m.export.notes.iter().map(|n| format!("note: {n}"));
    let rows = m.export.not_written.iter();
    let rows = rows.map(|r| format!("row: {:?} {}", r.kind, r.entry));
    let log = m.messages.entries().skip(earlier).map(|e| e.text.clone());
    let dir = dir.display().to_string();
    let lines = notes.chain(rows).chain(log);
    lines
        .map(|l| format!("{}\n", l.replace(&dir, "<d>").replace('\\', "/")))
        .collect()
}

/// A pin: the texts are those of the code before the outcomes.
#[test]
fn the_window_shows_the_same_words_and_rows() {
    let mut all = vec![];
    for c in CASES {
        let d = tempfile::tempdir().unwrap();
        let mut m = (c.open)(d.path());
        let mut said = |m: &mut AppModel, what: &str| {
            let earlier = m.messages.entries().count();
            export(m);
            all.push(format!(
                "== {:?} {what}\n{}",
                c.kind,
                words(m, earlier, d.path())
            ));
        };
        m.before_export_worker = Some(cancel);
        said(&mut m, "cancelled");
        said(&mut m, "created");
        said(&mut m, "current");
        (c.change)(&mut m);
        said(&mut m, "replaced");
        let path = (c.path)(&m);
        std::fs::write(&path, b"mine").unwrap();
        said(&mut m, "kept");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        said(&mut m, "folder");
        m.before_export_worker = Some(break_manifest);
        said(&mut m, "failed");
    }
    let want = include_str!("data/file_outcomes_words.txt").replace("\r\n", "\n");
    let all = all.concat();
    assert_eq!(all, want, "\n{all}");
}

/// What the last export says of the file at `path`, once.
fn said(m: &AppModel, path: &Path) -> (FileKind, Option<String>, FileState, Option<String>) {
    let of: Vec<&FileOutcome> = m.export.files.iter().filter(|f| f.path == path).collect();
    assert_eq!(of.len(), 1, "{}: {:?}", path.display(), m.export.files);
    let f = of[0].clone();
    (f.kind, f.set, f.state, f.why)
}

/// `said` of the case's own file; `why` without the temp folder.
fn case_said(c: &Case, m: &AppModel, dir: &Path) -> (FileKind, FileState, Option<String>) {
    let (kind, set, state, why) = said(m, &(c.path)(m));
    assert_eq!(set.as_deref(), c.set, "{kind:?}");
    let dir = dir.display().to_string();
    let why = why.map(|w| w.replace(&dir, "<d>").replace('\\', "/"));
    (kind, state, why)
}

fn omitted(kind: FileKind, set: &str, why: &str, failure: bool) -> Omission {
    Omission {
        kind,
        set: set.into(),
        why: why.into(),
        failure,
    }
}

#[test]
fn each_file_says_created_current_replaced_or_kept() {
    let (mut got, mut want) = (vec![], vec![]);
    for c in CASES {
        let d = tempfile::tempdir().unwrap();
        let mut m = (c.open)(d.path());
        let path = (c.path)(&m);
        export(&mut m);
        got.push(case_said(&c, &m, d.path()));
        let first = std::fs::read(&path).unwrap();
        export(&mut m);
        got.push(case_said(&c, &m, d.path()));
        assert_eq!(std::fs::read(&path).unwrap(), first);
        (c.change)(&mut m);
        export(&mut m);
        got.push(case_said(&c, &m, d.path()));
        assert_ne!(std::fs::read(&path).unwrap(), first);
        std::fs::write(&path, b"mine").unwrap();
        export(&mut m);
        got.push(case_said(&c, &m, d.path()));
        assert_eq!(std::fs::read(&path).unwrap(), b"mine");
        let changed = Some("changed since Tessalith wrote it".to_string());
        want.extend([
            (c.kind, FileState::Created, None),
            (c.kind, FileState::Current, None),
            (c.kind, FileState::Replaced, None),
            (c.kind, FileState::Kept, changed),
        ]);
    }
    assert_eq!(got, want);
}

#[test]
fn a_folder_at_the_destination_is_a_failure() {
    let (mut got, mut want) = (vec![], vec![]);
    for c in CASES {
        let d = tempfile::tempdir().unwrap();
        let mut m = (c.open)(d.path());
        let path = (c.path)(&m);
        std::fs::create_dir_all(&path).unwrap();
        export(&mut m);
        got.push(case_said(&c, &m, d.path()));
        assert!(path.is_dir());
        let rel = path.strip_prefix(d.path()).unwrap().display().to_string();
        let why = format!("<d>/{} is a folder", rel.replace('\\', "/"));
        want.push((c.kind, FileState::Failed, Some(why)));
    }
    assert_eq!(got, want);
}

/// The hair JSON has no gate: it is written after any end, so it fails for what it finds on disk.
#[test]
fn a_gate_that_refuses_gives_each_file_its_state() {
    let (mut got, mut want) = (vec![], vec![]);
    for c in CASES.into_iter().filter(|c| c.kind != FileKind::Hair) {
        for (before, state) in [
            (cancel as fn(&AppModel), FileState::Cancelled),
            (break_manifest, FileState::Failed),
        ] {
            let d = tempfile::tempdir().unwrap();
            let mut m = (c.open)(d.path());
            m.before_export_worker = Some(before);
            export(&mut m);
            got.push(case_said(&c, &m, d.path()));
            assert!(!(c.path)(&m).exists());
            want.push((c.kind, state, Some("the export did not finish".into())));
        }
    }
    assert_eq!(got, want);
}

#[test]
fn a_failed_texture_holds_the_complex_material_json_back() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cm(d.path());
    m.before_export_worker =
        Some(|m| std::fs::write(m.root.as_ref().unwrap().join("m/axe.png"), b"bad").unwrap());
    export(&mut m);
    let (_, set, state, why) = said(&m, &m.export_root().join("m/iron_m.json"));
    assert_eq!((set.as_deref(), state), (Some("m/iron"), FileState::Failed));
    assert_eq!(why.as_deref(), Some("the export did not finish"));
}

#[test]
fn a_copy_without_its_source_is_a_failure() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, src, copy) = crate::pbr_export::vanilla_borrow(d.path());
    let gone = src.clone();
    let hook = engine::publish::on_after_publish(&src, move || {
        std::fs::remove_file(&gone).unwrap();
    });
    export(&mut m);
    drop(hook);
    let (kind, set, state, why) = said(&m, &copy);
    assert_eq!((kind, state), (FileKind::Copy, FileState::Failed));
    assert_eq!(set.as_deref(), Some("landscape/leaf-2"));
    assert!(why.unwrap().ends_with("not exported?"));
    assert!(!copy.exists());

    // The owner's texture fails: the copy of the export before stays, and is a failure of this one.
    export(&mut m);
    assert!(copy.is_file());
    m.before_export_worker = Some(|m| {
        let owner = m.root.as_ref().unwrap().join("landscape/rock01_normal.png");
        break_keeping_stamp(&owner);
    });
    export(&mut m);
    let (_, _, state, why) = said(&m, &copy);
    assert_eq!(state, FileState::Failed);
    assert!(why.unwrap().starts_with("failed: "));
}

/// The texture a JSON describes is gone once the engine wrote it.
#[test]
fn a_json_without_its_texture_is_a_failure() {
    let textures = [
        (FileKind::ComplexMaterial, "m/iron_m.dds"),
        (FileKind::Xpmf, "textures/pbr/landscape/rock01.dds"),
        (FileKind::CsSkin, "textures/x/h.dds"),
        (FileKind::Hair, "textures/hair/x_n.dds"),
    ];
    let (mut got, mut want) = (vec![], vec![]);
    for (kind, texture) in textures {
        let c = CASES.into_iter().find(|c| c.kind == kind).unwrap();
        let d = tempfile::tempdir().unwrap();
        let mut m = (c.open)(d.path());
        let dds = m.export_root().join(texture);
        let (gone, (tx, rx)) = (dds.clone(), std::sync::mpsc::channel());
        let tx = std::sync::Mutex::new(tx);
        let hook = engine::publish::on_after_publish(&dds, move || {
            std::fs::remove_file(&gone).unwrap();
            tx.lock().unwrap().send(()).unwrap();
        });
        export(&mut m);
        drop(hook);
        assert!(rx.try_recv().is_ok(), "guard: {texture} was written");
        let (kind, state, why) = case_said(&c, &m, d.path());
        got.push((kind, state, why.unwrap_or_default()));
        assert!(!(c.path)(&m).exists());
        let name = Path::new(texture).file_name().unwrap().to_string_lossy();
        let why = match kind {
            FileKind::Xpmf => format!("{texture} was not exported"),
            FileKind::Hair => {
                "its normal or flow map is not on disk as Tessalith exported it".into()
            }
            _ => format!("{name} was not exported"),
        };
        want.push((kind, FileState::Failed, why));
    }
    assert_eq!(got, want);
}

#[test]
fn an_unreadable_manifest_fails_the_hair_json() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::hair_json::project(d.path(), false);
    export(&mut m);
    m.before_export_worker = Some(break_manifest);
    export(&mut m);
    let (kind, set, state, why) = said(&m, &m.export_root().join("textures/hair/x_n.json"));
    assert_eq!((kind, state), (FileKind::Hair, FileState::Failed));
    assert_eq!(set.as_deref(), Some("hair/x"));
    assert!(why.unwrap().contains("manifest.jsonl"));
    assert_eq!(m.export.files.len(), 1, "{:?}", m.export.files);

    // No hair set in the project: only the manifest could have named one, so it stands for the file.
    let d = tempfile::tempdir().unwrap();
    let mut m = cm(d.path());
    m.before_export_worker = Some(break_manifest);
    export(&mut m);
    let manifest = m.export_root().join("_sdc/manifest.jsonl");
    let (kind, _, state, _) = said(&m, &manifest);
    assert_eq!((kind, state), (FileKind::Hair, FileState::Failed));
}

/// rock01 and leaf, both with a PGPatcher entry.
fn two_entries(dir: &Path) -> AppModel {
    let mut m = pbr_ready(dir);
    m.set_field("landscape/leaf.png", "subtype", json!("pbr_albedo"));
    idle_long(&mut m);
    m
}

#[test]
fn a_written_pgpatcher_json_still_names_the_set_it_lacks() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_entries(d.path());
    // Ready, so that the run is what fails it.
    m.decide(
        "landscape/leaf.png",
        sdc_gui::model::Answer::Alpha(engine::config::AlphaPolicy::Cutout),
    );
    idle_long(&mut m);
    m.before_export_worker = Some(|m| {
        let leaf = m.root.as_ref().unwrap().join("landscape/leaf.png");
        break_keeping_stamp(&leaf);
    });
    export(&mut m);
    let path = pgp_json_path(&m);
    assert_eq!(said(&m, &path).2, FileState::Created);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("rock01") && !text.contains("leaf"), "{text}");
    let o = &m.export.omissions;
    assert_eq!(o.len(), 1, "{o:?}");
    assert_eq!((o[0].kind, o[0].failure), (FileKind::PgPatcher, true));
    assert_eq!(o[0].set, "landscape/leaf");
    assert!(o[0].why.starts_with("failed: "), "{o:?}");
}

#[test]
fn a_pgpatcher_json_without_any_entry_is_a_failure() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    m.before_export_worker = Some(|m| {
        let rock = m.root.as_ref().unwrap().join("landscape/rock01.png");
        break_keeping_stamp(&rock);
    });
    export(&mut m);
    let (_, _, state, why) = said(&m, &pgp_json_path(&m));
    assert_eq!(state, FileState::Failed);
    assert!(why.unwrap().starts_with("no PBR set exported completely"));
    assert!(m
        .export
        .omissions
        .iter()
        .any(|o| o.set == ROCK && o.failure));
}

#[test]
fn a_cm_set_without_its_m_is_an_omission() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cm(d.path());
    m.set_cm_export("m/bolt", true);
    export(&mut m);
    assert_eq!(
        m.export.omissions,
        [omitted(
            FileKind::ComplexMaterial,
            "m/bolt",
            "no complex _m",
            true
        )]
    );
    let files: Vec<_> = m.export.files.iter().map(|f| f.set.as_deref()).collect();
    assert_eq!(files, [Some("m/iron")]);
}

#[test]
fn a_refused_edid_is_an_omission() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::cs_pbr_export::with_blocks(d.path());
    m.set_cs_edids(ROCK, Kind::Mato, &["CON".into()]);
    export(&mut m);
    let of = |k| m.export.omissions.iter().filter(move |o| o.kind == k);
    let refused: Vec<_> = of(FileKind::CsPbr).collect();
    assert_eq!(refused.len(), 1, "{refused:?}");
    // Written: the two texture sets.
    assert_eq!(files_of(&m, FileKind::CsPbr).len(), 2);
    assert!(refused[0].failure && refused[0].set == ROCK);
    assert!(refused[0].why.contains("CON"), "{refused:?}");
    // No scan: the set's texture-set block leaves it without a PGPatcher entry.
    let left: Vec<_> = of(FileKind::PgPatcher).collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].failure && left[0].set == ROCK);
}

#[test]
fn an_excluded_set_is_no_failure() {
    let (mut got, mut want) = (vec![], vec![]);
    for c in CASES {
        let d = tempfile::tempdir().unwrap();
        let mut m = (c.open)(d.path());
        let set = c.set.unwrap_or(ROCK);
        m.move_to_group(&[set.to_string()], GroupTarget::New("Out".into()))
            .unwrap();
        m.set_group_excluded("Out", true).unwrap();
        export(&mut m);
        let path = (c.path)(&m);
        assert!(!path.exists(), "{:?}: {:?}", c.kind, m.export.notes);
        assert!(m.export.files.iter().all(|f| f.path != path));
        let mine = m.export.omissions.iter().filter(|o| o.kind == c.kind);
        got.extend(mine.map(|o| (o.kind, o.set.clone(), o.failure)));
        want.push((c.kind, set.to_string(), false));
        let failed = m.export.omissions.iter().any(|o| o.failure);
        assert!(!failed, "{:?}", m.export.omissions);
    }
    assert_eq!(got, want);
}

#[test]
fn a_set_switched_off_is_no_failure() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cm(d.path());
    m.set_cm_export("m/iron", false);
    export(&mut m);
    assert_eq!(
        m.export.omissions,
        [omitted(
            FileKind::ComplexMaterial,
            "m/iron",
            "its export is off",
            false
        )]
    );
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::cs_pbr_export::with_blocks(d.path());
    m.set_cs_statics(ROCK, sdc_gui::model::cs_pbr::Statics::Never);
    export(&mut m);
    assert_eq!(
        m.export.omissions,
        [omitted(FileKind::PgPatcher, ROCK, "statics = never", false)]
    );
}

/// Each folder's profile is a file of its own.
#[test]
fn the_vanilla_copy_of_a_profile_has_its_own_outcome() {
    use crate::xpmf_export::{opened_pbr_dir, PBR_ID};
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    let block = json!({"shelterFade": 40}).as_object().cloned();
    m.sets_doc.as_mut().unwrap().set_xpmf(PBR_ID, block);
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    let [pbr, vanilla, _] = m.also_folders();
    let rel = "SKSE/Plugins/XPMF/tessalith_rock01.json";
    std::fs::create_dir_all(vanilla.join(rel)).unwrap();
    export(&mut m);
    for (root, state) in [(pbr, FileState::Created), (vanilla, FileState::Failed)] {
        let (kind, set, got, _) = said(&m, &root.join(rel));
        assert_eq!((kind, got), (FileKind::Xpmf, state));
        assert_eq!(set.as_deref(), Some(PBR_ID));
    }
}

/// The reason is the note's, without the set's name and the "not written" around it.
#[test]
fn a_refused_profile_is_an_omission_with_its_reason() {
    let d = tempfile::tempdir().unwrap();
    let mut m = xpmf(d.path());
    m.set_cs_edids(ROCK, Kind::Mato, &[]);
    export(&mut m);
    let mut of = m
        .export
        .omissions
        .iter()
        .filter(|o| o.kind == FileKind::Xpmf);
    let want = omitted(FileKind::Xpmf, ROCK, "no editorIds", true);
    assert_eq!(of.next(), Some(&want), "{:?}", m.export.omissions);
    assert_eq!(of.next(), None);
}

/// `CON` typed twice, once in another case, is one file that is not there; another set's refusal is its own.
#[test]
fn an_edid_refused_twice_is_one_omission() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_entries(d.path());
    for (set, edids) in [
        (ROCK, vec!["CON", "con", "Shared"]),
        ("landscape/leaf", vec!["Shared"]),
    ] {
        m.add_cs_block(set, Kind::Mato);
        let edids: Vec<String> = edids.into_iter().map(String::from).collect();
        m.set_cs_edids(set, Kind::Mato, &edids);
    }
    export(&mut m);
    let refused = m.export.omissions.iter();
    let refused = refused.filter(|o| o.kind == FileKind::CsPbr);
    let sets: Vec<_> = refused.map(|o| o.set.as_str()).collect();
    let o = &m.export.omissions;
    assert_eq!(sets, [ROCK, ROCK, "landscape/leaf"], "{o:?}");
}

fn files_of(m: &AppModel, kind: FileKind) -> Vec<PathBuf> {
    let of = m.export.files.iter().filter(|f| f.kind == kind);
    let mut paths: Vec<_> = of.map(|f| f.path.clone()).collect();
    paths.sort();
    paths
}

#[test]
fn each_file_of_a_set_has_its_own_outcome() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::cs_pbr_export::with_blocks(d.path());
    export(&mut m);
    let mut want = vec![];
    for folder in ["PBRTextureSets", "PBRMaterialObjects"] {
        let files = std::fs::read_dir(m.export_root().join(folder)).unwrap();
        want.extend(files.map(|f| f.unwrap().path()));
    }
    want.sort();
    assert_eq!(want.len(), 3);
    assert_eq!(files_of(&m, FileKind::CsPbr), want);
    let mut mine = m.export.files.iter().filter(|f| f.kind == FileKind::CsPbr);
    assert!(mine.all(|f| f.set.as_deref() == Some(ROCK) && f.state == FileState::Created));
}

/// It is written after any end, so it fails for what the cancelled run did not leave on disk.
#[test]
fn a_cancelled_first_export_fails_the_hair_json() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::hair_json::project(d.path(), false);
    m.before_export_worker = Some(cancel);
    export(&mut m);
    let path = m.export_root().join("textures/hair/x_n.json");
    let (kind, set, state, why) = said(&m, &path);
    assert_eq!((kind, state), (FileKind::Hair, FileState::Failed));
    assert_eq!(set.as_deref(), Some("hair/x"));
    let want = "its normal or flow map is not on disk as Tessalith exported it";
    assert_eq!(why.as_deref(), Some(want));
    assert!(!path.exists());
    assert_eq!(m.export.files.len(), 1);
}

/// Catches either list carried over from the export before.
#[test]
fn the_next_export_says_nothing_of_a_file_no_longer_due() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cm(d.path());
    m.set_cm_export("m/bolt", true);
    export(&mut m);
    assert_eq!((m.export.files.len(), m.export.omissions.len()), (1, 1));
    let off = ["m/bolt", "m/iron"].map(|set| {
        m.set_cm_export(set, false);
        omitted(FileKind::ComplexMaterial, set, "its export is off", false)
    });
    export(&mut m);
    assert_eq!(m.export.files, []);
    let mut omissions = m.export.omissions.clone();
    omissions.sort_by(|a, b| a.set.cmp(&b.set));
    assert_eq!(omissions, off);
}

/// Delete sections alone are never written, so no end of the run fails a file. The note stays as it is.
#[test]
fn delete_sections_alone_are_no_file() {
    for end in ENDS {
        let d = tempfile::tempdir().unwrap();
        let mut m = crate::cm_json::fixture(d.path(), Target::Cs);
        m.add_section("aaa_one");
        m.before_export_worker = end;
        export(&mut m);
        let noted = |n: &String| n.starts_with("PGPatcher JSON not written");
        assert!(m.export.notes.iter().any(noted), "{:?}", m.export.notes);
        assert!(files_of(&m, FileKind::PgPatcher).is_empty());
        assert_eq!(m.export.omissions, []);
    }
}

/// A clean run, a cancelled one and one that fails.
const ENDS: [Option<fn(&AppModel)>; 3] = [None, Some(cancel), Some(break_manifest)];

/// Projects with sets that get no file or entry, for a reason known before the run.
const OMITTING: [fn(&Path) -> AppModel; 10] = [
    crate::hair_json::refused_flow,
    |d| excluded(crate::hair_json::refused_flow(d), "hår/x"),
    |d| excluded(cm(d), "m/iron"),
    |d| excluded(crate::hair_json::project(d, false), "hair/x"),
    |d| {
        let m = crate::cs_skin_json::skin_project(d, "textures/x", &["h"]);
        excluded(m, "textures/x/h")
    },
    |d| excluded(crate::pbr_export::vanilla_borrow(d).0, "landscape/leaf-2"),
    |d| {
        let mut m = cm(d);
        m.set_cm_export("m/bolt", true);
        m
    },
    |d| {
        let mut m = crate::cs_pbr_export::with_blocks(d);
        m.set_cs_edids(ROCK, Kind::Mato, &["CON".into(), "con".into()]);
        m
    },
    |d| {
        let mut m = xpmf(d);
        m.set_cs_edids(ROCK, Kind::Mato, &[]);
        m
    },
    |d| {
        let mut m = crate::xpmf_export::opened_pbr_dir(d);
        let (id, block) = (crate::xpmf_export::PBR_ID, json!({"shelterFade": 40}));
        let doc = m.sets_doc.as_mut().unwrap();
        doc.set_xpmf(id, block.as_object().cloned());
        m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
        m.set_skip_also(id, true);
        m
    },
];

fn excluded(mut m: AppModel, set: &str) -> AppModel {
    m.move_to_group(&[set.to_string()], GroupTarget::New("Out".into()))
        .unwrap();
    m.set_group_excluded("Out", true).unwrap();
    m
}

/// The files due: those Review lists, and the borrowed copies.
fn due(m: &mut AppModel) -> Vec<(String, PathBuf)> {
    idle_long(m);
    m.expire_review_json();
    let lines = m.review_json();
    let mut due: Vec<_> = lines
        .iter()
        .map(|l| (format!("{:?}", FileKind::from(l.kind)), l.path.clone()))
        .collect();
    let copies = sdc_gui::model::pbr_export::prepare(m).map(|p| p.copies);
    let copies = copies.into_iter().flatten();
    due.extend(copies.map(|(_, to, ..)| ("Copy".to_string(), to)));
    due.sort();
    due
}

/// However a run ends, the files due and the outcomes match one to one, and the sets without a file are the same.
#[test]
fn every_due_file_and_set_is_named_once_however_the_run_ends() {
    let projects = CASES.map(|c| c.open).into_iter().chain(OMITTING);
    for (n, open) in projects.enumerate() {
        let mut clean: Option<Vec<Omission>> = None;
        for (e, end) in ENDS.into_iter().enumerate() {
            let d = tempfile::tempdir().unwrap();
            let mut m = open(d.path());
            let mut want = due(&mut m);
            m.before_export_worker = end;
            export(&mut m);
            // An unreadable manifest hides which hair normals are packed: it stands for them when no set names one.
            let hair = |(k, _): &(String, PathBuf)| k == "Hair";
            if e == 2 && m.target == Target::Cs && !want.iter().any(hair) {
                let root = engine::discover::effective_output_root(
                    m.root.as_ref().unwrap(),
                    &m.output_root(),
                    &[],
                );
                want.push(("Hair".into(), root.join("_sdc/manifest.jsonl")));
                want.sort();
            }
            let files = m.export.files.iter();
            let mut got: Vec<_> = files
                .map(|f| (format!("{:?}", f.kind), f.path.clone()))
                .collect();
            got.sort();
            assert_eq!(got, want, "project {n}, end {e}");
            let omissions = &m.export.omissions;
            for (i, o) in omissions.iter().enumerate() {
                assert!(!omissions[..i].contains(o), "project {n}: {omissions:?}");
            }
            let clean = clean.get_or_insert_with(|| omissions.clone());
            assert_eq!(omissions, clean, "project {n}, end {e}");
            assert_eq!(
                clean.is_empty(),
                n < CASES.len() && n != 1,
                "project {n}: {clean:?}"
            );
        }
    }
}

/// Review prepares the same files each second, without what only an export's outcomes need.
#[test]
fn a_preview_collects_no_outcome_data() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::cs_pbr_export::with_blocks(d.path());
    m.set_cs_edids(ROCK, Kind::Mato, &["CON".into()]);
    idle_long(&mut m);
    let p = sdc_gui::model::cs_pbr_export::prepare(&m).unwrap();
    assert_eq!((p.files.len(), p.refused.len()), (2, 1));
    assert!(p.sets.is_empty() && p.omissions.is_empty(), "{p:?}");
    let d = tempfile::tempdir().unwrap();
    let mut m = cm(d.path());
    m.set_cm_export("m/bolt", true);
    idle_long(&mut m);
    let p = sdc_gui::model::cm_json::prepare(&m).unwrap();
    assert_eq!((p.files.len(), p.notes.len()), (1, 1));
    assert!(p.sets.is_empty() && p.omissions.is_empty(), "{p:?}");
    let d = tempfile::tempdir().unwrap();
    let m = crate::pbr_export::vanilla_borrow(d.path()).0;
    let p = sdc_gui::model::pbr_export::prepare(&m).unwrap();
    assert!(p.copies.len() == 1 && p.copies[0].3.is_empty(), "{p:?}");
    let d = tempfile::tempdir().unwrap();
    let mut m = xpmf(d.path());
    idle_long(&mut m);
    let p = sdc_gui::model::xpmf_json::prepare(&m).unwrap();
    assert!(p.files.len() == 1 && p.sets.is_empty());
    m.set_cs_edids(ROCK, Kind::Mato, &[]);
    idle_long(&mut m);
    let p = sdc_gui::model::xpmf_json::prepare(&m).unwrap();
    assert!(p.notes.len() == 1 && p.omissions.is_empty(), "{p:?}");
}

/// Two entries with one id, the block on the second: the CS PBR writer reads both, so an excluded set names its files.
/// Catches the first entry deciding, as it does for the other kinds.
#[test]
fn a_block_on_a_repeated_set_entry_is_left_out_too() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::cs_pbr_export::with_blocks(d.path());
    m.save().unwrap();
    let path = m.sets_doc.as_ref().unwrap().path().to_path_buf();
    let text = std::fs::read_to_string(&path).unwrap();
    let first = format!("[[sets]]\nid = \"{ROCK}\"\n\n[[sets]]");
    let text = text.replacen("[[sets]]", &first, 1);
    std::fs::write(&path, text).unwrap();
    m.reload_documents();
    idle_long(&mut m);
    let ids = m.sets_doc.as_ref().unwrap().entries();
    let ids = ids.iter().filter(|e| e.id == ROCK).count();
    assert_eq!(ids, 2, "guard");
    export(&mut m);
    assert_eq!(files_of(&m, FileKind::CsPbr).len(), 3);
    let mut m = excluded(m, ROCK);
    export(&mut m);
    assert!(files_of(&m, FileKind::CsPbr).is_empty());
    let mine = m.export.omissions.iter();
    let mine: Vec<_> = mine.filter(|o| o.kind == FileKind::CsPbr).collect();
    let left_out = omitted(FileKind::CsPbr, ROCK, "left out of this export", false);
    assert_eq!(mine, [&left_out]);
}

/// Review asks whether a set is in the run only for one with a slot command, and an export indexes what it said before
/// only when there is more to say.
#[test]
fn outcome_data_costs_nothing_where_there_is_none() {
    use sdc_gui::model::{hot_calls, Hot};
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::cs_pbr_export::with_blocks(d.path());
    m.set_cs_statics(ROCK, sdc_gui::model::cs_pbr::Statics::Always);
    idle_long(&mut m);
    let entries = |m: &AppModel| {
        sdc_gui::model::pbr_export::prepare(m)
            .unwrap()
            .entries
            .len()
    };
    assert_eq!(entries(&m), 1);
    let asked = hot_calls(Hot::RunAsks);
    entries(&m);
    assert_eq!(hot_calls(Hot::RunAsks) - asked, 0);
    // Without a scan the CS PBR preview has a note for the set, and asks no more than it does with statics Always.
    let cs_asks = |m: &AppModel| {
        let asked = hot_calls(Hot::RunAsks);
        let notes = sdc_gui::model::cs_pbr_export::prepare(m).unwrap().notes;
        (notes.len(), hot_calls(Hot::RunAsks) - asked)
    };
    cs_asks(&m);
    let (none, always) = cs_asks(&m);
    m.set_cs_statics(ROCK, sdc_gui::model::cs_pbr::Statics::Auto);
    idle_long(&mut m);
    cs_asks(&m);
    assert_eq!(cs_asks(&m), (none + 1, always));
    m.set_cs_statics(ROCK, sdc_gui::model::cs_pbr::Statics::Always);
    idle_long(&mut m);
    let indexed = hot_calls(Hot::OutcomesIndexed);
    export(&mut m);
    let kinds: Vec<_> = m.export.files.iter().map(|f| f.kind).collect();
    use FileKind::{CsPbr, PgPatcher};
    assert_eq!(kinds, [PgPatcher, CsPbr, CsPbr, CsPbr]);
    // The CS PBR files meet the PGPatcher JSON; the complex material and hair finishers add none.
    assert_eq!(hot_calls(Hot::OutcomesIndexed) - indexed, 1);
}

#[test]
fn a_refused_vanilla_profile_omits_only_the_copy() {
    use crate::xpmf_export::{opened_pbr_dir, PBR_ID};
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    // Only the Vanilla copy reads specularMult.
    let block = json!({"pbr":true,"specularMult":11}).as_object().cloned();
    m.sets_doc.as_mut().unwrap().set_xpmf(PBR_ID, block);
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    let [pbr, vanilla, _] = m.also_folders();
    export(&mut m);
    let rel = "SKSE/Plugins/XPMF/tessalith_rock01.json";
    assert_eq!(said(&m, &pbr.join(rel)).2, FileState::Created);
    assert!(!vanilla.join(rel).exists());
    let refused: Vec<_> = m
        .export
        .omissions
        .iter()
        .filter(|o| o.kind == FileKind::Xpmf)
        .collect();
    assert_eq!(refused.len(), 1, "{:?}", m.export.omissions);
    let o = refused[0];
    assert!(
        o.failure
            && o.set == PBR_ID
            && o.why.starts_with("Vanilla folder: ")
            && o.why.contains("specularMult"),
        "{o:?}"
    );
}

#[test]
fn only_export_collects_pgpatcher_omissions() {
    use sdc_gui::model::pbr_export::OMITTED_ENTRIES;
    let d = tempfile::tempdir().unwrap();
    let mut m = excluded(pbr_ready(d.path()), ROCK);
    idle_long(&mut m);
    m.expire_review_json();
    OMITTED_ENTRIES.set((0, 0));
    m.review_writes();
    assert_eq!(OMITTED_ENTRIES.get(), (1, 0));
    export(&mut m);
    assert_eq!(OMITTED_ENTRIES.get().1, 1);
    assert!(m
        .export
        .omissions
        .iter()
        .any(|o| o.kind == FileKind::PgPatcher && o.set == ROCK));
}
