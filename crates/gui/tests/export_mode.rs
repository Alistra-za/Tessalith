//! Note PX: the model as `sdc export` runs it (`AppModel::export_mode`) writes the window's files and saves no document.
use crate::support;
use engine::api::CancelToken;
use engine::command_wire::Choice;
use engine::events::EventKind;
use engine::inventory::OutputState;
use engine::outcome::{FileKind, FileState};
use engine::presets::{AlsoTarget, FolderNames};
use engine::publish::{path_key, sha256_hex, FileLock};
use sdc_gui::model::export_mode::ExportMode;
use sdc_gui::model::history::record_key;
use sdc_gui::model::{AppModel, Dialog, DocKind};
use sdc_gui::settings::GuiSettings;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use support::{idle_long, tree_hashes};

fn mode(out: Option<&Path>) -> ExportMode {
    ExportMode {
        out: out.map(Path::to_path_buf),
        cancel: CancelToken::default(),
        events: None,
        foreign: false,
        ev: Default::default(),
        flags: Default::default(),
        settings: Default::default(),
        approvals: BTreeMap::new(),
    }
}

/// `root` opened by a new model in export mode, planned.
fn headless(root: &Path, out: Option<&Path>) -> AppModel {
    headless_with(root, mode(out), GuiSettings::default(), None)
}

fn headless_with(
    root: &Path,
    mode: ExportMode,
    settings: GuiSettings,
    settings_path: Option<PathBuf>,
) -> AppModel {
    let mut m = AppModel::new(settings, settings_path, support::session());
    m.export_mode = Some(mode);
    m.open_folder(root.to_path_buf());
    idle_long(&mut m);
    assert!(m.settled());
    m
}

/// `root` opened by a new model as the window opens it.
pub(crate) fn window(root: &Path) -> AppModel {
    let mut m = AppModel::new(GuiSettings::default(), None, support::session());
    m.open_folder(root.to_path_buf());
    idle_long(&mut m);
    m
}

#[track_caller]
fn export(m: &mut AppModel) {
    support::export_through(m);
    assert!(
        m.export.running.is_some(),
        "{} {:?} {:?}",
        m.status_line,
        m.dialog,
        m.review_gate()
    );
    assert!(!m.export_finished());
    idle_long(m);
    assert!(m.export_finished() && m.settled());
    assert!(m.export.error.is_none(), "{:?}", m.export.error);
}

/// `m`'s documents saved; the opened folder.
fn saved(mut m: AppModel) -> PathBuf {
    idle_long(&mut m);
    m.save().unwrap();
    m.root.clone().unwrap()
}

fn token(m: &AppModel) -> CancelToken {
    m.export_mode.as_ref().unwrap().cancel.clone()
}

fn date(p: &Path) -> SystemTime {
    std::fs::metadata(p).unwrap().modified().unwrap()
}

/// Every file under `dir` with this hash is new or changed since `before`, relative to `dir`, with `/`.
fn changed(dir: &Path, before: &BTreeMap<PathBuf, String>) -> BTreeSet<String> {
    let now = tree_hashes(&[dir]);
    let gone = before.keys().filter(|p| !now.contains_key(*p));
    let moved = now
        .iter()
        .filter(|(p, h)| before.get(*p) != Some(h))
        .map(|(p, _)| p);
    moved.chain(gone).map(|p| rel(dir, p)).collect()
}

fn rel(dir: &Path, p: &Path) -> String {
    p.strip_prefix(dir)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|s| s.to_string()).collect()
}

const SIDECAR: &str = "_sdc/generated.json";
const LOCK: &str = "_sdc/generated.lock";

/// The DDS and JSON files under `out` by relative path, without Tessalith's own `_sdc` folders.
fn outputs(out: &Path) -> BTreeMap<String, String> {
    tree_hashes(&[out])
        .into_iter()
        .map(|(p, h)| (rel(out, &p), h))
        .filter(|(p, _)| !p.contains("_sdc/") && (p.ends_with(".dds") || p.ends_with(".json")))
        .collect()
}

