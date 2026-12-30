//! Note PX: `inventory::inventory` lists what an export would write. Most tests list, then run the same request for real
//! and compare the two (`listed_then_run`).
mod also_support;
use also_support::*;
use engine::also::{AlsoSpec, Phase};
use engine::api::*;
use engine::codes::Code;
use engine::events::*;
use engine::inventory::{inventory, OutputState, Owner, PlannedOutput};
use engine::manifest::{output_key, Manifest, ManifestRecord};
use engine::overrides::parse_set;
use engine::presets::AlsoTarget;
use engine::publish::{path_key, sha256_hex, NotWrittenReason};
use engine::session::{AnalysisCache, Session};
use engine::sets::{set_key, OutputKey, SetEdit};
use engine::shader::Shader;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use OutputState::*;

const NEW: OutputState = WillWrite { exists: false };
const REPLACED: OutputState = WillWrite { exists: true };

fn look(req: &BatchRequest, also: Option<&AlsoSpec>) -> Result<Vec<PlannedOutput>, Stopped> {
    let engine = Engine::new().unwrap();
    let (cache, cancel) = (AnalysisCache::default(), CancelToken::default());
    inventory(&engine, &cache, req.clone(), also, &cancel).map(|list| list.outputs)
}

fn plain(req: BatchRequest) -> (BatchSummary, Vec<EngineEvent>) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let plan = engine
        .plan_cached(req, &rep, &cancel, &AnalysisCache::default())
        .unwrap();
    let sum = engine.run(plan, &rep, &cancel).unwrap();
    (sum, sink.take())
}

fn export(req: &BatchRequest, spec: Option<&AlsoSpec>) -> Vec<EngineEvent> {
    match spec {
        Some(spec) => {
            let (sum, ev) = also(req.clone(), spec);
            assert!(sum.as_ref().is_ok_and(|s| s.error.is_none()), "{sum:?}");
            ev
        }
        None => plain(req.clone()).1,
    }
}

/// What the run did with a file, in the inventory's words.
fn did(kind: &EventKind) -> Option<&'static str> {
    Some(match kind {
        EventKind::FileDone { .. } => "written",
        EventKind::FileFailed { .. } => "not made",
        EventKind::FileSkipped {
            not_written: Some(nw),
            ..
        } => match nw.reason {
            NotWrittenReason::Unreadable(_) => "failed",
            _ => "kept",
        },
        EventKind::FileSkipped { kind, .. } => match kind {
            SkipKind::UpToDate => "current",
            SkipKind::OnExistingSkip => "kept",
            SkipKind::Unresolved | SkipKind::Blocked | SkipKind::Duplicate => "not made",
            _ => return None,
        },
        _ => return None,
    })
}

fn says(state: &OutputState) -> &'static str {
    match state {
        WillWrite { .. } => "written",
        Current => "current",
        Kept(_) => "kept",
        Duplicate(_) | NotMade { .. } => "not made",
        DecidedByRun(_) => "decided",
        Failed(_) => "failed",
    }
}

/// The list as `<phase> <output below its root>` to state. Rows of one path make one entry only when they agree.
fn by_path(rows: &[PlannedOutput]) -> BTreeMap<String, Vec<OutputState>> {
    let mut out: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for r in rows {
        let key = format!("{:?} {}", r.phase, output_key(&r.root, &r.output));
        out.entry(key).or_default().push(r.state.clone());
    }
    out
}

/// Lists `req`, runs it for real, and fails unless the run did what the list says: every file it wrote, kept or found
/// current has a row, and every row the run does not decide says what became of it.
#[track_caller]
fn listed_then_run(req: &BatchRequest, spec: Option<&AlsoSpec>) -> Vec<PlannedOutput> {
    let rows = look(req, spec).unwrap();
    for r in &rows {
        let there = std::fs::symlink_metadata(&r.output).is_ok();
        match r.state {
            WillWrite { exists } => assert_eq!(exists, there, "{r:?}"),
            Current => assert!(there, "{r:?}"),
            _ => {}
        }
    }
    let mut ended: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for e in export(req, spec) {
        let (Some(job), Some(end)) = (&e.job, did(&e.kind)) else {
            continue;
        };
        let folders = [("Mod Vanilla/", Phase::Vanilla), ("Mod CM/", Phase::Cm)];
        let split = |(name, phase)| job.strip_prefix(name).map(|key| (phase, key));
        let (phase, key) = folders
            .into_iter()
            .find_map(split)
            .unwrap_or((Phase::Pbr, job));
        ended
            .entry(format!("{phase:?} {key}"))
            .or_default()
            .insert(end);
    }
    let listed = by_path(&rows);
    for (path, ends) in &ended {
        if ends.iter().any(|e| *e != "not made") {
            assert!(
                listed.contains_key(path),
                "{path} ({ends:?}) has no row: {listed:#?}"
            );
        }
    }
    for (path, states) in &listed {
        for state in states
            .iter()
            .filter(|s| !matches!(s, DecidedByRun(_) | Duplicate(_)))
        {
            let ends = ended.get(path);
            let failed = matches!(state, Failed(_));
            let agrees = |ends: &BTreeSet<&str>| {
                ends.contains(says(state)) || failed && ends.contains("not made")
            };
            assert!(ends.is_some_and(agrees), "{path}: {state:?}, but {ends:?}");
        }
    }
    rows
}

#[track_caller]
fn state(rows: &[PlannedOutput], path: &str) -> OutputState {
    let all = by_path(rows);
    match all.get(path).map(Vec::as_slice) {
        Some([one]) => one.clone(),
        other => panic!("{path}: {other:?} in {all:#?}"),
    }
}

/// `steel` under another name.
fn wood(m: &Path) {
    let d = m.join("textures/pbr/arm");
    png(&d.join("wood.png"), 16, 16, [120, 90, 60, 255]);
    png(&d.join("wood_n.png"), 16, 16, [128, 128, 255, 255]);
    png(&d.join("wood_rmaos.png"), 16, 16, [200, 0, 200, 255]);
}

/// The PBR sets `steel` and `wood`, the plain sets `cup` and `bowl`, and `lamp_glow`, which waits for a type.
fn mixed(m: &Path) {
    steel(m);
    wood(m);
    cup(m);
    gradient(&m.join("textures/clutter/bowl.png"));
    gradient(&m.join("textures/clutter/lamp_zork.png"));
}

/// `req` writes every set of [`mixed`] but `bowl`.
fn without_bowl(req: &mut BatchRequest) {
    let root = req.output_root.clone();
    let ids = [
        "pbr/arm/steel",
        "pbr/arm/wood",
        "clutter/cup",
        "clutter/lamp_zork",
    ];
    let keys = ids.map(|id| set_key(&root, &format!("textures/{id}")));
    req.write_only = Some(keys.into());
}

fn append(path: &Path) {
    let mut bytes = std::fs::read(path).unwrap();
    bytes.extend_from_slice(b"mine");
    std::fs::write(path, bytes).unwrap();
}

/// Changes `path`, in its first byte too, and keeps its size and time.
fn edit_unseen(path: &Path) {
    let modified = std::fs::metadata(path).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(path).unwrap();
    bytes[0] ^= 1;
    *bytes.last_mut().unwrap() ^= 1;
    std::fs::write(path, bytes).unwrap();
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(modified).unwrap();
}

const CUP: &str = "textures/clutter/cup.dds";
const CUP_N: &str = "textures/clutter/cup_n.dds";

#[test]
fn a_plain_list_is_what_the_run_does() {
    let (_d, m, loc) = project(|m| {
        mixed(m);
        // Left out like `bowl`: two inputs of one name, and one that can't be read.
        for f in ["crate.png", "crate.bmp"] {
            image::RgbImage::new(16, 16)
                .save(m.join("textures/clutter").join(f))
                .unwrap();
        }
        std::fs::write(m.join("textures/clutter/crate_n.png"), b"broken").unwrap();
    });
    let out = loc.join("out");
    let mut req = request(&m, &out);
    without_bowl(&mut req);

    let rows = listed_then_run(&req, None);
    assert!(
        rows.iter().all(|r| r.phase == Phase::Pbr && r.root == out),
        "{rows:#?}"
    );
    let new = rows.iter().filter(|r| r.state == NEW).count();
    assert_eq!((rows.len(), new), (9, 8), "{rows:#?}");
    let lamp = rows.iter().find(|r| r.state != NEW).unwrap();
    assert!(
        matches!(&lamp.state, NotMade { code: Some(_), reason, failed: false } if !reason.is_empty())
    );
    assert_eq!(lamp.set, "textures/clutter/lamp_zork");
    assert_eq!(lamp.source, m.join("textures/clutter/lamp_zork.png"));

    let rows = listed_then_run(&req, None);
    let current = rows.iter().filter(|r| r.state == Current).count();
    assert_eq!((rows.len(), current), (9, 8), "unchanged: {rows:#?}");

    append(&out.join(CUP_N));
    std::fs::remove_file(out.join("textures/pbr/arm/wood.dds")).unwrap();
    let format = parse_set("file:**/cup.png.format=bc1").unwrap();
    req.overrides.push(format);
    let rows = listed_then_run(&req, None);
    assert_eq!(state(&rows, &format!("Pbr {CUP}")), REPLACED);
    let edited = NotWrittenReason::Changed.to_string();
    assert_eq!(state(&rows, &format!("Pbr {CUP_N}")), Kept(edited));
    assert_eq!(state(&rows, "Pbr textures/pbr/arm/wood.dds"), NEW);
    assert_eq!(state(&rows, "Pbr textures/pbr/arm/steel.dds"), Current);
}

/// Only a copy that is there and whose twin changes is `DecidedByRun`; a first and an unchanged list have none, so the
/// comparison is never about nothing.
#[test]
fn an_also_list_is_what_the_run_does_in_every_folder() {
    let (_d, m, loc) = project(mixed);
    let mut sp = spec(&loc, BOTH);
    sp.cfg.skip = ["textures/pbr/arm/wood".to_string()].into();
    let mut req = request(&m, &loc);
    without_bowl(&mut req);
    let (pbr, van, cm) = (
        loc.join("Mod PBR"),
        loc.join("Mod Vanilla"),
        loc.join("Mod CM"),
    );
    let waiting = |rows: &[PlannedOutput]| -> Vec<(Phase, String, Option<PathBuf>)> {
        rows.iter()
            .filter(|r| matches!(r.state, DecidedByRun(_)))
            .map(|r| {
                (
                    r.phase,
                    output_key(&r.root, &r.output),
                    r.copied_from.clone(),
                )
            })
            .collect()
    };
    let copy = |key: &str| (Phase::Vanilla, key.to_string(), Some(pbr.join(key)));

    let rows = listed_then_run(&req, Some(&sp));
    assert_eq!(waiting(&rows), [], "a missing file is written either way");
    let copies: Vec<_> = rows.iter().filter_map(|r| r.copied_from.clone()).collect();
    assert_eq!(copies, [pbr.join(CUP), pbr.join(CUP_N)]);
    let ready = |p: Phase, s: &OutputState| {
        let of = |r: &&PlannedOutput| r.phase == p && r.state == *s;
        rows.iter().filter(of).count()
    };
    assert_eq!(
        [Phase::Pbr, Phase::Vanilla, Phase::Cm].map(|p| ready(p, &NEW)),
        [8, 4, 1]
    );
    assert!(
        !rows
            .iter()
            .any(|r| r.set.contains("bowl") || r.phase != Phase::Pbr && r.set.contains("wood")),
        "a left-out set: {rows:#?}"
    );
    let roots: BTreeSet<_> = rows.iter().map(|r| (r.phase as u8, &r.root)).collect();
    assert_eq!(roots, BTreeSet::from([(0, &pbr), (1, &van), (2, &cm)]));

    let rows = listed_then_run(&req, Some(&sp));
    let other: Vec<_> = rows.iter().filter(|r| r.state != Current).collect();
    assert_eq!(
        other.len(),
        2,
        "unchanged: the undecided texture alone, twice: {other:#?}"
    );
    assert!(other.iter().all(|r| matches!(r.state, NotMade { .. })));
    let copies = rows.iter().filter(|r| r.copied_from.is_some()).count();
    assert_eq!(copies, 2, "{rows:#?}");

    // A new setting of the one twin; the other copy is gone beside a current twin; a hand-edited file per folder.
    req.overrides
        .push(parse_set("file:**/cup.png.format=bc1").unwrap());
    std::fs::remove_file(van.join(CUP_N)).unwrap();
    append(&pbr.join("textures/pbr/arm/steel_n.dds"));
    append(&van.join("textures/arm/steel.dds"));
    append(&cm.join("textures/arm/steel_m.dds"));
    let rows = listed_then_run(&req, Some(&sp));
    assert_eq!(state(&rows, &format!("Pbr {CUP}")), REPLACED);
    assert_eq!(waiting(&rows), [copy(CUP)]);
    assert_eq!(state(&rows, &format!("Vanilla {CUP_N}")), NEW);
    let edited = Kept(NotWrittenReason::Changed.to_string());
    for path in [
        "Pbr textures/pbr/arm/steel_n.dds",
        "Vanilla textures/arm/steel.dds",
        "Cm textures/arm/steel_m.dds",
    ] {
        assert_eq!(state(&rows, path), edited, "{path}");
    }

    // Another file where a copy goes, then one that holds the twin's bytes already.
    for (bytes, want) in [
        (
            b"theirs".to_vec(),
            Kept(NotWrittenReason::Changed.to_string()),
        ),
        (std::fs::read(pbr.join(CUP_N)).unwrap(), REPLACED),
    ] {
        std::fs::write(van.join(CUP_N), bytes).unwrap();
        let rows = listed_then_run(&req, Some(&sp));
        assert_eq!(state(&rows, &format!("Vanilla {CUP_N}")), want);
    }
}

