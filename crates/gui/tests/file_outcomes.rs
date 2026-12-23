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
struct Case {
    kind: FileKind,
    set: Option<&'static str>,
    open: fn(&Path) -> AppModel,
    path: fn(&AppModel) -> PathBuf,
    /// An edit that gives the file another text.
    change: fn(&mut AppModel),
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

const CASES: [Case; 7] = [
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

fn export(m: &mut AppModel) {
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
    let root = engine::discover::effective_output_root(m.root.as_ref().unwrap(), &m.output_root());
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
        std::fs::write(owner, b"bad").unwrap();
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
    m.before_export_worker = Some(|m| {
        let leaf = m.root.as_ref().unwrap().join("landscape/leaf.png");
        std::fs::write(leaf, b"bad").unwrap();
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
        std::fs::write(rock, b"bad").unwrap();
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