pub(crate) fn copy_tree(from: &Path, to: &Path) {
    for e in walkdir::WalkDir::new(from).into_iter().map(|e| e.unwrap()) {
        let to = to.join(e.path().strip_prefix(from).unwrap());
        if e.file_type().is_dir() {
            std::fs::create_dir_all(to).unwrap();
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

/// A texture named so that the app types it by itself.
fn auto_normal(root: &Path, rel: &str) {
    support::flat(&root.join(rel));
}

fn states(m: &AppModel, kind: FileKind) -> Vec<FileState> {
    let of = m.export.files.iter().filter(|f| f.kind == kind);
    of.map(|f| f.state).collect()
}

/// The window keeps saving both documents before the export and the records after it. Catches a skip that also holds
/// without an export mode.
#[test]
fn the_windows_export_still_saves_both_files() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    auto_normal(&root, "auto/teeth_n.png");
    let mut m = window(&root);
    assert!(m.needs_write() && !m.unsaved(), "guard: a choice waits");
    m.set_json_name("mine");
    assert!(m.unsaved(), "guard");
    // Before the worker starts, so a run that fails leaves the edits saved too.
    m.before_export_worker = Some(|m| {
        let read = |n: &str| std::fs::read_to_string(m.root.as_ref().unwrap().join(n)).unwrap();
        let (toml, sets) = (read("sdc.toml"), read("sdc-project.toml"));
        assert!(toml.contains("teeth_n.png"), "{toml}");
        assert!(sets.contains("json_name = \"mine\""), "{sets}");
    });
    export(&mut m);
    assert!(m.before_export_worker.is_none(), "guard: the hook ran");
    let sets = std::fs::read_to_string(root.join("sdc-project.toml")).unwrap();
    let json = support::pgp_json_path(&m);
    assert!(sets.contains(&record_key(&json)), "{sets}");
}

/// Catches a save or a record written into either document, a rewrite with the same bytes (the date), a recovery or NIF
/// draft touched, and a gui.toml written for the opened folder.
#[test]
fn export_mode_leaves_both_toml_files_alone() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    auto_normal(&root, "auto/teeth_n.png");
    let (toml, project) = (root.join("sdc.toml"), root.join("sdc-project.toml"));
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, format!("# mine\n{text}\n# the end\n")).unwrap();
    let text = std::fs::read_to_string(&project).unwrap();
    assert!(!text.contains("lock_cubemap"), "guard");
    let retired = "\n[[sets]] # an old one\nid = \"old/set\"\nlock_cubemap = true\n";
    std::fs::write(&project, format!("{text}{retired}")).unwrap();
    let old = SystemTime::now() - Duration::from_secs(86_400);
    for p in [&toml, &project] {
        let f = std::fs::File::options().write(true).open(p).unwrap();
        f.set_modified(old).unwrap();
    }
    std::fs::create_dir_all(root.join("_sdc/nif-edits")).unwrap();
    std::fs::write(root.join("_sdc/nif-edits/draft.json"), b"{}").unwrap();
    let theirs = record_key(&d.path().join("export/other.json"));
    std::fs::write(
        root.join(SIDECAR),
        json!({"cs_pbr_sha256": {&theirs: "aa"}}).to_string(),
    )
    .unwrap();
    let dates = [date(&toml), date(&project)];
    let before = tree_hashes(&[&root]);
    let gui_toml = d.path().join("gui.toml");
    let mut m = headless_with(
        &root,
        mode(None),
        GuiSettings::default(),
        Some(gui_toml.clone()),
    );
    assert!(m.needs_write(), "guard: a choice waits");
    export(&mut m);
    assert!(support::pgp_json_path(&m).is_file(), "guard");
    let allowed = names(&[SIDECAR, LOCK]);
    let changed = changed(&root, &before);
    assert!(changed.contains(SIDECAR), "{changed:?}");
    assert!(changed.is_subset(&allowed), "{changed:?}");
    assert_eq!([date(&toml), date(&project)], dates);
    let side = std::fs::read_to_string(root.join(SIDECAR)).unwrap();
    assert!(side.contains(&theirs), "{side}");
    assert!(side.contains(&record_key(&support::pgp_json_path(&m))));
    m.save_settings();
    assert!(!gui_toml.exists());
    assert!(m.settings.recent.is_empty());
    assert!(m.export.record_failures.is_empty());
    assert!(
        !m.export.notes.iter().any(|n| n.contains("next Save")),
        "{:?}",
        m.export.notes
    );
    assert_eq!(m.take_error(), None);
}

/// With a choice the window saves before its export and export mode has only in memory. Catches a setting, a choice or
/// a finisher that export mode reads another way, and a phase that reads `sdc.toml` from the disk.
#[test]
fn its_files_equal_the_windows() {
    let pbr = |d: &Path| support::pbr_ready(d);
    let plain = |d: &Path| support::ready_project(d, &["a", "u"]);
    let also = |d: &Path| {
        let mut m = crate::also_export::project(d);
        m.set_also_tick(AlsoTarget::Vanilla, true);
        m.set_also_tick(AlsoTarget::Cm, true);
        m
    };
    for (case, make, folders) in [
        ("pbr", &pbr as &dyn Fn(&Path) -> AppModel, vec![""]),
        ("plain", &plain, vec![""]),
        ("also", &also, vec!["Mod PBR/", "Mod Vanilla/", "Mod CM/"]),
    ] {
        let d = tempfile::tempdir().unwrap();
        let made = saved(make(&d.path().join("made")));
        auto_normal(&made, "auto/teeth_n.png");
        let name = made.file_name().unwrap();
        let [w, h] = ["w", "h"].map(|n| d.path().join(n).join(name));
        copy_tree(&made, &w);
        copy_tree(&made, &h);
        let [w_out, h_out] = ["w", "h"].map(|n| d.path().join(n).join("export"));
        let mut m = window(&w);
        support::choose_export(&mut m, w_out.clone());
        export(&mut m);
        let mut m = headless(&h, Some(&h_out));
        assert!(m.needs_write(), "guard: a choice waits");
        export(&mut m);
        let (theirs, ours) = (outputs(&w_out), outputs(&h_out));
        for folder in folders {
            let dds = |p: &&String| p.starts_with(folder) && p.ends_with(".dds");
            assert!(ours.keys().any(|p| dds(&p)), "guard: {case}: {ours:?}");
        }
        assert!(ours.keys().any(|p| p.ends_with("teeth_n.dds")), "guard");
        let json = ours.keys().any(|p| p.contains("PBRNIFPatcher/"));
        assert_eq!(json, case != "plain", "guard: {ours:?}");
        assert_eq!(ours, theirs, "{case}");
    }
}

/// The sidecar alone carries the records to the window. Catches a record export mode keeps in memory only.
#[test]
fn a_fresh_window_takes_the_records_in() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(&saved(support::pbr_ready(d.path())));
    m.save().unwrap();
    let root = saved(m);
    let mut m = headless(&root, None);
    assert!(!m.needs_write(), "guard: no choice waits");
    export(&mut m);
    let json = support::pgp_json_path(&m);
    let key = record_key(&json);
    let project = root.join("sdc-project.toml");
    assert!(!std::fs::read_to_string(&project).unwrap().contains(&key));

    let mut m = window(&root);
    assert!(!m.unsaved() && !m.needs_write(), "opens clean");
    m.set_json_value("landscape/rock01", "specular_level", Some(json!(0.05)));
    idle_long(&mut m);
    export(&mut m);
    assert!(
        m.export.not_written.is_empty(),
        "{:?}",
        m.export.not_written
    );
    assert_eq!(states(&m, FileKind::PgPatcher), [FileState::Replaced]);
    let text = std::fs::read_to_string(&project).unwrap();
    assert!(text.contains(&key), "{text}");
}