/// The overwrite scope decides for an output and for a copy alike, a locked file is a failed look even then, and a
/// link or a folder is never `WillWrite`.
#[test]
fn what_is_in_the_way_is_said() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let req = request(&m, &loc);
    export(&req, Some(&sp));
    let (pbr, van) = (
        loc.join("Mod PBR").join(CUP_N),
        loc.join("Mod Vanilla").join(CUP),
    );
    let paths = [format!("Pbr {CUP_N}"), format!("Vanilla {CUP}")];
    let foreign = |scope: OverwriteScope| BatchRequest {
        overwrite: scope,
        ..req.clone()
    };
    let approve = |bytes: &[u8]| {
        let hash = sha256_hex(bytes);
        let entry = |p: &PathBuf| (path_key(p), (p.clone(), hash.clone()));
        foreign(OverwriteScope::Approved([&pbr, &van].map(entry).into()))
    };
    let both = |req: &BatchRequest| {
        let rows = listed_then_run(req, Some(&sp));
        [&paths[0], &paths[1]].map(|p| state(&rows, p))
    };
    let edit = || [&pbr, &van].map(|p| std::fs::write(p, b"theirs").unwrap());
    let stale = Kept(NotWrittenReason::ChangedSinceApproved.to_string());

    edit();
    let changed = Kept(NotWrittenReason::Changed.to_string());
    assert_eq!(both(&req), [changed.clone(), changed]);
    assert_eq!(both(&approve(b"another")), [stale.clone(), stale.clone()]);
    assert_eq!(both(&approve(b"theirs")), [REPLACED, REPLACED]);
    edit();
    assert_eq!(
        both(&foreign(OverwriteScope::Foreign)),
        [REPLACED, REPLACED]
    );
    for p in [&pbr, &van] {
        std::fs::remove_file(p).unwrap();
    }
    assert_eq!(
        both(&approve(b"theirs")),
        [stale.clone(), stale],
        "an approved file that is gone"
    );

    export(&req, Some(&sp));
    for p in [&pbr, &van] {
        std::fs::remove_file(p).unwrap();
        std::fs::create_dir(p).unwrap();
    }
    let folder = Failed("a folder has this name".into());
    assert_eq!(both(&req), [folder.clone(), folder]);

    for link in [&pbr, &van] {
        std::fs::remove_dir(link).unwrap();
        dir_link(link, &m);
    }
    let link = Kept(NotWrittenReason::Link.to_string());
    assert_eq!(both(&req), [link.clone(), link]);
}

/// A link to a file no record knows is kept for the record it lacks, as the run says it.
#[test]
fn a_linked_file_has_the_runs_reason() {
    let (d, m, loc) = project(cup);
    let (out, theirs) = (loc.join("out"), d.path().join("theirs.dds"));
    std::fs::write(&theirs, b"theirs").unwrap();
    std::fs::create_dir_all(out.join("textures/clutter")).unwrap();
    #[cfg(windows)]
    let link = std::os::windows::fs::symlink_file;
    #[cfg(not(windows))]
    let link = std::os::unix::fs::symlink::<&PathBuf, PathBuf>;
    if let Err(e) = link(&theirs, out.join(CUP)) {
        assert!(
            cfg!(windows) && e.raw_os_error() == Some(1314),
            "cannot create symbolic link: {e}"
        );
        eprintln!("skipped: missing privilege to create a symbolic link ({e})");
        return;
    }
    let req = request(&m, &out);
    let rows = look(&req, None).unwrap();
    let Kept(why) = state(&rows, &format!("Pbr {CUP}")) else {
        panic!("{rows:#?}");
    };
    let refused = plain(req).0.not_written;
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0].reason.to_string(), why);
}

/// Every `on_existing` mode, a lower quality target, and a copy whose record alone is old (Note PC5), each over folders
/// with an edited file, a missing one and one without a record.
#[test]
fn every_mode_is_what_the_run_does() {
    let ultrafast = "encoder.effort=ultrafast";
    for (mode, extra) in [
        (OnExisting::IfChanged, None),
        (OnExisting::IfChanged, Some(ultrafast)),
        (OnExisting::Skip, None),
        (OnExisting::Overwrite, None),
        (OnExisting::Reencode, None),
    ] {
        let (_d, m, loc) = project(mixed);
        let sp = spec(&loc, BOTH);
        let mut req = request(&m, &loc);
        export(&req, Some(&sp));
        let van = loc.join("Mod Vanilla");
        let mut old: ManifestRecord = serde_json::from_value(record(&van, CUP).raw).unwrap();
        old.encode_version = Some("3.4.0".into());
        Manifest::at(&van).append(&old).unwrap();
        for folder in ["Mod PBR", "Mod Vanilla"] {
            let at = |f: &str| loc.join(folder).join("textures").join(f);
            append(&at("clutter/cup_n.dds"));
            std::fs::remove_file(at("clutter/bowl.dds")).unwrap();
        }
        gradient(&m.join("textures/clutter/vase.png"));
        std::fs::write(loc.join("Mod PBR/textures/clutter/vase.dds"), b"theirs").unwrap();

        req.on_existing = mode;
        req.overrides.extend(extra.map(|s| parse_set(s).unwrap()));
        let rows = listed_then_run(&req, Some(&sp));
        let cup = state(&rows, &format!("Vanilla {CUP}"));
        let want = match mode {
            OnExisting::IfChanged => "current",
            OnExisting::Skip => "kept",
            OnExisting::Overwrite => "written",
            _ => "decided",
        };
        assert_eq!(says(&cup), want, "{mode:?} {extra:?}: {cup:?}");
        let steel = state(&rows, "Pbr textures/pbr/arm/steel.dds");
        let want = match mode {
            OnExisting::IfChanged => "current",
            OnExisting::Skip => "kept",
            _ => "written",
        };
        assert_eq!(says(&steel), want, "{mode:?} {extra:?}: {steel:?}");
    }
}

/// A source that can't be read, and the packed file it stops, are not made; the second has no set in the plan.
#[test]
fn a_file_that_fails_to_load_is_not_made() {
    let (_d, m, loc) = project(|m| {
        let at = |f: &str| m.join("textures/pbr").join(f);
        png(&at("rock.png"), 16, 16, [200, 200, 200, 255]);
        png(&at("rock_metallic.png"), 16, 16, [9, 9, 9, 255]);
        std::fs::write(at("rock_roughness.png"), b"broken").unwrap();
    });
    let rows = look(&request(&m, &loc.join("out")), None).unwrap();
    let not_made = |name: &str| {
        let row = rows.iter().find(|r| r.output.ends_with(name)).unwrap();
        match &row.state {
            NotMade { reason, .. } => (row.set.as_str(), reason.as_str()),
            other => panic!("{name}: {other:?}"),
        }
    };
    let (set, why) = not_made("rock_roughness.dds");
    assert_eq!(set, "textures/pbr/rock");
    assert!(why.starts_with("Load: "), "{why}");
    let (set, why) = not_made("rock_rmaos.dds");
    assert_eq!(set, "");
    assert!(why.contains("rock_roughness.png"), "{why}");
}

/// A file in no set has no row, but one that can't be read has: the run lists its failure too.
#[test]
fn a_no_set_file_that_fails_to_load_is_not_made() {
    let (_d, m, loc) = project(|m| {
        cup(m);
        std::fs::write(m.join("textures/clutter/bowl.png"), b"broken").unwrap();
    });
    let mut req = request(&m, &loc.join("out"));
    req.set_edits = ["bowl", "cup_n"]
        .map(|f| SetEdit::NoSet {
            file: format!("textures/clutter/{f}.png"),
        })
        .into();
    let rows = listed_then_run(&req, None);
    let bowl = state(&rows, "Pbr textures/clutter/bowl.dds");
    assert!(
        matches!(&bowl, NotMade { code: None, reason, failed: true } if reason.starts_with("Load: ")),
        "{bowl:?}"
    );
    assert_eq!(rows.len(), 2, "cup and bowl: {rows:#?}");
}

/// Note RE: an output that only got a new name is `WillWrite` like any new one, and only the run names the old file.
#[test]
fn a_renamed_output_is_written_and_names_no_old_file() {
    let (_d, m, loc) = project(cup);
    let req = request(&m, &loc.join("out"));
    export(&req, None);
    let at = |f: &str| m.join("textures/clutter").join(f);
    std::fs::rename(at("cup.png"), at("mug.png")).unwrap();
    let mug = "textures/clutter/mug.dds";
    let rows = look(&req, None).unwrap();
    let row = rows.iter().find(|r| r.output.ends_with(mug)).unwrap();
    assert_eq!((&row.state, &row.copied_from), (&NEW, &None));
    let from: Vec<_> = export(&req, None)
        .into_iter()
        .filter(|e| e.job.as_deref() == Some(mug))
        .filter_map(|e| match e.kind {
            EventKind::FileDone { copied_from, .. } => copied_from,
            _ => None,
        })
        .collect();
    assert!(
        matches!(&from[..], [old] if old.ends_with(CUP)),
        "the run copies it: {from:?}"
    );
}

/// A file due a new encode, edited with its size and time kept: only its bytes tell, and the run keeps it.
#[test]
fn an_edit_that_keeps_size_and_time_is_found_before_a_write() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let sp = spec(&loc, BOTH);
    let mut req = request(&m, &loc);
    export(&req, Some(&sp));
    let edited = [
        ("Pbr", "Mod PBR", CUP),
        ("Vanilla", "Mod Vanilla", "textures/arm/steel.dds"),
        ("Cm", "Mod CM", "textures/arm/steel_m.dds"),
    ];
    for (_, folder, key) in edited {
        edit_unseen(&loc.join(folder).join(key));
    }
    png(
        &m.join("textures/pbr/arm/steel.png"),
        16,
        16,
        [20, 200, 90, 255],
    );
    let format = parse_set("file:**/cup.png.format=bc1").unwrap();
    req.overrides.push(format);
    for (scope, want) in [
        (
            OverwriteScope::None,
            Kept(NotWrittenReason::Changed.to_string()),
        ),
        (OverwriteScope::Foreign, REPLACED),
    ] {
        req.overwrite = scope;
        let rows = listed_then_run(&req, Some(&sp));
        for (phase, _, key) in edited {
            assert_eq!(
                state(&rows, &format!("{phase} {key}")),
                want,
                "{phase} {key}"
            );
        }
    }
}

/// A file with a folder's name stops the run in that folder, so the ones after it have no rows.
#[test]
fn a_file_with_an_also_folders_name_ends_the_list_there() {
    let folders = ["Mod PBR", "Mod Vanilla", "Mod CM"];
    let phases = [Phase::Pbr, Phase::Vanilla, Phase::Cm];
    // With `cup` alone every Vanilla file is a copy, so the plan has none of its own to show the failure.
    for (i, with_steel) in [(0, true), (1, true), (2, true), (1, false)] {
        let folder = folders[i];
        let (_d, m, loc) = project(|m| {
            cup(m);
            if with_steel {
                steel(m);
            }
        });
        std::fs::write(loc.join(folder), b"a file").unwrap();
        let (req, sp) = (request(&m, &loc), spec(&loc, BOTH));
        let rows = look(&req, Some(&sp)).unwrap();
        for (j, phase) in phases.into_iter().enumerate() {
            let states: Vec<_> = rows.iter().filter(|r| r.phase == phase).collect();
            let blocked =
                |s: &OutputState| matches!(s, Failed(why) if why.ends_with("is not a folder"));
            assert_eq!(states.is_empty(), j > i, "{folder}, {phase:?}: {rows:#?}");
            for r in states {
                assert!(
                    if j < i {
                        r.state == NEW
                    } else {
                        blocked(&r.state)
                    },
                    "{r:?}"
                );
            }
        }
        let s = also(req, &sp).0.unwrap();
        assert_eq!(
            s.error.map(|e| e.0),
            Some(phases[i]),
            "the run stops there too"
        );
    }
}

/// What is known of a Vanilla file before its PBR file is written is said, and only the rest waits.
#[test]
fn a_waiting_copy_says_what_is_known_already() {
    let (_d, m, loc) = project(|m| {
        cup(m);
        gradient(&m.join("textures/clutter/bowl.png"));
    });
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    std::fs::create_dir_all(van.join(CUP)).unwrap();
    let rows = listed_then_run(&req, Some(&sp));
    let at = |rows: &[PlannedOutput], key: &str| {
        let r = rows
            .iter()
            .find(|r| r.phase == Phase::Vanilla && r.output == van.join(key));
        let r = r.unwrap_or_else(|| panic!("{key}: {rows:#?}"));
        assert_eq!(r.copied_from, Some(pbr.join(key)));
        r.state.clone()
    };
    assert_eq!(at(&rows, CUP), Failed("a folder has this name".into()));

    std::fs::remove_dir(van.join(CUP)).unwrap();
    export(&req, Some(&sp));
    let bowl = "textures/clutter/bowl.dds";
    for (mode, want) in [
        (
            OnExisting::Skip,
            Kept("output exists (--on-existing skip)".into()),
        ),
        (OnExisting::Overwrite, REPLACED),
    ] {
        std::fs::remove_file(pbr.join(bowl)).unwrap();
        req.on_existing = mode;
        let rows = listed_then_run(&req, Some(&sp));
        assert_eq!(state(&rows, &format!("Pbr {bowl}")), NEW);
        assert_eq!(at(&rows, bowl), want, "{mode:?}");
    }
}

/// Note PB3: a file Vanilla encoded on its own and that still stands is no copy, though its PBR file is written now.
#[test]
fn a_standing_vanilla_encode_waits_for_no_twin() {
    for (own, now, aged) in [
        ("max", "ultrafast", false),
        ("ultrafast", "ultrafast", false),
        ("ultrafast", "ultrafast", true),
    ] {
        let (_d, m, loc) = project(cup);
        export_vanilla_alone(&m, &loc, own);
        if aged {
            age(&loc.join("Mod Vanilla"), CUP);
        }
        let req = at_effort(request(&m, &loc), now);
        let rows = listed_then_run(&req, Some(&spec(&loc, &[AlsoTarget::Vanilla])));
        for key in [CUP, CUP_N] {
            let at = |phase| {
                let of = |r: &&PlannedOutput| r.phase == phase && r.output == r.root.join(key);
                let r = rows.iter().find(of).unwrap();
                (r.state.clone(), r.copied_from.clone())
            };
            assert_eq!(at(Phase::Pbr), (NEW, None));
            assert_eq!(
                at(Phase::Vanilla),
                (Current, None),
                "{own} {now} {aged} {key}"
            );
        }
    }
}

