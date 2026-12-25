//! Note PX: `inventory::inventory` lists what an export would write. Most tests list, then run the same request for real
//! and compare the two (`listed_then_run`).
mod also_support;
use also_support::*;
use engine::also::{AlsoSpec, Phase};
use engine::api::*;
use engine::codes::Code;
use engine::events::*;
use engine::inventory::{inventory, OutputState, PlannedOutput};
use engine::manifest::{output_key, Manifest, ManifestRecord};
use engine::overrides::parse_set;
use engine::publish::{path_key, sha256_hex, NotWrittenReason};
use engine::session::AnalysisCache;
use engine::sets::set_key;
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
    inventory(&engine, &cache, req.clone(), also, &cancel)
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
        Duplicate | NotMade { .. } => "not made",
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
            .filter(|s| !matches!(s, DecidedByRun(_) | Duplicate))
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

/// Changes `path` and keeps its size and time.
fn edit_unseen(path: &Path) {
    let modified = std::fs::metadata(path).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(path).unwrap();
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
    assert!(matches!(&lamp.state, NotMade { code: Some(_), reason } if !reason.is_empty()));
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
    let sp = spec(&loc, &[engine::presets::AlsoTarget::Vanilla]);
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

    let junction = |link: &Path| {
        std::fs::remove_dir(link).unwrap();
        let mut cmd = std::process::Command::new("cmd");
        let made = cmd.args(["/C", "mklink", "/J"]).arg(link).arg(&m).output();
        made.is_ok_and(|o| o.status.success())
    };
    if !(junction(&pbr) && junction(&van)) {
        eprintln!("skipped: no junction here");
        return;
    }
    let link = Kept(NotWrittenReason::Link.to_string());
    assert_eq!(both(&req), [link.clone(), link]);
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

/// The Vanilla copies wait for their PBR files, but nothing the run does makes their folder.
#[test]
fn a_file_with_an_also_folders_name_fails_that_folder() {
    let (_d, m, loc) = project(cup);
    std::fs::write(loc.join("Mod Vanilla"), b"a file").unwrap();
    let rows = look(&request(&m, &loc), Some(&spec(&loc, BOTH))).unwrap();
    assert_eq!(state(&rows, &format!("Pbr {CUP}")), NEW);
    for key in [CUP, CUP_N] {
        let state = state(&rows, &format!("Vanilla {key}"));
        assert!(
            matches!(&state, Failed(why) if why.ends_with("is not a folder")),
            "{state:?}"
        );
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
        let duplicate = at.iter().filter(|r| r.state == Duplicate).count();
        assert_eq!(duplicate, lost, "{phase:?} {key}: {at:#?}");
    }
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
        let lost = rows.iter().filter(|r| r.state == Duplicate);
        lost.filter(|r| r.output.ends_with(name)).count()
    };
    let lost = ["chrome_e.dds", "tile.dds", "tile_px.dds"].map(lost_at);
    assert_eq!(lost, [7, 2, 2], "{rows:#?}");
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

/// A twin that can't be read, and one with other bytes at the recorded size and time, fail the copy as the run does.
#[cfg(windows)]
#[test]
fn an_unreadable_twin_or_destination_is_a_failure() {
    use std::os::windows::fs::OpenOptionsExt;
    let lock = |p: &Path| {
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(p)
            .unwrap()
    };
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[engine::presets::AlsoTarget::Vanilla]);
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
    req.set_edits = vec![engine::sets::SetEdit::Move {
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

/// How often `run` hashes each of `sources`, whatever the thread.
fn hashes<T>(sources: &[PathBuf], run: impl FnOnce() -> T) -> (T, Vec<usize>) {
    let counts: Vec<Arc<AtomicUsize>> = sources.iter().map(|_| Default::default()).collect();
    let hooks: Vec<_> = sources
        .iter()
        .zip(&counts)
        .map(|(s, n)| {
            let n = n.clone();
            engine::publish::on_hash(s, move || {
                n.fetch_add(1, Ordering::SeqCst);
            })
        })
        .collect();
    let out = run();
    drop(hooks);
    let counts = counts.iter().map(|n| n.load(Ordering::SeqCst)).collect();
    (out, counts)
}

/// How each file of a dry run ended: its key and the first word of the reason `convert` prints.
fn endings(ev: &[EngineEvent]) -> Vec<String> {
    ev.iter()
        .filter_map(|e| {
            let end = match &e.kind {
                EventKind::FileSkipped { reason, .. } => reason.split(' ').next().unwrap(),
                EventKind::FileDone { .. } => "done",
                EventKind::FileFailed { .. } => "failed",
                EventKind::BatchDone { .. } => "batch",
                _ => return None,
            };
            Some(format!("{} {end}", e.job.as_deref().unwrap_or("-")))
        })
        .collect()
}

/// `convert --dry-run` judges no output for the list. A source is hashed only to judge a record against it, so the
/// hashes tell. The numbers and the endings are those of the code before the list existed.
#[test]
fn converts_dry_run_does_no_new_reads() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let sources = [
        "pbr/arm/steel",
        "pbr/arm/steel_n",
        "clutter/cup",
        "clutter/cup_n",
    ]
    .map(|f| m.join("textures").join(format!("{f}.png")));

    let out = loc.join("out");
    let mut req = request(&m, &out);
    assert_eq!(plain(req.clone()).0.exit_code(), 0);
    req.dry_run = true;
    let ((sum, ev), n) = hashes(&sources, || plain(req));
    assert_eq!(n, [0, 0, 0, 0], "a plain dry run");
    assert_eq!((sum.ready, sum.up_to_date), (5, 0));
    assert_eq!(endings(&ev), ["- batch"]);

    let sp = spec(&loc, BOTH);
    let mut req = request(&m, &loc);
    assert_eq!(also(req.clone(), &sp).0.unwrap().exit_code(), 0);
    req.dry_run = true;
    let ((s, ev), n) = hashes(&sources, || also(req.clone(), &sp));
    let s = s.unwrap();
    assert_eq!(n, [0, 0, 1, 1], "an Also dry run judges the two twins");
    let ready: Vec<u32> = s.phases.iter().map(|(_, p)| p.ready).collect();
    assert_eq!((ready, s.copied), (vec![5, 4, 1], 2));
    let want = [
        "- batch",
        "Mod Vanilla/textures/arm/steel.dds derived",
        "Mod Vanilla/textures/arm/steel.dds derived",
        "Mod Vanilla/textures/arm/steel_n.dds derived",
        "- batch",
        "Mod CM/textures/pbr/arm/steel_n.dds steel_n.png",
        "Mod CM/textures/arm/steel_m.dds derived",
        "Mod CM/textures/arm/steel_m.dds derived",
        "- batch",
    ];
    assert_eq!(endings(&ev), want);

    // The control: the list does judge them.
    let (_, n) = hashes(&sources, || look(&req, Some(&sp)).unwrap());
    assert!(n.iter().all(|n| *n > 0), "{n:?}");
}