/// Catches an export that restores crash edits, or drops the recovery of either document.
#[test]
fn waiting_crash_edits_are_still_offered_after_an_export() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let (toml, project) = (root.join("sdc.toml"), root.join("sdc-project.toml"));
    let text = std::fs::read_to_string(&toml).unwrap();
    let crashed = format!("{text}# not saved\n");
    let same = std::fs::read_to_string(&project).unwrap();
    let (edits, _) = sdc_gui::crash_log::write_recovery_one(&toml, &crashed).unwrap();
    // One that holds nothing new: the window deletes it at its next open.
    let (equal, _) = sdc_gui::crash_log::write_recovery_one(&project, &same).unwrap();
    let before = tree_hashes(&[&root]);
    let mut m = headless(&root, None);
    assert!(!m.project.as_ref().unwrap().text().contains("# not saved"));
    export(&mut m);
    let changed = changed(&root, &before);
    assert!(
        changed.is_subset(&names(&[SIDECAR, LOCK])),
        "{changed:?} ({edits:?}, {equal:?})"
    );
    let m = window(&root);
    assert!(m.project.as_ref().unwrap().text().contains("# not saved"));
    assert!(!equal.exists(), "guard: the window reads the recoveries");
}

/// Spoils the sidecar of the project at a root while the value it returns lives; `None`: this machine cannot.
type Fault = fn(&Path) -> Option<Box<dyn std::any::Any>>;

fn sidecar_folder(root: &Path) -> PathBuf {
    let side = root.join(SIDECAR);
    let _ = std::fs::remove_file(&side);
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    side
}

fn none(_: &Path) -> Option<Box<dyn std::any::Any>> {
    Some(Box::new(()))
}

fn malformed(root: &Path) -> Option<Box<dyn std::any::Any>> {
    std::fs::write(sidecar_folder(root), b"{not json").unwrap();
    Some(Box::new(()))
}

fn locked(root: &Path) -> Option<Box<dyn std::any::Any>> {
    if cfg!(not(windows)) {
        eprintln!("skipped: `FileLock` locks on Windows only");
        return None;
    }
    sidecar_folder(root);
    let held = FileLock::take(&root.join(LOCK), Duration::ZERO).unwrap();
    Some(Box::new(held.expect("guard: free")))
}

fn linked(root: &Path) -> Option<Box<dyn std::any::Any>> {
    let target = root.join("../elsewhere.json");
    std::fs::write(&target, b"{}").unwrap();
    let side = sidecar_folder(root);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&target, &side);
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(&target, &side);
    match made {
        Ok(()) => Some(Box::new(())),
        Err(e) if cfg!(windows) && e.raw_os_error() == Some(1314) => {
            eprintln!("skipped: no right to make a symbolic link ({e})");
            None
        }
        Err(e) => panic!("symbolic link: {e}"),
    }
}

fn unwritable(root: &Path) -> Option<Box<dyn std::any::Any>> {
    let _ = std::fs::remove_dir_all(root.join("_sdc"));
    std::fs::write(root.join("_sdc"), b"not a folder").unwrap();
    Some(Box::new(()))
}

/// Exports `root` into `out` under `fault`; every JSON file and copy it wrote, and the paths it says have no record.
fn unrecorded(root: &Path, out: &Path, fault: Fault) -> Option<(BTreeSet<PathBuf>, Vec<PathBuf>)> {
    let _held = fault(root)?;
    let mut m = headless(root, Some(out));
    export(&mut m);
    let made = m.export.files.iter().filter(|f| {
        assert_eq!(f.state, FileState::Created, "{f:?}");
        assert!(f.path.is_file(), "{f:?}");
        true
    });
    let made = made.map(|f| f.path.clone()).collect();
    // No note says the hash is in the document instead.
    let kept = |n: &String| n == sdc_gui::model::SIDECAR_KEPT;
    assert!(!m.export.notes.iter().any(kept), "{:?}", m.export.notes);
    for f in &m.export.record_failures {
        assert!(f.why.contains("not recorded"), "{f:?}");
    }
    let failures = m.export.record_failures.iter();
    Some((made, failures.map(|f| f.path.clone()).collect()))
}

/// Catches each way a record is lost that would leave the next export taking the file for someone else's, unsaid.
#[test]
fn a_record_that_fails_is_reported() {
    for (case, out, fault) in [
        ("linked", "c", linked as Fault),
        ("locked", "c", locked),
        ("malformed", "c", malformed),
        ("unwritable", "c", unwritable),
        ("no Unicode name", "c\u{fffd}", none),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = saved(support::pbr_ready(d.path()));
        let Some((made, said)) = unrecorded(&root, &d.path().join(out), fault) else {
            continue;
        };
        assert_eq!(made.len(), 1, "guard: the PGPatcher JSON");
        assert_eq!(said, Vec::from_iter(made), "{case}");
    }
}