#[test]
fn a_file_where_a_folder_must_go_is_a_failure() {
    let (_d, m, loc) = project(cup);
    let out = loc.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("textures"), b"a file").unwrap();
    let rows = listed_then_run(&request(&m, &out), None);
    assert_eq!(rows.len(), 2);
    for r in &rows {
        assert!(
            matches!(&r.state, Failed(why) if why.ends_with("is not a folder")),
            "{r:?}"
        );
    }
}

/// Each case makes two owners in one folder: two inputs of one name, a PBR set whose Vanilla name another set has, and
/// two PBR sets with one complex material name.
#[test]
fn both_owners_of_one_path_are_listed() {
    fn two_inputs(m: &Path) {
        cup(m);
        let tga = m.join("textures/clutter/cup.tga");
        image::RgbaImage::new(16, 16).save(tga).unwrap();
    }
    fn plain_arm(m: &Path) {
        steel(m);
        gradient(&m.join("textures/arm/steel.png"));
    }
    fn pbr_twice(m: &Path) {
        plain_arm(m);
        let d = m.join("textures/arm");
        png(&d.join("steel_n.png"), 16, 16, [128, 128, 255, 255]);
        png(&d.join("steel_rmaos.png"), 16, 16, [128, 255, 200, 255]);
    }
    type Build = fn(&Path);
    let cups = ["textures/clutter/cup.png", "textures/clutter/cup.tga"];
    let steels = ["textures/arm/steel.png", "textures/pbr/arm/steel.png"];
    let steel_m = "textures/arm/steel_m.dds";
    // The last number is how many of the two are not written.
    let cases = [
        (two_inputs as Build, Phase::Pbr, CUP, cups, 2),
        (two_inputs, Phase::Vanilla, CUP, cups, 2),
        (
            plain_arm,
            Phase::Vanilla,
            "textures/arm/steel.dds",
            steels,
            1,
        ),
        (
            pbr_twice,
            Phase::Vanilla,
            "textures/arm/steel.dds",
            steels,
            1,
        ),
        (pbr_twice, Phase::Cm, steel_m, steels, 1),
    ];
    for (build, phase, key, sources, lost) in cases {
        let (_d, m, loc) = project(build);
        let rows = listed_then_run(&request(&m, &loc), Some(&spec(&loc, BOTH)));
        let at: Vec<_> = rows
            .iter()
            .filter(|r| r.phase == phase && r.output == r.root.join(key))
            .collect();
        let from: BTreeSet<_> = at.iter().map(|r| r.source.clone()).collect();
        let want = sources.map(|s| m.join(s)).into();
        assert_eq!(from, want, "{phase:?} {key}: {at:#?}");
        let duplicate = at
            .iter()
            .filter(|r| matches!(r.state, Duplicate(_)))
            .count();
        assert_eq!(duplicate, lost, "{phase:?} {key}: {at:#?}");
    }
}

/// The rows at `key` in `phase`: the source's file name and the state.
fn owners_at<'a>(
    rows: &'a [PlannedOutput],
    phase: Phase,
    key: &str,
) -> Vec<(&'a str, &'a OutputState)> {
    let mut at: Vec<_> = rows
        .iter()
        .filter(|r| r.phase == phase && r.output == r.root.join(key))
        .map(|r| {
            let name = r.source.file_name().unwrap().to_str().unwrap();
            (name, &r.state)
        })
        .collect();
    at.sort_by_key(|(name, _)| *name);
    at
}

fn owner(set: &str, source: &Path, not_written: Option<&str>) -> Owner {
    Owner {
        set: set.into(),
        source: source.into(),
        not_written: not_written.map(str::to_owned),
    }
}

/// `req` leaves out the sets with these ids; `sets` are all of the project's.
fn leave_out(req: &mut BatchRequest, sets: &[&str], out: &[&str]) {
    let run = sets.iter().filter(|s| !out.contains(s));
    let root = req.output_root.clone();
    req.write_only = Some(run.map(|id| set_key(&root, id)).collect());
}

/// An owner outside the run still takes the path, or loses it with the other: it has no row, and the row of the one in
/// the run names it.
#[test]
fn a_lost_path_names_its_other_owner() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
        gradient(&m.join("textures/arm/steel.png"));
    });
    let (plain_steel, pbr_steel) = ("textures/arm/steel", "textures/pbr/arm/steel");
    let (sp, key) = (spec(&loc, BOTH), "textures/arm/steel.dds");
    let other = |why| owner(plain_steel, &m.join("textures/arm/steel.png"), why);
    let lost = |why| Duplicate(vec![other(why)]);
    for (out, want) in [
        (&[][..], vec![NEW, lost(None)]),
        (&[plain_steel], vec![lost(Some("excluded"))]),
        (&[pbr_steel], vec![NEW]),
        (&[plain_steel, pbr_steel], vec![]),
    ] {
        let mut req = request(&m, &loc);
        leave_out(
            &mut req,
            &[plain_steel, pbr_steel, "textures/clutter/cup"],
            out,
        );
        let rows = look(&req, Some(&sp)).unwrap();
        let at = owners_at(&rows, Phase::Vanilla, key);
        // Both files are `steel.png`, so the states alone are compared.
        let mut at: Vec<_> = at.into_iter().map(|(_, s)| s.clone()).collect();
        at.sort_by_key(|s| matches!(s, Duplicate(_)));
        assert_eq!(at, want, "without {out:?}: {rows:#?}");
        assert!(rows.iter().any(|r| r.set == "textures/clutter/cup"));
        listed_then_run(&req, Some(&sp));
        for f in ["Mod PBR", "Mod Vanilla", "Mod CM"] {
            let _ = std::fs::remove_dir_all(loc.join(f));
        }
    }
}

/// The owner that keeps a path and is not written either says why: a file in no set, one the user must decide on, and one
/// that can no longer be read when it is packed.
#[test]
fn an_owner_that_keeps_a_path_unwritten_says_why() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        gradient(&m.join("textures/arm/steel.png"));
    });
    let (sp, from) = (spec(&loc, BOTH), m.join("textures/arm/steel.png"));
    let named = |req: &BatchRequest| {
        let rows = listed_then_run(req, Some(&sp));
        let lost = rows
            .iter()
            .find(|r| r.output.ends_with("Mod Vanilla/textures/arm/steel.dds") && r.source != from);
        let Some(Duplicate(others)) = lost.map(|r| r.state.clone()) else {
            panic!("{rows:#?}");
        };
        assert_eq!(others.len(), 1, "{others:?}");
        assert_eq!(others[0].source, from);
        others[0].not_written.clone().unwrap()
    };
    let mut req = request(&m, &loc);
    req.set_edits = vec![SetEdit::NoSet {
        file: "textures/arm/steel.png".into(),
    }];
    assert_eq!(named(&req), "in no set");
    let mut req = request(&m, &loc);
    let typed = "file:textures/arm/steel.png.subtype=skin_rfaos";
    req.overrides.push(parse_set(typed).unwrap());
    let why = named(&req);
    assert!(why.starts_with("blocked by "), "{why}");

    let (_d, m, loc) = project(|m| {
        let at = |f: &str| m.join("textures/pbr").join(f);
        for f in ["rock", "stone"] {
            png(&at(&format!("{f}.png")), 16, 16, [200, 200, 200, 255]);
            png(
                &at(&format!("{f}_roughness.png")),
                16,
                16,
                [128, 128, 128, 255],
            );
        }
    });
    let (engine, cache) = (Engine::new().unwrap(), AnalysisCache::default());
    let mut req = request(&m, &loc.join("out"));
    let list = |req: &BatchRequest| {
        inventory(&engine, &cache, req.clone(), None, &CancelToken::default())
            .unwrap()
            .outputs
    };
    // The first plan reads each file and packs nothing, so the second reads it again only to pack it.
    let mut unpacked = req.clone();
    unpacked
        .overrides
        .push(parse_set("packing.enabled=false").unwrap());
    list(&unpacked);
    let rough = m.join("textures/pbr/rock_roughness.png");
    edit_unseen(&rough);
    let rock = "textures/pbr/rock_rmaos.dds";
    let packed = OutputKey::Packed {
        set: "textures/pbr/stone".into(),
        suffix: "rmaos".into(),
    };
    req.output_paths.insert(packed, rock.into());
    let rows = list(&req);
    let at = owners_at(&rows, Phase::Pbr, rock);
    let lost = at.iter().find(|(f, _)| f.starts_with("stone")).unwrap().1;
    assert!(
        matches!(lost, Duplicate(o) if o.len() == 1 && o[0].source == rough
            && o[0].not_written.as_ref().is_some_and(|w| w.starts_with("Load: "))),
        "{at:#?}"
    );
}

/// The CM folder drops the plain sets once it is planned, and one of them can hold the path of a derived file.
#[test]
fn a_path_lost_to_a_plain_set_in_the_cm_folder_names_it() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        let at = |f: &str| m.join("textures/arm").join(f);
        gradient(&at("steel.png"));
        png(&at("steel_m.png"), 16, 16, [90, 90, 90, 255]);
    });
    let mut req = request(&m, &loc);
    let typed = "file:**/steel_m.png.subtype=complex_material";
    req.overrides.push(parse_set(typed).unwrap());
    let rows = listed_then_run(&req, Some(&spec(&loc, BOTH)));
    let steel_m = m.join("textures/arm/steel_m.png");
    let why = "the CM folder holds files of PBR sets only";
    let want = Duplicate(vec![owner("textures/arm/steel", &steel_m, Some(why))]);
    assert_eq!(
        owners_at(&rows, Phase::Cm, "textures/arm/steel_m.dds"),
        [("steel.png", &want)],
        "{rows:#?}"
    );
}

/// Inputs of one name: each names all the others. A set left out loses the path with the one in the run.
#[test]
fn inputs_of_one_name_name_each_other() {
    let (_d, m, loc) = project(|m| {
        cup(m);
        gradient(&m.join("textures/clutter/bowl.png"));
        for f in ["cup.tga", "cup.bmp"] {
            image::RgbImage::new(16, 16)
                .save(m.join("textures/clutter").join(f))
                .unwrap();
        }
    });
    let (cup_id, bowl_id) = ("textures/clutter/cup", "textures/clutter/bowl");
    let at = |f: &str| m.join("textures/clutter").join(f);
    let both = Some("two inputs map to one output; exclude one");
    let mut req = request(&m, &loc.join("out"));
    let rows = listed_then_run(&req, None);
    let others = |a: &str, b: &str| {
        Duplicate(vec![
            owner(cup_id, &at(a), both),
            owner(cup_id, &at(b), both),
        ])
    };
    assert_eq!(
        owners_at(&rows, Phase::Pbr, CUP),
        [
            ("cup.bmp", &others("cup.png", "cup.tga")),
            ("cup.png", &others("cup.bmp", "cup.tga")),
            ("cup.tga", &others("cup.bmp", "cup.png")),
        ]
    );
    // The list goes on the wire as it is.
    let wire = serde_json::to_string(&rows).unwrap();
    for name in ["\"phase\":\"pbr\"", "\"state\":{\"duplicate\":[{\"set\":"] {
        assert!(wire.contains(name), "{name}: {wire}");
    }
    assert_eq!(
        serde_json::from_str::<Vec<PlannedOutput>>(&wire).unwrap(),
        rows
    );

    for f in ["cup.tga", "cup.bmp"] {
        std::fs::remove_file(at(f)).unwrap();
    }
    let bowl = OutputKey::File("textures/clutter/bowl.png".into());
    req.output_paths.insert(bowl, CUP.into());
    leave_out(&mut req, &[cup_id, bowl_id], &[bowl_id]);
    let rows = listed_then_run(&req, None);
    let want = Duplicate(vec![owner(bowl_id, &at("bowl.png"), Some("excluded"))]);
    assert_eq!(owners_at(&rows, Phase::Pbr, CUP), [("cup.png", &want)]);
}

/// Note GW1: the detail maps of one landscape set lose its one slot, whatever their names, and each names all the others.
/// The first folder is landscape by its path, the second once a mesh says so.
#[test]
fn detail_maps_of_one_slot_name_each_other() {
    let names = ["dirt_detail.bmp", "dirt_detail.png", "dirt_detailnorm.png"];
    for folder in ["textures/landscape", "textures/a"] {
        let (_d, m, loc) = project(|m| {
            gradient(&m.join(folder).join("dirt.png"));
            for f in names {
                image::RgbImage::from_pixel(16, 16, image::Rgb([128, 128, 255]))
                    .save(m.join(folder).join(f))
                    .unwrap();
            }
        });
        let set = format!("{folder}/dirt");
        let mut req = request(&m, &loc);
        req.set_shaders.clear();
        req.mesh_shaders = [(set.clone(), vec![Shader::Landscape])].into();
        let rows = listed_then_run(&req, Some(&spec(&loc, &[AlsoTarget::Vanilla])));
        for phase in [Phase::Pbr, Phase::Vanilla] {
            let of = |r: &&PlannedOutput| r.phase == phase && r.state != NEW;
            let mut lost: Vec<_> = rows.iter().filter(of).collect();
            lost.sort_by_key(|r| r.source.clone());
            let want = names.map(|own| {
                let others = names.iter().filter(|f| **f != own).map(|f| {
                    let why = Some("two inputs map to one output; exclude one");
                    owner(&set, &m.join(folder).join(f), why)
                });
                (m.join(folder).join(own), Duplicate(others.collect()))
            });
            let got: Vec<_> = lost
                .iter()
                .map(|r| (r.source.clone(), r.state.clone()))
                .collect();
            assert_eq!(got, want, "{folder} {phase:?}");
        }
    }
}

/// One of two detail maps can't be read: the run fails that one and skips the other for the slot, which names it.
#[test]
fn a_detail_map_that_failed_is_named_by_the_other() {
    let (_d, m, loc) = project(|m| {
        gradient(&m.join("textures/a/dirt.png"));
        let map = image::RgbImage::from_pixel(16, 16, image::Rgb([128, 128, 255]));
        map.save(m.join("textures/a/dirt_detailnorm.png")).unwrap();
        std::fs::write(m.join("textures/a/dirt_detail.png"), b"no image").unwrap();
    });
    let set = "textures/a/dirt";
    let mut req = request(&m, &loc);
    req.set_shaders.clear();
    req.mesh_shaders = [(set.into(), vec![Shader::Landscape])].into();
    let rows = listed_then_run(&req, None);
    let failed = state(&rows, "Pbr textures/a/dirt_detail.dds");
    let NotMade {
        reason,
        failed: true,
        ..
    } = &failed
    else {
        panic!("{failed:?}");
    };
    let rival = owner(set, &m.join("textures/a/dirt_detail.png"), Some(reason));
    let other = state(&rows, "Pbr textures/a/dirt_detailnorm.dds");
    assert_eq!(other, Duplicate(vec![rival]));

    let list = |req| {
        inventory(
            &Engine::new().unwrap(),
            &AnalysisCache::default(),
            req,
            None,
            &CancelToken::default(),
        )
        .unwrap()
        .lost_details
    };
    let maps = ["dirt_detail.png", "dirt_detailnorm.png"].map(|f| m.join("textures/a").join(f));
    assert_eq!(list(req.clone()), [(set.into(), maps.into())].into());
    req.write_only = Some(BTreeSet::new());
    assert!(list(req).is_empty());
}

/// Notes RM1, RE8: a PBR file of a size that Direct3D 11 refuses, or of a size nobody can read now, is no twin: the Vanilla
/// file is an encode of its own. A copy that is there stays.
#[test]
fn a_twin_that_may_not_be_copied_is_not_listed_as_one() {
    let (_d, m, loc) = project(|m| {
        let at = m.join("textures/clutter/cup_n.png");
        png(&at, 30, 30, [128, 128, 255, 255]);
    });
    let mut req = request(&m, &loc);
    req.on_existing = OnExisting::IfChanged;
    req.overrides.push(parse_set("mips.levels=none").unwrap());
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let folders = ["Mod PBR", "Mod Vanilla"].map(|f| loc.join(f));
    let vanilla = |rows: &[PlannedOutput]| {
        let of = |r: &&PlannedOutput| r.phase == Phase::Vanilla && r.output.ends_with(CUP_N);
        let row = rows.iter().find(of).unwrap();
        (row.state.clone(), row.copied_from.is_some())
    };
    assert_eq!(vanilla(&listed_then_run(&req, Some(&sp))), (NEW, true));
    let van = folders[1].join(CUP_N);
    #[cfg(windows)]
    {
        std::fs::remove_file(&van).unwrap();
        assert_eq!(vanilla(&look(&req, Some(&sp)).unwrap()), (NEW, true));
        let _held = lock(&folders[0].join(CUP_N));
        assert_eq!(vanilla(&listed_then_run(&req, Some(&sp))), (NEW, false));
    }

    // Both files as 3.6 left them.
    let mut twin = serde_json::Value::Null;
    for folder in &folders {
        let path = folder.join(CUP_N);
        let mut bytes = std::fs::read(&path).unwrap();
        for at in [12, 16] {
            assert_eq!(bytes[at..at + 4], 32u32.to_le_bytes(), "premise");
            bytes[at..at + 4].copy_from_slice(&30u32.to_le_bytes());
        }
        std::fs::write(&path, &bytes).unwrap();
        let mut old = record(folder, CUP_N).raw;
        old["engine_version"] = "3.6.0".into();
        old["output_sha256"] = sha256_hex(&bytes).into();
        let stamp = engine::policy::SourceStamp::of(&path);
        old["output_stamp"] = serde_json::to_value(stamp).unwrap();
        old["copied_from"] = twin;
        twin = old["output_stamp"].clone();
        std::fs::write(folder.join("_sdc/manifest.jsonl"), format!("{old}\n")).unwrap();
    }
    assert_eq!(vanilla(&listed_then_run(&req, Some(&sp))), (Current, false));
    std::fs::remove_file(&van).unwrap();
    assert_eq!(vanilla(&listed_then_run(&req, Some(&sp))), (NEW, false));
}

/// Note RL8: a record of 3.6 that could be the one of a file beside the output root owns no file, so the list has it as
/// somebody else's. One of this version owns its file.
#[test]
fn a_file_with_an_old_record_that_can_mean_two_is_kept() {
    let (_d, m, loc) = project(|m| {
        let at = m.join("textures/arch/gate_n.png");
        png(&at, 16, 16, [128, 128, 255, 255]);
    });
    let mut req = request(&m.join("textures/arch"), &loc.join("out"));
    assert!(req.output_root.ends_with("out/textures/arch"), "premise");
    let below = "a/textures/pbr/arch/gate_n.dds";
    let place = Path::new("textures/arch").join(below);
    let key = OutputKey::File("gate_n.png".into());
    req.output_paths.insert(key, place);
    export(&req, None);
    let source = m.join("textures/arch/gate_n.png");
    png(&source, 16, 16, [150, 128, 250, 255]);
    let manifest = req.output_root.join("_sdc/manifest.jsonl");
    let row = format!("Pbr {below}");
    assert_eq!(state(&look(&req, None).unwrap(), &row), REPLACED);
    let mut old = record(&req.output_root, below).raw;
    old["engine_version"] = "3.6.0".into();
    std::fs::write(&manifest, format!("{old}\n")).unwrap();
    let want = Kept(NotWrittenReason::Unrecorded.to_string());
    assert_eq!(state(&listed_then_run(&req, None), &row), want);
}

/// The first writer in plan order keeps a path only the final names collide on, also when its set is left out.
#[test]
fn a_path_kept_by_a_set_left_out_is_lost() {
    let (_d, m, loc) = project(|m| {
        image::GrayImage::new(64, 64)
            .save(m.join("a_fuzz.png"))
            .unwrap();
        gradient(&m.join("b/z.png"));
    });
    let mut req = request(&m, &loc.join("out"));
    req.overrides
        .push(parse_set("file:**/a_fuzz.png.subtype=pbr_fuzz").unwrap());
    req.output_paths
        .insert(OutputKey::File("b/z.png".into()), "a_f.dds".into());
    for (out, a_fuzz, why) in [(&[][..], true, None), (&["a"], false, Some("excluded"))] {
        leave_out(&mut req, &["a", "b/z"], out);
        let rows = look(&req, None).unwrap();
        let lost = Duplicate(vec![owner("a", &m.join("a_fuzz.png"), why)]);
        let mut want = vec![("a_fuzz.png", &NEW), ("z.png", &lost)];
        want.retain(|(f, _)| a_fuzz || *f == "z.png");
        assert_eq!(owners_at(&rows, Phase::Pbr, "a_f.dds"), want, "{rows:#?}");
    }
    listed_then_run(&req, None);
}

/// A packed file that loses its path stays at that path, whatever else ends like a cube's face.
#[test]
fn a_packed_path_that_ends_like_a_face_is_no_cubes() {
    let (_d, m, loc) = project(|m| {
        let at = |f: &str| m.join("textures/clutter").join(f);
        gradient(&at("tile_px.png"));
        for f in ["tile.png", "tile.bmp"] {
            image::RgbImage::new(16, 16).save(at(f)).unwrap();
        }
        let pbr = |f: &str| m.join("textures/pbr").join(f);
        png(&pbr("rock.png"), 16, 16, [200, 200, 200, 255]);
        png(&pbr("rock_roughness.png"), 16, 16, [128, 128, 128, 255]);
    });
    let mut req = request(&m, &loc.join("out"));
    let typed = "file:**/tile_px.png.subtype=diffuse";
    req.overrides.push(parse_set(typed).unwrap());
    let packed = OutputKey::Packed {
        set: "textures/pbr/rock".into(),
        suffix: "rmaos".into(),
    };
    let tile_px = "textures/clutter/tile_px.dds";
    req.output_paths.insert(packed, tile_px.into());
    let rows = listed_then_run(&req, None);
    let from = &m.join("textures/clutter/tile_px.png");
    let set = rows.iter().find(|r| r.source == *from).unwrap().set.clone();
    let lost = Duplicate(vec![owner(&set, from, None)]);
    assert_eq!(
        owners_at(&rows, Phase::Pbr, tile_px),
        [("rock_roughness.png", &lost), ("tile_px.png", &NEW)]
    );
    assert_eq!(
        owners_at(&rows, Phase::Pbr, "textures/clutter/tile.dds").len(),
        2
    );
}

/// The reason is the one the run lists the file with, which offers `--allow` only where it helps.
#[test]
fn a_blocked_texture_has_a_remedy_that_works() {
    let (_d, m, loc) = project(|m| {
        for f in ["h.png", "h_rfaos.png", "h_wet.png"] {
            gradient(&m.join(f));
        }
    });
    let mut req = request(&m, &loc.join("out"));
    let format = "subtype:skin_wet.format=bc4";
    req.overrides.push(parse_set(format).unwrap());
    let rows = look(&req, None).unwrap();
    let wet = rows
        .iter()
        .find(|r| r.output.ends_with("h_wet.dds"))
        .unwrap();
    let NotMade { reason, .. } = &wet.state else {
        panic!("{wet:?}");
    };
    assert!(reason.ends_with("; change the setting"), "{reason}");
    let unmade = plain(req).0.unmade;
    let run = unmade
        .iter()
        .find(|u| u.output.as_ref() == Some(&wet.output));
    assert_eq!(run.map(|u| &u.reason), Some(reason), "{unmade:?}");
}

/// The six faces are skipped under names of their own; the path they lose is the cube's.
#[test]
fn a_cube_of_six_faces_is_listed_at_the_path_it_loses() {
    let faces = ["posx", "negx", "posy", "negy", "posz", "negz"];
    let (_d, m, loc) = project(|m| {
        let at = |name: &str| m.join("textures/cubemaps").join(name);
        for f in faces {
            png(&at(&format!("chrome_e_{f}.png")), 16, 16, [90, 90, 90, 255]);
        }
        png(&at("chrome_e.png"), 96, 16, [90, 90, 90, 255]);
        // Two inputs of one name that ends like a face are no face of a cube, though `tile.dds` is lost too.
        for f in ["tile.png", "tile.bmp", "tile_px.png", "tile_px.bmp"] {
            image::RgbImage::new(16, 16).save(at(f)).unwrap();
        }
    });
    let rows = listed_then_run(&request(&m, &loc.join("out")), None);
    let lost_at = |name: &str| {
        let lost = rows.iter().filter(|r| matches!(r.state, Duplicate(_)));
        lost.filter(|r| r.output.ends_with(name)).count()
    };
    let lost = ["chrome_e.dds", "tile.dds", "tile_px.dds"].map(lost_at);
    assert_eq!(lost, [7, 2, 2], "{rows:#?}");

    // The faces are one owner, named by the first, and none names another.
    let why = Some("two inputs map to one output; exclude one");
    let at = |f: &str| m.join("textures/cubemaps").join(f);
    for r in rows.iter().filter(|r| r.output.ends_with("chrome_e.dds")) {
        let other = match r.source == at("chrome_e.png") {
            true => "chrome_e_negx.png",
            false => "chrome_e.png",
        };
        let Duplicate(others) = &r.state else {
            panic!("{r:?}");
        };
        let named: Vec<_> = others
            .iter()
            .map(|o| (&o.source, o.not_written.as_deref()))
            .collect();
        assert_eq!(named, [(&at(other), why)], "{r:?}");
    }
}

/// A folder where the manifest is makes it unreadable: that folder's outputs fail, the ones before it keep their state,
/// and the run would not reach the ones after it.
#[test]
fn an_unreadable_manifest_is_a_failure() {
    let (_d, m, loc) = project(mixed);
    let (req, sp) = (request(&m, &loc), spec(&loc, BOTH));
    export(&req, Some(&sp));
    let phases = [Phase::Pbr, Phase::Vanilla, Phase::Cm];
    for (i, folder) in ["Mod PBR", "Mod Vanilla", "Mod CM"].into_iter().enumerate() {
        let manifest = Manifest::at(&loc.join(folder)).path().to_path_buf();
        let aside = manifest.with_extension("aside");
        std::fs::rename(&manifest, &aside).unwrap();
        std::fs::create_dir(&manifest).unwrap();
        let rows = look(&req, Some(&sp)).unwrap();
        for (j, phase) in phases.into_iter().enumerate() {
            let of: Vec<_> = rows.iter().filter(|r| r.phase == phase).collect();
            let made = of.iter().filter(|r| !matches!(r.state, NotMade { .. }));
            let states: BTreeSet<_> = made.map(|r| says(&r.state)).collect();
            let want: &[&str] = match j.cmp(&i) {
                std::cmp::Ordering::Less => &["current"],
                std::cmp::Ordering::Equal => &["failed"],
                std::cmp::Ordering::Greater => &[],
            };
            assert_eq!(
                states,
                want.iter().copied().collect(),
                "{folder}, {phase:?}: {of:#?}"
            );
        }
        let why = rows.iter().find_map(|r| match &r.state {
            Failed(why) => Some(why),
            _ => None,
        });
        assert!(why.is_some_and(|w| w.contains("manifest.jsonl")), "{why:?}");
        std::fs::remove_dir(&manifest).unwrap();
        std::fs::rename(&aside, &manifest).unwrap();
    }
}

/// With no output to carry it, the error is the answer.
#[test]
fn an_unreadable_manifest_beside_no_output_is_an_error() {
    let (_d, m, loc) = project(|m| gradient(&m.join("textures/clutter/lamp_zork.png")));
    let out = loc.join("out");
    std::fs::create_dir_all(Manifest::at(&out).path()).unwrap();
    let stopped = look(&request(&m, &out), None).unwrap_err();
    assert_eq!(stopped.error.exit_code(), 3);
    assert!(
        stopped.error.to_string().contains("manifest.jsonl"),
        "{stopped:?}"
    );
}

/// Holds `p` open so that nobody else can open it.
#[cfg(windows)]
fn lock(p: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let mut held = std::fs::OpenOptions::new();
    held.read(true).share_mode(0).open(p).unwrap()
}