/// The guarded kinds and the borrowed copies say it too, for a sidecar that refuses and for a name no record can hold.
/// Catches a check behind `finish_guarded`'s or `copy_files`' early return.
#[test]
fn every_finisher_reports_its_unrecorded_files() {
    let cs = |d: &Path| saved(crate::cs_pbr_export::with_blocks(d));
    let copies = |d: &Path| saved(crate::pbr_export::vanilla_borrow(d).0);
    for (kind, make, files) in [
        ("cs", &cs as &dyn Fn(&Path) -> PathBuf, 3),
        ("copies", &copies, 1),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = make(d.path());
        for (case, out, fault) in [
            ("malformed", "c", malformed as Fault),
            ("no Unicode name", "c\u{fffd}", none),
        ] {
            let (made, said) = unrecorded(&root, &d.path().join(out), fault).unwrap();
            assert_eq!(made.len(), files, "guard: {kind}: {made:?}");
            assert_eq!(said.len(), files, "{kind}, {case}: each once: {said:?}");
            assert_eq!(BTreeSet::from_iter(said), made, "{kind}, {case}");
            let _ = std::fs::remove_dir_all(root.join("_sdc"));
        }
    }
}

/// PX13's rule holds for the failures: two spellings of one file are one. Catches a hair JSON named twice, for a path
/// no record can hold and for a sidecar that refuses both spellings.
#[cfg(windows)]
#[test]
fn a_file_with_two_spellings_fails_once() {
    let mut wrong = vec![];
    for (to, fault) in [("\u{fffd}", none as Fault), ("plain", malformed)] {
        let d = tempfile::tempdir().unwrap();
        let m = crate::hair_json::two_spellings(d.path(), &d.path().join(to));
        let root = saved(m);
        let _held = fault(&root);
        let mut m = headless(&root, None);
        export(&mut m);
        let files: Vec<&PathBuf> = m.export.files.iter().map(|f| &f.path).collect();
        assert_eq!(files.len(), 1, "guard: {to}: {files:?}");
        let failures = &m.export.record_failures;
        if !failures.iter().map(|f| &f.path).eq(files) {
            wrong.push((to, failures.clone()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// `-o C` over a saved export folder A and a saved Also location B. Catches one root that still reads a saved folder.
#[test]
fn out_replaces_both_saved_folders() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::xpmf_export::opened_pbr_dir(d.path());
    m.sets_doc.as_mut().unwrap().set_xpmf(
        crate::xpmf_export::PBR_ID,
        json!({"shelterFade": 40}).as_object().cloned(),
    );
    let [a, b, c] = ["export", "also", "c"].map(|n| d.path().join(n));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_location(&b);
    m.set_also_settings(|e| {
        e.names = FolderNames {
            pbr: Some("P".into()),
            vanilla: Some("V".into()),
            cm: None,
        }
    });
    let root = saved(m);
    for saved in [&a, &b] {
        std::fs::create_dir_all(saved).unwrap();
        std::fs::write(saved.join("mine.txt"), b"mine").unwrap();
    }
    let before = [tree_hashes(&[&a]), tree_hashes(&[&b])];
    let mut m = headless(&root, Some(&c));
    export(&mut m);
    assert_eq!([tree_hashes(&[&a]), tree_hashes(&[&b])], before);
    let made: Vec<String> = outputs(&c).into_keys().collect();
    for under in ["P/", "V/"] {
        for (what, end) in [("texture", ".dds"), ("profile", ".json")] {
            let some = made.iter().any(|p| {
                p.starts_with(under) && p.ends_with(end) && (end == ".dds" || p.contains("/XPMF/"))
            });
            assert!(some, "{under} {what}: {made:?}");
        }
    }
    assert!(
        made.iter()
            .all(|p| p.starts_with("P/") || p.starts_with("V/")),
        "{made:?}"
    );
}

/// `-o` moves the files and changes nothing else, whatever earlier exports left in the project's own folders. With a
/// tick on, the export folder is such a folder beside the Also location; without one, it is the other way round.
/// Catches old outputs read as sources, and a `textures` folder among them read as the layout of the sources.
#[test]
fn out_gives_the_files_of_a_run_without_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_ready(d.path());
    let root = m.root.clone().unwrap();
    let [build, also] = ["build", "also"].map(|n| root.join(n));
    support::choose_export(&mut m, build.clone());
    export(&mut m);
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_location(&also);
    saved_again(&mut m);
    export(&mut headless(&root, None));
    let sources = |m: &AppModel| -> Vec<String> { m.items.iter().map(|i| i.key.clone()).collect() };
    for (tick, place) in [(true, also), (false, build)] {
        if !tick {
            m.set_also_tick(AlsoTarget::Vanilla, false);
            saved_again(&mut m);
        }
        let mut without = headless(&root, None);
        let read = sources(&without);
        assert!(
            !read.iter().any(|k| k.ends_with(".dds")),
            "{tick}: {read:?}"
        );
        export(&mut without);
        let c = d.path().join(format!("c{tick}"));
        let mut with = headless(&root, Some(&c));
        assert_eq!(sources(&with), read, "{tick}");
        // Review names the manifest where the plan puts it, although it works the place out by itself.
        let planned = with.request().unwrap().output_root;
        let listed = support::listed(&with.review_writes());
        let manifest = planned.join("_sdc").join("manifest.jsonl");
        assert!(listed.iter().any(|e| e.path == manifest), "{manifest:?}");
        export(&mut with);
        assert_eq!(outputs(&c), outputs(&place), "{tick}");
        assert!(outputs(&c).keys().any(|p| p.contains("textures/")), "guard");
    }
}

fn saved_again(m: &mut AppModel) {
    idle_long(m);
    m.save().unwrap();
}

/// The files the inventory of `m`'s Also export says will be there, relative to `dir`.
fn planned(m: &AppModel, dir: &Path) -> BTreeSet<String> {
    let rows = engine::inventory::inventory(
        &engine::api::Engine::new().unwrap(),
        &engine::session::AnalysisCache::default(),
        m.request().unwrap(),
        Some(&m.also_spec()),
        &CancelToken::default(),
    );
    let made = |s: &OutputState| {
        matches!(
            s,
            OutputState::WillWrite { .. } | OutputState::Current | OutputState::DecidedByRun(_)
        )
    };
    let rows = rows.unwrap().outputs.into_iter().filter(|r| made(&r.state));
    rows.map(|r| rel(dir, &r.output)).collect()
}

/// The first file that the walk at an Also export's end calls not written.
fn left(m: &AppModel) -> Option<&String> {
    let mut notes = m.export.notes.iter();
    notes.find(|n| n.contains(engine::also::NOT_WRITTEN))
}

/// The location can lie in a `textures` folder that the export itself makes. Catches a later folder that reads it as
/// the layout of the sources, where the first folder and a dry run could not see it.
#[test]
fn a_folder_the_export_makes_moves_no_later_folders_files() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_ready(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_tick(AlsoTarget::Cm, true);
    let root = saved(m);
    let build = root.join("textures/build");
    let mut m = headless(&root, Some(&build));
    let listed = planned(&m, &build);
    assert!(
        listed.iter().all(|p| p.contains("/textures/")),
        "{listed:?}"
    );
    export(&mut m);
    let dds = outputs(&build).into_keys().filter(|p| p.ends_with(".dds"));
    assert_eq!(dds.collect::<BTreeSet<_>>(), listed);
    assert_eq!(left(&m), None);
}

/// An Also folder can be named `textures`, and the location can lie in the project. Catches a phase that reads the
/// folder an earlier phase, or an earlier export, made there as the layout of the sources.
#[test]
fn a_folder_named_textures_moves_no_other_folders_files() {
    let mut wrong = vec![];
    for (pbr, vanilla) in [("textures", "V"), ("P", "textures")] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::pbr_ready(d.path());
        m.set_also_tick(AlsoTarget::Vanilla, true);
        m.set_also_settings(|e| {
            e.names = FolderNames {
                pbr: Some(pbr.into()),
                vanilla: Some(vanilla.into()),
                cm: None,
            }
        });
        let root = saved(m);
        let build = root.join("build");
        let mut lists = vec![];
        for _ in 0..2 {
            let mut m = headless(&root, Some(&build));
            lists.push(planned(&m, &build));
            export(&mut m);
            assert_eq!(left(&m), None, "{pbr} {vanilla}");
            let dds = outputs(&build).into_keys().filter(|p| p.ends_with(".dds"));
            lists.push(dds.collect());
        }
        let below = |p: &String| {
            p.starts_with(&format!("{pbr}/textures/"))
                || p.starts_with(&format!("{vanilla}/textures/"))
        };
        if !lists[0].iter().all(below) || lists.iter().any(|l| *l != lists[0]) {
            wrong.push((pbr, vanilla, lists));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// `-o` at a project file of a loose folder. Catches a folder made there, which the window could not open again.
#[test]
fn out_never_takes_a_project_files_place() {
    let d = tempfile::tempdir().unwrap();
    let root = support::mod_folder(d.path());
    let before = tree_hashes(&[&root]);
    for (out, also) in [
        ("sdc.toml/out", false),
        ("sdc-project.toml", false),
        ("sdc-project.toml/out", true),
    ] {
        let mut m = AppModel::new(GuiSettings::default(), None, support::session());
        m.export_mode = Some(mode(Some(&root.join(out))));
        m.open_folder(root.clone());
        idle_long(&mut m);
        if also {
            m.set_also_tick(AlsoTarget::Vanilla, true);
            idle_long(&mut m);
        }
        let said = m.take_error().unwrap_or_default();
        assert!(said.contains("project file"), "{out}: {said}");
        support::export_through(&mut m);
        idle_long(&mut m);
        assert!(!m.export_finished(), "{out}");
        assert_eq!(tree_hashes(&[&root]), before, "{out}");
        assert!(!root.join("sdc.toml").exists() && !root.join("sdc-project.toml").exists());
    }
}

/// Catches one public call of the model that still writes a project file, its read-only flag included.
#[test]
fn no_call_changes_a_project_file() {
    type Call = fn(&mut AppModel);
    let locked = |m: &mut AppModel, name: &str| {
        let p = m.root.as_ref().unwrap().join(name);
        let writable = std::fs::metadata(&p).unwrap().permissions();
        let mut perm = writable.clone();
        perm.set_readonly(true);
        std::fs::set_permissions(&p, perm).unwrap();
        let cleared = m.clear_read_only_flag(&p);
        let still = std::fs::metadata(&p).unwrap().permissions().readonly();
        std::fs::set_permissions(&p, writable).unwrap();
        !still || cleared.is_ok()
    };
    let calls: [(&str, Call); 7] = [
        ("export folder", |m| {
            m.set_export_folder(PathBuf::from("other"))
        }),
        ("without review", |m| {
            m.set_export_without_review(!m.export_without_review())
        }),
        ("target mod", |m| {
            let target = m.root.as_ref().unwrap().parent().unwrap().join("target");
            let _ = m.set_target_mod(Some(target));
        }),
        ("overwrite sdc.toml", |m| {
            m.resolve_external_change(DocKind::SdcToml, true)
        }),
        ("overwrite sdc-project.toml", |m| {
            m.resolve_external_change(DocKind::Project, true)
        }),
        ("rename conflict", |m| m.resolve_rename_conflict(true)),
        ("save", |m| {
            let _ = m.save();
        }),
    ];
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("target")).unwrap();
    // The second save takes what the app chose at the reopen.
    let root = saved(window(&saved(support::pbr_ready(d.path()))));
    let files = ["sdc.toml", "sdc-project.toml"].map(|n| root.join(n));
    let texts = files.each_ref().map(|p| std::fs::read(p).unwrap());
    let mut wrote = vec![];
    // A choice the app makes at the open gives the saves something to write, and lets a setting's own save wait for them.
    for waits in [false, true] {
        if waits {
            auto_normal(&root, "auto/teeth_n.png");
        }
        for (name, call) in calls {
            let mut m = headless(&root, None);
            assert_eq!(m.needs_write(), waits, "guard");
            let (before, dates) = (tree_hashes(&[&root]), files.each_ref().map(|p| date(p)));
            call(&mut m);
            idle_long(&mut m);
            if tree_hashes(&[&root]) != before || files.each_ref().map(|p| date(p)) != dates {
                wrote.push(name);
            }
            for (p, text) in files.iter().zip(&texts) {
                std::fs::write(p, text).unwrap();
            }
        }
    }
    let mut m = headless(&root, None);
    for name in ["sdc.toml", "sdc-project.toml"] {
        if locked(&mut m, name) {
            wrote.push(name);
        }
    }
    assert!(wrote.is_empty(), "{wrote:?}");
}

/// Without its ticker thread a plan fails as a plan does. Catches a wait for a plan that never lands.
#[test]
fn a_plan_that_cannot_start_its_ticker_fails() {
    let d = tempfile::tempdir().unwrap();
    let root = support::mod_folder(d.path());
    sdc_gui::worker::NO_PLAN_TICKER
        .lock()
        .unwrap()
        .push(root.clone());
    let mut m = AppModel::new(GuiSettings::default(), None, support::session());
    m.export_mode = Some(mode(None));
    m.open_folder(root);
    assert!(m.wait_idle(Duration::from_secs(20)), "the plan never lands");
    assert!(m.settled());
    assert_eq!(m.plan_exit_code, Some(3));
    let said = m.take_error().unwrap();
    assert!(said.contains("no thread"), "{said}");
}

/// Neither a project without a folder nor one whose `sdc-project.toml` cannot be read exports to the app-wide default,
/// which the window falls back to for the second.
#[test]
fn gui_tomls_folder_is_never_used() {
    for project in [None, Some("not toml [")] {
        let d = tempfile::tempdir().unwrap();
        let root = support::mod_folder(d.path());
        if let Some(text) = project {
            std::fs::write(root.join("sdc-project.toml"), text).unwrap();
        }
        let default = d.path().join("default");
        let settings = || GuiSettings {
            export_folder: Some(default.clone()),
            ..GuiSettings::default()
        };
        let mut m = AppModel::new(settings(), None, support::session());
        m.open_folder(root.clone());
        idle_long(&mut m);
        assert_eq!(m.export_folder_chosen().is_some(), project.is_some());
        let mut m = headless_with(&root, mode(None), settings(), None);
        assert_eq!(m.export_folder_chosen(), None, "{project:?}");
        support::export_through(&mut m);
        idle_long(&mut m);
        assert!(!m.export_finished() && !default.exists());
        let c = d.path().join("c");
        let m = headless_with(&root, mode(Some(&c)), settings(), None);
        assert_eq!(m.export_folder_chosen(), Some(c));
    }
}

/// Catches a document made for a folder that has none.
#[test]
fn a_loose_folder_gets_only_the_sidecar() {
    let d = tempfile::tempdir().unwrap();
    let root = crate::also_export::project(d.path()).root.unwrap();
    for f in ["sdc.toml", "sdc-project.toml"] {
        let _ = std::fs::remove_file(root.join(f));
    }
    let _ = std::fs::remove_dir_all(root.join("_sdc"));
    let before = tree_hashes(&[&root]);
    let mut m = headless(&root, Some(&d.path().join("c")));
    export(&mut m);
    assert!(support::pgp_json_path(&m).is_file(), "guard");
    let changed = changed(&root, &before);
    assert!(changed.contains(SIDECAR), "{changed:?}");
    assert!(changed.is_subset(&names(&[SIDECAR, LOCK])), "{changed:?}");
}

/// Catches a run that exports while the scan's texture paths are still to come.
#[test]
fn it_waits_for_known_paths() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::ready_project(d.path(), &["a"]));
    let db = d.path().join("scan.db");
    drop(modscan::store::Store::open(&db).unwrap());
    let mut m = headless(&root, None);
    m.scan_db = Some(db);
    m.refresh_known_paths();
    assert!(!m.busy(), "guard: nothing else is under way");
    assert!(!m.settled());
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while !m.settled() {
        assert!(std::time::Instant::now() < end, "it never settled");
        m.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn choice(key: &str, field: &str, value: Option<serde_json::Value>) -> Choice {
    Choice {
        key: key.into(),
        field: field.into(),
        value,
    }
}

/// Catches a choice named by its file name alone, a saved setting or another program's edit listed as the run's, and a
/// setting taken out that is not listed.
#[test]
fn choices_are_listed_by_full_key() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for f in ["a/rock_n.png", "b/rock_n.png", "c/rock_n.png"] {
        auto_normal(&root, f);
    }
    std::fs::write(
        root.join("sdc.toml"),
        "[files.\"c/rock_n.png\"]\nsubtype = \"normal\"\ngreen = \"directx\"\n",
    )
    .unwrap();
    let mut m = headless(&root, Some(&d.path().join("c")));
    let normal = || Some(json!("normal"));
    let ours = [
        choice("a/rock_n.png", "subtype", normal()),
        choice("b/rock_n.png", "subtype", normal()),
    ];
    assert_eq!(m.choices_made(), ours);
    support::touch_sdc_toml_by_hand(&root, "[files.\"x.png\"]\nsubtype = \"diffuse\"\n");
    assert_eq!(m.choices_made(), ours);
    m.replan();
    idle_long(&mut m);
    assert_eq!(m.choices_made(), ours);
    m.clear_field("c/rock_n.png", "green");
    let mut all = ours.to_vec();
    all.push(choice("c/rock_n.png", "green", None));
    assert_eq!(m.choices_made(), all);
}

/// `root` holds a hair set whose normal packs the flow, and a PBR set.
fn hair_and_pbr(d: &Path) -> PathBuf {
    let root = saved(crate::hair_json::project(d, true));
    for (n, c) in [
        ("steel", [200, 200, 200]),
        ("steel_n", [128, 128, 255]),
        ("steel_rmaos", [128, 255, 200]),
    ] {
        let to = root.join("pbr/arm");
        std::fs::create_dir_all(&to).unwrap();
        support::flat_png(&to, &format!("{n}.png"), c);
    }
    root
}

/// The command's token is set once the engine is done. Catches a finisher that asks only how the engine ended.
#[test]
fn a_cancel_before_the_json_writes_only_hair() {
    let d = tempfile::tempdir().unwrap();
    let root = hair_and_pbr(d.path());
    let mut m = headless(&root, None);
    m.before_finishers = Some(Box::new(|m| token(m).cancel()));
    export(&mut m);
    let s = m.export.summary.as_ref().unwrap();
    assert!(s.cancelled.is_empty(), "guard: {s:?}");
    assert_eq!(states(&m, FileKind::Hair), [FileState::Created]);
    assert_eq!(states(&m, FileKind::PgPatcher), [FileState::Cancelled]);
    assert!(!support::pgp_json_path(&m).exists());
    assert!(m.export.record_failures.is_empty());

    let mut m = headless(&root, None);
    export(&mut m);
    assert!(
        support::pgp_json_path(&m).is_file(),
        "guard: it was due: {:?}",
        m.export.notes
    );
}

/// A cancel while the PGPatcher JSON is written: that kind ends and is recorded, the next one does not start.
#[test]
fn a_cancel_in_one_json_kind_stops_the_next() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(crate::xpmf_export::opened_pbr_dir(d.path()));
    let mut m = headless(&root, None);
    let json = support::pgp_json_path(&m);
    let cancel = token(&m);
    let _hook = engine::publish::on_after_publish(&json, move || cancel.cancel());
    export(&mut m);
    assert_eq!(states(&m, FileKind::PgPatcher), [FileState::Created]);
    let side = std::fs::read_to_string(root.join(SIDECAR)).unwrap();
    assert!(side.contains(&record_key(&json)), "{side}");
    let cs = states(&m, FileKind::CsPbr);
    assert_eq!(cs, [FileState::Cancelled; 2]);
    assert!(!m.export_root().join("PBRMaterialObjects").exists());
}

/// Catches an Also export's walk that has a token of its own.
#[test]
fn a_cancel_before_the_walk_stops_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::also_export::project(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    let root = saved(m);
    let vanilla = d.path().join("out/Mod Vanilla");
    std::fs::create_dir_all(&vanilla).unwrap();
    std::fs::write(vanilla.join("mine.txt"), b"mine").unwrap();
    for cancelled in [true, false] {
        let mut m = headless(&root, None);
        if cancelled {
            m.before_walk = Some(Box::new(|m| {
                assert!(support::pgp_json_path(m).is_file() || m.also_root().is_some());
                token(m).cancel();
            }));
        }
        export(&mut m);
        let named = |n: &String| n.ends_with(engine::also::NOT_WRITTEN);
        assert_eq!(m.export.notes.iter().any(named), !cancelled);
        let json = m.also_root().unwrap().join("PBRNIFPatcher/Mod.json");
        assert!(json.is_file(), "{:?}", m.export.notes);
    }
}

/// Catches a worker that runs on a token of its own, which the command's Ctrl+C never reaches.
#[test]
fn the_worker_runs_on_the_commands_token() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::ready_project(d.path(), &["a"]));
    let mut m = headless(&root, None);
    m.before_export_worker = Some(|m| token(m).cancel());
    export(&mut m);
    let s = m.export.summary.as_ref().unwrap();
    assert!(!s.cancelled.is_empty(), "{s:?}");
}