/// The run reads an up-to-date file whose record says it was never validated, so a locked one fails. Any other
/// up-to-date file is taken by its size and date.
#[cfg(windows)]
#[test]
fn a_current_file_due_a_check_must_be_readable() {
    let (_d, m, loc) = project(cup);
    let out = loc.join("out");
    let mut req = request(&m, &out);
    req.validate = false;
    export(&req, None);
    req.validate = true;
    let path = format!("Pbr {CUP}");
    let held = lock(&out.join(CUP));
    let rows = listed_then_run(&req, None);
    let cup = state(&rows, &path);
    assert!(
        matches!(&cup, Failed(why) if why.contains("could not be read")),
        "{cup:?}"
    );
    assert_eq!(state(&rows, &format!("Pbr {CUP_N}")), Current);
    drop(held);
    export(&req, None);
    let _held = lock(&out.join(CUP));
    assert_eq!(
        state(&listed_then_run(&req, None), &path),
        Current,
        "checked now"
    );

    // An Also copy is never checked in place.
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    req.validate = false;
    export(&req, Some(&sp));
    req.validate = true;
    let _copy = lock(&loc.join("Mod Vanilla").join(CUP));
    let rows = listed_then_run(&req, Some(&sp));
    assert_eq!(state(&rows, &format!("Vanilla {CUP}")), Current);
}

/// A locked Vanilla file fails whatever the PBR file will be.
#[cfg(windows)]
#[test]
fn a_locked_file_is_a_failure_before_its_twin_is_written() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let req = request(&m, &loc);
    export(&req, Some(&sp));
    std::fs::remove_file(loc.join("Mod PBR").join(CUP)).unwrap();
    append(&loc.join("Mod Vanilla").join(CUP));
    let _held = lock(&loc.join("Mod Vanilla").join(CUP));
    let rows = listed_then_run(&req, Some(&sp));
    let cup = state(&rows, &format!("Vanilla {CUP}"));
    assert!(
        matches!(&cup, Failed(why) if why.contains("could not be read")),
        "{cup:?}"
    );
}

/// A twin that can't be read, and one with other bytes at the recorded size and time, fail the copy as the run does.
#[cfg(windows)]
#[test]
fn an_unreadable_twin_or_destination_is_a_failure() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    export(&req, Some(&sp));
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let failed = |rows: &[PlannedOutput], path: String, with: &str| {
        let state = state(rows, &path);
        assert!(
            matches!(&state, Failed(why) if why.contains(with)),
            "{path}: {state:?}"
        );
    };

    std::fs::remove_file(van.join(CUP)).unwrap();
    let held = lock(&pbr.join(CUP));
    let rows = listed_then_run(&req, Some(&sp));
    assert_eq!(state(&rows, &format!("Pbr {CUP}")), Current);
    failed(&rows, format!("Vanilla {CUP}"), "Mod PBR");
    drop(held);

    let twin = pbr.join(CUP);
    edit_unseen(&twin);
    let rows = listed_then_run(&req, Some(&sp));
    failed(
        &rows,
        format!("Vanilla {CUP}"),
        "changed since it was checked",
    );

    // Locked destinations, which not even `--overwrite-foreign` writes.
    req.overwrite = OverwriteScope::Foreign;
    std::fs::write(van.join(CUP_N), b"theirs").unwrap();
    std::fs::write(pbr.join(CUP), b"theirs").unwrap();
    // This one has no record, so no verdict reads it.
    let vase = "textures/clutter/vase.dds";
    gradient(&m.join("textures/clutter/vase.png"));
    std::fs::write(pbr.join(vase), b"theirs").unwrap();
    let _held = [van.join(CUP_N), pbr.join(CUP), pbr.join(vase)].map(|p| lock(&p));
    let rows = listed_then_run(&req, Some(&sp));
    failed(&rows, format!("Vanilla {CUP_N}"), "could not be read");
    failed(&rows, format!("Pbr {CUP}"), "could not be read");
    failed(&rows, format!("Pbr {vase}"), "could not be read");
}

/// Locks `p`'s bytes, as a bad sector or a dropped share does: it still opens, and a read of it fails.
#[cfg(windows)]
fn byte_lock(p: &Path) -> std::fs::File {
    let held = std::fs::File::options().read(true).write(true).open(p);
    let held = held.unwrap();
    held.lock().unwrap();
    held
}

/// The list reads the file the run reads, so one that opens but can't be read is not listed as kept or current.
#[cfg(windows)]
#[test]
fn a_file_that_opens_but_cannot_be_read_is_a_failure() {
    let (_d, m, loc) = project(cup);
    let out = loc.join("out");
    let mut req = request(&m, &out);
    req.validate = false;
    export(&req, None);
    req.validate = true;
    // `cup` is due a check in place; `theirs` has no record.
    let vase = "textures/clutter/vase.dds";
    gradient(&m.join("textures/clutter/vase.png"));
    std::fs::write(out.join(vase), b"theirs").unwrap();
    let held = [CUP, vase].map(|f| byte_lock(&out.join(f)));
    let rows = listed_then_run(&req, None);
    for f in [CUP, vase] {
        let got = state(&rows, &format!("Pbr {f}"));
        assert!(
            matches!(&got, Failed(why) if why.contains("could not be read")),
            "{f}: {got:?}"
        );
    }
    drop(held);

    // A copy's destination that has no record.
    let van = loc.join("Mod Vanilla").join(CUP);
    std::fs::create_dir_all(van.parent().unwrap()).unwrap();
    std::fs::write(&van, b"theirs").unwrap();
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let req = request(&m, &loc);
    export(&req, Some(&sp));
    let _held = byte_lock(&van);
    let got = state(&listed_then_run(&req, Some(&sp)), &format!("Vanilla {CUP}"));
    assert!(
        matches!(&got, Failed(why) if why.contains("could not be read")),
        "{got:?}"
    );
}

/// `reencode` gives an unchanged PBR file its old bytes, which leaves the copy's record fitting: the run keeps the
/// copy without opening it, so a locked one is not known to fail.
#[cfg(windows)]
#[test]
fn a_locked_copy_whose_record_fits_is_the_runs_to_decide() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    export(&req, Some(&sp));
    req.on_existing = OnExisting::Reencode;
    let van = loc.join("Mod Vanilla").join(CUP);
    let held = lock(&van);
    let rows = listed_then_run(&req, Some(&sp));
    let got = state(&rows, &format!("Vanilla {CUP}"));
    assert!(matches!(got, DecidedByRun(_)), "{got:?}");
    drop(held);
}

#[cfg(windows)]
#[test]
fn a_locked_copy_can_stand_after_the_pbr_manifest_is_lost() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    export(&req, Some(&sp));
    let pbr = loc.join("Mod PBR");
    std::fs::remove_file(Manifest::at(&pbr).path()).unwrap();
    req.overwrite = OverwriteScope::Foreign;
    let _held = lock(&loc.join("Mod Vanilla").join(CUP));
    let rows = listed_then_run(&req, Some(&sp));
    let got = state(&rows, &format!("Vanilla {CUP}"));
    assert!(matches!(got, DecidedByRun(_)), "{got:?}");
    assert!(Manifest::at(&pbr).path().is_file());
    assert_eq!(
        state(&look(&req, Some(&sp)).unwrap(), &format!("Vanilla {CUP}")),
        Current
    );
}

/// The list's own opens of a destination pass `publish::on_read`, so `converts_dry_run_does_no_new_reads` sees them.
#[test]
fn the_lists_opens_of_a_destination_are_counted() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let req = request(&m, &loc);
    export(&req, Some(&sp));
    // The PBR file is missing, so the copy needs one full read.
    std::fs::remove_file(loc.join("Mod PBR").join(CUP)).unwrap();
    let van = [loc.join("Mod Vanilla").join(CUP)];
    let (_, _, read) = reads(&[], &van, || look(&req, Some(&sp)).unwrap());
    assert_eq!(read, [1]);
}

/// A folder where the manifest's lock goes keeps every record from being written, so nothing is replaced.
#[test]
fn a_folder_in_the_manifest_locks_place_stops_the_export_before_it_writes() {
    let (_d, m, loc) = project(cup);
    let out = loc.join("out");
    let req = request(&m, &out);
    export(&req, None);
    png(&m.join("textures/clutter/cup.png"), 16, 16, [1, 2, 3, 255]);
    let lock = out.join("_sdc/manifest.lock");
    let _ = std::fs::remove_file(&lock);
    std::fs::create_dir(&lock).unwrap();
    let before = tree(&out);

    let got = state(&look(&req, None).unwrap(), &format!("Pbr {CUP}"));
    assert!(
        matches!(&got, Failed(why) if why.contains("manifest.lock")),
        "{got:?}"
    );
    let rep = Reporter::new(Arc::new(NullSink), new_batch_id());
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let plan = engine.plan(req, &rep, &cancel).unwrap();
    let stopped = engine.run(plan, &rep, &cancel);
    assert!(tree(&out) == before, "written: {stopped:?}");
    assert!(stopped.is_err(), "{stopped:?}");
}

/// The copy's record can't fit a PBR file made from a changed source, so the run has to open the copy, and fails.
#[cfg(windows)]
#[test]
fn a_locked_copy_of_a_changed_source_is_a_failure() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let req = request(&m, &loc);
    export(&req, Some(&sp));
    png(&m.join("textures/clutter/cup.png"), 16, 16, [1, 2, 3, 255]);
    let _held = lock(&loc.join("Mod Vanilla").join(CUP));
    let rows = listed_then_run(&req, Some(&sp));
    let got = state(&rows, &format!("Vanilla {CUP}"));
    assert!(
        matches!(&got, Failed(why) if why.contains("could not be read")),
        "{got:?}"
    );
}

#[cfg(windows)]
#[test]
fn a_byte_locked_copy_of_a_changed_source_is_a_failure() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let req = request(&m, &loc);
    export(&req, Some(&sp));
    png(&m.join("textures/clutter/cup.png"), 16, 16, [1, 2, 3, 255]);
    let _held = byte_lock(&loc.join("Mod Vanilla").join(CUP));
    let rows = listed_then_run(&req, Some(&sp));
    let got = state(&rows, &format!("Vanilla {CUP}"));
    assert!(
        matches!(&got, Failed(why) if why.contains("could not be read")),
        "{got:?}"
    );
}

/// An unrecorded copy's destination is read once, and what that read said counts, under an overwrite scope too.
#[test]
fn an_unrecorded_copy_destination_is_read_once() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    let van = loc.join("Mod Vanilla").join(CUP);
    std::fs::create_dir_all(van.parent().unwrap()).unwrap();
    std::fs::write(&van, b"theirs").unwrap();
    export(&req, Some(&sp));
    let files = [van.clone()];
    let (rows, _, read) = reads(&[], &files, || look(&req, Some(&sp)).unwrap());
    assert_eq!(read, [2], "opened, then read");
    let got = state(&rows, &format!("Vanilla {CUP}"));
    assert!(matches!(got, Kept(_)), "{got:?}");

    #[cfg(windows)]
    {
        req.overwrite = OverwriteScope::Foreign;
        let _held = byte_lock(&van);
        let got = state(&listed_then_run(&req, Some(&sp)), &format!("Vanilla {CUP}"));
        assert!(
            matches!(&got, Failed(why) if why.contains("could not be read")),
            "{got:?}"
        );
    }
}

/// The run reads a destination before it writes over it, whatever the overwrite scope allows.
#[cfg(windows)]
#[test]
fn an_overwrite_scope_still_finds_a_file_that_cannot_be_read() {
    let (_d, m, loc) = project(cup);
    let out = loc.join("out");
    let mut req = request(&m, &out);
    export(&req, None);
    // `cup` is recorded and due a write; `vase` has no record.
    png(&m.join("textures/clutter/cup.png"), 16, 16, [1, 2, 3, 255]);
    let vase = "textures/clutter/vase.dds";
    gradient(&m.join("textures/clutter/vase.png"));
    std::fs::write(out.join(vase), b"theirs").unwrap();
    req.overwrite = OverwriteScope::Foreign;
    let _held = [CUP, vase].map(|f| byte_lock(&out.join(f)));
    let rows = listed_then_run(&req, None);
    for f in [CUP, vase] {
        let got = state(&rows, &format!("Pbr {f}"));
        assert!(
            matches!(&got, Failed(why) if why.contains("could not be read")),
            "{f}: {got:?}"
        );
    }
}

#[cfg(windows)]
#[test]
fn a_read_only_lock_allows_current_files_and_copies() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    for spec in [None, Some(&sp)] {
        let out = loc.join("out");
        let req = request(&m, if spec.is_some() { &loc } else { &out });
        export(&req, spec);
        let roots = match spec {
            None => vec![out],
            Some(_) => vec![loc.join("Mod PBR"), loc.join("Mod Vanilla")],
        };
        for root in &roots {
            let lock = root.join("_sdc/manifest.lock");
            let mut permissions = std::fs::metadata(&lock).unwrap().permissions();
            permissions.set_readonly(true);
            std::fs::set_permissions(lock, permissions).unwrap();
        }
        let rows = look(&req, spec).unwrap();
        assert_eq!(rows.len(), 2 * roots.len());
        assert!(rows.iter().all(|r| r.state == Current), "{rows:?}");
        export(&req, spec);
    }
}

#[cfg(windows)]
#[test]
fn a_validation_record_also_requires_a_writable_lock() {
    let (_d, m, loc) = project(cup);
    let out = loc.join("out");
    let mut req = request(&m, &out);
    req.validate = false;
    export(&req, None);
    req.validate = true;
    let lock = out.join("_sdc/manifest.lock");
    let mut permissions = std::fs::metadata(&lock).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(lock, permissions).unwrap();
    let got = state(&look(&req, None).unwrap(), &format!("Pbr {CUP}"));
    assert!(
        matches!(&got, Failed(why) if why.contains("manifest.lock")),
        "{got:?}"
    );
    let rep = Reporter::new(Arc::new(NullSink), new_batch_id());
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let plan = engine.plan(req, &rep, &cancel).unwrap();
    let error = engine.run(plan, &rep, &cancel).unwrap_err();
    assert!(error.to_string().contains("manifest.lock"), "{error}");
}

#[cfg(windows)]
#[test]
fn a_read_only_lock_does_not_fail_a_copy_already_skipped() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let req = request(&m, &loc);
    export(&req, Some(&sp));
    let van = loc.join("Mod Vanilla");
    std::fs::remove_file(van.join(CUP_N)).unwrap();
    let lock = van.join("_sdc/manifest.lock");
    let mut permissions = std::fs::metadata(&lock).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(lock, permissions).unwrap();
    let rows = look(&req, Some(&sp)).unwrap();
    let (sum, events) = also(req, &sp);
    assert!(sum.unwrap().error.is_some());
    assert!(!van.join(CUP_N).exists());
    let key = format!("Mod Vanilla/{CUP}");
    assert!(events
        .iter()
        .any(|e| e.job.as_ref() == Some(&key) && did(&e.kind) == Some("current")));
    assert_eq!(state(&rows, &format!("Vanilla {CUP}")), Current);
    assert!(matches!(
        state(&rows, &format!("Vanilla {CUP_N}")),
        Failed(_)
    ));
}

#[cfg(windows)]
fn three_copies(m: &Path) {
    for name in ["a", "b", "c"] {
        gradient(&m.join(format!("textures/{name}.png")));
    }
}

#[cfg(windows)]
fn refuse_copy_records(van: &Path) {
    let lock = van.join("_sdc/manifest.lock");
    let mut permissions = std::fs::metadata(&lock).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(lock, permissions).unwrap();
}

#[cfg(windows)]
#[test]
fn a_refused_copy_lock_leaves_current_and_skipped_copies_alone_in_either_order() {
    use engine::unmade::Why;
    for mode in [OnExisting::IfChanged, OnExisting::Skip] {
        for (due, stays) in [("a", "c"), ("c", "a")] {
            let (_d, m, loc) = project(three_copies);
            let sp = spec(&loc, &[AlsoTarget::Vanilla]);
            let mut req = request(&m, &loc);
            export(&req, Some(&sp));
            req.on_existing = mode;
            let van = loc.join("Mod Vanilla");
            let key = |name: &str| format!("textures/{name}.dds");
            // The middle copy waits for its PBR file and enters the list before both plain copies.
            std::fs::remove_file(loc.join("Mod PBR").join(key("b"))).unwrap();
            for name in [due, "b"] {
                std::fs::remove_file(van.join(key(name))).unwrap();
            }
            refuse_copy_records(&van);
            let rows = look(&req, Some(&sp)).unwrap();
            assert_eq!(state(&rows, "Pbr textures/b.dds"), NEW);
            let (sum, events) = also(req, &sp);
            let sum = sum.unwrap();
            let failed = |e: &&EngineEvent| matches!(&e.kind, EventKind::Warning(w) if w.code == Code::AlsoPhaseFailed);
            assert_eq!(events.iter().filter(failed).count(), 1);
            let listed = |name| state(&rows, &format!("Vanilla {}", key(name)));
            let skipped = mode == OnExisting::Skip;
            let expected = says(&listed(stays));
            assert_eq!(expected, if skipped { "kept" } else { "current" });
            let kept = format!("Mod Vanilla/{}", key(stays));
            assert!(
                events
                    .iter()
                    .any(|e| e.job.as_ref() == Some(&kept) && did(&e.kind) == Some(expected)),
                "{mode:?} {stays}: {:?}",
                sum.unmade
            );
            for name in [due, "b"] {
                assert!(matches!(listed(name), Failed(why) if why.contains("manifest.lock")));
                let output = van.join(key(name));
                assert!(!output.exists());
                assert!(
                    sum.unmade
                        .iter()
                        .any(|u| u.why == Why::NotRun && u.output.as_ref() == Some(&output)),
                    "{:?}",
                    sum.unmade
                );
            }
            assert_eq!(
                sum.unmade.len(),
                2 + usize::from(skipped),
                "{:?}",
                sum.unmade
            );
            let (_, copies) = sum
                .phases
                .iter()
                .find(|(p, _)| *p == Phase::Vanilla)
                .unwrap();
            assert_eq!(
                (copies.up_to_date, copies.skipped),
                if skipped { (0, 1) } else { (1, 0) }
            );
            if skipped {
                assert!(sum
                    .unmade
                    .iter()
                    .any(|u| u.why == Why::LeftOut && u.output == Some(van.join(key(stays)))));
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn a_cancel_after_a_refused_copy_lock_still_stops_the_remaining_copies() {
    struct CancelAtB(CancelToken);
    impl EventSink for CancelAtB {
        fn emit(&self, e: &EngineEvent) {
            if e.job.as_deref() == Some("Mod Vanilla/textures/b.dds")
                && did(&e.kind) == Some("current")
            {
                self.0.cancel();
            }
        }
    }
    let (_d, m, loc) = project(three_copies);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let req = request(&m, &loc);
    export(&req, Some(&sp));
    let van = loc.join("Mod Vanilla");
    std::fs::remove_file(van.join("textures/a.dds")).unwrap();
    refuse_copy_records(&van);
    let cancel = CancelToken::default();
    let sum = also_with(req, &sp, Arc::new(CancelAtB(cancel.clone())), &cancel).unwrap();
    assert!(cancel.is_cancelled());
    assert!(
        matches!(sum.error, Some((Phase::Vanilla, ref why, _)) if why.contains("manifest.lock"))
    );
    assert_eq!(sum.unmade.len(), 2, "{:?}", sum.unmade);
    assert!(sum
        .unmade
        .iter()
        .any(|u| u.is_cancelled() && u.output == Some(van.join("textures/c.dds"))));
}

#[cfg(windows)]
#[test]
fn a_refused_copy_lock_fails_a_waiting_copy_at_a_dangling_link_even_under_skip() {
    let (d, m, loc) = project(|m| gradient(&m.join("textures/cup.png")));
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    export(&req, Some(&sp));
    let van = loc.join("Mod Vanilla");
    let key = "textures/cup.dds";
    let link = van.join(key);
    std::fs::remove_file(&link).unwrap();
    std::fs::remove_file(loc.join("Mod PBR").join(key)).unwrap();
    let target = d.path().join("absent");
    // A junction gives the same dangling entry on Windows without file symlink privileges.
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&target)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    assert_eq!(
        std::fs::metadata(&link).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    refuse_copy_records(&van);
    req.on_existing = OnExisting::Skip;
    let rows = look(&req, Some(&sp)).unwrap();
    let sum = also(req, &sp).0.unwrap();
    assert!(
        matches!(sum.error, Some((Phase::Vanilla, ref why, _)) if why.contains("manifest.lock")),
        "{sum:?}"
    );
    assert!(link.is_symlink() && !target.exists());
    let got = state(&rows, &format!("Vanilla {key}"));
    assert!(
        matches!(&got, Failed(why) if why.contains("manifest.lock")),
        "{got:?}"
    );
}

/// A read-only lock file keeps every record from being written too, in a Vanilla folder before its first copy.
#[cfg(windows)]
#[test]
fn a_read_only_lock_file_stops_the_export_before_it_writes() {
    let read_only = |p: &Path, on: bool| {
        let mut to = std::fs::metadata(p).unwrap().permissions();
        to.set_readonly(on);
        std::fs::set_permissions(p, to).unwrap();
    };
    let (_d, m, loc) = project(cup);
    let out = loc.join("out");
    let req = request(&m, &out);
    export(&req, None);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let also_req = request(&m, &loc);
    export(&also_req, Some(&sp));

    let van = loc.join("Mod Vanilla");
    std::fs::remove_file(van.join(CUP)).unwrap();
    let lock = van.join("_sdc/manifest.lock");
    read_only(&lock, true);
    let got = state(
        &look(&also_req, Some(&sp)).unwrap(),
        &format!("Vanilla {CUP}"),
    );
    assert!(
        matches!(&got, Failed(why) if why.contains("manifest.lock")),
        "{got:?}"
    );
    let (sum, _) = self::also(also_req, &sp);
    assert!(!van.join(CUP).exists(), "{sum:?}");
    read_only(&lock, false);

    png(&m.join("textures/clutter/cup.png"), 16, 16, [1, 2, 3, 255]);
    let lock = out.join("_sdc/manifest.lock");
    read_only(&lock, true);
    let before = tree(&out);
    let got = state(&look(&req, None).unwrap(), &format!("Pbr {CUP}"));
    assert!(
        matches!(&got, Failed(why) if why.contains("manifest.lock")),
        "{got:?}"
    );
    let rep = Reporter::new(Arc::new(NullSink), new_batch_id());
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let plan = engine.plan(req, &rep, &cancel).unwrap();
    let stopped = engine.run_listed(plan, &rep, &cancel).unwrap_err();
    assert!(tree(&out) == before, "written: {stopped:?}");
    let pending = |path: &Path| {
        stopped
            .unmade
            .iter()
            .any(|u| u.output.as_deref() == Some(path))
    };
    assert!(pending(&out.join(CUP)), "{stopped:?}");
    assert!(!pending(&out.join(CUP_N)), "{stopped:?}");
    assert_eq!(
        state(
            &look(&request(&m, &out), None).unwrap(),
            &format!("Pbr {CUP_N}")
        ),
        Current
    );
    read_only(&lock, false);
}

/// An approval of a file no verdict reads (it has no record) is asked of the file itself.
#[test]
fn an_approval_of_an_unread_file_is_checked() {
    let (_d, m, loc) = project(cup);
    let out = loc.join("out");
    let file = out.join(CUP);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"theirs").unwrap();
    let mut req = request(&m, &out);
    let stale = Kept(NotWrittenReason::ChangedSinceApproved.to_string());
    for (approved, want) in [(&b"another"[..], stale), (b"theirs", REPLACED)] {
        let entry = (path_key(&file), (file.clone(), sha256_hex(approved)));
        req.overwrite = OverwriteScope::Approved([entry].into());
        let rows = listed_then_run(&req, None);
        assert_eq!(state(&rows, &format!("Pbr {CUP}")), want);
    }
}

/// A read-only file: the run adopts equal bytes and can't write others, so it decides. What is known without a write is
/// said as ever, and the Vanilla copy of a PBR file that may be written waits for it.
#[test]
fn a_read_only_file_due_a_write_is_the_runs_to_decide() {
    let set_read_only = |p: &Path, on: bool| {
        let mut to = std::fs::metadata(p).unwrap().permissions();
        to.set_readonly(on);
        std::fs::set_permissions(p, to).unwrap();
    };
    let (_d, m, loc) = project(|m| {
        cup(m);
        gradient(&m.join("textures/clutter/bowl.png"));
    });
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    export(&req, Some(&sp));
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let bowl = "textures/clutter/bowl.dds";
    let held = [
        pbr.join(CUP),
        pbr.join(CUP_N),
        pbr.join(bowl),
        van.join(bowl),
    ];
    edit_unseen(&held[1]);
    for p in &held {
        set_read_only(p, true);
    }
    let waits = DecidedByRun("the file is read-only".into());
    let edited = Kept(NotWrittenReason::Changed.to_string());

    let unchanged = listed_then_run(&req, Some(&sp));
    assert_eq!(state(&unchanged, &format!("Pbr {CUP}")), Current);

    // Equal bytes, then others.
    let format = parse_set("file:**/cup*.png.format=bc1").unwrap();
    for (mode, over, done) in [
        (OnExisting::Reencode, None, true),
        (OnExisting::IfChanged, Some(format), false),
    ] {
        req.on_existing = mode;
        req.overrides.extend(over);
        let rows = look(&req, Some(&sp)).unwrap();
        assert_eq!(state(&rows, &format!("Pbr {CUP}")), waits, "{mode:?}");
        assert_eq!(state(&rows, &format!("Pbr {CUP_N}")), edited, "{mode:?}");
        let copy = state(&rows, &format!("Vanilla {CUP}"));
        assert!(
            matches!(&copy, DecidedByRun(why) if why.contains("PBR file")),
            "{mode:?}: {copy:?}"
        );
        let ends: Vec<_> = export(&req, Some(&sp))
            .iter()
            .filter(|e| e.job.as_deref() == Some(CUP))
            .filter_map(|e| did(&e.kind))
            .collect();
        let want = if done { "written" } else { "not made" };
        #[cfg(windows)]
        assert_eq!(ends, [want], "{mode:?}");
        #[cfg(not(windows))]
        let _ = (ends, want);
    }

    // A copy beside a current twin.
    req = request(&m, &loc);
    req.on_existing = OnExisting::Overwrite;
    set_read_only(&van.join(bowl), false);
    std::fs::write(van.join(bowl), b"theirs").unwrap();
    set_read_only(&van.join(bowl), true);
    let rows = look(&req, Some(&sp)).unwrap();
    assert_eq!(state(&rows, &format!("Vanilla {bowl}")), waits);
    for p in &held {
        set_read_only(p, false);
    }
}

/// Every file and folder under `root`, with a file's bytes and its time.
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<(Vec<u8>, std::time::SystemTime)>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                out.insert(p.clone(), None);
                todo.push(p);
            } else {
                let time = p.metadata().unwrap().modified().unwrap();
                out.insert(p.clone(), Some((std::fs::read(&p).unwrap(), time)));
            }
        }
    }
    out
}

/// Neither before the first export nor over an old one, though the request is a real run's.
#[test]
fn it_creates_nothing() {
    let (d, m, loc) = project(mixed);
    let sp = spec(&loc, BOTH);
    let (plain_req, also_req) = (request(&m, &loc.join("out")), request(&m, &loc));
    assert!(!plain_req.dry_run && !also_req.dry_run);
    for round in ["first", "stale"] {
        let before = tree(d.path());
        assert!(!look(&plain_req, None).unwrap().is_empty());
        assert!(!look(&also_req, Some(&sp)).unwrap().is_empty());
        assert!(tree(d.path()) == before, "{round}: the list changed a file");
        export(&plain_req, None);
        export(&also_req, Some(&sp));
        gradient(&m.join("textures/clutter/cup_n.png"));
        std::fs::remove_file(loc.join("Mod Vanilla").join(CUP)).unwrap();
    }
}