/// The command gets what the engine emits, in its order: the events as they enter the export's worker, `Progress` and the
/// refusal of one texture included. Catches one lost, doubled, changed or reordered on the way.
#[test]
fn every_event_reaches_the_command() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::ready_project(d.path(), &["a"]));
    let (tx, rx) = std::sync::mpsc::channel();
    let mut mode = mode(None);
    mode.events = Some(tx);
    let mut m = headless_with(&root, mode, GuiSettings::default(), None);
    let refused = &m.item("g/a_n.png").unwrap().job.as_ref().unwrap().output;
    std::fs::create_dir_all(refused.parent().unwrap()).unwrap();
    std::fs::write(refused, b"theirs").unwrap();
    let emitted = std::sync::Arc::new(engine::events::VecSink::default());
    let tap = (m.request().unwrap().output_root, emitted.clone());
    sdc_gui::worker::EVENT_TAPS.lock().unwrap().push(tap);
    export(&mut m);
    let (emitted, sent) = (emitted.take(), rx.try_iter().collect::<Vec<_>>());
    assert_eq!(sent, emitted);
    let count = |of: fn(&EventKind) -> bool| sent.iter().filter(|e| of(&e.kind)).count();
    assert!(count(|k| matches!(k, EventKind::Progress { .. })) > 1);
    let refused = |k: &EventKind| matches!(k, EventKind::FileSkipped { not_written, .. } if not_written.is_some());
    assert_eq!(count(refused), 1);
}