/// A cache that keeps its analyses on disk: the list neither writes one there nor marks an old one as used.
#[test]
fn a_cache_on_disk_is_left_alone() {
    let (d, m, loc) = project(mixed);
    let req = request(&m, &loc.join("out"));
    let store = d.path().join("cache");
    let list = || {
        let session = Session::new()
            .unwrap()
            .with_disk_cache(store.clone(), u64::MAX);
        let cancel = CancelToken::default();
        inventory(
            session.engine(),
            session.cache(),
            req.clone(),
            None,
            &cancel,
        )
        .unwrap()
    };
    let rows = list();
    assert!(!store.exists(), "a cold cache");

    let session = Session::new()
        .unwrap()
        .with_disk_cache(store.clone(), u64::MAX);
    let rep = Reporter::new(Arc::new(NullSink), "x");
    session
        .plan(req.clone(), &rep, &CancelToken::default())
        .unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 3600);
    for f in tree(&store).into_keys() {
        let f = std::fs::File::options().write(true).open(f).unwrap();
        f.set_modified(old).unwrap();
    }
    let before = tree(&store);
    assert!(!before.is_empty(), "guard: the plan wrote its analyses");
    assert_eq!(list(), rows);
    assert!(tree(&store) == before, "an old entry");
}

/// A cancel while the Vanilla copies are judged: no source, and no PBR file, is read after it.
#[test]
fn a_cancel_stops_the_look_at_the_next_file() {
    let (_d, m, loc) = project(|m| {
        cup(m);
        gradient(&m.join("textures/clutter/bowl.png"));
    });
    let (req, sp) = (request(&m, &loc), spec(&loc, &[AlsoTarget::Vanilla]));
    export(&req, Some(&sp));
    let files = ["cup", "cup_n", "bowl"].map(|f| format!("textures/clutter/{f}"));
    let sources = files.clone().map(|f| m.join(f + ".png"));
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let twins = files.clone().map(|f| pbr.join(f + ".dds"));
    // How many of `paths` are read when the list is cancelled at the read `stop`.
    let read = |paths: &[PathBuf; 3], stop: usize| {
        let (cancel, n) = (CancelToken::default(), Arc::new(AtomicUsize::new(0)));
        let at = |p: &PathBuf| {
            let (cancel, n) = (cancel.clone(), n.clone());
            let seen = move || {
                if n.fetch_add(1, Ordering::SeqCst) + 1 == stop {
                    cancel.cancel();
                }
            };
            match p.extension().unwrap() == "png" {
                true => engine::publish::on_hash(p, seen),
                false => engine::publish::on_read(p, seen),
            }
        };
        let _hooks = paths.each_ref().map(at);
        let (engine, cache) = (Engine::new().unwrap(), AnalysisCache::default());
        let listed = inventory(&engine, &cache, req.clone(), Some(&sp), &cancel);
        assert_eq!(listed.is_err(), cancel.is_cancelled(), "{listed:?}");
        n.load(Ordering::SeqCst)
    };
    // Each source is hashed for its PBR file, then for the copy.
    assert_eq!(read(&sources, usize::MAX), 6);
    assert_eq!(read(&sources, 4), 4);

    for f in &files {
        std::fs::remove_file(van.join(f).with_extension("dds")).unwrap();
    }
    assert_eq!(read(&twins, usize::MAX), 3);
    assert_eq!(read(&twins, 1), 1);

    // A copy beside another file: the cancel comes with the read of the PBR file, before that of the other one.
    for f in &files {
        std::fs::write(van.join(f).with_extension("dds"), b"theirs").unwrap();
    }
    let cup = [pbr.join(CUP), van.join(CUP), van.join(CUP_N)];
    // Each destination is opened, then read.
    assert_eq!(read(&cup, usize::MAX), 5);
    assert_eq!(read(&cup, 1), 1);
}

/// The run looks up in the records which DDS sources it wrote itself. A cancelled look opens them no more; an ordinary dry
/// run still lists what it skips. Catches a look that ends only behind that read.
#[test]
fn a_cancelled_look_reads_no_records_for_dds_sources() {
    let d = tempfile::tempdir().unwrap();
    let folder = d.path().join("in");
    png(&folder.join("a.png"), 8, 8, [90, 80, 20, 255]);
    std::fs::write(folder.join("old.dds"), b"DDS ").unwrap();
    let mut req = BatchRequest::new(
        vec![folder],
        d.path().join("out"),
        engine::config::Target::Cs,
    );
    req.accept = engine::policy::AcceptSuggestions::High;
    req.dry_run = true;
    let rep = Reporter::new(Arc::new(NullSink), "b");
    let engine = Engine::new().unwrap();
    for look in [true, false] {
        req.keep_lost = look;
        let cancel = CancelToken::default();
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        let root = plan.request.output_root.clone();
        let own = |s: &SkippedFile| s.code == Some(Code::InDdsSkipped);
        assert!(plan.skipped.iter().any(own), "guard: {:?}", plan.skipped);
        let reads = Arc::new(AtomicUsize::new(0));
        let n = reads.clone();
        let hook = engine::publish::on_read(&root.join("_sdc/manifest.jsonl"), move || {
            n.fetch_add(1, Ordering::SeqCst);
        });
        cancel.cancel();
        let ran = engine.run_listed(plan, &rep, &cancel);
        drop(hook);
        assert_eq!(ran.is_err(), look, "{ran:?}");
        assert_eq!(reads.load(Ordering::SeqCst), usize::from(!look));
    }
}

/// A cancel once the Vanilla rows are made: the export would go no further, and the list would lack the CM folder.
#[test]
fn a_cancel_between_two_folders_is_an_error() {
    let (_d, m, loc) = project(steel);
    let (engine, cache) = (Engine::new().unwrap(), AnalysisCache::default());
    let cancel = CancelToken::default();
    let token = cancel.clone();
    let _hook = engine::publish::on_before_copies(&loc.join("Mod Vanilla"), move || token.cancel());
    let sp = spec(&loc, BOTH);
    let listed = inventory(&engine, &cache, request(&m, &loc), Some(&sp), &cancel);
    assert!(cancel.is_cancelled(), "guard: the hook ran");
    assert!(listed.is_err(), "{listed:?}");
}

/// `sdc.toml` breaks while the PBR folder is judged, so the Vanilla folder can't be planned: its error, with its exit
/// code, and not a list without that folder.
#[test]
fn a_folder_that_cannot_be_planned_is_an_error() {
    let (_d, m, loc) = project(cup);
    let (req, sp) = (request(&m, &loc), spec(&loc, BOTH));
    export(&req, Some(&sp));
    let toml = m.join("sdc.toml");
    let source = m.join("textures/clutter/cup.png");
    let _hook = engine::publish::on_hash(&source, move || std::fs::write(&toml, "[").unwrap());
    let stopped = look(&req, Some(&sp)).unwrap_err();
    assert_eq!(stopped.error.exit_code(), 2, "{stopped:?}");
    assert!(
        stopped.error.to_string().contains("sdc.toml"),
        "{stopped:?}"
    );
}

/// Note PY7: of two packed files with one `[files]` key the refused one is not made, with its code. It has a path of its
/// own, so it is no second owner.
#[test]
fn a_packed_file_refused_for_its_key_is_not_made() {
    let (_d, m, loc) = project(|m| {
        let at = |f: &str| m.join("textures/pbr").join(f);
        for f in ["src/rock.png", "src/other.png"] {
            png(&at(f), 16, 16, [200, 200, 200, 255]);
        }
        for f in ["src/rock_roughness.png", "maps/stone_roughness.png"] {
            png(&at(f), 16, 16, [128, 128, 128, 255]);
        }
        let toml = "[inputs.\"textures/pbr/src/other.png\"]\nas = \"textures/pbr/b/rock.png\"\n";
        std::fs::write(m.join("sdc.toml"), toml).unwrap();
    });
    let mut req = request(&m, &loc.join("out"));
    req.set_edits = vec![SetEdit::Move {
        file: "textures/pbr/maps/stone_roughness.png".into(),
        to: "textures/pbr/b/rock".into(),
    }];
    let rows = listed_then_run(&req, None);
    let refused: Vec<_> = rows.iter().filter(|r| r.state != NEW).collect();
    let code = |r: &PlannedOutput| match &r.state {
        NotMade { code, .. } => *code,
        other => panic!("{other:?}"),
    };
    assert_eq!(refused.len(), 1, "{rows:#?}");
    assert_eq!(code(refused[0]), Some(Code::InDuplicate));
}

#[test]
fn an_undecided_texture_has_its_code() {
    let (_d, m, loc) = project(mixed);
    let rows = look(&request(&m, &loc), Some(&spec(&loc, BOTH))).unwrap();
    let codes: Vec<_> = rows
        .iter()
        .filter_map(|r| match &r.state {
            NotMade { code, .. } => Some((r.phase, *code)),
            _ => None,
        })
        .collect();
    let code = Some(Code::SugLowConfidence);
    assert_eq!(codes, [(Phase::Pbr, code), (Phase::Vanilla, code)]);
}

/// How often `run` hashes each of `sources`, and how often it reads each of `outputs`: destinations, PBR files and
/// manifests alike.
fn reads<T>(
    sources: &[PathBuf],
    outputs: &[PathBuf],
    run: impl FnOnce() -> T,
) -> (T, Vec<usize>, Vec<usize>) {
    let of = |paths: &[PathBuf]| paths.iter().map(|_| Default::default()).collect();
    let counts: [Vec<Arc<AtomicUsize>>; 2] = [of(sources), of(outputs)];
    let count = |n: &Arc<AtomicUsize>| {
        let n = n.clone();
        move || {
            n.fetch_add(1, Ordering::SeqCst);
        }
    };
    let on = |(p, n): (&PathBuf, &Arc<AtomicUsize>)| engine::publish::on_hash(p, count(n));
    let hashed: Vec<_> = sources.iter().zip(&counts[0]).map(on).collect();
    let on = |(p, n): (&PathBuf, &Arc<AtomicUsize>)| engine::publish::on_read(p, count(n));
    let read: Vec<_> = outputs.iter().zip(&counts[1]).map(on).collect();
    let out = run();
    drop((hashed, read));
    let [hashed, read] = counts.map(|c| {
        c.iter()
            .map(|n| n.load(Ordering::SeqCst))
            .collect::<Vec<_>>()
    });
    (out, hashed, read)
}

/// The events of a dry run as `convert --json` writes them, with the time, the batch and the test's folder left out.
/// First what the plan says, whose text the list has no part in, then the rest.
fn text(ev: &[EngineEvent], dir: &Path) -> (Vec<String>, Vec<String>) {
    let dir = dir.to_string_lossy().replace('\\', "/");
    let line = |e: &EngineEvent| {
        let mut v = serde_json::to_value(e).unwrap();
        for key in ["ts", "batch", "seq", "schema"] {
            v.as_object_mut().unwrap().remove(key).unwrap();
        }
        let line = v.to_string().replace("\\\\", "/");
        line.replace(&dir, "").replace(&dir.to_lowercase(), "")
    };
    let planned = |e: &&EngineEvent| {
        matches!(
            e.kind,
            EventKind::BatchStarted { .. }
                | EventKind::FileDiscovered { .. }
                | EventKind::SetResolved { .. }
                | EventKind::FilePlanned { .. }
        )
    };
    let (plan, rest): (Vec<_>, Vec<_>) = ev.iter().partition(planned);
    let lines = |ev: Vec<&EngineEvent>| ev.into_iter().map(line).collect();
    (lines(plan), lines(rest))
}

/// `convert --dry-run` judges no output for the list: it hashes a source only to judge a PBR file's record against it,
/// and reads no output. Compare the plan with a real run and the remaining events with the original
/// `inventory/dry_run.txt` plus the two dry-run fields.
#[test]
fn converts_dry_run_does_no_new_reads() {
    let (d, m, loc) = project(|m| {
        mixed(m);
        let at = |f: &str| m.join("textures").join(f);
        for f in ["clutter/crate.png", "clutter/crate.bmp"] {
            image::RgbImage::new(16, 16).save(at(f)).unwrap();
        }
        std::fs::write(at("clutter/crate_n.png"), b"broken").unwrap();
        for f in ["h.png", "h_rfaos.png", "h_wet.png"] {
            gradient(&at("actors").join(f));
        }
    });
    let sources = ["pbr/arm/steel", "clutter/cup", "clutter/cup_n"]
        .map(|f| m.join("textures").join(format!("{f}.png")));
    // Every output under `roots`, then their manifests.
    let outputs = |roots: &[PathBuf]| -> Vec<PathBuf> {
        let below = |r: &PathBuf| {
            dds_files(r)
                .into_iter()
                .map(|f| r.join(f))
                .collect::<Vec<_>>()
        };
        let manifests = roots.iter().map(|r| Manifest::at(r).path().to_path_buf());
        roots.iter().flat_map(below).chain(manifests).collect()
    };
    let blocked = parse_set("subtype:skin_wet.format=bc4").unwrap();
    let mut told = vec![];

    let out = loc.join("out");
    let mut req = request(&m, &out);
    req.overrides.push(blocked.clone());
    let (_, real) = plain(req.clone());
    req.dry_run = true;
    let files = outputs(&[out]);
    assert_eq!(files.len(), 12, "{files:?}");
    let ((_, ev), hashed, read) = reads(&sources, &files, || plain(req));
    assert_eq!((hashed, read), (vec![0; 3], vec![0; 12]), "a plain dry run");
    let (plan, rest) = text(&ev, d.path());
    assert!(!plan.is_empty() && plan == text(&real, d.path()).0);
    told.extend(rest);

    let sp = spec(&loc, BOTH);
    let mut req = request(&m, &loc);
    req.overrides.push(blocked);
    let (_, real) = also(req.clone(), &sp);
    req.dry_run = true;
    let files = outputs(&["Mod PBR", "Mod Vanilla", "Mod CM"].map(|f| loc.join(f)));
    let ((s, ev), hashed, read) = reads(&sources, &files, || also(req.clone(), &sp));
    assert_eq!(s.unwrap().copied, 3);
    assert_eq!(hashed, [0, 1, 1], "an Also dry run judges the twins alone");
    let (dds, manifests) = read.split_at(files.len() - 3);
    assert!(dds.iter().all(|n| *n == 0), "{files:?} {dds:?}");
    assert_eq!(manifests, [1, 1, 0], "which twins are current");
    let (plan, rest) = text(&ev, d.path());
    assert!(!plan.is_empty() && plan == text(&real, d.path()).0);
    told.extend(rest);
    // Plain, PBR, Vanilla (including the three copies), CM. Keep every original field pinned.
    let mut ready = [11, 11, 8, 2].into_iter();
    let pinned: Vec<_> = include_str!("inventory/dry_run.txt")
        .lines()
        .map(|line| {
            let mut event: serde_json::Value = serde_json::from_str(line).unwrap();
            if event["kind"] == "batch_done" {
                event["dry_run"] = true.into();
                event["ready"] = ready.next().unwrap().into();
                return event.to_string();
            }
            line.to_owned()
        })
        .collect();
    assert_eq!(ready.next(), None);
    assert_eq!(told, pinned);

    // The control: the list does read them. It takes each folder's records as the export reads them, and the PBR ones a
    // second time, for the twins.
    append(&loc.join("Mod PBR").join(CUP_N));
    std::fs::remove_file(loc.join("Mod Vanilla").join(CUP)).unwrap();
    let (_, hashed, read) = reads(&sources, &files, || look(&req, Some(&sp)).unwrap());
    assert!(hashed.iter().all(|n| *n > 0), "{hashed:?}");
    let (dds, manifests) = read.split_at(files.len() - 3);
    for f in [CUP, CUP_N] {
        let twin = files.iter().position(|p| *p == loc.join("Mod PBR").join(f));
        assert_eq!(dds[twin.unwrap()], 1, "{f}");
    }
    assert_eq!(manifests, [2, 1, 1]);
}

/// `p` with the system's separators alone.
fn own(p: &Path) -> PathBuf {
    p.components().collect()
}

/// A folder link. `mklink` takes a `/` in a path for a switch.
fn dir_link(link: &Path, target: &Path) {
    let (link, target) = (own(link), own(target));
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    #[cfg(windows)]
    {
        let mut cmd = std::process::Command::new("cmd");
        let made = cmd.args(["/C", "mklink", "/J"]).arg(&link).arg(&target);
        let made = made.output().unwrap();
        assert!(made.status.success(), "{made:?}");
    }
    #[cfg(not(windows))]
    std::os::unix::fs::symlink(target, link).unwrap();
}

const WALL: &str = "textures/a/wall_n.dds";

/// `a/wall_n.png`, and the finished texture `b/wall_n.dds` beside it.
fn wall(m: &Path) {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("b/wall_n.png"), 16, 16, [90, 128, 220, 255]);
    let made = plain(request(d.path(), &d.path().join("out"))).0;
    assert_eq!(made.converted, 1, "{made:?}");
    std::fs::create_dir_all(m.join("textures/b")).unwrap();
    let dds = d.path().join("out/b/wall_n.dds");
    let dds = std::fs::copy(&dds, m.join("textures/b/wall_n.dds"));
    dds.unwrap();
    png(
        &m.join("textures/a/wall_n.png"),
        16,
        16,
        [128, 128, 255, 255],
    );
}

/// The folder of an output leads to a source of the same name: the plan refuses the file and names the source, in the
/// export folder and in an Also folder, whether the source is only found or encoded too, and whatever answer was given.
/// Catches a run that replaces the source, and one that calls it an earlier output.
#[test]
fn a_source_behind_a_link_is_never_replaced() {
    for (reencode, on_existing) in [
        (false, OnExisting::IfChanged),
        (false, OnExisting::Overwrite),
        (true, OnExisting::Overwrite),
    ] {
        let (_d, m, loc) = project(wall);
        let source = own(&m.join("textures/b/wall_n.dds"));
        let bytes = std::fs::read(&source).unwrap();
        let of = |out: &Path| {
            let mut req = request(&m, out);
            req.on_existing = on_existing;
            if reencode {
                let set = "file:**/b/wall_n.dds.reencode=true";
                req.overrides.push(parse_set(set).unwrap());
            }
            req
        };
        let refused = |rows: &[PlannedOutput], path: &str| {
            let state = state(rows, path);
            let NotMade { failed, reason, .. } = &state else {
                panic!("{path}: {state:?}");
            };
            assert!(
                *failed && reason.contains(&source.display().to_string()),
                "{reason}"
            );
        };
        let out = loc.join("out");
        dir_link(&out.join("textures/a"), &m.join("textures/b"));
        let rows = listed_then_run(&of(&out), None);
        refused(&rows, &format!("Pbr {WALL}"));
        assert!(std::fs::read(&source).unwrap() == bytes, "{on_existing:?}");
        if reencode {
            assert_eq!(state(&rows, "Pbr textures/b/wall_n.dds"), NEW);
        }

        dir_link(&loc.join("Mod Vanilla/textures/a"), &m.join("textures/b"));
        let rows = listed_then_run(&of(&loc), Some(&spec(&loc, BOTH)));
        assert_eq!(state(&rows, &format!("Pbr {WALL}")), NEW);
        refused(&rows, &format!("Vanilla {WALL}"));
        assert!(std::fs::read(&source).unwrap() == bytes, "{on_existing:?}");
    }
}

/// The link comes between the plan and the write, or before the Also export's copies. Catches a check in the plan alone.
#[test]
fn a_link_that_comes_after_the_plan_is_seen_at_the_write() {
    let (_d, m, loc) = project(wall);
    let source = own(&m.join("textures/b/wall_n.dds"));
    let bytes = std::fs::read(&source).unwrap();
    let mut req = request(&m, &loc.join("out"));
    req.on_existing = OnExisting::Overwrite;
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
    dir_link(&loc.join("out/textures/a"), &m.join("textures/b"));
    let sum = engine.run(plan, &rep, &cancel).unwrap();
    assert_eq!((sum.converted, sum.failed), (0, 1), "{sum:?}");
    let named = |ev: &[EngineEvent]| {
        ev.iter().any(|e| {
            matches!(&e.kind, EventKind::FileFailed { stage: Stage::Write, error }
                if error.contains(&source.display().to_string()))
        })
    };
    assert!(named(&sink.take()));
    assert!(std::fs::read(&source).unwrap() == bytes, "the run");

    let vanilla = loc.join("Mod Vanilla");
    let _hook = engine::publish::on_before_copies(&vanilla, {
        let (link, target) = (vanilla.join("textures/a"), m.join("textures/b"));
        move || dir_link(&link, &target)
    });
    let mut req = request(&m, &loc);
    req.on_existing = OnExisting::Overwrite;
    let (sum, ev) = also(req, &spec(&loc, &[AlsoTarget::Vanilla]));
    let sum = sum.unwrap();
    assert_eq!((sum.error.is_none(), sum.copied), (true, 0), "{sum:?}");
    assert!(named(&ev), "{ev:#?}");
    assert!(std::fs::read(&source).unwrap() == bytes, "the copies");
}

/// What Tessalith wrote into the project through a link is found again as a DDS file and is still its own: the next run
/// has nothing to do, and one with a new source replaces it. Catches a refusal of every file a link leads to.
#[test]
fn an_earlier_output_behind_a_link_stays_tessaliths() {
    let (_d, m, loc) = project(cup);
    let out = loc.join("out");
    dir_link(&out.join("textures"), &m.join("textures"));
    let req = request(&m, &out);
    let run = || {
        let rows = listed_then_run(&req, None);
        state(&rows, &format!("Pbr {CUP}"))
    };
    assert_eq!(run(), NEW);
    assert_eq!(run(), Current);
    png(&m.join("textures/clutter/cup.png"), 16, 16, [9, 9, 9, 255]);
    assert_eq!(run(), REPLACED);
    assert_eq!(run(), Current);
}

fn trial_plan(req: BatchRequest) -> Plan {
    let rep = Reporter::new(Arc::new(VecSink::default()), new_batch_id());
    Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap()
}

#[cfg(windows)]
#[test]
fn trial_output_case() {
    let (_d, m, loc) = project(cup);
    let p = trial_plan(request(&m, &loc.join("MOD/TEXTURES")));
    assert!(p.jobs.is_empty());
    assert!(p.skipped_sources.is_some());
}

#[cfg(windows)]
fn trial_junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[cfg(windows)]
#[test]
fn trial_output_through_junction() {
    let (_d, m, loc) = project(cup);
    let out = loc.join("link");
    trial_junction(&out, &m.join("textures"));
    let p = trial_plan(request(&m, &out));
    assert!(p.jobs.is_empty());
    assert!(p.skipped_sources.is_some());
}

#[cfg(windows)]
#[test]
fn trial_output_links_back_to_input() {
    let (_d, m, _) = project(|m| {
        std::fs::write(m.join("a.png"), b"").unwrap();
    });
    let out = m.join("link");
    trial_junction(&out, &m);
    let p = trial_plan(request(&m, &out));
    assert_eq!(p.skipped_sources, None);
}

#[test]
fn trial_other_outputs() {
    let (_d, m, loc) = project(cup);
    let mut req = request(&m, &loc.join("out"));
    req.own_exports.push(m.join("textures"));
    let p = trial_plan(req);
    assert!(p.jobs.is_empty());
    assert!(p.skipped_sources.unwrap().contains("textures"));
}

#[test]
fn trial_output_scan_cap() {
    let (_d, m, _) = project(|_| {});
    let out = m.join("out");
    std::fs::create_dir_all(out.join("deep")).unwrap();
    std::fs::write(out.join("deep/past.png"), b"").unwrap();
    std::fs::write(out.join("here.png"), b"").unwrap();
    for n in 0..1998 {
        std::fs::write(out.join(format!("{n}.dds")), b"").unwrap();
    }
    let p = trial_plan(request(&m, &out));
    let notice = p.skipped_sources.unwrap();
    assert!(notice.contains("at least 1 source image "), "{notice}");
}

#[test]
fn trial_output_inspection_images() {
    let (_d, m, _) = project(|_| {});
    let out = m.join("out");
    for name in ["png/view.exr", "_sdc/hidden.png", "_sdc/manifest.jsonl"] {
        let file = out.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"").unwrap();
    }
    assert_eq!(trial_plan(request(&m, &out)).skipped_sources, None);
}

#[test]
fn trial_inventory_keeps_rows_when_cm_root_is_a_file() {
    let (_d, m, loc) = project(steel);
    std::fs::write(loc.join("Mod CM"), b"x").unwrap();
    let rows = look(&request(&m, &loc), Some(&spec(&loc, BOTH))).unwrap();
    for phase in [Phase::Pbr, Phase::Vanilla, Phase::Cm] {
        assert!(rows
            .iter()
            .any(|r| r.phase == phase && (phase != Phase::Cm || matches!(r.state, Failed(_)))));
    }
}

#[test]
fn trial_r2_output_stems() {
    let (_d, m, _) = project(cup);
    let out = m.join("out");
    gradient(&out.join("deep/wall.png"));
    std::fs::write(out.join("mask.dds"), b"").unwrap();
    std::fs::write(
        m.join("sdc.toml"),
        "[files.'out/deep/wall']\nformat='bc7'\n[files.'out/mask']\nformat='bc7'\n",
    )
    .unwrap();
    let p = trial_plan(request(&m, &out));
    assert!(p.unmatched_keys.is_empty(), "{:?}", p.unmatched_keys);
    let text = p.skipped_sources.unwrap();
    for key in ["out/deep/wall", "out/mask"] {
        assert!(
            text.contains(&format!("'{key}' is in the output folder")),
            "{text}"
        );
    }
}

#[test]
fn trial_r2_invalid_output_keys() {
    let (_d, m, _) = project(cup);
    let out = m.join("out");
    gradient(&out.join("wall.png"));
    gradient(&out.join("_sdc/hidden.png"));
    std::fs::write(out.join("readme.txt"), b"").unwrap();
    let absolute = out.join("wall.png").to_string_lossy().replace('\\', "/");
    let keys = [
        absolute.as_str(),
        "out/../out/wall.png",
        "out/./wall.png",
        r"out\wall.png",
        "out/_sdc/hidden.png",
        "out/readme.txt",
    ];
    let config: String = keys
        .iter()
        .map(|k| format!("[files.'{k}']\nformat='bc7'\n"))
        .collect();
    std::fs::write(m.join("sdc.toml"), config).unwrap();
    let p = trial_plan(request(&m, &out));
    assert_eq!(
        p.unmatched_keys.len(),
        keys.len(),
        "{:?}",
        p.skipped_sources
    );
}

#[test]
fn trial_r2_overlapping_inputs() {
    let (_d, m, _) = project(|m| gradient(&m.join("a.png")));
    let out = m.join("out");
    let file = out.join("b.png");
    gradient(&file);
    for extra in [&out, &file] {
        let mut req = request(&m, &out);
        req.inputs.push(extra.clone());
        let p = trial_plan(req);
        assert!(p.jobs.iter().any(|j| j.input == file));
        assert_eq!(p.skipped_sources, None, "{extra:?}");
    }
    gradient(&out.join("c.png"));
    let mut req = request(&m, &out);
    req.inputs.push(file);
    assert!(trial_plan(req)
        .skipped_sources
        .unwrap()
        .contains("Skipped 1 source image "));
}

#[test]
fn trial_r2_preview_folder_does_not_make_a_count_partial() {
    let (_d, m, _) = project(cup);
    let out = m.join("out");
    gradient(&out.join("wall.png"));
    gradient(&out.join("png/view.png"));
    std::fs::create_dir(out.join("_sdc")).unwrap();
    std::fs::write(out.join("_sdc/manifest.jsonl"), b"").unwrap();
    let notice = trial_plan(request(&m, &out)).skipped_sources.unwrap();
    assert!(notice.contains("Skipped 1 source image "), "{notice}");
}