/// `foreign` is the engine's scope alone; a JSON file or a copy needs its own approval. Catches one that opens the other.
#[test]
fn foreign_files_are_replaced_only_as_the_mode_says() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    for (foreign, approved) in [(false, false), (true, false), (true, true)] {
        let case = format!("foreign {foreign}, approved {approved}");
        let out = d.path().join(format!("{foreign}{approved}"));
        let mut mode = mode(Some(&out));
        mode.foreign = foreign;
        let json = out.join("PBRNIFPatcher/textures.json");
        if approved {
            let theirs = (json.clone(), sha256_hex(b"theirs"));
            mode.approvals = [(path_key(&json), theirs)].into();
        }
        let mut m = headless_with(&root, mode, GuiSettings::default(), None);
        assert_eq!(json, support::pgp_json_path(&m), "guard");
        let item = m.item("landscape/rock01.png").unwrap();
        let dds = item.job.as_ref().unwrap().output.clone();
        for p in [&json, &dds] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"theirs").unwrap();
        }
        export(&mut m);
        let kept = |p: &Path| std::fs::read(p).unwrap() == b"theirs";
        assert_eq!(kept(&dds), !foreign, "{case}");
        assert_eq!(kept(&json), !approved, "{case}");
    }
}

/// `sdc.toml` is not saved, so its read-only flag stops nothing. The window says why it stops.
#[test]
fn a_read_only_sdc_toml_does_not_stop_an_also_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::also_export::project(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    let root = saved(m);
    let toml = root.join("sdc.toml");
    let writable = std::fs::metadata(&toml).unwrap().permissions();
    let mut locked = writable.clone();
    locked.set_readonly(true);
    std::fs::set_permissions(&toml, locked).unwrap();
    let mut w = window(&root);
    w.open_review();
    assert!(w.also_gate().is_err(), "guard");
    let mut m = headless(&root, None);
    export(&mut m);
    std::fs::set_permissions(&toml, writable).unwrap();
    assert!(m.export.summary.is_some());
}

/// Nobody looks at the tiles. Catches images decoded for a DDS mod's files while it is planned.
#[test]
fn no_tile_image_is_read() {
    let d = tempfile::tempdir().unwrap();
    let root = support::dds_pbr_sets(d.path(), &["a"]);
    assert!(window(&root).dds_thumb_requests > 0, "guard");
    assert_eq!(headless(&root, None).dds_thumb_requests, 0);
}

/// Catches a dialog the command never hears of, or hears of twice.
#[test]
fn an_open_dialog_is_taken_as_text() {
    let d = tempfile::tempdir().unwrap();
    let mut m = headless(&support::mod_folder(d.path()), None);
    assert_eq!(m.take_error(), None);
    m.dialog = Some(Dialog::Error("the disk is full".into()));
    assert_eq!(m.take_error().as_deref(), Some("the disk is full"));
    assert_eq!(m.take_error(), None);
    m.dialog = Some(Dialog::ExternalChange(DocKind::SdcToml));
    let said = m.take_error().unwrap();
    assert!(said.contains("sdc.toml"), "{said}");
}

/// Note PX25 holds in the window: an Also folder named `textures` inside a project that lies under a `textures`
/// folder is not the layout of the sources, so a second export writes where the first did, as `sdc export` does.
#[test]
fn the_window_reads_no_also_folder_as_layout() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("Mod/textures/armor");
    auto_normal(&root, "teeth_n.png");
    let mut m = window(&root);
    support::choose_export(&mut m, d.path().join("out"));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_settings(|e| e.names.vanilla = Some("textures".into()));
    let build = root.join("build");
    m.set_also_location(&build);
    saved_again(&mut m);
    export(&mut m);
    let first = outputs(&build);
    assert!(
        first.contains_key("textures/textures/armor/teeth_n.dds"),
        "guard: {first:?}"
    );
    export(&mut m);
    assert_eq!(outputs(&build), first);
    assert_eq!(left(&m), None);
    export(&mut headless(&root, None));
    assert_eq!(outputs(&build), first, "sdc export");
    // A file at the path the second export wrote before is named, and kept.
    std::fs::write(build.join("armor PBR/teeth_n.dds"), b"old").unwrap();
    export(&mut m);
    let note = left(&m).expect("a note");
    assert!(note.starts_with("armor PBR/teeth_n.dds: "), "{note}");
}

/// The window reads as source what it always read: the saved export folder while an Also export writes elsewhere, and
/// the folders of a saved Also location while no tick is on (Note PX25).
#[test]
fn the_window_loses_no_source_to_an_export_folder() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("Mod");
    auto_normal(&root, "textures/armor/iron_n.png");
    let mut m = window(&root);
    support::choose_export(&mut m, root.join("textures"));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_location(&d.path().join("build"));
    saved_again(&mut m);
    let read = |key: &str| {
        let m = window(&root);
        assert!(m.item(key).is_some_and(|i| i.job.is_some()), "{key}");
    };
    read("textures/armor/iron_n.png");
    m.set_also_location(&root.join("kept"));
    m.set_also_tick(AlsoTarget::Vanilla, false);
    support::choose_export(&mut m, d.path().join("out"));
    saved_again(&mut m);
    auto_normal(&root, "kept/Mod PBR/x_n.png");
    read("textures/armor/iron_n.png");
    read("kept/Mod PBR/x_n.png");
}
