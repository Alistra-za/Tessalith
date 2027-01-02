//! Track A Task 7 (DECISIONS Note CN): `also::run_also` writes `<name> PBR`, `<name> Vanilla` and `<name> CM` side by
//! side, as three engine runs. Fixtures are generated: a PBR set `textures/pbr/arm/steel`, a plain set
//! `textures/clutter/cup`, a PBR landscape set `textures/landscape/dirt` and a complex-material set
//! `textures/clutter/plate` (a raw `_height`: cs packs a `_p`, vanilla a complex `_m`, Note AZ2). The byte-identity test
//! with a BC1 output is `also_export_bc1.rs`.
mod also_support;
use also_support::*;
use engine::also::*;
use engine::api::*;
use engine::config::Target;
use engine::events::*;
use engine::manifest::{Manifest, ManifestRecord};
use engine::overrides::parse_set;
use engine::presets::{AlsoTarget, ExportConfig};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

#[test]
fn a_copy_is_not_checked_in_place() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let mut req = request(&m, &loc);
    req.validate = false;
    req.on_existing = OnExisting::IfChanged;
    let sp = spec(&loc, BOTH);
    assert_eq!(also(req.clone(), &sp).0.unwrap().exit_code(), 0);
    let key = "textures/clutter/cup_n.dds";
    let van = loc.join("Mod Vanilla");
    let path = van.join(key);
    let before = record(&van, key);
    assert!(!before.raw["copied_from"].is_null());
    let bytes = std::fs::read(&path).unwrap();
    let stamp = engine::policy::SourceStamp::of(&path).unwrap();
    req.validate = true;
    let (s, ev) = also(req, &sp);
    let s = s.unwrap();
    assert_eq!(s.exit_code(), 0);
    assert!(s.combined().checked > 0);
    let after = record(&van, key);
    assert_eq!(after.raw["copied_from"], before.raw["copied_from"]);
    assert_eq!(after.raw["validation"]["skipped"], true);
    assert!(std::fs::read(&path).unwrap() == bytes);
    assert_eq!(engine::policy::SourceStamp::of(&path), Some(stamp));
    assert!(record(&loc.join("Mod PBR"), key).raw["validation"]
        .get("skipped")
        .is_none());
    let copy_key = format!("Mod Vanilla/{key}");
    let reasons: Vec<_> = ev
        .iter()
        .filter(|e| e.job.as_deref() == Some(&copy_key))
        .filter_map(|e| match &e.kind {
            EventKind::FileSkipped {
                kind: SkipKind::UpToDate,
                reason,
                ..
            } => Some(reason.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reasons, ["up to date"]);
}

fn set(v: &[&str]) -> BTreeSet<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn phase(s: &AlsoSummary, p: Phase) -> &BatchSummary {
    &s.phases.iter().find(|(q, _)| *q == p).expect("phase ran").1
}

fn keys_of(ev: &[EngineEvent], f: impl Fn(&EventKind) -> bool) -> Vec<String> {
    ev.iter()
        .filter(|e| f(&e.kind))
        .filter_map(|e| e.job.clone())
        .collect()
}

#[test]
fn a_vanilla_mode_project_is_refused() {
    let (_d, m, loc) = project(cup);
    let mut req = request(&m, &loc);
    req.target = Some(Target::Vanilla.into());
    match also(req, &spec(&loc, BOTH)).0 {
        Err(EngineError::Usage(msg)) => assert!(msg.contains("cs mode"), "{msg}"),
        other => panic!("{other:?}"),
    }
    for f in ["Mod PBR", "Mod Vanilla", "Mod CM"] {
        assert!(!loc.join(f).exists(), "{f}");
    }
}

#[test]
fn a_location_containing_the_opened_folder_is_allowed() {
    let (_d, m, loc) = project(cup);
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    assert_eq!(
        s.folders,
        [
            loc.join("Mod PBR"),
            loc.join("Mod Vanilla"),
            loc.join("Mod CM")
        ]
    );
    assert!(loc.join("Mod PBR/textures/clutter/cup.dds").exists());
    assert!(loc.join("Mod Vanilla/textures/clutter/cup.dds").exists());

    let mut sp = spec(&loc, BOTH);
    sp.cfg.names.pbr = Some("Mod".into());
    match also(request(&m, &loc), &sp).0 {
        Err(EngineError::Usage(msg)) => assert!(msg.contains("opened folder"), "{msg}"),
        other => panic!("{other:?}"),
    }
}

/// Removes `SDC_TEST_PANIC_ON` when the PBR phase ends (its `batch_done`, the first one), so Vanilla encodes the file.
struct ClearHookOnPbrDone(VecSink);

impl EventSink for ClearHookOnPbrDone {
    fn emit(&self, ev: &EngineEvent) {
        if matches!(ev.kind, EventKind::BatchDone { .. }) {
            std::env::remove_var("SDC_TEST_PANIC_ON");
        }
        self.0.emit(ev);
    }
}

struct HookVar(&'static str);

impl Drop for HookVar {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

#[test]
fn a_failed_pbr_encode_is_encoded_again_in_vanilla_not_copied() {
    // No underscore in the name: a lone `cup_panic_hook` would wait for a type (Note GY1).
    let (_d, m, loc) = project(|m| {
        cup(m);
        gradient(&m.join("textures/clutter/cuppanichook.png"));
    });
    let key = "textures/clutter/cuppanichook.dds";
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    // A clean export copies it; then its source changes and the PBR encode fails, leaving a stale PBR file and record.
    also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]))
        .0
        .unwrap();
    assert!(record(&van, key).raw.get("copied_from").is_some());
    png(
        &m.join("textures/clutter/cuppanichook.png"),
        16,
        16,
        [250, 10, 10, 255],
    );
    std::env::set_var("SDC_TEST_PANIC_ON", "cuppanichook.png");
    let _hook = HookVar("SDC_TEST_PANIC_ON");
    let sink = Arc::new(ClearHookOnPbrDone(VecSink::default()));
    let s = also_with(
        request(&m, &loc),
        &spec(&loc, &[AlsoTarget::Vanilla]),
        sink,
        &CancelToken::default(),
    )
    .unwrap();
    assert_eq!(phase(&s, Phase::Pbr).failed, 1, "{s:#?}");
    assert!(pbr.join(key).exists(), "the stale PBR file stays");
    let r = record(&van, key);
    assert!(r.raw.get("copied_from").is_none(), "encoded, not copied");
    assert_ne!(
        std::fs::read(pbr.join(key)).unwrap(),
        std::fs::read(van.join(key)).unwrap()
    );
    assert_eq!(phase(&s, Phase::Vanilla).converted, 1, "{s:#?}");
    assert_eq!(s.copied, 0, "cup and cup_n are up to date");
}

#[test]
fn the_cm_summary_counts_only_derived_items() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
        std::fs::write(m.join("textures/clutter/broken.png"), b"not a png").unwrap();
    });
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    assert_eq!(phase(&s, Phase::Pbr).failed, 1, "{s:#?}");
    assert_eq!(phase(&s, Phase::Vanilla).failed, 1, "{s:#?}");
    assert_eq!(phase(&s, Phase::Cm).failed, 0, "{s:#?}");
    assert_eq!(s.combined().failed, 2);
    assert_eq!(s.exit_code(), 1);
}

#[test]
fn three_folders_side_by_side_with_their_own_manifests() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    assert_eq!(s.exit_code(), 0, "{s:#?}");
    for f in ["Mod PBR", "Mod Vanilla", "Mod CM"] {
        assert!(loc.join(f).join("_sdc/manifest.jsonl").exists(), "{f}");
    }
    assert_eq!(
        dds_files(&loc.join("Mod Vanilla")),
        set(&[
            "textures/arm/steel.dds",
            "textures/arm/steel_n.dds",
            "textures/clutter/cup.dds",
            "textures/clutter/cup_n.dds"
        ])
    );
    assert_eq!(
        dds_files(&loc.join("Mod CM")),
        set(&["textures/arm/steel_m.dds"])
    );
}

#[test]
fn plain_sets_are_copied_and_their_bytes_match_the_pbr_folder() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    assert_eq!(s.copied, 2, "{s:#?}");
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    for f in ["textures/clutter/cup.dds", "textures/clutter/cup_n.dds"] {
        assert_eq!(
            std::fs::read(pbr.join(f)).unwrap(),
            std::fs::read(van.join(f)).unwrap()
        );
        let (twin, copy) = (record(&pbr, f), record(&van, f));
        assert_eq!(
            copy.raw["copied_from"],
            serde_json::to_value(twin.output_stamp).unwrap()
        );
        assert_eq!(
            copy.output_stamp,
            engine::policy::SourceStamp::of(&van.join(f))
        );
        assert_eq!(copy.source_sha256, twin.source_sha256);
    }
}

/// Note RM1: a PBR file from 3.6 whose size Direct3D 11 refuses is encoded into the Vanilla folder, not copied. A copy that
/// is there already stays as the PBR file does.
#[test]
fn a_pbr_file_direct3d_refuses_is_not_copied() {
    let (_d, m, loc) = project(|m| {
        let at = m.join("textures/clutter/cup_n.png");
        png(&at, 30, 30, [128, 128, 255, 255]);
    });
    let mut req = request(&m, &loc);
    req.on_existing = OnExisting::IfChanged;
    req.overrides.push(parse_set("mips.levels=none").unwrap());
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let key = "textures/clutter/cup_n.dds";
    let folders = ["Mod PBR", "Mod Vanilla"].map(|f| loc.join(f));
    assert_eq!(also(req.clone(), &sp).0.unwrap().copied, 1);
    let mut twin = serde_json::Value::Null;
    for folder in &folders {
        let path = folder.join(key);
        let mut bytes = std::fs::read(&path).unwrap();
        for at in [12, 16] {
            assert_eq!(bytes[at..at + 4], 32u32.to_le_bytes(), "premise");
            bytes[at..at + 4].copy_from_slice(&30u32.to_le_bytes());
        }
        std::fs::write(&path, &bytes).unwrap();
        let mut old = record(folder, key).raw;
        old["engine_version"] = "3.6.0".into();
        old["output_sha256"] = engine::publish::sha256_hex(&bytes).into();
        let stamp = engine::policy::SourceStamp::of(&path);
        old["output_stamp"] = serde_json::to_value(stamp).unwrap();
        if !twin.is_null() {
            old["copied_from"] = twin.clone();
        }
        twin = old["output_stamp"].clone();
        std::fs::write(folder.join("_sdc/manifest.jsonl"), format!("{old}\n")).unwrap();
    }
    let s = also(req.clone(), &sp).0.unwrap();
    assert_eq!((s.copied, s.combined().converted), (0, 0), "{s:#?}");
    assert_eq!(s.combined().up_to_date, 2, "{s:#?}");

    let van = folders[1].join(key);
    let manifest = folders[1].join("_sdc/manifest.jsonl");
    let records = std::fs::read(&manifest).unwrap();
    let encoded = |s: AlsoSummary| {
        assert_eq!(s.exit_code(), 0, "{s:#?}");
        let dds = engine::dds::read_dds(&std::fs::read(&van).unwrap()).unwrap();
        assert_eq!((dds.width, dds.height), (32, 32));
        assert!(record(&folders[1], key).raw["copied_from"].is_null());
    };
    std::fs::remove_file(&van).unwrap();
    encoded(also(req.clone(), &sp).0.unwrap());

    // The same with the PBR file held by another program while the copies are chosen: its size is unknown then.
    #[cfg(windows)]
    {
        std::fs::remove_file(&van).unwrap();
        std::fs::write(&manifest, records).unwrap();
        let sink = Arc::new(LockOnPbrDone {
            path: folders[0].join(key),
            held: Default::default(),
            sink: VecSink::default(),
        });
        let holder = sink.clone();
        let _hook = engine::publish::on_before_copies(&folders[1], move || {
            holder.held.lock().unwrap().take().expect("premise: held");
        });
        encoded(also_with(req, &sp, sink, &CancelToken::default()).unwrap());
    }
}

/// Note LG: all three phases follow the request's `validate`, except that the CM phase's complex `_m` is always
/// validated; a copied Vanilla output carries its PBR twin's `validation`, `skipped` included.
#[test]
fn the_also_phases_follow_the_requests_validate() {
    for validate in [true, false] {
        let (_d, m, loc) = project(|m| {
            steel(m);
            cup(m);
        });
        let mut r = request(&m, &loc);
        r.overrides.clear(); // the Vanilla phase encodes the perceptual diffuse (Note FM43)
        r.validate = validate;
        let (s, ev) = also(r, &spec(&loc, BOTH));
        s.unwrap();
        let (pbr, van, cm) = (
            loc.join("Mod PBR"),
            loc.join("Mod Vanilla"),
            loc.join("Mod CM"),
        );
        let done: Vec<(String, bool)> = ev
            .iter()
            .filter_map(|e| match &e.kind {
                EventKind::FileDone {
                    output, validation, ..
                } => Some((output.replace('\\', "/"), validation.skipped)),
                _ => None,
            })
            .collect();
        for folder in ["Mod PBR", "Mod Vanilla", "Mod CM"] {
            assert!(
                done.iter().any(|(o, _)| o.contains(&format!("{folder}/"))),
                "validate={validate}: no FileDone under {folder}: {done:?}"
            );
        }
        if validate {
            assert!(
                done.iter().all(|(_, skipped)| !skipped),
                "validate=true: {done:?}"
            );
        } else {
            assert_eq!(
                record(&pbr, "textures/pbr/arm/steel.dds").raw["validation"]["skipped"],
                true
            );
            assert!(
                record(&cm, "textures/arm/steel_m.dds").raw["validation"]
                    .get("skipped")
                    .is_none(),
                "complex_material is always validated"
            );
            // The Vanilla phase's own encode follows the switch too (Note FM43: the perceptual diffuse is encoded).
            let enc = record(&van, "textures/clutter/cup.dds");
            assert!(enc.raw["copied_from"].is_null(), "encoded, not copied");
            assert_eq!(enc.raw["validation"]["skipped"], true);
        }
        let copy = record(&van, "textures/clutter/cup_n.dds");
        assert!(
            !copy.raw["copied_from"].is_null(),
            "validate={validate}: a copy"
        );
        assert_eq!(
            copy.raw["validation"],
            record(&pbr, "textures/clutter/cup_n.dds").raw["validation"],
            "validate={validate}"
        );
    }
}

/// Note PU: an Advanced Skin set whose `_rfaos` bakes and a complex set whose `_m` is switched on: a second Also export
/// writes and copies nothing in any folder. A plain `_n` that is baked equals its Vanilla twin, so that file is a copy.
#[test]
fn a_second_also_export_of_baking_sets_writes_nothing() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        let bumpy = |path: &Path| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            image::ImageBuffer::from_fn(16, 16, |x, _| {
                image::Rgba([if x % 2 == 0 { 242u8 } else { 13 }, 128, 183, 255])
            })
            .save(path)
            .unwrap();
        };
        let skin = m.join("textures/actors/skin");
        gradient(&skin.join("body.png"));
        bumpy(&skin.join("body_n.png"));
        png(&skin.join("body_opacity.png"), 32, 32, [79, 18, 85, 255]);
        png(&skin.join("body_rfaos.png"), 16, 16, [90, 30, 200, 255]);
        let wall = m.join("textures/clutter");
        gradient(&wall.join("wall.png"));
        bumpy(&wall.join("wall_n.png"));
        png(&wall.join("wall_opacity.png"), 32, 32, [84, 32, 60, 255]);
        png(&wall.join("wall_m.png"), 16, 16, [64, 204, 90, 255]);
    });
    let mut req = request(&m, &loc);
    req.on_existing = OnExisting::IfChanged;
    for s in [
        "file:**/body_n.png.subtype=normal",
        "file:**/body_opacity.png.helper.fills=[\"n.a\"]",
        "file:**/wall_opacity.png.helper.fills=[\"n.a\"]",
        "file:**/wall_m.png.subtype=complex_material",
        "file:**/wall_m.png.mips.variance_bake=true",
    ] {
        req.overrides.push(parse_set(s).unwrap());
    }
    let sp = spec(&loc, BOTH);
    let run = || {
        let s = also(req.clone(), &sp).0.unwrap();
        let written = [Phase::Pbr, Phase::Vanilla, Phase::Cm].map(|p| {
            let b = phase(&s, p);
            assert_eq!((b.failed, b.validation_failed), (0, 0), "{p:?}: {b:?}");
            b.converted
        });
        (s.copied, written)
    };
    let first = run();
    assert!(first.1.iter().all(|&n| n > 0), "{first:?}");
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    for (folder, key) in [
        (&pbr, "textures/actors/skin/body_rfaos.dds"),
        (&pbr, "textures/clutter/wall_m.dds"),
        (&van, "textures/clutter/wall_m.dds"),
    ] {
        let r = record(folder, key);
        assert!(r.sources.iter().any(|s| s.bake.is_some()), "{key} bakes");
        assert!(
            r.sources
                .iter()
                .any(|s| s.bake.is_some() && s.path.ends_with("_opacity.png")),
            "{key} needs its normal's helper"
        );
    }
    let n = record(&van, "textures/actors/skin/body_n.dds");
    assert!(!n.raw["copied_from"].is_null(), "the _n is a copy");
    // A copied record would carry its twin's bake source, so only these two show that Vanilla baked its own.
    let m = record(&van, "textures/clutter/wall_m.dds");
    assert!(m.raw["copied_from"].is_null(), "the _m is encoded");
    assert_eq!(m.raw["profile"]["target"], "vanilla");
    assert_eq!(run(), (0, [0; 3]), "the second export");
}

/// Note RE: a derived output is held to all its sources until it is written: the roughness map its CM `_m` is made from
/// is saved again while the `_m` is compressed.
#[test]
fn a_source_changed_while_a_derived_file_is_encoded_fails() {
    const M: &str = "Mod CM/textures/arm/arm_m.dds";
    struct Sink(std::path::PathBuf, VecSink);
    impl EventSink for Sink {
        fn emit(&self, event: &EngineEvent) {
            let mip = matches!(
                &event.kind,
                EventKind::Progress {
                    stage: Stage::Compress,
                    done: 1,
                    ..
                }
            );
            if mip && event.job.as_deref() == Some(M) {
                png(&self.0, 16, 16, [10; 4]);
                // Dated later whatever the clock's step is.
                let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
                let file = std::fs::File::options().append(true).open(&self.0);
                file.unwrap().set_modified(later).unwrap();
            }
            self.1.emit(event);
        }
    }
    let rough = "textures/pbr/arm/arm_roughness.png";
    let (_d, m, loc) = project(|m| {
        gradient(&m.join("textures/pbr/arm/arm.png"));
        png(
            &m.join("textures/pbr/arm/arm_n.png"),
            16,
            16,
            [128, 128, 255, 255],
        );
        png(&m.join(rough), 16, 16, [90; 4]);
        png(
            &m.join("textures/pbr/arm/arm_metallic.png"),
            16,
            16,
            [200; 4],
        );
    });
    let sink = Arc::new(Sink(m.join(rough), VecSink::default()));
    let s = also_with(
        request(&m, &loc),
        &spec(&loc, BOTH),
        sink.clone(),
        &CancelToken::default(),
    );
    let ev = sink.1.take();
    assert_eq!(s.unwrap().combined().failed, 1, "{ev:#?}");
    let failed = ev.iter().find_map(|e| match &e.kind {
        EventKind::FileFailed { error, .. } => Some((e.job.as_deref(), error.as_str())),
        _ => None,
    });
    let (job, error) = failed.unwrap();
    assert_eq!(job, Some(M));
    assert!(error.contains("source changed since planning"), "{error}");
    let cm = loc.join("Mod CM");
    assert!(!cm.join("textures/arm/arm_m.dds").exists());
    let records = engine::manifest::Manifest::at(&cm).read().unwrap();
    assert!(!records.contains_key("textures/arm/arm_m.dds"));
}

/// Note RE: renamed sets are copied in each of the three folders: a packed `_rmaos` that bakes and the derived Vanilla
/// and CM files from their own old files, and a plain set's Vanilla files from their PBR twins, as always (Note PC5).
#[test]
fn a_renamed_set_is_copied_in_every_folder() {
    let bumpy = |path: &Path| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(16, 16, |x, _| {
            image::Rgba([if x % 2 == 0 { 242u8 } else { 13 }, 128, 183, 255])
        })
        .save(path)
        .unwrap();
    };
    let (_d, m, loc) = project(|m| {
        let arm = m.join("textures/pbr/arm");
        gradient(&arm.join("bake_1001.png"));
        bumpy(&arm.join("bake_1001_n.png"));
        png(&arm.join("bake_1001_roughness.png"), 16, 16, [90; 4]);
        png(&arm.join("bake_1001_metallic.png"), 16, 16, [200; 4]);
        png(&arm.join("bake_1001_ao.png"), 16, 16, [250; 4]);
        cup(m);
    });
    let sp = spec(&loc, BOTH);
    let export = || {
        let (s, ev) = also(request(&m, &loc), &sp);
        let s = s.unwrap();
        assert_eq!(s.exit_code(), 0, "{s:#?}");
        (s, ev)
    };
    let (first, _) = export();
    let made = first.combined().converted;
    let names = |set: &str, cup: &str| {
        let own = |f: &str| f.contains(set) || f.contains(cup);
        ["Mod PBR", "Mod Vanilla", "Mod CM"].map(|f| {
            let root = loc.join(f);
            let files = dds_files(&root).into_iter().filter(|f| own(f));
            files
                .map(|f| (std::fs::read(root.join(&f)).unwrap(), f))
                .collect::<Vec<_>>()
        })
    };
    let old = names("/bake_1001", "/cup");
    for (folder, from, to) in [
        ("textures/pbr/arm", "bake_1001", "head"),
        ("textures/clutter", "cup", "mug"),
    ] {
        for e in std::fs::read_dir(m.join(folder)).unwrap() {
            let p = e.unwrap().path();
            let name = p
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .replacen(from, to, 1);
            std::fs::rename(&p, p.with_file_name(name)).unwrap();
        }
    }
    let (s, ev) = export();
    let encoded = keys_of(&ev, |k| {
        matches!(
            k,
            EventKind::Progress {
                stage: Stage::Compress,
                ..
            }
        )
    });
    assert_eq!(encoded, Vec::<String>::new());
    let all = s.combined();
    assert_eq!(
        (all.converted, all.copied, s.copied),
        (made, made, first.copied)
    );
    let new = names("/head", "/mug");
    for (old, new) in old.iter().zip(&new) {
        let bytes =
            |v: &[(Vec<u8>, String)]| v.iter().map(|f| f.0.clone()).collect::<BTreeSet<_>>();
        assert_eq!(old.len(), new.len());
        assert!(bytes(old) == bytes(new));
    }
    let (pbr, van, cm) = (&new[0], &new[1], &new[2]);
    for (files, f) in [
        (pbr, "textures/pbr/arm/head_rmaos.dds"),
        (van, "textures/arm/head.dds"),
        (cm, "textures/arm/head_m.dds"),
        (van, "textures/clutter/mug_n.dds"),
    ] {
        assert!(files.iter().any(|(_, n)| n == f), "{f}");
    }
    let rmaos = record(&loc.join("Mod PBR"), "textures/pbr/arm/head_rmaos.dds");
    assert!(rmaos.sources.iter().any(|s| s.bake.is_some()));
    let van = loc.join("Mod Vanilla");
    assert!(record(&van, "textures/arm/head.dds").copied_from.is_none());
    let twin = record(&loc.join("Mod PBR"), "textures/clutter/mug_n.dds");
    let copy = record(&van, "textures/clutter/mug_n.dds");
    assert_eq!(copy.copied_from, twin.output_stamp, "it follows its twin");
    let (s, _) = export();
    assert_eq!((s.combined().converted, s.copied), (0, 0));
}

/// Note FM43: the vanilla presets encode a diffuse perceptually and cs-quality does not, so the Vanilla phase encodes
/// the diffuse itself instead of copying the PBR output. The normal map has the same profile in both and is copied.
#[test]
fn a_perceptual_vanilla_diffuse_is_encoded_not_copied() {
    let (_d, m, loc) = project(cup);
    let mut r = request(&m, &loc);
    r.overrides.clear(); // the cs phase keeps its preset default (perceptual off for a diffuse)
    let s = also(r, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
    assert_eq!(s.exit_code(), 0, "{s:#?}");
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let diffuse = "textures/clutter/cup.dds";
    assert!(record(&van, diffuse).raw.get("copied_from").is_none());
    assert_ne!(
        std::fs::read(pbr.join(diffuse)).unwrap(),
        std::fs::read(van.join(diffuse)).unwrap(),
        "the perceptual encode differs from the plain one on a gradient"
    );
    assert!(record(&van, "textures/clutter/cup_n.dds")
        .raw
        .get("copied_from")
        .is_some());
    assert_eq!(s.copied, 1, "{s:#?}");
}

#[test]
fn a_set_whose_vanilla_plan_differs_is_encoded_not_copied() {
    let (_d, m, loc) = project(plate);
    let s = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]))
        .0
        .unwrap();
    assert_eq!(s.exit_code(), 0, "{s:#?}");
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    assert!(pbr.join("textures/clutter/plate_p.dds").exists());
    let m_rec = record(&van, "textures/clutter/plate_m.dds");
    assert!(
        m_rec.raw.get("copied_from").is_none(),
        "the complex _m is encoded"
    );
    assert!(record(&van, "textures/clutter/plate.dds")
        .raw
        .get("copied_from")
        .is_some());
    assert!(!van.join("textures/clutter/plate_p.dds").exists());
    assert_eq!(s.copied, 1);
}

#[test]
fn a_second_export_is_all_up_to_date() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    let (s, ev) = also(request(&m, &loc), &spec(&loc, BOTH));
    let s = s.unwrap();
    for (p, b) in &s.phases {
        assert_eq!(b.converted, 0, "{p:?}: {b:#?}");
    }
    assert_eq!(s.copied, 0);
    assert_eq!(s.exit_code(), 0);
    let up = keys_of(&ev, |k| {
        matches!(
            k,
            EventKind::FileSkipped {
                kind: SkipKind::UpToDate,
                ..
            }
        )
    });
    assert!(
        up.contains(&"Mod Vanilla/textures/clutter/cup.dds".to_string()),
        "{up:?}"
    );
}

#[test]
fn a_1x_twin_without_encode_version_is_re_encoded_and_the_copy_records_the_current_version() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    also(request(&m, &loc), &sp).0.unwrap();
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let f = "textures/clutter/cup.dds";
    // Make the PBR record look like a 1.x one: engine 1.0.0 and no encode_version.
    let mut raw = record(&pbr, f).raw;
    raw.as_object_mut().unwrap().remove("encode_version");
    raw["engine_version"] = "1.0.0".into();
    let rec: ManifestRecord = serde_json::from_value(raw).unwrap();
    assert_eq!(rec.encode_version, None);
    Manifest::at(&pbr).append(&rec).unwrap();
    std::fs::remove_file(van.join(f)).unwrap();
    let (s, ev) = also(request(&m, &loc), &sp);
    let s = s.unwrap();
    let failed = keys_of(&ev, |k| matches!(k, EventKind::FileFailed { .. }));
    assert!(failed.is_empty(), "{failed:?} {s:#?}");
    // The 1.x record is a stale baseline, so the PBR twin is re-encoded (and no OUT-UNKNOWN-EXISTING).
    assert_eq!(phase(&s, Phase::Pbr).converted, 1, "{s:#?}");
    assert!(van.join(f).exists(), "the deleted Vanilla file is restored");
    let copy = record(&van, f);
    assert!(copy.raw.get("copied_from").is_some());
    let r: ManifestRecord = serde_json::from_value(copy.raw.clone()).unwrap();
    assert_eq!(
        copy.raw["encode_version"],
        engine::manifest::encode_version(r.profile.subtype)
    );
}

const CUP: &str = "textures/clutter/cup.dds";

/// Both folders hold `build`'s outputs after one export, then the two records of each of `keys` are aged.
fn an_aged_export(
    build: impl Fn(&Path),
    keys: &[&str],
) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let (d, m, loc) = project(build);
    also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]))
        .0
        .unwrap();
    for key in keys {
        age(&loc.join("Mod PBR"), key);
        age(&loc.join("Mod Vanilla"), key);
    }
    (d, m, loc)
}

fn an_export_with_aged_cup_records() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf)
{
    an_aged_export(cup, &[CUP])
}

/// An uncompressed 24-bit 16x16 TGA, so one byte of it can change while its size and mtime stay (`edit_in_place`).
fn raw_tga(path: &Path) {
    let mut b = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0, 16, 0, 24, 0x20];
    for y in 0..16u8 {
        for x in 0..16u8 {
            b.extend([(x + y) * 8, y * 16, x * 16]);
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b).unwrap();
}

const CUP_TGA: &str = "textures/clutter/cup.tga";

/// `cup` with a TGA diffuse, beside a second diffuse `bowl`, which plans before it.
fn tga_cup_and_bowl(m: &Path) {
    cup(m);
    std::fs::remove_file(m.join("textures/clutter/cup.png")).unwrap();
    raw_tga(&m.join(CUP_TGA));
    gradient(&m.join("textures/clutter/bowl.png"));
}

const BOWL: &str = "textures/clutter/bowl.dds";

/// Runs `f` after the Vanilla phase judged the twins and before it classifies its outputs: `cup_n`'s Vanilla file is
/// gone, so `cup_n` is copied in between.
fn before_the_vanilla_run(
    loc: &Path,
    f: impl Fn() + Send + Sync + 'static,
) -> engine::publish::Hook {
    let copy = loc.join("Mod Vanilla").join(CUP_N);
    std::fs::remove_file(&copy).unwrap();
    engine::publish::on_before_copy_read(&copy, f)
}

/// Flips the last byte of `p`; its mtime moves. Returns the bytes now there.
fn edit(p: &Path) -> Vec<u8> {
    let bytes = edit_in_place(p);
    let later =
        std::fs::metadata(p).unwrap().modified().unwrap() + std::time::Duration::from_secs(5);
    let f = std::fs::File::options().write(true).open(p).unwrap();
    f.set_modified(later).unwrap();
    bytes
}

/// Note NS20: the copy's verdict reads the source when the run classifies, not when the twin was judged. An edit that
/// keeps the source's size and mtime is encoded; one that moves the mtime fails the run's source check, as it does for
/// every output. Catches a kept verdict remembered from before the edit: the old bytes stay and the export succeeds.
#[test]
fn a_source_edited_after_its_twin_was_judged_is_not_kept() {
    for same_stamp in [true, false] {
        let (_d, m, loc) = an_aged_export(tga_cup_and_bowl, &[CUP]);
        let copy = loc.join("Mod Vanilla").join(CUP);
        let before = std::fs::read(&copy).unwrap();
        let source = m.join(CUP_TGA);
        let _hook = before_the_vanilla_run(&loc, move || {
            if same_stamp {
                edit_in_place(&source);
            } else {
                edit(&source);
            }
        });
        let s = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]))
            .0
            .unwrap();
        assert_eq!(phase(&s, Phase::Pbr).kept_older_encode, 1, "{s:#?}");
        let v = phase(&s, Phase::Vanilla);
        assert_eq!(
            (v.kept_older_encode, v.converted, v.failed),
            if same_stamp { (0, 1, 0) } else { (0, 0, 1) },
            "{s:#?}"
        );
        assert_eq!(std::fs::read(&copy).unwrap() != before, same_stamp);
    }
}

/// Runs `f` when the event of job `key` goes out.
struct OnJob<F>(String, F, VecSink);

impl<F: Fn() + Send + Sync> EventSink for OnJob<F> {
    fn emit(&self, ev: &EngineEvent) {
        if ev.job.as_deref() == Some(&self.0) && matches!(ev.kind, EventKind::FileSkipped { .. }) {
            (self.1)();
        }
        self.2.emit(ev);
    }
}

/// Note NS20: a Vanilla file edited after classification gets what any other output gets: a stale one is listed as
/// changed at its write, the edit kept. `bowl`'s skip event goes out between the classification and `cup`'s verdict.
/// Catches a kept verdict that hides the changed file.
#[test]
fn a_vanilla_file_edited_after_classification_is_listed_when_its_source_changed() {
    let (_d, m, loc) = an_aged_export(tga_cup_and_bowl, &[CUP, BOWL]);
    let copy = loc.join("Mod Vanilla").join(CUP);
    let source = m.join(CUP_TGA);
    let _hook = before_the_vanilla_run(&loc, move || {
        edit_in_place(&source);
    });
    let target = copy.clone();
    let before = std::fs::read(&copy).unwrap();
    let sink = Arc::new(OnJob(
        format!("Mod Vanilla/{BOWL}"),
        move || {
            edit(&target);
        },
        VecSink::default(),
    ));
    let s = also_with(
        request(&m, &loc),
        &spec(&loc, &[AlsoTarget::Vanilla]),
        sink,
        &CancelToken::default(),
    )
    .unwrap();
    assert_ne!(
        std::fs::read(&copy).unwrap(),
        before,
        "the edit ran and stays"
    );
    let v = phase(&s, Phase::Vanilla);
    assert_eq!((v.kept_older_encode, v.converted), (1, 0), "bowl: {s:#?}");
    assert_eq!(v.not_written.len(), 1, "{s:#?}");
    assert_eq!(v.not_written[0].path, copy);
    assert_eq!(
        v.not_written[0].reason,
        engine::publish::NotWrittenReason::Changed
    );
}

/// Note NS20: `--overwrite-foreign` rewrites a hand-edited Vanilla file beside a kept twin, also when the edit lands
/// after the twin was judged. Catches a kept verdict that overrides the scope's write.
#[test]
fn overwrite_foreign_rewrites_a_vanilla_file_edited_beside_a_kept_twin() {
    let (_d, m, loc) = an_export_with_aged_cup_records();
    let copy = loc.join("Mod Vanilla").join(CUP);
    let good = std::fs::read(&copy).unwrap();
    let target = copy.clone();
    let _hook = before_the_vanilla_run(&loc, move || {
        edit(&target);
    });
    let mut req = request(&m, &loc);
    req.overwrite = OverwriteScope::Foreign;
    let s = also(req, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
    let v = phase(&s, Phase::Vanilla);
    assert_eq!((v.kept_older_encode, v.converted), (0, 1), "{s:#?}");
    assert_eq!(std::fs::read(&copy).unwrap(), good, "the edit is gone");
}

/// Note NS20: a twin kept for both reasons (older encode, lower target) keeps its copy for both. Catches a rule that
/// takes the twin only without a lower target: the copy is encoded again at the lower effort.
#[test]
fn a_vanilla_copy_of_a_doubly_kept_twin_is_kept() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let at = |effort: &str| {
        let mut r = request(&m, &loc);
        r.overrides
            .push(parse_set(&format!("file:**/cup.png.encoder.effort={effort}")).unwrap());
        also(r, &sp).0.unwrap()
    };
    at("default");
    for f in ["Mod PBR", "Mod Vanilla"] {
        age(&loc.join(f), CUP);
    }
    let s = at("fast");
    for p in [Phase::Pbr, Phase::Vanilla] {
        let b = phase(&s, p);
        assert_eq!(
            (b.converted, b.kept_older_encode, b.kept_lower_target),
            (0, 1, 1),
            "{p:?}: {s:#?}"
        );
    }
}

const SKY: &str = "textures/a/sky_e.dds";

/// Swaps the -X and -Y faces of `sky_e` when the PBR phase ends: two `[inputs]` aliases saved while the CLI runs.
struct SwapFacesOnPbrDone(std::path::PathBuf, VecSink);

impl EventSink for SwapFacesOnPbrDone {
    fn emit(&self, ev: &EngineEvent) {
        if matches!(ev.kind, EventKind::BatchDone { .. }) {
            std::fs::write(
                self.0.join("sdc.toml"),
                "[inputs.\"textures/a/sky_e_negx.png\"]\nas = \"textures/a/sky_e_ny.png\"\n\
                 [inputs.\"textures/a/sky_e_negy.png\"]\nas = \"textures/a/sky_e_nx.png\"\n",
            )
            .unwrap();
        }
        self.1.emit(ev);
    }
}

/// Note NS20: a Vanilla cube with other faces than its twin is another picture, so it is encoded: neither copied from a
/// current twin nor kept with an older one. Its first face, output and profile are the twin's. Catches an identity that
/// leaves out the cube.
#[test]
fn cube_faces_swapped_between_the_phases_are_encoded_in_vanilla() {
    for older in [true, false] {
        let (_d, m, loc) = project(|m| {
            for (k, f) in ["posx", "negx", "posy", "negy", "posz", "negz"]
                .iter()
                .enumerate()
            {
                let p = m.join(format!("textures/a/sky_e_{f}.png"));
                png(&p, 16, 16, [40 * k as u8, 90, 200, 255]);
            }
        });
        let sp = spec(&loc, &[AlsoTarget::Vanilla]);
        let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
        let s = also(request(&m, &loc), &sp).0.unwrap();
        assert_eq!(s.copied, 1, "the fixture is copied: {s:#?}");
        if older {
            age(&pbr, SKY);
            age(&van, SKY);
        } else {
            std::fs::remove_file(van.join(SKY)).unwrap();
        }
        let sink = Arc::new(SwapFacesOnPbrDone(m.clone(), VecSink::default()));
        let s = also_with(request(&m, &loc), &sp, sink, &CancelToken::default()).unwrap();
        let v = phase(&s, Phase::Vanilla);
        assert_eq!(
            (s.copied, v.kept_older_encode, v.converted),
            (0, 0, 1),
            "older {older}: {s:#?}"
        );
        assert_ne!(
            std::fs::read(van.join(SKY)).unwrap(),
            std::fs::read(pbr.join(SKY)).unwrap(),
            "older {older}"
        );
    }
}

/// Note NS20: a PBR file replaced after its record was checked is not copied: the job fails, and nothing is written or
/// recorded in the Vanilla folder. Catches a copy that publishes whatever the twin's path holds now.
#[test]
fn a_twin_replaced_before_the_copy_reads_it_is_not_copied() {
    let (_d, m, loc) = project(cup);
    let (twin, copy) = (
        loc.join("Mod PBR").join(CUP),
        loc.join("Mod Vanilla").join(CUP),
    );
    let _hook = engine::publish::on_before_copy_read(&copy, move || {
        std::fs::write(&twin, b"another program's file").unwrap();
    });
    let (s, ev) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]));
    let s = s.unwrap();
    let key = format!("Mod Vanilla/{CUP}");
    let errors: Vec<_> = ev
        .iter()
        .filter(|e| e.job.as_deref() == Some(&key))
        .filter_map(|e| match &e.kind {
            EventKind::FileFailed { error, .. } => Some(error.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(errors.len(), 1, "{s:#?}");
    assert!(
        errors[0].ends_with("the PBR file changed since it was checked; export again"),
        "{errors:?}"
    );
    assert_eq!(
        (s.copied, phase(&s, Phase::Vanilla).failed),
        (1, 1),
        "cup_n only"
    );
    assert!(!copy.exists());
    let records = Manifest::at(&loc.join("Mod Vanilla")).read().unwrap();
    assert!(records.values().all(|r| r.output != CUP));
}

/// Note NS20: a Vanilla output with its own encode's record is judged as its own job even when its bytes equal the kept
/// twin's. Catches the twin's job taken by the equal hash alone: the profiles differ, so every run encodes it again.
#[test]
fn a_vanilla_output_encoded_beside_a_kept_twin_stays_current() {
    let (_d, m, loc) = an_export_with_aged_cup_records();
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    std::fs::remove_file(van.join(CUP)).unwrap();
    let s = also(request(&m, &loc), &sp).0.unwrap();
    assert_eq!(phase(&s, Phase::Vanilla).converted, 1, "{s:#?}");
    let own = record(&van, CUP);
    assert!(own.copied_from.is_none());
    assert_eq!(own.output_sha256, record(&pbr, CUP).output_sha256);
    let s = also(request(&m, &loc), &sp).0.unwrap();
    assert_eq!(phase(&s, Phase::Pbr).kept_older_encode, 1, "{s:#?}");
    let v = phase(&s, Phase::Vanilla);
    assert_eq!((v.converted, v.kept_older_encode), (0, 0), "{s:#?}");
}

/// Note PB3: a Vanilla file that an export of its own wrote, and that its own record still calls up to date or kept, is
/// not replaced by the PBR twin: encoded at a higher effort, at the same one, or by an older encode version without
/// `--ev`. Catches the twin copied over every file whose record is no copy.
#[test]
fn a_current_independent_vanilla_encode_is_not_replaced_by_the_twin() {
    for (own, now, aged) in [
        ("max", "ultrafast", false),
        ("ultrafast", "ultrafast", false),
        ("ultrafast", "ultrafast", true),
    ] {
        let (_d, m, loc) = project(cup);
        let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
        export_vanilla_alone(&m, &loc, own);
        if aged {
            age(&van, CUP);
        }
        let state = || (std::fs::read(van.join(CUP)).unwrap(), record(&van, CUP).raw);
        let before = state();
        let (s, ev) = also(
            at_effort(request(&m, &loc), now),
            &spec(&loc, &[AlsoTarget::Vanilla]),
        );
        let s = s.unwrap();
        let case = format!("{own} {now} {aged}: {s:#?}");
        assert_eq!(phase(&s, Phase::Pbr).converted, 2, "{case}");
        if own != now {
            assert!(
                std::fs::read(pbr.join(CUP)).unwrap() != before.0,
                "the fixture's efforts write different bytes"
            );
        }
        assert!(state() == before, "{case}");
        assert_eq!(s.copied, 0, "{case}");
        let v = phase(&s, Phase::Vanilla);
        assert_eq!((v.converted, v.failed, v.skipped), (0, 0, 0), "{case}");
        assert_eq!(
            (v.kept_lower_target, v.kept_older_encode),
            (u32::from(own != now), u32::from(aged)),
            "{case}"
        );
        // Both files end as up to date in the run, `cup` with the reason it is kept.
        assert_eq!(v.up_to_date, 2, "{case}");
        let ended = |key: &str| -> Vec<&str> {
            let key = format!("Mod Vanilla/{key}");
            ev.iter()
                .filter(|e| e.job.as_deref() == Some(&key))
                .filter_map(|e| match &e.kind {
                    EventKind::FileSkipped {
                        kind: SkipKind::UpToDate,
                        reason,
                        ..
                    } => Some(reason.as_str()),
                    _ => None,
                })
                .collect()
        };
        let why = match (own != now, aged) {
            (true, _) => "kept: encoded at a higher quality target",
            (_, true) => "kept: written by an older encode version (--ev re-encodes it)",
            _ => "up to date",
        };
        assert_eq!(ended(CUP), [why], "{case}");
        assert_eq!(ended(CUP_N), ["up to date"], "{case}");
    }
}

/// An Also export at a low effort over a Vanilla folder with an independent max encode, whose manifest is away when the
/// export chooses its copies and back when the copies start. `as_folder`: a folder stands in its place, so it cannot be
/// read; otherwise it is missing. Asserts that `cup` was not replaced.
fn also_with_the_manifest_away(
    as_folder: bool,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    AlsoSummary,
    Vec<EngineEvent>,
) {
    let (d, m, loc) = project(cup);
    let van = loc.join("Mod Vanilla");
    export_vanilla_alone(&m, &loc, "max");
    let before = std::fs::read(van.join(CUP)).unwrap();
    let manifest = Manifest::at(&van).path().to_path_buf();
    let aside = loc.join("manifest.aside");
    std::fs::rename(&manifest, &aside).unwrap();
    if as_folder {
        std::fs::create_dir(&manifest).unwrap();
    }
    let _hook = engine::publish::on_before_copies(&van, move || {
        if as_folder {
            std::fs::remove_dir(&manifest).unwrap();
        }
        std::fs::rename(&aside, &manifest).unwrap();
    });
    let (s, ev) = also(
        at_effort(request(&m, &loc), "ultrafast"),
        &spec(&loc, &[AlsoTarget::Vanilla]),
    );
    let s = s.unwrap();
    assert!(
        std::fs::read(van.join(CUP)).unwrap() == before,
        "the independent file was replaced: {s:#?}"
    );
    (d, van, s, ev)
}

/// Note PB3: a Vanilla manifest that cannot be read fails the phase, as it fails a run. Catches it read as empty, which
/// makes a copy of every job, read again for the copies, whose record then lets them replace the file, and a failure
/// that loses the finished PBR phase.
#[test]
fn an_unreadable_vanilla_manifest_fails_the_phase() {
    let (_d, van, s, ev) = also_with_the_manifest_away(true);
    let (failed, text, _) = s.error.as_ref().expect("the phase fails");
    assert_eq!(*failed, Phase::Vanilla);
    assert!(text.contains("manifest.jsonl"), "{text}");
    assert_eq!(s.exit_code(), 3);
    assert_eq!(s.copied, 0, "{s:#?}");
    assert_eq!(s.phases.len(), 1, "{s:#?}");
    assert_eq!(phase(&s, Phase::Pbr).converted, 2, "{s:#?}");
    let pbr = van.with_file_name("Mod PBR");
    for key in [CUP, CUP_N] {
        let written = engine::publish::sha256_hex(&std::fs::read(pbr.join(key)).unwrap());
        assert_eq!(record(&pbr, key).raw["output_sha256"], written, "{key}");
    }
    let told: Vec<_> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == engine::codes::Code::AlsoPhaseFailed => {
                Some(w.message.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("Vanilla") && told[0].contains("manifest.jsonl"),
        "{told:?}"
    );
}

/// Note PB3: records that another window writes after the copies are chosen do not vouch for its files: `cup` is kept and
/// listed as a file this export has no record of. (`cup_n` holds the twin's bytes already, so it is adopted, Note LY.)
/// Catches a second reading of the manifest for the copies.
#[test]
fn a_record_that_appears_before_the_copies_does_not_let_them_replace_its_file() {
    let (_d, van, s, _) = also_with_the_manifest_away(false);
    assert!(s.error.is_none(), "{s:#?}");
    let kept: Vec<_> = phase(&s, Phase::Vanilla)
        .not_written
        .iter()
        .map(|n| (n.path.clone(), n.reason.to_string()))
        .collect();
    let why = engine::publish::NotWrittenReason::Unrecorded.to_string();
    assert_eq!(kept, [(van.join(CUP), why)]);
    assert!(record(&van, CUP).copied_from.is_none());
}

/// Note PB3: an independent Vanilla file whose own verdict is stale is copied over as before. Catches every independent
/// record kept without its verdict: the run then encodes the job, and the record is no copy.
#[test]
fn an_independent_vanilla_encode_that_is_not_current_is_copied_over() {
    for case in ["source", "date", "effort", "ev"] {
        let (_d, m, loc) = project(cup);
        let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
        export_vanilla_alone(&m, &loc, "ultrafast");
        let mut req = at_effort(
            request(&m, &loc),
            if case == "effort" { "max" } else { "ultrafast" },
        );
        match case {
            "source" => png(
                &m.join("textures/clutter/cup.png"),
                16,
                16,
                [250, 10, 10, 255],
            ),
            "date" => {
                let f = std::fs::File::options()
                    .write(true)
                    .open(van.join(CUP))
                    .unwrap();
                let was = f.metadata().unwrap().modified().unwrap();
                f.set_modified(was + std::time::Duration::from_secs(5))
                    .unwrap();
            }
            "ev" => {
                age(&van, CUP);
                req.ev = engine::ev_scope::EvScope::All;
            }
            _ => {}
        }
        let s = also(req, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
        assert!(record(&van, CUP).copied_from.is_some(), "{case}: {s:#?}");
        assert!(
            std::fs::read(van.join(CUP)).unwrap() == std::fs::read(pbr.join(CUP)).unwrap(),
            "{case}"
        );
    }
}

/// Note PB3: only `if-changed` keeps an independent Vanilla file. Catches the verdict asked under every mode.
#[test]
fn re_encode_everything_still_copies_over_it() {
    for mode in [OnExisting::Reencode, OnExisting::Overwrite] {
        let (_d, m, loc) = project(cup);
        export_vanilla_alone(&m, &loc, "max");
        let mut req = at_effort(request(&m, &loc), "ultrafast");
        req.on_existing = mode;
        let s = also(req, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
        assert_eq!(s.copied, 2, "{mode:?}: {s:#?}");
        let copy = record(&loc.join("Mod Vanilla"), CUP);
        assert!(copy.copied_from.is_some(), "{mode:?}");
    }
}

/// Note PB3: a deleted file has nothing to keep, whatever its record says. Catches a verdict without the output's stamp.
#[test]
fn a_missing_independent_file_is_copied_again() {
    let (_d, m, loc) = project(cup);
    let van = loc.join("Mod Vanilla");
    export_vanilla_alone(&m, &loc, "ultrafast");
    std::fs::remove_file(van.join(CUP)).unwrap();
    let s = also(
        at_effort(request(&m, &loc), "ultrafast"),
        &spec(&loc, &[AlsoTarget::Vanilla]),
    )
    .0
    .unwrap();
    assert!(van.join(CUP).exists());
    assert!(record(&van, CUP).copied_from.is_some(), "{s:#?}");
}

const MUG: &str = "textures/clutter/mug.dds";

/// `mug`, whose alpha an assigned opacity checker fills. Half of the checker is 0 and half 255, so inverting it changes
/// the alpha and nothing the plan measures.
fn mug(m: &Path) {
    let d = m.join("textures/clutter");
    std::fs::create_dir_all(&d).unwrap();
    image::ImageBuffer::from_fn(16, 16, |x, y| {
        image::Rgb([(x * 16) as u8, (y * 16) as u8, 90u8])
    })
    .save(d.join("mug.png"))
    .unwrap();
    image::ImageBuffer::from_fn(16, 16, |x, y| {
        image::Luma([if (x / 4 + y / 4) % 2 == 0 { 255u8 } else { 0 }])
    })
    .save(d.join("mug_opacity.png"))
    .unwrap();
    write_mug_toml(m, false);
}

fn write_mug_toml(m: &Path, invert: bool) {
    std::fs::write(
        m.join("sdc.toml"),
        format!("[files.\"textures/clutter/mug_opacity\"]\nhelper.fills = [\"diffuse.a\"]\nhelper.invert = {invert}\n"),
    )
    .unwrap();
}

/// Inverts `mug`'s helper when the PBR phase ends, as a project file saved while the CLI runs does.
struct InvertOnPbrDone(std::path::PathBuf, VecSink);

impl EventSink for InvertOnPbrDone {
    fn emit(&self, ev: &EngineEvent) {
        if matches!(ev.kind, EventKind::BatchDone { .. }) {
            write_mug_toml(&self.0, true);
        }
        self.1.emit(ev);
    }
}

/// Note NS20: a Vanilla job whose helper fill differs from its twin's is another picture, so it is encoded: neither
/// copied from a current twin nor kept with an older one. Catches an identity that leaves out the fill.
#[test]
fn a_helper_inverted_between_the_phases_is_encoded_in_vanilla() {
    for older in [false, true] {
        let (_d, m, loc) = project(mug);
        let req = || {
            let mut r = request(&m, &loc);
            r.overrides.extend([
                parse_set("file:**/mug.png.subtype=diffuse").unwrap(),
                parse_set("file:**/mug.png.alpha.policy=blend").unwrap(),
            ]);
            r
        };
        let sp = spec(&loc, &[AlsoTarget::Vanilla]);
        let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
        let s = also(req(), &sp).0.unwrap();
        assert_eq!(s.copied, 1, "the fixture is copied: {s:#?}");
        if older {
            age(&pbr, MUG);
            age(&van, MUG);
        } else {
            std::fs::remove_file(van.join(MUG)).unwrap();
        }
        let sink = Arc::new(InvertOnPbrDone(m.clone(), VecSink::default()));
        let s = also_with(req(), &sp, sink, &CancelToken::default()).unwrap();
        let v = phase(&s, Phase::Vanilla);
        assert_eq!(
            (s.copied, v.kept_older_encode, v.converted),
            (0, 0, 1),
            "older {older}: {s:#?}"
        );
        assert_ne!(
            std::fs::read(van.join(MUG)).unwrap(),
            std::fs::read(pbr.join(MUG)).unwrap(),
            "older {older}"
        );
    }
}

/// Note NS20 (JA7): a Vanilla copy of a twin that `if-changed` keeps as an older encode is kept with it, with the same
/// code, instead of being encoded again.
#[test]
fn a_vanilla_copy_of_a_kept_older_twin_is_kept() {
    let (_d, m, loc) = an_export_with_aged_cup_records();
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let stamps = || {
        [pbr.join(CUP), van.join(CUP)].map(|p| {
            (
                std::fs::read(&p).unwrap(),
                std::fs::metadata(&p).unwrap().modified().unwrap(),
            )
        })
    };
    let before = stamps();
    let (s, ev) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]));
    let s = s.unwrap();
    assert!(stamps() == before, "neither file is rewritten");
    let (p, v) = (phase(&s, Phase::Pbr), phase(&s, Phase::Vanilla));
    assert_eq!((p.converted, p.kept_older_encode), (0, 1), "{s:#?}");
    assert_eq!((v.converted, v.kept_older_encode), (0, 1), "{s:#?}");
    assert_eq!(s.copied, 0, "{s:#?}");
    assert_eq!(s.combined().kept_older_encode, 2);
    let kept = keys_of(
        &ev,
        |k| matches!(k, EventKind::FileSkipped { kind: SkipKind::UpToDate, reason, .. } if reason.starts_with("kept: written by an older encode version")),
    );
    // The PBR phase's keys carry no folder prefix.
    for key in [CUP.to_string(), format!("Mod Vanilla/{CUP}")] {
        assert!(kept.contains(&key), "{key}: {kept:?}");
    }
    assert_eq!(s.exit_code(), 0);
}

/// Note NS20: a Vanilla file edited by hand is not the bytes its record names, so the copy is not kept for it: the
/// run lists it as changed. As for every output, an edit that keeps the size and mtime is not seen (FS-T2).
#[test]
fn a_hand_edited_vanilla_copy_of_a_kept_older_twin_is_listed_not_kept() {
    let (_d, m, loc) = an_export_with_aged_cup_records();
    let van = loc.join("Mod Vanilla");
    let edited = edit(&van.join(CUP));
    let s = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]))
        .0
        .unwrap();
    let v = phase(&s, Phase::Vanilla);
    assert_eq!(v.kept_older_encode, 0, "{s:#?}");
    assert_eq!(v.not_written.len(), 1, "{s:#?}");
    assert_eq!(std::fs::read(van.join(CUP)).unwrap(), edited);
}

/// Note NS20: `--ev` re-encodes the older twin, and its Vanilla copy follows it as before.
#[test]
fn an_ev_run_copies_the_re_encoded_twin_as_before() {
    for ev in [
        engine::ev_scope::EvScope::All,
        // Outside the scope: the twin is kept, and the Vanilla job is encoded as before.
        engine::ev_scope::EvScope::matching(vec!["rdo".parse().unwrap()]).unwrap(),
    ] {
        let (_d, m, loc) = an_export_with_aged_cup_records();
        let mut req = request(&m, &loc);
        req.ev = ev.clone();
        let (s, events) = also(req, &spec(&loc, &[AlsoTarget::Vanilla]));
        let s = s.unwrap();
        let (p, v) = (phase(&s, Phase::Pbr), phase(&s, Phase::Vanilla));
        if ev == engine::ev_scope::EvScope::All {
            // The twin is encoded again to the same bytes, so its copy is still the file it was: the copy step says so.
            let copy = format!("Mod Vanilla/{CUP}");
            let reasons: Vec<_> = events
                .iter()
                .filter(|e| e.job.as_deref() == Some(&copy))
                .filter_map(|e| match &e.kind {
                    EventKind::FileSkipped { reason, .. } => Some(reason.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(reasons, ["up to date"], "{s:#?}");
            assert_eq!((p.converted, p.kept_older_encode), (1, 0), "{s:#?}");
            assert_eq!((v.converted, v.kept_older_encode), (0, 0), "{s:#?}");
            let [twin, copy] = ["Mod PBR", "Mod Vanilla"].map(|f| record(&loc.join(f), CUP));
            assert_eq!(
                copy.encode_version, twin.encode_version,
                "the record follows"
            );
        } else {
            assert_eq!((p.kept_older_encode, v.kept_older_encode), (1, 0), "{s:#?}");
            assert_eq!(v.converted, 1, "{s:#?}");
        }
    }
}

/// Both folders hold `cup`'s outputs after one Also export of the returned request.
fn an_exported_cup(
    overrides: &[&str],
) -> (
    tempfile::TempDir,
    BatchRequest,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    an_exported(cup, overrides)
}

/// [`an_exported_cup`] of the project `build` writes.
fn an_exported(
    build: impl Fn(&Path),
    overrides: &[&str],
) -> (
    tempfile::TempDir,
    BatchRequest,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let (d, m, loc) = project(build);
    let mut req = request(&m, &loc);
    req.overrides
        .extend(overrides.iter().map(|s| parse_set(s).unwrap()));
    let s = also(req.clone(), &sp_for(&loc)).0.unwrap();
    assert_eq!(s.copied, 2, "{s:#?}");
    (d, req, loc.join("Mod PBR"), loc.join("Mod Vanilla"))
}

/// Appends `folder`'s record of `key` again after `f` changed it.
fn rerecord(folder: &Path, key: &str, f: impl Fn(&mut ManifestRecord)) {
    let mut rec: ManifestRecord = serde_json::from_value(record(folder, key).raw).unwrap();
    f(&mut rec);
    Manifest::at(folder).append(&rec).unwrap();
}

/// Note PC5: a twin with other bytes at the same size and time is copied again, whatever its format. Catches a copy
/// judged by sources and file stamps alone, and a hash compared only on BC7.
#[test]
fn a_copy_of_a_rewritten_twin_is_copied_again() {
    for format in ["bc7", "bc1"] {
        let (_d, req, pbr, van) = an_exported_cup(&[&format!("file:**/cup.png.format={format}")]);
        assert_eq!(record(&pbr, CUP).raw["profile"]["format"], format);
        let bytes = edit_in_place(&pbr.join(CUP));
        let sha = engine::publish::sha256_hex(&bytes);
        rerecord(&pbr, CUP, |r| r.output_sha256 = Some(sha.clone()));
        assert_eq!(
            record(&van, CUP).copied_from,
            engine::policy::SourceStamp::of(&pbr.join(CUP)),
            "the twin's stamp is the one the copy recorded"
        );
        let s = also(req, &sp_for(pbr.parent().unwrap())).0.unwrap();
        assert_eq!(phase(&s, Phase::Pbr).converted, 0, "the twin is current");
        assert_eq!(s.copied, 1, "{format}, cup only: {s:#?}");
        assert!(std::fs::read(van.join(CUP)).unwrap() == bytes, "{format}");
        assert_eq!(record(&van, CUP).output_sha256, Some(sha), "{format}");
    }
}

/// Note PC5: a copy without a recorded hash beside a twin with one is adopted once, which records the hash. Catches
/// hashes compared only when both records have one.
#[test]
fn a_hashless_copy_of_a_hashed_twin_is_adopted_once() {
    let (_d, req, pbr, van) = an_exported_cup(&[]);
    let sp = sp_for(pbr.parent().unwrap());
    let sha = record(&van, CUP).output_sha256;
    assert!(sha.is_some());
    let stamp = engine::policy::SourceStamp::of(&van.join(CUP));
    rerecord(&van, CUP, |r| r.output_sha256 = None);
    let s = also(req.clone(), &sp).0.unwrap();
    assert_eq!(s.copied, 1, "cup only: {s:#?}");
    assert_eq!(record(&van, CUP).output_sha256, sha);
    assert_eq!(
        engine::policy::SourceStamp::of(&van.join(CUP)),
        stamp,
        "adopted, not written"
    );
    let s = also(req, &sp).0.unwrap();
    assert_eq!(s.copied, 0, "{s:#?}");
}

/// The reasons of the skips reported for the Vanilla copy of `cup`.
fn copy_skips(ev: &[EngineEvent]) -> Vec<&str> {
    let key = format!("Mod Vanilla/{CUP}");
    ev.iter()
        .filter(|e| e.job.as_deref() == Some(&key))
        .filter_map(|e| match &e.kind {
            EventKind::FileSkipped { reason, .. } => Some(reason.as_str()),
            _ => None,
        })
        .collect()
}

/// `raw` without the time it was recorded.
fn timeless(mut raw: serde_json::Value) -> serde_json::Value {
    raw.as_object_mut().unwrap().remove("ts").unwrap();
    raw
}

/// Note PC5: a copy whose record names another encode than a copy made now has its record corrected. The file is not
/// written and the run calls it up to date (Note NS20); the next run leaves the record alone. Catches a fact that is
/// not compared, and a route name compared by its revision or by its suffix alone.
#[test]
fn a_copy_with_another_encoder_name_has_its_record_refreshed() {
    type Change = fn(&mut ManifestRecord);
    let rows: [(&str, &str, Change); 7] = [
        ("route", "bc7", |r| {
            r.encoders.bc7e_fixes = Some("bc7e-r1-nm".into())
        }),
        ("revision", "bc7", |r| {
            r.encoders.bc7e_fixes = Some("bc7e-r2-std".into())
        }),
        ("no name", "bc7", |r| r.encoders.bc7e_fixes = None),
        ("ispc", "bc7", |r| r.encoders.ispc = "1.0.0".into()),
        ("bc7e patch", "bc7", |r| r.encoders.bc7e_patch = None),
        ("rgbcx patch", "bc1", |r| r.encoders.rgbcx_patch = None),
        ("bc1 model", "bc1", |r| r.bc1_model = None),
    ];
    let seen = rows.map(|(case, format, change)| {
        let (_d, req, pbr, van) = an_exported_cup(&[&format!("file:**/cup.png.format={format}")]);
        let sp = sp_for(pbr.parent().unwrap());
        let first = timeless(record(&van, CUP).raw);
        let stamp = engine::policy::SourceStamp::of(&van.join(CUP));
        rerecord(&van, CUP, change);
        let (s, ev) = also(req.clone(), &sp);
        let s = s.unwrap();
        assert_eq!(phase(&s, Phase::Pbr).converted, 0, "the twin is current");
        let refreshed = record(&van, CUP).raw;
        also(req, &sp).0.unwrap();
        (
            case,
            (s.copied, phase(&s, Phase::Vanilla).up_to_date),
            copy_skips(&ev) == ["up to date"],
            timeless(refreshed.clone()) == first,
            record(&van, CUP).raw == refreshed,
            engine::policy::SourceStamp::of(&van.join(CUP)) == stamp,
        )
    });
    assert_eq!(
        seen,
        rows.map(|(case, ..)| (case, (0, 2), true, true, true, true))
    );
}

/// Note PC5: a twin encoded again to the same bytes takes its copy's record with it, so a lower target later keeps both
/// Max files: after a covering `--ev` run over an older encode version, and after a profile change that moves no byte.
/// A run whose records agree reads no file for the copy. Catches a copy left with the facts of the encode before.
#[test]
fn a_copy_follows_a_twin_re_encoded_to_the_same_bytes() {
    use engine::ev_scope::EvScope;
    use std::sync::atomic::{AtomicU32, Ordering};
    let seen = [("encode version", EvScope::All), ("profile", EvScope::Off)].map(|(case, ev)| {
        let (_d, mut req, pbr, van) = an_exported_cup(&[
            "file:**/cup.png.subtype=generic_data",
            "file:**/cup.png.encoder.effort=max",
        ]);
        let sp = sp_for(pbr.parent().unwrap());
        let file = || {
            let p = van.join(CUP);
            (
                std::fs::read(&p).unwrap(),
                engine::policy::SourceStamp::of(&p),
            )
        };
        let max = file();
        if case == "profile" {
            req.overrides
                .push(parse_set("file:**/cup.png.encoder.bc7_weights=linear").unwrap());
        } else {
            age(&pbr, CUP);
            age(&van, CUP);
        }
        req.ev = ev;
        let (s, events) = also(req.clone(), &sp);
        let s = s.unwrap();
        assert_eq!(phase(&s, Phase::Pbr).converted, 1, "{case}: {s:#?}");
        assert_eq!(s.copied, 0, "{case}: {s:#?}");
        assert_eq!(copy_skips(&events), ["up to date"], "{case}");
        let refreshed = record(&van, CUP).raw;

        let reads = Arc::new(AtomicU32::new(0));
        let count = reads.clone();
        let _hook = engine::publish::on_before_copy_read(&van.join(CUP), move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        let hashes = Arc::new(AtomicU32::new(0));
        let count = hashes.clone();
        let _hash = engine::publish::on_destination_hash(&van.join(CUP), move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        also(req.clone(), &sp).0.unwrap();
        assert_eq!(
            hashes.load(Ordering::Relaxed),
            0,
            "{case}: destination hashes"
        );
        assert_eq!(reads.load(Ordering::Relaxed), 0, "{case}");
        assert_eq!(record(&van, CUP).raw, refreshed, "{case}");

        req.overrides
            .push(parse_set("file:**/cup.png.encoder.effort=default").unwrap());
        let s = also(req, &sp).0.unwrap();
        let kept = [Phase::Pbr, Phase::Vanilla].map(|p| {
            let b = phase(&s, p);
            (b.converted, b.kept_older_encode, b.kept_lower_target)
        });
        (case, s.copied, kept, file() == max)
    });
    assert_eq!(
        seen,
        ["encode version", "profile"].map(|case| (case, 0, [(0, 0, 1); 2], true))
    );
}

/// Note PC5: a program that holds the copy open for writing, sharing reads, keeps the adoption from reading a stamp. The
/// refresh keeps the recorded one, which already matches, so the next run has nothing to do and a lower target later
/// keeps the Max file. Catches a refresh that drops the stamp: it repeats on every run, and the copy is encoded lower.
#[cfg(windows)]
#[test]
fn a_refresh_beside_an_idle_writer_keeps_the_stamp() {
    let (_d, mut req, pbr, van) = an_exported_cup(&[
        "file:**/cup.png.subtype=generic_data",
        "file:**/cup.png.encoder.effort=max",
    ]);
    let sp = sp_for(pbr.parent().unwrap());
    let first = timeless(record(&van, CUP).raw);
    let max = std::fs::read(van.join(CUP)).unwrap();
    rerecord(&van, CUP, |r| r.encoders.bc7e_patch = None);
    // std shares reads, writes and deletes.
    let writer = std::fs::File::options()
        .write(true)
        .open(van.join(CUP))
        .unwrap();
    also(req.clone(), &sp).0.unwrap();
    let refreshed = record(&van, CUP).raw;
    assert_eq!(timeless(refreshed.clone()), first);
    let s = also(req.clone(), &sp).0.unwrap();
    assert_eq!(s.copied, 0, "{s:#?}");
    assert_eq!(record(&van, CUP).raw, refreshed, "nothing left to refresh");
    drop(writer);
    req.overrides
        .push(parse_set("file:**/cup.png.encoder.effort=default").unwrap());
    let s = also(req, &sp).0.unwrap();
    let v = phase(&s, Phase::Vanilla);
    assert_eq!((v.converted, v.kept_lower_target), (0, 1), "{s:#?}");
    assert!(std::fs::read(van.join(CUP)).unwrap() == max);
}

/// Note PC5: a copy edited in place is not the bytes its record names, so its record is not refreshed: the file is kept
/// and listed. Catches a refresh that trusts the stamp.
#[test]
fn an_edited_copy_is_listed_not_refreshed() {
    let (_d, mut req, pbr, van) = an_exported_cup(&[]);
    age(&pbr, CUP);
    age(&van, CUP);
    let edited = edit_in_place(&van.join(CUP));
    let before = record(&van, CUP).raw;
    req.ev = engine::ev_scope::EvScope::All;
    let s = also(req, &sp_for(pbr.parent().unwrap())).0.unwrap();
    let listed: Vec<_> = phase(&s, Phase::Vanilla)
        .not_written
        .iter()
        .map(|n| (n.path.clone(), n.reason.to_string()))
        .collect();
    let why = engine::publish::NotWrittenReason::Changed.to_string();
    assert_eq!(listed, [(van.join(CUP), why)], "{s:#?}");
    assert!(std::fs::read(van.join(CUP)).unwrap() == edited);
    assert_eq!(record(&van, CUP).raw, before);
}

/// Note PC5, guard: what the comparisons leave out keeps a copy up to date and its record untouched. Catches a twin
/// without a hash read as changed, names compared with their digests (Note NL4), and an encoder compared on a format it
/// does not write.
#[test]
fn a_copy_stays_up_to_date_without_a_hash_a_bare_name_or_bc7() {
    for case in ["hashless twin", "older beside it", "digests", "bc1"] {
        let bc1: &[&str] = &["file:**/cup.png.format=bc1"];
        let (_d, req, pbr, van) = an_exported_cup(if case == "bc1" { bc1 } else { &[] });
        let named = |folder: &Path, name: &str| {
            rerecord(folder, CUP, |r| r.encoders.bc7e_fixes = Some(name.into()))
        };
        match case {
            "hashless twin" => rerecord(&pbr, CUP, |r| r.output_sha256 = None),
            "older beside it" => {
                rerecord(&pbr, CUP, |r| r.output_sha256 = None);
                age(&van, CUP);
            }
            "digests" => {
                named(&pbr, "bc7e-r1-std@sha256:aa");
                named(&van, "bc7e-r1-std@sha256:bb");
            }
            _ => rerecord(&van, CUP, |r| {
                r.encoders.bc7e_fixes = Some("0005-bc7e-fixes@sha256:aa".into());
                r.encoders.ispc = "1.0.0".into();
            }),
        }
        let before = record(&van, CUP).raw;
        let s = also(req, &sp_for(pbr.parent().unwrap())).0.unwrap();
        assert_eq!(phase(&s, Phase::Pbr).converted, 0, "{case}: {s:#?}");
        let v = phase(&s, Phase::Vanilla);
        assert_eq!(
            (s.copied, v.converted, v.up_to_date),
            (0, 0, 2),
            "{case}: {s:#?}"
        );
        assert_eq!(record(&van, CUP).raw, before, "{case}");
    }
}

/// Note PC5: a copy of a twin kept only for a lower target is kept with it, on every run and under a covering `--ev`,
/// which keeps the twin too. Catches the copy judged against the Vanilla profile, which encodes it at the lower effort.
#[test]
fn a_copy_of_a_twin_kept_for_a_lower_target_is_kept() {
    let mut seen = vec![];
    for ev in [
        engine::ev_scope::EvScope::Off,
        engine::ev_scope::EvScope::All,
    ] {
        let (_d, mut req, pbr, van) = an_exported_cup(&[
            "file:**/cup.png.subtype=generic_data",
            "file:**/cup.png.encoder.effort=max",
        ]);
        let state =
            || [&pbr, &van].map(|f| (std::fs::read(f.join(CUP)).unwrap(), record(f, CUP).raw));
        let before = state();
        assert_eq!(before[1].1["profile"]["subtype"], "generic_data");
        assert_eq!(before[1].1["profile"]["format"], "bc7");
        req.overrides
            .push(parse_set("file:**/cup.png.encoder.effort=default").unwrap());
        req.ev = ev;
        for _ in 0..2 {
            let s = also(req.clone(), &sp_for(pbr.parent().unwrap())).0.unwrap();
            let kept = [Phase::Pbr, Phase::Vanilla].map(|p| {
                let b = phase(&s, p);
                (b.converted, b.kept_older_encode, b.kept_lower_target)
            });
            seen.push((s.copied, kept, state() == before));
        }
    }
    assert_eq!(seen, vec![(0, [(0, 0, 1); 2], true); 4]);
}

/// Gives `folder`'s `cup` other bytes and the route name 3.5.0 recorded for a generic data map.
fn as_3_5_0_wrote(folder: &Path) {
    let old = engine::publish::sha256_hex(&edit_in_place(&folder.join(CUP)));
    rerecord(folder, CUP, |r| {
        r.output_sha256 = Some(old.clone());
        r.encoders.bc7e_fixes = Some("bc7e-r1-std".into());
    });
}

/// One Also run: the copies made, then each phase's (converted, kept older, kept lower).
fn copied_and_kept(req: &BatchRequest, sp: &AlsoSpec) -> (u32, [(u32, u32, u32); 2]) {
    let s = also(req.clone(), sp).0.unwrap();
    let kept = [Phase::Pbr, Phase::Vanilla].map(|p| {
        let b = phase(&s, p);
        (b.converted, b.kept_older_encode, b.kept_lower_target)
    });
    (s.copied, kept)
}

/// `cup` at Max as a generic data map, as two 3.5.0 exports left it, with the request of the second: that one set
/// `bc7_weights = linear`, which moves no byte, so the twin took the new profile and the copy's record kept the old one.
fn two_3_5_0_exports() -> (
    tempfile::TempDir,
    BatchRequest,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let (d, mut req, pbr, van) = an_exported_cup(&[
        "file:**/cup.png.subtype=generic_data",
        "file:**/cup.png.encoder.effort=max",
    ]);
    for folder in [&pbr, &van] {
        as_3_5_0_wrote(folder);
    }
    rerecord(&pbr, CUP, |r| {
        r.profile.encoder.bc7_weights = Some(engine::config::Bc7Weights::Linear);
        r.profile_sha256 = engine::manifest::profile_sha256(&r.profile).unwrap();
    });
    req.overrides
        .push(parse_set("file:**/cup.png.encoder.bc7_weights=linear").unwrap());
    (d, req, pbr, van)
}

/// Keeps `path` open, shared with nobody, from the end of the first phase (its `batch_done`).
#[cfg(windows)]
struct LockOnPbrDone {
    path: std::path::PathBuf,
    held: std::sync::Mutex<Option<std::fs::File>>,
    sink: VecSink,
}

#[cfg(windows)]
impl EventSink for LockOnPbrDone {
    fn emit(&self, ev: &EngineEvent) {
        use std::os::windows::fs::OpenOptionsExt;
        if matches!(ev.kind, EventKind::BatchDone { .. }) {
            self.held.lock().unwrap().get_or_insert_with(|| {
                let mut o = std::fs::File::options();
                o.read(true).share_mode(0).open(&self.path).unwrap()
            });
        }
        self.sink.emit(ev);
    }
}

/// Review T9-10 (Note PC5): a PBR manifest another program holds when the Vanilla phase reads it again fails that phase
/// by name before it writes anything. Catches an unreadable manifest read as empty, whose kept twins are then unknown.
#[cfg(windows)]
#[test]
fn a_pbr_manifest_unreadable_in_the_vanilla_phase_fails_it() {
    let (_d, req, pbr, van) = two_3_5_0_exports();
    let state = || {
        [&pbr, &van].map(|f| {
            let log = std::fs::read(f.join("_sdc/manifest.jsonl")).unwrap();
            (std::fs::read(f.join(CUP)).unwrap(), log)
        })
    };
    let before = state();
    let sink = Arc::new(LockOnPbrDone {
        path: pbr.join("_sdc/manifest.jsonl"),
        held: Default::default(),
        sink: VecSink::default(),
    });
    let sp = sp_for(pbr.parent().unwrap());
    let s = also_with(req, &sp, sink.clone(), &CancelToken::default()).unwrap();
    sink.held.lock().unwrap().take().expect("premise: held");
    assert!(state() == before, "no DDS and no record changes: {s:#?}");
    let (phase, error, code) = s.error.expect("the phase fails");
    assert_eq!((phase, code), (Phase::Vanilla, 3));
    let named = pbr.join("_sdc").join("manifest.jsonl");
    assert!(error.contains(&named.display().to_string()), "{error}");
}

/// Review T9-11 (Note PC5): a `cup.png` taken out of the sets lends no kept twin to a `cup.tga` that now writes the same
/// `cup.dds`. The TGA's PBR write fails, so the PNG's file and record stay there; the Vanilla output is the TGA's encode.
/// Catches an excluded job whose old twin vouches for the copy, which is then kept as up to date.
#[cfg(windows)]
#[test]
fn an_excluded_file_lends_no_twin_to_another_source() {
    use std::os::windows::fs::OpenOptionsExt;
    let (d, mut req, pbr, van) = two_3_5_0_exports();
    let dir = d.path().join("mods/Mod/textures/clutter");
    image::RgbImage::from_fn(16, 16, |x, y| {
        image::Rgb([(y * 16) as u8, 200, (x * 9) as u8])
    })
    .save(dir.join("cup.tga"))
    .unwrap();
    req.overrides
        .push(parse_set("file:**/cup.tga.subtype=generic_data").unwrap());
    req.set_edits = vec![engine::sets::SetEdit::NoSet {
        file: "textures/clutter/cup.png".into(),
    }];
    assert!(req.write_only.is_none(), "premise");
    let old = std::fs::read(van.join(CUP)).unwrap();
    let sha = |name: &str| engine::publish::sha256_hex(&std::fs::read(dir.join(name)).unwrap());
    // Shared for reading only, so the PBR output can be judged but not replaced.
    let mut shared = std::fs::File::options();
    let held = shared.read(true).share_mode(1).open(pbr.join(CUP)).unwrap();
    let s = also(req, &sp_for(pbr.parent().unwrap())).0.unwrap();
    drop(held);
    assert_eq!(phase(&s, Phase::Pbr).failed, 1, "premise: {s:#?}");
    assert_eq!(record(&pbr, CUP).source_sha256, sha("cup.png"), "premise");
    let v = phase(&s, Phase::Vanilla);
    assert_eq!((v.converted, v.kept_older_encode), (1, 0), "{s:#?}");
    assert!(std::fs::read(van.join(CUP)).unwrap() != old);
    assert_eq!(record(&van, CUP).source_sha256, sha("cup.tga"));
}

/// Review T9-01 (Note PC4): 3.5.0 exported a Max data map, then exported it again with `bc7_weights = linear`, which
/// moves no byte: the twin took the new profile, and the copy's record kept the old one. A plain run on this engine
/// keeps the older twin, and its copy with it: no file and no record changes, on every run. A covering `--ev` writes
/// both, and a drop to Default then keeps both. Catches the copy judged by its own stale record, which encodes it.
#[test]
fn a_stale_copy_of_a_kept_older_twin_is_kept_with_it() {
    let (_d, mut req, pbr, van) = two_3_5_0_exports();
    let sp = sp_for(pbr.parent().unwrap());
    let mut signed = std::fs::read(pbr.join(CUP)).unwrap();
    // What `as_3_5_0_wrote` changed.
    *signed.last_mut().unwrap() ^= 0xff;
    let state = || {
        [&pbr, &van].map(|f| {
            let p = f.join(CUP);
            let stamp = engine::policy::SourceStamp::of(&p);
            (std::fs::read(&p).unwrap(), stamp, record(f, CUP).raw)
        })
    };
    let before = state();
    let plain = [0, 1].map(|_| (copied_and_kept(&req, &sp), state() == before));
    req.ev = engine::ev_scope::EvScope::All;
    let asked = copied_and_kept(&req, &sp);
    let after = state();
    let written = after.clone().map(|(bytes, _, raw)| {
        let name = raw["encoders"]["bc7e_fixes"].as_str().unwrap().to_owned();
        (bytes == signed, name)
    });
    req.ev = engine::ev_scope::EvScope::Off;
    req.overrides
        .push(parse_set("file:**/cup.png.encoder.effort=default").unwrap());
    let dropped = (copied_and_kept(&req, &sp), state() == after);
    assert_eq!(
        (plain, asked, written, dropped),
        (
            [((0, [(0, 1, 0); 2]), true); 2],
            (1, [(1, 0, 0), (0, 0, 0)]),
            [(); 2].map(|_| (true, "bc7e-r2-pdm".to_owned())),
            ((0, [(0, 0, 1); 2]), true),
        )
    );
}

/// Review T9-01 (Note PC5): a copy whose record 3.5 left behind its twin's is kept with the twin when the very next run
/// lowers the target, without `--ev` and under a covering one, which keeps the twin too. Catches the copy judged by its
/// own stale record.
#[test]
fn a_stale_copy_of_a_twin_kept_for_a_lower_target_is_kept() {
    use engine::ev_scope::EvScope;
    let mut seen = vec![];
    for stale in ["encode version", "encoder name", "profile", "route"] {
        for ev in [EvScope::Off, EvScope::All] {
            let (_d, mut req, pbr, van) = an_exported_cup(&[
                "file:**/cup.png.subtype=generic_data",
                "file:**/cup.png.encoder.effort=max",
                "file:**/cup.png.encoder.bc7_weights=linear",
            ]);
            let sp = sp_for(pbr.parent().unwrap());
            rerecord(&van, CUP, |r| match stale {
                "encode version" => r.encode_version = Some("0.9.0".into()),
                "encoder name" => r.encoders.bc7e_patch = None,
                "route" => r.encoders.bc7e_fixes = Some("bc7e-r1-std".into()),
                _ => {
                    r.profile.encoder.bc7_weights = None;
                    r.profile_sha256 = engine::manifest::profile_sha256(&r.profile).unwrap();
                }
            });
            let state =
                || [&pbr, &van].map(|f| (std::fs::read(f.join(CUP)).unwrap(), record(f, CUP).raw));
            let before = state();
            req.overrides
                .push(parse_set("file:**/cup.png.encoder.effort=default").unwrap());
            req.ev = ev.clone();
            for _ in 0..2 {
                let got = copied_and_kept(&req, &sp);
                if got != (0, [(0, 0, 1); 2]) || state() != before {
                    seen.push((stale, ev.clone(), got));
                }
            }
        }
    }
    assert!(seen.is_empty(), "{seen:#?}");
}

/// Note PC5: a copy recorded from other sources is not its kept twin's, though the bytes are equal: it is encoded. Catches
/// a copy taken for the twin's by its output hash alone.
#[test]
fn a_copy_of_other_sources_is_not_kept_with_its_twin() {
    for single in [true, false] {
        let (_d, mut req, pbr, van) = an_exported_cup(&["file:**/cup.png.encoder.effort=max"]);
        rerecord(&van, CUP, |r| {
            let other = engine::publish::sha256_hex(b"another source");
            if single {
                r.source_sha256 = other;
            } else {
                r.sources = vec![serde_json::from_value(
                    serde_json::json!({ "path": "textures/clutter/other.png", "sha256": other }),
                )
                .unwrap()];
            }
        });
        req.overrides
            .push(parse_set("file:**/cup.png.encoder.effort=default").unwrap());
        let got = copied_and_kept(&req, &sp_for(pbr.parent().unwrap()));
        assert_eq!(got, (0, [(0, 0, 1), (1, 0, 0)]), "single source: {single}");
    }
}

#[test]
fn a_copy_with_a_different_helper_hash_or_fill_is_not_kept() {
    let got = ["hash", "fill"].map(|change| {
        let (_d, m, loc) = project(mug);
        let sp = spec(&loc, &[AlsoTarget::Vanilla]);
        let mut req = request(&m, &loc);
        req.overrides.extend([
            parse_set("file:**/mug.png.subtype=diffuse").unwrap(),
            parse_set("file:**/mug.png.alpha.policy=blend").unwrap(),
            parse_set("file:**/mug.png.encoder.effort=max").unwrap(),
        ]);
        let s = also(req.clone(), &sp).0.unwrap();
        assert_eq!(s.copied, 1, "{s:#?}");
        let (pbr, van) = (&s.folders[0], &s.folders[1]);
        let sources = record(pbr, MUG).sources;
        assert_eq!(sources.len(), 1);
        assert!(sources[0].path.ends_with("mug_opacity.png"));
        rerecord(van, MUG, |r| {
            assert_eq!(r.sources, sources);
            if change == "hash" {
                r.sources[0].sha256 = engine::publish::sha256_hex(b"other opacity");
            } else {
                r.sources[0].fill.as_mut().unwrap().push_str(":inv");
            }
        });
        req.overrides
            .push(parse_set("file:**/mug.png.encoder.effort=default").unwrap());
        copied_and_kept(&req, &sp)
    });
    assert_eq!(got, [(0, [(0, 0, 1), (1, 0, 0)]); 2]);
}

/// An r1 and an r2 encode can coincide. The upgrade must move the copy's record without replacing its file.
#[test]
fn equal_bytes_refresh_the_3_5_0_copy_route() {
    let (_d, mut req, pbr, van) = an_exported_cup(&[
        "file:**/cup.png.subtype=generic_data",
        "file:**/cup.png.encoder.effort=max",
    ]);
    let sp = sp_for(pbr.parent().unwrap());
    let file = |folder: &Path| {
        let path = folder.join(CUP);
        (
            std::fs::read(&path).unwrap(),
            engine::policy::SourceStamp::of(&path),
        )
    };
    let before = [file(&pbr), file(&van)];
    for folder in [&pbr, &van] {
        rerecord(folder, CUP, |r| {
            r.schema = 2;
            r.engine_version = "3.5.0".into();
            r.engine_commit = "bfcb89657db6".into();
            r.encode_version = Some("3.5.0".into());
            r.encoders = serde_json::from_value(bare_std_encoders()).unwrap();
        });
    }
    assert_eq!(copied_and_kept(&req, &sp), (0, [(0, 1, 0); 2]));
    req.ev = engine::ev_scope::EvScope::All;
    assert_eq!(copied_and_kept(&req, &sp), (0, [(1, 0, 0), (0, 0, 0)]));
    for folder in [&pbr, &van] {
        assert_eq!(
            record(folder, CUP).raw["encoders"]["bc7e_fixes"],
            "bc7e-r2-pdm"
        );
    }
    assert_eq!([file(&pbr), file(&van)], before);
    assert_eq!(copied_and_kept(&req, &sp), (0, [(0, 0, 0); 2]));
}

/// Note PC4: a Max data map 3.5.0 exported (its bytes and its `bc7e-r1-std`) is left alone by a plain run, twin and
/// copy, files and records. A covering `--ev` writes both as `bc7e-r2-pdm`, and a later drop to Default keeps them.
/// Catches the new name put on old bytes, and an old Max file encoded again unasked.
#[test]
fn old_max_files_stay_until_asked_then_move_to_the_signed_route() {
    old_max_files_wait_for_ev(cup, &[]);
}

/// Note PC6: the same for a data map whose alpha varies, which 3.6 alone signs. Catches the route read from the opaque
/// claim only: the twin and its copy would stay `bc7e-r1-std` under a covering `--ev`.
#[test]
fn old_max_data_alpha_files_stay_until_asked_then_move_to_the_signed_route() {
    let build = |m: &Path| {
        let d = m.join("textures/clutter");
        std::fs::create_dir_all(&d).unwrap();
        image::ImageBuffer::from_fn(16, 16, |x, y| {
            image::Rgba([
                (x * 16) as u8,
                (y * 16) as u8,
                ((x + y) * 8) as u8,
                (40 + 9 * x + y) as u8,
            ])
        })
        .save(d.join("cup.png"))
        .unwrap();
        png(&d.join("cup_n.png"), 16, 16, [128, 128, 255, 255]);
    };
    old_max_files_wait_for_ev(build, &["file:**/cup.png.alpha.policy=data"]);
}

fn old_max_files_wait_for_ev(build: impl Fn(&Path), extra: &[&str]) {
    let sets = [
        "file:**/cup.png.subtype=generic_data",
        "file:**/cup.png.encoder.effort=max",
    ];
    let (_d, mut req, pbr, van) = an_exported(build, &[&sets[..], extra].concat());
    let sp = sp_for(pbr.parent().unwrap());
    let state = || [&pbr, &van].map(|f| (std::fs::read(f.join(CUP)).unwrap(), record(f, CUP).raw));
    let today = state().map(|(bytes, _)| bytes);
    for (_, raw) in state() {
        assert_eq!(raw["encoders"]["bc7e_fixes"], "bc7e-r2-pdm", "premise");
    }
    for folder in [&pbr, &van] {
        as_3_5_0_wrote(folder);
    }
    let before = state();
    let run = |req: &BatchRequest| copied_and_kept(req, &sp);
    for _ in 0..2 {
        assert_eq!(run(&req), (0, [(0, 1, 0); 2]), "a plain run");
        assert!(state() == before, "a plain run");
    }
    req.ev = engine::ev_scope::EvScope::All;
    assert_eq!(run(&req), (1, [(1, 0, 0), (0, 0, 0)]), "with --ev");
    let after = state();
    assert!(after.clone().map(|(bytes, _)| bytes) == today);
    for (_, raw) in &after {
        assert_eq!(raw["encoders"]["bc7e_fixes"], "bc7e-r2-pdm");
    }
    req.ev = engine::ev_scope::EvScope::Off;
    req.overrides
        .push(parse_set("file:**/cup.png.encoder.effort=default").unwrap());
    assert_eq!(run(&req), (0, [(0, 0, 1); 2]), "a drop to Default");
    assert!(state() == after, "a drop to Default");
}

/// Note JA (TA25 kept): a PBR twin if-changed keeps, because an older encode version wrote it and the run has no
/// `--ev`, is not copied; a Vanilla record that is not a copy of it (another hash, Note NS20) goes through the run's
/// verdict on its own record instead.
#[test]
fn a_twin_kept_for_an_older_encode_is_not_copied() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    also(request(&m, &loc), &sp).0.unwrap();
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let f = "textures/clutter/cup.dds";
    let copy = record(&van, f);
    assert!(copy.raw.get("copied_from").is_some());
    // The copy's record is the twin's (Note CN33): it holds the PBR job's profile hash.
    assert_eq!(copy.profile_sha256, record(&pbr, f).profile_sha256);
    age(&van, f);
    // The twin's record names another encode's hash. Nothing else differs: both files are as they were.
    let mut rec: ManifestRecord = serde_json::from_value(record(&pbr, f).raw).unwrap();
    rec.encode_version = Some("0.9.0".into());
    rec.output_sha256 = Some(engine::publish::sha256_hex(b"another encode"));
    Manifest::at(&pbr).append(&rec).unwrap();
    let twin = std::fs::read(pbr.join(f)).unwrap();
    let (s, ev) = also(request(&m, &loc), &sp);
    let s = s.unwrap();
    let p = phase(&s, Phase::Pbr);
    assert_eq!((p.converted, p.kept_older_encode), (0, 1), "{s:#?}");
    assert_eq!(
        std::fs::read(pbr.join(f)).unwrap(),
        twin,
        "the twin is kept"
    );
    assert_eq!(s.copied, 0, "{s:#?}");
    assert_eq!(phase(&s, Phase::Vanilla).converted, 1, "{s:#?}");
    assert!(
        record(&van, f).raw.get("copied_from").is_none(),
        "the Vanilla output is encoded, not a copy of the kept twin"
    );
    // Why it is encoded: the copy's record names the PBR job's profile, not the Vanilla job's, so its own verdict is
    // stale (a profile change beyond a quality target), not kept.
    assert_ne!(
        record(&van, f).profile_sha256,
        copy.profile_sha256,
        "the Vanilla job's profile is not the twin's"
    );
    assert_eq!(phase(&s, Phase::Vanilla).kept_older_encode, 0, "{s:#?}");
    assert_eq!(s.combined().kept_older_encode, 1);
    assert_eq!(s.exit_code(), 0);
    let failed = keys_of(&ev, |k| matches!(k, EventKind::FileFailed { .. }));
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn a_1x_bc1_target_re_copies_the_plain_sets() {
    let (_d, m, loc) = project(cup);
    let mut req = request(&m, &loc);
    req.overrides
        .push(parse_set("file:**/cup.png.format=bc1").unwrap());
    also(req.clone(), &spec(&loc, &[AlsoTarget::Vanilla]))
        .0
        .unwrap();
    // The earlier export is made to look like a 1.x one (no encode version): its PBR record says so, and this export
    // must re-encode cup.dds and copy it again. (A 1.x BC1 target alone, `bc1_model` naming a decoder model on a
    // record with an encode version, is only an older encode, kept without `--ev`: Note JA, the `currency` table.)
    let pbr = loc.join("Mod PBR");
    let mut rec: ManifestRecord =
        serde_json::from_value(record(&pbr, "textures/clutter/cup.dds").raw).unwrap();
    rec.encode_version = None;
    // The older encode wrote other bytes, which its record vouches for; equal bytes would be adopted without a write
    // (Note LY), leaving the twin's stamp, and so its copy, as they were.
    let twin = pbr.join("textures/clutter/cup.dds");
    let mut older = std::fs::read(&twin).unwrap();
    let last = older.len() - 1;
    older[last] ^= 0xff;
    std::fs::write(&twin, &older).unwrap();
    rec.output_sha256 = Some(engine::publish::sha256_hex(&older));
    rec.output_stamp = engine::policy::SourceStamp::of(&twin);
    Manifest::at(&pbr).append(&rec).unwrap();
    // Its Vanilla copy was made from that older twin: the same bytes, and a record that says so (CN33).
    let f = "textures/clutter/cup.dds";
    let van = loc.join("Mod Vanilla");
    let copy = van.join(f);
    let mut copy_rec: ManifestRecord = serde_json::from_value(record(&van, f).raw).unwrap();
    std::fs::write(&copy, &older).unwrap();
    copy_rec.output_sha256 = Some(engine::publish::sha256_hex(&older));
    copy_rec.output_stamp = engine::policy::SourceStamp::of(&copy);
    copy_rec.copied_from = rec.output_stamp;
    Manifest::at(&van).append(&copy_rec).unwrap();
    let s = also(req, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
    assert_eq!(phase(&s, Phase::Pbr).converted, 1, "{s:#?}");
    assert_eq!(s.copied, 1, "{s:#?}");
    let now = std::fs::read(&copy).unwrap();
    assert!(now != older, "the copy was written again");
    assert!(std::fs::read(&twin).unwrap() == now);
}

#[test]
fn a_landscape_p_is_copied_into_vanilla_when_identical() {
    let (_d, m, loc) = project(dirt);
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    assert_eq!(s.exit_code(), 0, "{s:#?}");
    let f = "textures/landscape/dirt_p.dds";
    let van = loc.join("Mod Vanilla");
    assert_eq!(
        std::fs::read(loc.join("Mod PBR").join(f)).unwrap(),
        std::fs::read(van.join(f)).unwrap()
    );
    assert!(record(&van, f).raw.get("copied_from").is_some());
    assert!(!loc.join("Mod CM").join(f).exists());
}

#[test]
fn cm_alone_also_writes_vanilla_and_says_why() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let s = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Cm]))
        .0
        .unwrap();
    assert!(loc.join("Mod Vanilla/textures/arm/steel.dds").exists());
    assert!(loc.join("Mod CM/textures/arm/steel_m.dds").exists());
    assert!(
        s.notes
            .iter()
            .any(|n| n.contains("CM installs on top of Vanilla")),
        "{:?}",
        s.notes
    );
}

#[test]
fn a_project_without_pbr_sets_writes_no_cm_folder() {
    let (_d, m, loc) = project(cup);
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    assert!(!loc.join("Mod CM").exists());
    assert!(s.phases.iter().all(|(p, _)| *p != Phase::Cm));
    assert!(
        s.notes
            .contains(&"no PBR sets: Vanilla holds copies only; no CM folder written".to_string()),
        "{:?}",
        s.notes
    );
}

#[test]
fn vanilla_alone_writes_two_folders() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let s = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]))
        .0
        .unwrap();
    assert!(loc.join("Mod PBR").exists() && loc.join("Mod Vanilla").exists());
    assert!(!loc.join("Mod CM").exists());
    assert_eq!(s.phases.len(), 2);
}

/// Note FM23: an Also export keeps no `also.json`. A fresh export creates none, and a record a 1.x export left (readable
/// or not) is neither read, rewritten nor deleted, and raises no warning.
#[test]
fn a_1x_also_json_is_left_untouched() {
    let (_d, m, loc) = project(cup);
    let s = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]))
        .0
        .unwrap();
    assert_eq!(s.exit_code(), 0, "{:?}", s.notes);
    assert!(!loc.join("Mod PBR/_sdc/also.json").exists());

    for old in [
        &b"{\"c:/x/mod sha256sums.txt\": {\"sha256\": \"ab\"}}"[..],
        &b"{ not json"[..],
    ] {
        let rec = loc.join("Mod PBR/_sdc/also.json");
        std::fs::write(&rec, old).unwrap();
        let (s, ev) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]));
        let s = s.unwrap();
        assert_eq!(s.exit_code(), 0, "{:?}", s.notes);
        assert_eq!(std::fs::read(&rec).unwrap(), old);
        assert!(
            !s.notes.iter().any(|n| n.contains("also.json")),
            "{:?}",
            s.notes
        );
        assert!(
            !ev.iter().any(|e| matches!(&e.kind,
                EventKind::Warning(w) if w.message.contains("also.json"))),
            "a warning names also.json"
        );
    }
}

/// Review M1: an error of a later phase keeps its class: recorded with its phase, its exit code wins, it is not a
/// cancel, and a warning event names the phase.
#[test]
fn a_later_phase_error_keeps_its_exit_code_and_is_reported() {
    let (_d, m, loc) = project(cup);
    // The Vanilla folder's name is taken by a file: its run cannot create the output root (Fatal, exit 3).
    std::fs::create_dir_all(&loc).unwrap();
    std::fs::write(loc.join("Mod Vanilla"), b"a file").unwrap();
    let (s, ev) = also(request(&m, &loc), &spec(&loc, BOTH));
    let s = s.unwrap();
    assert_eq!(s.cancelled_after, None);
    let (phase, _, code) = s.error.clone().expect("the error is kept");
    assert_eq!((phase, code), (Phase::Vanilla, 3));
    assert_eq!(s.exit_code(), 3);
    assert!(ev.iter().any(|e| matches!(&e.kind,
        EventKind::Warning(w) if w.code == engine::codes::Code::AlsoPhaseFailed && w.message.contains("Vanilla"))));
}

/// Review M2: the copies' events come before the Vanilla phase's `batch_done`.
#[test]
fn copy_events_come_before_the_vanilla_batch_done() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let (s, ev) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]));
    assert_eq!(s.unwrap().copied, 2);
    let copy = ev
        .iter()
        .position(|e| {
            e.job.as_deref() == Some("Mod Vanilla/textures/clutter/cup.dds")
                && matches!(e.kind, EventKind::FileDone { .. })
        })
        .unwrap();
    let done = ev
        .iter()
        .position(|e| e.batch == ev[copy].batch && matches!(e.kind, EventKind::BatchDone { .. }))
        .unwrap();
    assert!(copy < done, "copy {copy}, batch_done {done}");
}

/// Review M7: a batch-level planning warning (here an unmatched `[files]` key) appears once, not once per phase.
#[test]
fn batch_level_warnings_appear_once() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    std::fs::write(
        m.join("sdc.toml"),
        "[files.\"textures/nothing.png\"]\nalpha.threshold = 90\n",
    )
    .unwrap();
    let (s, ev) = also(request(&m, &loc), &spec(&loc, BOTH));
    assert_eq!(s.unwrap().phases.len(), 3);
    let n = ev
        .iter()
        .filter(|e| {
            matches!(&e.kind,
            EventKind::Warning(w) if w.code == engine::codes::Code::CfgFileUnmatched)
        })
        .count();
    assert_eq!(n, 1);
}

/// Review M3: `same_identity` holds for a cs job and its vanilla clone, and fails when any compared field differs.
#[test]
fn same_identity_fails_when_any_compared_field_differs() {
    use engine::config::{Format, Target};
    use engine::policy::{JobStatus, ResolvedJob};
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
        plate(m);
    });
    let (cs_root, van_root) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let e = Engine::new().unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "t");
    let cs = e
        .plan(request(&m, &cs_root), &rep, &CancelToken::default())
        .unwrap();
    let job = |p: &engine::api::Plan, tail: &str| -> ResolvedJob {
        p.jobs
            .iter()
            .find(|j| {
                j.output
                    .to_string_lossy()
                    .replace('\\', "/")
                    .ends_with(tail)
            })
            .unwrap_or_else(|| panic!("{tail}"))
            .clone()
    };
    let cup = job(&cs, "textures/clutter/cup.dds");
    let packed = job(&cs, "textures/clutter/plate_p.dds");
    let mut vreq = request(&m, &van_root);
    vreq.target = Some(Target::Vanilla.into());
    vreq.derive = Some(engine::derive::DeriveRequest {
        mode: engine::derive::DeriveMode::Vanilla,
        params: Default::default(),
        sets: derive_sets(&cs, &BTreeSet::new()).0,
        drop: vec![],
        left_out: Default::default(),
        scanned: false,
    });
    let vp = e.plan(vreq, &rep, &CancelToken::default()).unwrap();
    let derived = job(&vp, "textures/arm/steel.dds");
    assert!(derived.derive.is_some());

    let mut van = cup.clone();
    van.profile.target = Target::Vanilla;
    van.output = van_root.join("textures/clutter/cup.dds");
    assert!(same_identity(&cup, &cs_root, &van, &van_root));
    type Flip = Box<dyn Fn(&mut ResolvedJob)>;
    let flips: Vec<(&str, Flip)> = vec![
        ("format", Box::new(|j| j.profile.format = Format::Bc1)),
        (
            "input",
            Box::new(|j| j.input = j.input.with_file_name("other.png")),
        ),
        (
            "output key",
            Box::new(|j| j.output = j.output.with_file_name("other.dds")),
        ),
        (
            "status",
            Box::new(|j| j.status = JobStatus::Blocked { codes: vec![] }),
        ),
        (
            "bake",
            Box::new(|j| {
                j.bake = Some(engine::bake::BakeJob {
                    loose_canvas: None,
                    normal: j.input.clone(),
                    normal_profile: j.profile.clone(),
                    fill: None,
                    shift: 0,
                    stamp: None,
                    fit: None,
                })
            }),
        ),
        (
            "fill",
            Box::new(|j| {
                j.fill = Some(engine::helper::FillJob {
                    source: engine::pack::PackSource {
                        read: None,
                        stamp: None,
                        path: j.input.with_file_name("cup_opacity.png"),
                        role: engine::config::RawMap::Opacity,
                    },
                    read: None,
                    invert: false,
                    assigned: true,
                })
            }),
        ),
    ];
    for (what, flip) in &flips {
        let mut v = van.clone();
        flip(&mut v);
        assert!(!same_identity(&cup, &cs_root, &v, &van_root), "{what}");
    }
    let mut v = van.clone();
    v.pack = packed.pack.clone();
    assert!(!same_identity(&cup, &cs_root, &v, &van_root), "pack");
    let mut v = van.clone();
    v.derive = derived.derive.clone();
    assert!(!same_identity(&cup, &cs_root, &v, &van_root), "derive");
    let mut c = cup.clone();
    c.status = JobStatus::Blocked { codes: vec![] };
    assert!(!same_identity(&c, &cs_root, &van, &van_root), "cs status");
}

#[test]
fn an_unknown_file_in_the_vanilla_folder_is_kept() {
    let (_d, m, loc) = project(cup);
    let mine = loc.join("Mod Vanilla/textures/clutter/cup.dds");
    std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
    std::fs::write(&mine, b"mine").unwrap();
    let (s, ev) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]));
    let s = s.unwrap();
    assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
    assert_eq!(s.copied, 1, "cup_n only");
    let key = "Mod Vanilla/textures/clutter/cup.dds";
    assert!(ev.iter().any(|e| e.job.as_deref() == Some(key)
        && matches!(&e.kind, EventKind::Warning(w) if w.code == engine::codes::Code::OutUnknownExisting)));
    assert!(keys_of(&ev, |k| matches!(
        k,
        EventKind::FileSkipped {
            kind: SkipKind::UnknownExisting,
            ..
        }
    ))
    .contains(&key.to_string()));
    assert_eq!(s.exit_code(), 1);
}

#[test]
fn the_opened_folder_is_refused_as_a_location_and_a_location_inside_it_is_not_discovered() {
    let (_d, m, _loc) = project(cup);
    match also(request(&m, &m), &spec(&m, BOTH)).0 {
        Err(EngineError::Usage(msg)) => assert!(msg.contains("opened folder"), "{msg}"),
        other => panic!("{other:?}"),
    }
    assert!(!m.join("Mod PBR").exists());

    let inside = m.join("out");
    also(request(&m, &inside), &spec(&inside, BOTH)).0.unwrap();
    assert!(inside.join("Mod Vanilla/textures/clutter/cup.dds").exists());
    let (s, ev) = also(request(&m, &inside), &spec(&inside, BOTH));
    assert_eq!(s.unwrap().exit_code(), 0);
    let dds_skip = ev.iter().any(|e| match &e.kind {
        EventKind::Warning(w) => w.code == engine::codes::Code::InDdsSkipped,
        EventKind::FileSkipped { code, .. } => *code == Some(engine::codes::Code::InDdsSkipped),
        _ => false,
    });
    assert!(!dds_skip);
    assert!(ev
        .iter()
        .all(|e| !e.path.as_deref().is_some_and(|p| p.contains("/out/"))));
}

#[test]
fn a_skipped_set_is_copied_nowhere_and_noted() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let mut sp = spec(&loc, BOTH);
    sp.cfg.skip = vec!["textures/pbr/arm/steel".into()];
    let s = also(request(&m, &loc), &sp).0.unwrap();
    assert!(loc.join("Mod PBR/textures/pbr/arm/steel.dds").exists());
    for f in ["Mod Vanilla", "Mod CM"] {
        let files = dds_files(&loc.join(f));
        assert!(files.iter().all(|f| !f.contains("steel")), "{f}: {files:?}");
    }
    assert_eq!(
        s.sets,
        vec![SetNote {
            id: "textures/pbr/arm/steel".into(),
            why: "skipped (Skip vanilla/CM for this set)".into()
        }]
    );
}

#[test]
fn vanilla_and_cm_job_keys_carry_their_folder_prefix() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let (s, ev) = also(request(&m, &loc), &spec(&loc, BOTH));
    s.unwrap();
    let done = keys_of(&ev, |k| matches!(k, EventKind::FileDone { .. }));
    for k in [
        "textures/clutter/cup.dds",
        "Mod Vanilla/textures/clutter/cup.dds",
        "Mod Vanilla/textures/arm/steel.dds",
        "Mod CM/textures/arm/steel_m.dds",
    ] {
        assert!(done.contains(&k.to_string()), "{k}: {done:?}");
    }
    // The CM phase keeps only the derived items: no event of the plain set.
    assert!(ev
        .iter()
        .filter_map(|e| e.job.as_deref())
        .all(|k| !k.starts_with("Mod CM/textures/clutter")));
}

#[test]
fn a_cs_only_set_override_fails_before_anything_is_written() {
    let (_d, m, loc) = project(cup);
    let mut req = request(&m, &loc);
    req.overrides.push(parse_set("format=bc6h_uf16").unwrap());
    let e = also(req, &spec(&loc, BOTH)).0.unwrap_err();
    assert_eq!(e.exit_code(), 2, "{e}");
    for f in ["Mod PBR", "Mod Vanilla", "Mod CM"] {
        assert!(!loc.join(f).exists(), "{f}");
    }
}

/// Cancels on the PBR phase's `batch_done`.
struct CancelOnPbrDone(CancelToken);

impl EventSink for CancelOnPbrDone {
    fn emit(&self, ev: &EngineEvent) {
        if matches!(ev.kind, EventKind::BatchDone { .. }) {
            self.0.cancel();
        }
    }
}

#[test]
fn cancel_after_the_pbr_phase_stops_the_rest() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let cancel = CancelToken::default();
    let s = also_with(
        request(&m, &loc),
        &spec(&loc, BOTH),
        Arc::new(CancelOnPbrDone(cancel.clone())),
        &cancel,
    )
    .unwrap();
    assert_eq!(s.cancelled_after, Some(Phase::Pbr));
    assert_eq!(s.phases.len(), 1);
    assert!(!loc.join("Mod Vanilla").exists());
    assert_eq!(s.exit_code(), 1);
}

// ---- the folder-name rule (Task 6 review: pairwise with the real project name, Windows names) ----

#[test]
fn a_custom_name_equal_to_another_folders_default_is_refused() {
    let (_d, m, loc) = project(cup);
    let mut sp = spec(&loc, BOTH);
    sp.cfg.names.cm = Some("mod vanilla".into());
    match also(request(&m, &loc), &sp).0 {
        Err(EngineError::Config(msg)) => assert!(msg.contains("export.names.cm"), "{msg}"),
        other => panic!("{other:?}"),
    }
    assert!(!loc.join("Mod PBR").exists());
}

#[test]
fn windows_illegal_and_reserved_folder_names_are_refused_by_key() {
    for (key, bad) in [
        ("pbr", "a:b"),
        ("vanilla", "what?"),
        ("cm", "x|y"),
        ("pbr", "CON"),
        ("vanilla", "nul.txt"),
        ("cm", "Com1"),
        ("cm", "LPT9"),
    ] {
        let mut c = ExportConfig::default();
        match key {
            "pbr" => c.names.pbr = Some(bad.into()),
            "vanilla" => c.names.vanilla = Some(bad.into()),
            _ => c.names.cm = Some(bad.into()),
        }
        let e = c.check().unwrap_err();
        assert!(e.contains(&format!("export.names.{key}")), "{bad}: {e}");
    }
    let mut c = ExportConfig::default();
    c.names.cm = Some("CONSOLE".into());
    c.check().unwrap();
}

#[test]
fn check_location_rules() {
    let d = tempfile::tempdir().unwrap();
    let m = d.path().join("mods/Mod");
    let loc = d.path().join("mods");
    let folders = |l: &Path| [l.join("Mod PBR"), l.join("Mod Vanilla"), l.join("Mod CM")];
    check_location(std::slice::from_ref(&m), &loc, &folders(&loc)).unwrap();
    assert!(check_location(std::slice::from_ref(&m), &m, &folders(&m)).is_err());
    let mut f = folders(&loc);
    f[1] = d.path().join("mods");
    assert!(check_location(std::slice::from_ref(&m), &loc, &f).is_err());
    let inside = m.join("out");
    check_location(std::slice::from_ref(&m), &inside, &folders(&inside)).unwrap();
    assert!(export_folder_problem(&m, &loc).is_some());
    assert!(export_folder_problem(&m, &m.join("x")).is_none());
}

#[test]
fn prefix_sink_prefixes_job_keys_only() {
    let inner = Arc::new(VecSink::default());
    let rep = Reporter::new(
        Arc::new(PrefixSink::new("Mod CM/".into(), inner.clone())),
        "b",
    );
    rep.emit_job(Some("textures/a.dds"), None, None, EventKind::FileStarted);
    rep.emit(None, None, EventKind::FileStarted);
    let ev = inner.take();
    assert_eq!(ev[0].job.as_deref(), Some("Mod CM/textures/a.dds"));
    assert_eq!(ev[1].job, None);
}

#[test]
fn derive_sets_skip_by_id() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let r = request(&m, &loc.join("Mod PBR"));
    let p = Engine::new()
        .unwrap()
        .plan(
            r,
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
        )
        .unwrap();
    let (sets, drop, notes) = derive_sets(&p, &BTreeSet::new());
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].id, "textures/pbr/arm/steel");
    assert!(drop.is_empty() && notes.is_empty());
    let (sets, drop, notes) = derive_sets(&p, &set(&["Textures/PBR/Arm/Steel"]));
    assert!(sets.is_empty());
    assert_eq!(drop.len(), 3);
    assert_eq!(notes.len(), 1);
}

/// Backlog T26: a PBR member that fails to load leaves its set out of the derive, with a note.
#[test]
fn derive_sets_leaves_out_a_set_with_a_failed_member() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
        std::fs::write(m.join("textures/pbr/arm/steel_rmaos.png"), b"not a png").unwrap();
    });
    let p = Engine::new()
        .unwrap()
        .plan(
            request(&m, &loc.join("Mod PBR")),
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
        )
        .unwrap();
    assert_eq!(p.failed.len(), 1, "{:?}", p.failed);
    let (sets, drop, notes) = derive_sets(&p, &BTreeSet::new());
    assert!(
        sets.is_empty(),
        "{:?}",
        sets.iter().map(|s| &s.id).collect::<Vec<_>>()
    );
    assert!(!drop.is_empty());
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].id, "textures/pbr/arm/steel");
    assert!(
        notes[0].why.contains("failed in the PBR export"),
        "{}",
        notes[0].why
    );
}

/// Backlog T26 (review): a set renamed by a `[sets]` edit is found through the final sets, not by file name.
#[test]
fn derive_sets_finds_a_renamed_set_with_a_failed_member() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        std::fs::write(m.join("textures/pbr/arm/steel_rmaos.png"), b"not a png").unwrap();
    });
    let mut r = request(&m, &loc.join("Mod PBR"));
    r.set_edits.push(engine::sets::SetEdit::Rename {
        from: "textures/pbr/arm/steel".into(),
        to: "textures/pbr/arm/iron".into(),
    });
    let p = Engine::new()
        .unwrap()
        .plan(
            r,
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
        )
        .unwrap();
    assert_eq!(p.failed.len(), 1, "{:?}", p.failed);
    let (sets, _, notes) = derive_sets(&p, &BTreeSet::new());
    assert!(
        sets.is_empty(),
        "{:?}",
        sets.iter().map(|s| &s.id).collect::<Vec<_>>()
    );
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].id, "textures/pbr/arm/iron");
}

/// Backlog T27: `helper.invert` on a raw cavity map reaches the derived set's cavity source.
#[test]
fn derive_sets_applies_a_cavity_maps_helper_invert() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        png(
            &m.join("textures/pbr/arm/steel_cavity.png"),
            16,
            16,
            [90, 90, 90, 255],
        );
    });
    png(
        &m.join("textures/pbr/arm/steel_curves.png"),
        16,
        16,
        [90, 90, 90, 255],
    );
    let curves = |sel: &str| {
        let mut r = request(&m, &loc.join("Mod PBR"));
        r.overrides.push(parse_set(sel).unwrap());
        let p = Engine::new()
            .unwrap()
            .plan(
                r,
                &Reporter::new(Arc::new(NullSink), "t"),
                &CancelToken::default(),
            )
            .unwrap();
        derive_sets(&p, &BTreeSet::new()).0[0]
            .curves
            .clone()
            .expect("curves map")
    };
    // `helper.read` on the curves map picks its channel; the plain curves map has none.
    assert!(matches!(
        curves("file:**/steel_curves.png.helper.read=g"),
        engine::pack::ChannelSource::Source {
            channel: Some(1),
            ..
        }
    ));
    assert!(matches!(
        curves("file:**/steel_curves.png.helper.invert=true"),
        engine::pack::ChannelSource::Source {
            invert: true,
            channel: None,
            ..
        }
    ));
    let cavity = |invert: bool| {
        let mut r = request(&m, &loc.join("Mod PBR"));
        if invert {
            r.overrides
                .push(parse_set("file:**/steel_cavity.png.helper.invert=true").unwrap());
        }
        let p = Engine::new()
            .unwrap()
            .plan(
                r,
                &Reporter::new(Arc::new(NullSink), "t"),
                &CancelToken::default(),
            )
            .unwrap();
        let (sets, ..) = derive_sets(&p, &BTreeSet::new());
        sets[0].cavity.clone().expect("cavity map")
    };
    assert_ne!(cavity(true), cavity(false));
    assert!(matches!(
        cavity(true),
        engine::pack::ChannelSource::Source { invert: true, .. }
    ));
}

/// Note PR4: the CM export reads a pre-packed `_rmaos` by physical channel (R roughness, G metallic, B AO, none
/// inverted) and a packed one through its recipe's sources (a glossiness inverted into roughness, metallic and AO
/// plain). Checks the serialised derived job's sources and the written complex `_m`: G = 1 − roughness, B = metallic,
/// R = gloss × metallic.
#[test]
fn derive_sets_read_the_rmaos_slots_by_physical_channel() {
    let cm_m = |build: &dyn Fn(&Path)| {
        let (_d, m, loc) = project(build);
        let (s, ev) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Cm]));
        assert_eq!(s.unwrap().exit_code(), 0);
        let job = ev
            .iter()
            .find_map(|e| match &e.kind {
                EventKind::FilePlanned { job }
                    if job.derive.is_some() && job.output.ends_with("textures/arm/steel_m.dds") =>
                {
                    Some(serde_json::to_value(&**job).unwrap())
                }
                _ => None,
            })
            .expect("a planned derived steel_m");
        let f = engine::dds::read_dds(
            &std::fs::read(loc.join("Mod CM/textures/arm/steel_m.dds")).unwrap(),
        )
        .unwrap();
        let (w, h, r) = f.levels[0].clone();
        let engine::decode::Decoded::Ldr(px) =
            engine::decode::decode_level(f.format, w, h, &f.data[r]).unwrap()
        else {
            panic!("steel_m: not LDR");
        };
        (job["derive"].clone(), px)
    };
    let near = |px: &[[u8; 4]], want: [u8; 3]| {
        for q in px {
            for c in 0..3 {
                assert!(q[c].abs_diff(want[c]) <= 2, "{q:?} vs {want:?}");
            }
        }
    };
    let source = |v: &serde_json::Value, file: &str, role: &str, invert: bool, ch: Option<u8>| {
        assert!(
            v["path"].as_str().unwrap().ends_with(file),
            "{v}: not {file}"
        );
        assert_eq!(
            (
                &v["role"],
                &v["invert"],
                v.get("channel").and_then(|c| c.as_u64())
            ),
            (&role.into(), &invert.into(), ch.map(u64::from)),
            "{v}"
        );
    };
    // Pre-packed R 100, G 180, B 150: G = 255 - 100, B = 180, R = 155 x 180 / 255.
    let (derive, px) = cm_m(&|m: &Path| {
        let d = m.join("textures/pbr/arm");
        png(&d.join("steel.png"), 16, 16, [200, 200, 200, 255]);
        png(&d.join("steel_n.png"), 16, 16, [128, 128, 255, 255]);
        png(&d.join("steel_rmaos.png"), 16, 16, [100, 180, 150, 255]);
    });
    for (slot, ch) in [("rough", 0), ("metal", 1), ("ao", 2)] {
        source(&derive[slot], "steel_rmaos.png", "rmaos", false, Some(ch));
    }
    near(&px, [109, 155, 180]);
    // Packed from gloss 60, metallic 230 and AO 150: G = 60, B = 230, R = 60 x 230 / 255.
    let (derive, px) = cm_m(&|m: &Path| {
        let d = m.join("textures/pbr/arm");
        png(&d.join("steel.png"), 16, 16, [200, 200, 200, 255]);
        png(&d.join("steel_n.png"), 16, 16, [128, 128, 255, 255]);
        png(&d.join("steel_glossiness.png"), 16, 16, [60, 60, 60, 255]);
        png(&d.join("steel_metallic.png"), 16, 16, [230, 230, 230, 255]);
        png(&d.join("steel_ao.png"), 16, 16, [150, 150, 150, 255]);
    });
    source(
        &derive["rough"],
        "steel_glossiness.png",
        "glossiness",
        true,
        None,
    );
    source(
        &derive["metal"],
        "steel_metallic.png",
        "metallic",
        false,
        None,
    );
    source(&derive["ao"], "steel_ao.png", "ao", false, None);
    near(&px, [54, 60, 230]);
}

// ---- Note FM: no zip, no sums file, no report; files the run did not write are noted ----

/// Every name in `loc` (not below it) but the opened folder `Mod`.
fn names_in(loc: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(loc)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "Mod")
        .collect();
    v.sort();
    v
}

#[test]
fn also_export_writes_no_zip_or_report() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    assert_eq!(names_in(&loc), ["Mod CM", "Mod PBR", "Mod Vanilla"]);
    assert_eq!(s.phases.len(), 3);
    assert_eq!(s.exit_code(), 0, "{:?}", s.notes);
    assert!(loc.join("Mod CM/textures/arm/steel_m.dds").exists());
    // A second, all up-to-date export writes nothing else either.
    also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    assert_eq!(names_in(&loc), ["Mod CM", "Mod PBR", "Mod Vanilla"]);
}

/// Final review I2: a file written into the PBR folder between the phases and the walk (the GUI's JSON) and passed as
/// `extra` is this run's, with no note; one not passed is noted. A path outside the PBR folder is ignored.
#[test]
fn extra_files_written_after_the_phases_are_not_noted() {
    let (_d, m, loc) = project(steel);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let start = || {
        start_also(
            &Engine::new().unwrap(),
            &engine::session::AnalysisCache::default(),
            request(&m, &loc),
            &sp,
            Arc::new(VecSink::default()),
            &CancelToken::default(),
        )
        .unwrap()
    };
    let json = loc.join("Mod PBR/PBRNIFPatcher/Mod.json");
    let note = format!("Mod PBR/PBRNIFPatcher/Mod.json: {NOT_WRITTEN}");
    let run = start();
    std::fs::create_dir_all(json.parent().unwrap()).unwrap();
    std::fs::write(&json, b"{}").unwrap();
    let outside = loc.join("elsewhere.json");
    let s = finish_also(run, &[json.clone(), outside], &CancelToken::default());
    assert!(!s.notes.contains(&note), "{:?}", s.notes);
    assert_eq!(s.exit_code(), 0, "{:?}", s.notes);
    let s = finish_also(start(), &[], &CancelToken::default());
    assert!(s.notes.contains(&note), "{:?}", s.notes);
}

/// Final review I1b (Note GI27): a file the GUI writes into the Vanilla folder after the phases (the XPMF profile copy)
/// and passes as `extra` is this run's, as the PBR folder's is.
#[test]
fn extra_files_in_the_vanilla_folder_are_not_noted() {
    let (_d, m, loc) = project(steel);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let run = start_also(
        &Engine::new().unwrap(),
        &engine::session::AnalysisCache::default(),
        request(&m, &loc),
        &sp,
        Arc::new(VecSink::default()),
        &CancelToken::default(),
    )
    .unwrap();
    let json = loc.join("Mod Vanilla/SKSE/Plugins/XPMF/tessalith_steel.json");
    std::fs::create_dir_all(json.parent().unwrap()).unwrap();
    std::fs::write(&json, b"{}").unwrap();
    let s = finish_also(run, &[json], &CancelToken::default());
    assert!(
        !s.notes.iter().any(|n| n.contains("tessalith_steel")),
        "{:?}",
        s.notes
    );
    assert_eq!(s.exit_code(), 0, "{:?}", s.notes);
}

#[test]
fn a_lone_file_counts_as_the_output_only_when_its_name_differs_in_ascii_case() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let van = loc.join("Mod Vanilla");
    std::fs::create_dir_all(van.join("Textures")).unwrap();
    let run = start_also(
        &Engine::new().unwrap(),
        &engine::session::AnalysisCache::default(),
        request(&m, &loc),
        &sp,
        Arc::new(VecSink::default()),
        &CancelToken::default(),
    )
    .unwrap();
    std::fs::write(van.join("Textures/Q.json"), b"{}").unwrap();
    // One folded key, two files on NTFS too: the recorded one is gone, so this one is somebody else's.
    std::fs::write(van.join("Textures/i\u{307}.json"), b"{}").unwrap();
    let extra = ["textures/q.json", "textures/İ.json"].map(|f| van.join(f));
    assert!(!extra[1].exists());
    let s = finish_also(run, &extra, &CancelToken::default());
    let left: Vec<_> = s.notes.iter().filter(|n| n.contains(NOT_WRITTEN)).collect();
    assert!(
        left.len() == 1 && left[0].contains("i\u{307}.json"),
        "{:?}",
        s.notes
    );
}

#[test]
fn a_foreign_file_with_the_same_folded_name_is_kept_and_noted() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let run = start_also(
        &Engine::new().unwrap(),
        &engine::session::AnalysisCache::default(),
        request(&m, &loc),
        &sp,
        Arc::new(VecSink::default()),
        &CancelToken::default(),
    )
    .unwrap();
    // These lower to the same key even on a volume that cannot create Rock.dds beside rock.dds.
    let written = loc.join("Mod Vanilla/İ.dds");
    let foreign = loc.join("Mod Vanilla/i\u{307}.dds");
    std::fs::write(&written, b"ours").unwrap();
    std::fs::File::create_new(&foreign).unwrap();
    std::fs::write(&foreign, b"theirs").unwrap();
    let s = finish_also(run, &[written], &CancelToken::default());
    assert!(
        s.notes
            .contains(&format!("Mod Vanilla/i\u{307}.dds: {NOT_WRITTEN}")),
        "{:?}",
        s.notes
    );
    assert!(!s.notes.iter().any(|n| n.contains("İ.dds")));
    assert_eq!(std::fs::read(foreign).unwrap(), b"theirs");
}

/// Final review I3 (Note FM: only the `NOT_WRITTEN` note is left): a file the run neither wrote nor found up to date
/// is kept and noted, in the folder that ran.
#[test]
fn a_file_this_run_did_not_write_is_kept_and_noted() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let mut sp = spec(&loc, BOTH);
    sp.cfg.legacy.keep_metal_brightness = true;
    also(request(&m, &loc), &sp).0.unwrap();
    let stale = "Mod CM/textures/arm/steel.dds";
    assert!(loc.join(stale).exists(), "the keep-metal CM diffuse");
    let unknown = "Mod Vanilla/textures/x.dds";
    std::fs::write(loc.join(unknown), b"mine").unwrap();

    sp.cfg.legacy.keep_metal_brightness = false;
    let s = also(request(&m, &loc), &sp).0.unwrap();
    assert_eq!(std::fs::read(loc.join(unknown)).unwrap(), b"mine");
    assert!(loc.join(stale).exists(), "never deleted");
    for f in [unknown, stale] {
        let want = format!("{f}: {NOT_WRITTEN}");
        assert!(s.notes.contains(&want), "{want}: {:?}", s.notes);
    }
    assert!(
        !s.notes.iter().any(|n| n.contains("steel_m.dds")),
        "{:?}",
        s.notes
    );
}

/// A cancel or a phase error leaves most files unreached, so none is noted.
#[test]
fn an_unfinished_export_notes_no_unwritten_file() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    std::fs::write(loc.join("Mod Vanilla/textures/x.dds"), b"mine").unwrap();
    let cancel = CancelToken::default();
    let s = also_with(
        request(&m, &loc),
        &spec(&loc, BOTH),
        Arc::new(CancelOnPbrDone(cancel.clone())),
        &cancel,
    )
    .unwrap();
    assert!(
        !s.notes.iter().any(|n| n.ends_with(NOT_WRITTEN)),
        "{:?}",
        s.notes
    );
    assert_eq!(s.exit_code(), 1);

    // A cancel after the phases, before the walk.
    let cancel = CancelToken::default();
    let run = start_also(
        &Engine::new().unwrap(),
        &engine::session::AnalysisCache::default(),
        request(&m, &loc),
        &spec(&loc, BOTH),
        Arc::new(VecSink::default()),
        &cancel,
    )
    .unwrap();
    cancel.cancel();
    let s = finish_also(run, &[], &cancel);
    assert!(
        !s.notes.iter().any(|n| n.ends_with(NOT_WRITTEN)),
        "{:?}",
        s.notes
    );
}

/// Note PX: a cancel while the folders are walked ends the walk at the next entry, and a walk cut short adds no note,
/// not even for the folder it had finished.
#[test]
fn a_cancel_stops_the_walk() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (_d, m, loc) = project(steel);
    let cancel = CancelToken::default();
    let run = start_also(
        &Engine::new().unwrap(),
        &engine::session::AnalysisCache::default(),
        request(&m, &loc),
        &spec(&loc, BOTH),
        Arc::new(VecSink::default()),
        &cancel,
    )
    .unwrap();
    let before = run.summary.notes.clone();
    std::fs::write(loc.join("Mod PBR/mine.txt"), b"mine").unwrap();
    let van = loc.join("Mod Vanilla");
    let seen: [Arc<AtomicBool>; 2] = Default::default();
    // `read_dir` promises no order: whichever of the two comes first cancels, and the other is never looked at.
    let _hooks = [0, 1].map(|i| {
        let file = van.join(format!("mine{i}.txt"));
        std::fs::write(&file, b"mine").unwrap();
        let (seen, cancel) = (seen[i].clone(), cancel.clone());
        engine::publish::on_walk_entry(&file, move || {
            seen.store(true, Ordering::SeqCst);
            cancel.cancel();
        })
    });
    let s = finish_also(run, &[], &cancel);
    let looked = seen.iter().filter(|s| s.load(Ordering::SeqCst)).count();
    assert_eq!(looked, 1, "the walk stops at the entry after the cancel");
    assert_eq!(s.notes, before);
}

/// Note PX: an empty folder has no entry to stop at, so the walk asks before it opens a folder too.
#[test]
fn a_cancel_stops_the_walk_between_empty_folders() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (_d, m, loc) = project(steel);
    let cancel = CancelToken::default();
    let run = start_also(
        &Engine::new().unwrap(),
        &engine::session::AnalysisCache::default(),
        request(&m, &loc),
        &spec(&loc, &[AlsoTarget::Vanilla]),
        Arc::new(VecSink::default()),
        &cancel,
    )
    .unwrap();
    let opened = Arc::new(AtomicUsize::new(0));
    let _hooks: Vec<_> = (0..50)
        .map(|i| {
            let folder = loc.join(format!("Mod Vanilla/empty/{i}"));
            std::fs::create_dir_all(&folder).unwrap();
            let (opened, cancel) = (opened.clone(), cancel.clone());
            engine::publish::on_walk_folder(&folder, move || {
                opened.fetch_add(1, Ordering::SeqCst);
                cancel.cancel();
            })
        })
        .collect();
    finish_also(run, &[], &cancel);
    assert_eq!(opened.load(Ordering::SeqCst), 1);
}

/// Note PX: an export refused after its PBR plan says what it did not make; one refused before it has nothing to list.
#[test]
fn a_refused_start_lists_what_it_did_not_make() {
    let (_d, m, loc) = project(cup);
    let start = |req: BatchRequest| {
        let engine = Engine::new().unwrap();
        let stopped = start_also_listed(
            &engine,
            &engine::session::AnalysisCache::default(),
            engine.check(req).unwrap(),
            &spec(&loc, BOTH),
            Arc::new(VecSink::default()),
            &CancelToken::default(),
        )
        .err()
        .expect("refused");
        let mut files: Vec<String> = (stopped.unmade.iter())
            .filter_map(|u| u.input.as_ref()?.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        files.sort();
        (stopped.error.exit_code(), files)
    };
    let mut req = request(&m, &loc);
    req.target = Some(Target::Vanilla.into());
    assert_eq!(start(req), (2, vec!["cup.png".into(), "cup_n.png".into()]));
    let mut req = request(&m, &loc);
    req.overrides.push(parse_set("format=bc6h_uf16").unwrap());
    assert_eq!(start(req), (2, vec![]), "its Vanilla preflight");
}
/// A dry run writes nothing and notes nothing.
#[test]
fn a_dry_run_writes_no_folder_and_notes_nothing() {
    let (_d, m, loc) = project(cup);
    let mut req = request(&m, &loc);
    req.dry_run = true;
    let s = also(req, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
    assert!(!loc.exists() || names_in(&loc).is_empty());
    assert!(
        s.notes.iter().all(|n| !n.ends_with(NOT_WRITTEN)),
        "{:?}",
        s.notes
    );
}

/// Task 13 M3 / final review I3: the CM text names the complex-grass stacks when a PBR grass set is exported.
#[test]
fn the_cm_text_names_the_grass_stacks() {
    let mut c = ExportConfig::default();
    assert_eq!(
        cm_lines(&c, false),
        [
            "Install the CM folder on top of the Vanilla folder.",
            "It holds only the `_m` files."
        ]
    );
    assert!(cm_lines(&c, true)[1].contains("complex-grass"));
    c.legacy.keep_metal_brightness = true;
    assert_eq!(cm_lines(&c, true).len(), 1);
    assert_eq!(
        cm_lines(&c, false),
        vec!["Install the CM folder on top of the Vanilla folder."]
    );
}

fn fake_dds(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"DDS not a real texture").unwrap();
}

/// A DDS-only PBR set `textures/pbr/arm/iron` (DERIVE-DDS-SOURCE).
fn iron(m: &Path) {
    for f in ["iron.dds", "iron_n.dds", "iron_rmaos.dds"] {
        fake_dds(&m.join("textures/pbr/arm").join(f));
    }
}

/// A set the Vanilla plan skips whole (here a DDS-only one) is a `SetNote` with the plan's reason; the others have none.
#[test]
fn a_set_the_vanilla_plan_skips_whole_is_noted() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        iron(m);
        cup(m);
    });
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    let iron = s
        .sets
        .iter()
        .find(|n| n.id.ends_with("textures/pbr/arm/iron"))
        .unwrap_or_else(|| panic!("{:?}", s.sets));
    assert!(iron.why.contains("is DDS"), "{iron:?}");
    assert!(
        s.sets.iter().all(|n| !n.id.ends_with("steel")),
        "{:?}",
        s.sets
    );
}

// ---- Task 9 fix round 1 (I1, M4, N1) ----

/// I1: a size mismatch only the CM `_m` meets (a `_p` of another aspect ratio) reaches the CM run: one `FileFailed`, a failed
/// count and a partial exit.
#[test]
fn a_cm_only_size_mismatch_fails_in_the_cm_phase() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        png(
            &m.join("textures/pbr/arm/steel_p.png"),
            32,
            16,
            [100, 100, 100, 255],
        );
    });
    let (s, ev) = also(request(&m, &loc), &spec(&loc, BOTH));
    let s = s.unwrap();
    assert_eq!(phase(&s, Phase::Vanilla).failed, 0, "{s:#?}");
    assert_eq!(phase(&s, Phase::Cm).failed, 1, "{s:#?}");
    let failed: Vec<String> = keys_of(&ev, |k| matches!(k, EventKind::FileFailed { .. }))
        .into_iter()
        .filter(|k| k.starts_with("Mod CM/"))
        .collect();
    assert_eq!(failed, ["Mod CM/textures/arm/steel_m.dds"], "{ev:#?}");
    // Every CM job key ends once.
    let mut ends = std::collections::BTreeMap::<String, u32>::new();
    for k in keys_of(&ev, |k| {
        matches!(
            k,
            EventKind::FileDone { .. }
                | EventKind::FileSkipped { .. }
                | EventKind::FileFailed { .. }
        )
    }) {
        if k.starts_with("Mod CM/") {
            *ends.entry(k).or_default() += 1;
        }
    }
    assert!(ends.values().all(|&n| n == 1), "{ends:?}");
    assert_eq!(s.exit_code(), 1);
}

/// N1: a PBR run that fails is recorded with its phase and exit code (here the PBR folder's name is taken by a file).
#[test]
fn a_failed_pbr_run_is_recorded_not_returned() {
    let (_d, m, loc) = project(cup);
    std::fs::write(loc.join("Mod PBR"), b"a file").unwrap();
    let (s, ev) = also(request(&m, &loc), &spec(&loc, BOTH));
    let s = s.unwrap();
    let (p, _, code) = s.error.clone().expect("the error is kept");
    assert_eq!((p, code), (Phase::Pbr, 3));
    assert_eq!(s.exit_code(), 3);
    assert!(!loc.join("Mod Vanilla").exists());
    assert!(ev.iter().any(|e| matches!(&e.kind,
        EventKind::Warning(w) if w.code == engine::codes::Code::AlsoPhaseFailed && w.message.contains("Pbr"))));
}

/// Final review I1: a set's `_curves` member reaches the Vanilla diffuse (spec step 3, CN3), and is not reported as
/// not converted.
#[test]
fn a_curves_member_changes_the_vanilla_diffuse() {
    let diffuse = |curves: bool| {
        let (_d, m, loc) = project(|m| {
            steel(m);
            if curves {
                png(
                    &m.join("textures/pbr/arm/steel_curves.png"),
                    16,
                    16,
                    [240, 240, 240, 255],
                );
            }
        });
        let (s, ev) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]));
        assert_eq!(s.unwrap().exit_code(), 0);
        let not_converted = ev.iter().any(|e| match &e.kind {
            EventKind::Warning(w) => w.code == engine::codes::Code::DeriveNotConverted,
            EventKind::FileSkipped { code, .. } => {
                *code == Some(engine::codes::Code::DeriveNotConverted)
            }
            _ => false,
        });
        assert!(!not_converted, "{curves}: {ev:#?}");
        std::fs::read(loc.join("Mod Vanilla/textures/arm/steel.dds")).unwrap()
    };
    assert_ne!(diffuse(false), diffuse(true));
}

/// Note GV2: a `_curves_generated` file (written by Tessalith 2.x) is still a source; the Also export reads it as the
/// set's `_curves`. A pin of existing behaviour: the engine no longer writes such files.
#[test]
fn curves_generated_reaches_also() {
    let diffuse = |curves: bool| {
        let (_d, m, loc) = project(|m| {
            steel(m);
            if curves {
                png(
                    &m.join("textures/pbr/arm/steel_curves_generated.png"),
                    16,
                    16,
                    [240, 240, 240, 255],
                );
            }
        });
        let (s, _ev) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]));
        assert_eq!(s.unwrap().exit_code(), 0);
        std::fs::read(loc.join("Mod Vanilla/textures/arm/steel.dds")).unwrap()
    };
    assert_ne!(diffuse(false), diffuse(true));
}

/// Note HQ6 (fix round 1): an Also export of a project opened at its `textures` folder writes under each folder's
/// `textures\`, and its walk finds every file the phases wrote (job keys get the prefix, `_sdc` below the folder is
/// skipped), so no file it wrote is noted as not written, on the first run or an up-to-date one.
#[test]
fn a_textures_root_notes_none_of_its_own_files() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    let root = m.join("textures");
    for run in 0..2 {
        let s = also(request(&root, &loc), &spec(&loc, BOTH)).0.unwrap();
        assert!(
            !s.notes.iter().any(|n| n.ends_with(NOT_WRITTEN)),
            "run {run}: {:?}",
            s.notes
        );
    }
    let all: Vec<String> = std::fs::read_dir(&loc)
        .unwrap()
        .flat_map(|e| dds_files(&e.unwrap().path()))
        .collect();
    assert!(
        all.iter().any(|f| f == "textures/pbr/arm/steel.dds"),
        "{all:?}"
    );
    assert!(all.iter().all(|f| f.starts_with("textures/")), "{all:?}");
}

/// Notes NS20, HQ1: a project opened inside `textures` keeps each phase's manifest under that phase's output root, below
/// its folder, so the twin's record is found there: the plain set is copied, then kept with an older twin. Catches a
/// record looked up in the outer folder: both files are encoded on their own.
#[test]
fn a_project_inside_textures_copies_and_keeps_its_twins() {
    for below in ["textures", "textures/clutter"] {
        let (_d, m, loc) = project(cup);
        let root = m.join(below);
        let sp = spec(&loc, &[AlsoTarget::Vanilla]);
        let s = also(request(&root, &loc), &sp).0.unwrap();
        let v = phase(&s, Phase::Vanilla);
        assert_eq!((s.copied, v.converted), (2, 0), "{below}: {s:#?}");
        // The project is named after the opened folder.
        let name = root.file_name().unwrap().to_str().unwrap();
        let key = CUP.strip_prefix(&format!("{below}/")).unwrap();
        for folder in ["PBR", "Vanilla"] {
            age(&loc.join(format!("{name} {folder}")).join(below), key);
        }
        let s = also(request(&root, &loc), &sp).0.unwrap();
        let v = phase(&s, Phase::Vanilla);
        assert_eq!(phase(&s, Phase::Pbr).kept_older_encode, 1, "{s:#?}");
        assert_eq!(
            (v.converted, v.kept_older_encode),
            (0, 1),
            "{below}: {s:#?}"
        );
    }
}

// ---- Note LY: a copy publishes through `publish`, so it never replaces a file it cannot show is its own ----

const CUP_N: &str = "textures/clutter/cup_n.dds";

/// Flip the last byte of `p` and restore its mtime, so its size and mtime still match a record made before. Returns the
/// bytes now there.
fn edit_in_place(p: &Path) -> Vec<u8> {
    let mtime = std::fs::metadata(p).unwrap().modified().unwrap();
    let mut b = std::fs::read(p).unwrap();
    let last = b.len() - 1;
    b[last] ^= 0xff;
    std::fs::write(p, &b).unwrap();
    std::fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    b
}

/// Another normal map, so the PBR twin of `cup_n` is encoded again with other bytes.
fn change_cup_n_source(m: &Path) {
    png(
        &m.join("textures/clutter/cup_n.png"),
        16,
        16,
        [100, 150, 255, 255],
    );
}

/// An Also export (Vanilla only) of `cup`, then `cup_n`'s copy edited in place with its size and mtime kept, then
/// `cup_n`'s source changed, so the next export re-encodes the twin and attempts the copy. Returns the project, the
/// copy's path and the edited bytes.
struct Edited {
    _dir: tempfile::TempDir,
    m: std::path::PathBuf,
    loc: std::path::PathBuf,
    copy: std::path::PathBuf,
    bytes: Vec<u8>,
}

fn an_edited_copy_and_a_new_twin() -> Edited {
    let (_dir, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let s = also(request(&m, &loc), &sp).0.unwrap();
    assert_eq!(s.copied, 2, "{s:#?}");
    let copy = loc.join("Mod Vanilla").join(CUP_N);
    let bytes = edit_in_place(&copy);
    change_cup_n_source(&m);
    Edited {
        _dir,
        m,
        loc,
        copy,
        bytes,
    }
}

/// Catches `write_atomic` for a first copy: it replaces the file that appeared between the look and the move.
#[test]
fn a_first_vanilla_copy_never_replaces_a_late_file() {
    let (_d, m, loc) = project(cup);
    let copy = loc.join("Mod Vanilla/textures/clutter/cup.dds");
    let late = copy.clone();
    let _hook = engine::publish::on_before_swap(&copy, move || {
        std::fs::write(&late, b"late").unwrap();
    });
    let (s, _) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]));
    let s = s.unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), b"late");
    let v = phase(&s, Phase::Vanilla);
    assert_eq!(v.not_written.len(), 1, "{s:#?}");
    assert_eq!(v.not_written[0].path, copy);
    assert_eq!(
        v.not_written[0].reason,
        engine::publish::NotWrittenReason::AppearedDuringExport
    );
    assert_eq!(s.copied, 1, "cup_n only");
}

/// The append fails after publication, past the manifest's preflight check.
#[test]
fn a_failed_append_removes_a_created_copy_and_keeps_a_replaced_one() {
    for replaced in [false, true] {
        let (_d, m, loc) = project(cup);
        let sp = spec(&loc, &[AlsoTarget::Vanilla]);
        let van = loc.join("Mod Vanilla");
        let copy = van.join(CUP_N);
        assert_eq!(also(request(&m, &loc), &sp).0.unwrap().copied, 2);
        let old = std::fs::read(&copy).unwrap();
        if replaced {
            change_cup_n_source(&m);
        } else {
            std::fs::remove_file(&copy).unwrap();
        }
        let path = Manifest::at(&van).path().to_owned();
        let _hook = engine::publish::on_after_publish(&copy, move || {
            std::fs::rename(&path, path.with_extension("saved")).unwrap();
            std::fs::create_dir(&path).unwrap();
        });
        let (s, ev) = also(request(&m, &loc), &sp);
        let s = s.unwrap();
        assert_eq!(
            (s.copied, phase(&s, Phase::Vanilla).failed),
            (0, 1),
            "{s:#?}"
        );
        let key = format!("Mod Vanilla/{CUP_N}");
        let errors: Vec<_> = ev
            .iter()
            .filter(|e| e.job.as_deref() == Some(&key))
            .filter_map(|e| match &e.kind {
                EventKind::FileFailed {
                    stage: Stage::Write,
                    error,
                } => Some(error),
                _ => None,
            })
            .collect();
        assert_eq!(errors.len(), 1, "{errors:?}");
        let error = errors[0];
        assert!(error.starts_with("manifest: "), "{error}");
        assert_eq!(
            error.ends_with("; the new file is kept without a record"),
            replaced,
            "{error}"
        );
        if replaced {
            let now = std::fs::read(&copy).unwrap();
            assert!(now != old && now == std::fs::read(loc.join("Mod PBR").join(CUP_N)).unwrap());
        } else {
            assert!(!copy.exists());
        }
    }
}

/// Catches `any` applied to a destination that was absent: `overwrite` would replace the late file.
#[test]
fn a_late_file_is_kept_even_under_overwrite() {
    let (_d, m, loc) = project(cup);
    let copy = loc.join("Mod Vanilla/textures/clutter/cup.dds");
    let late = copy.clone();
    let _hook = engine::publish::on_before_swap(&copy, move || {
        std::fs::write(&late, b"late").unwrap();
    });
    let mut req = request(&m, &loc);
    req.on_existing = OnExisting::Overwrite;
    let s = also(req, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), b"late");
    let v = phase(&s, Phase::Vanilla);
    assert_eq!(v.not_written.len(), 1, "{s:#?}");
    assert_eq!(
        v.not_written[0].reason,
        engine::publish::NotWrittenReason::AppearedDuringExport
    );
}

/// Catches the stamp-only `ours`: the edit kept the copy's size and mtime, so only its hash shows it changed.
#[test]
fn an_edited_vanilla_copy_is_kept_when_a_copy_is_attempted() {
    let Edited {
        _dir,
        m,
        loc,
        copy,
        bytes,
    } = an_edited_copy_and_a_new_twin();
    let (s, ev) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]));
    let s = s.unwrap();
    assert_eq!(
        phase(&s, Phase::Pbr).converted,
        1,
        "the twin is encoded again"
    );
    assert_eq!(std::fs::read(&copy).unwrap(), bytes, "the edit stays");
    let v = phase(&s, Phase::Vanilla);
    assert_eq!(v.not_written.len(), 1, "{s:#?}");
    assert_eq!(v.not_written[0].path, copy);
    assert_eq!(
        v.not_written[0].reason,
        engine::publish::NotWrittenReason::Changed
    );
    assert_eq!(s.copied, 0, "{s:#?}");
    let key = format!("Mod Vanilla/{CUP_N}");
    assert!(ev.iter().any(|e| e.job.as_deref() == Some(key.as_str())
        && matches!(&e.kind, EventKind::Warning(w) if w.code == engine::codes::Code::OutChangedExisting)));
}

/// Catches refusals added to the summary only after `batch_done` was emitted, and a refusal listed twice (the copy
/// summary's list added again when the phase's run summary already holds it).
#[test]
fn a_vanilla_phase_whose_only_refusal_is_a_copy_says_so_in_batch_done() {
    let Edited {
        _dir, m, loc, copy, ..
    } = an_edited_copy_and_a_new_twin();
    let (s, ev) = also(request(&m, &loc), &spec(&loc, &[AlsoTarget::Vanilla]));
    let s = s.unwrap();
    let key = format!("Mod Vanilla/{CUP_N}");
    let batch = ev
        .iter()
        .find(|e| {
            e.job.as_deref() == Some(key.as_str())
                && matches!(e.kind, EventKind::FileSkipped { .. })
        })
        .expect("the copy's skip event")
        .batch
        .clone();
    let listed: Vec<_> = ev
        .iter()
        .filter(|e| e.batch == batch)
        .filter_map(|e| match &e.kind {
            EventKind::BatchDone { not_written, .. } => Some(not_written.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(listed.len(), 1, "one batch_done for the phase");
    assert_eq!(listed[0].len(), 1, "{:?}", listed[0]);
    assert!(listed[0][0].path.ends_with(CUP_N), "{:?}", listed[0]);
    assert_eq!(s.combined().not_written.len(), 1, "{s:#?}");
    assert_eq!(s.combined().not_written[0].path, copy);
}

/// The request's overwrite scope reaches a copy: a foreign file at its path is written under `Foreign`, and under an
/// approval of its own hash by its exact path, and kept under an approval of another hash. Catches a copy that ignores
/// the scope (`Scoped::default()`), and an approval that degrades to a blanket overwrite.
#[test]
fn the_overwrite_scope_reaches_a_vanilla_copy() {
    let foreign = b"mine";
    let run = |scope: &dyn Fn(&Path) -> OverwriteScope| {
        let (_d, m, loc) = project(cup);
        let copy = loc.join("Mod Vanilla/textures/clutter/cup.dds");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::write(&copy, foreign).unwrap();
        let mut req = request(&m, &loc);
        req.overwrite = scope(&copy);
        let s = also(req, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
        (s, std::fs::read(&copy).unwrap() == foreign, copy, _d)
    };
    let approval = |sha: &[u8]| {
        let sha = engine::publish::sha256_hex(sha);
        move |p: &Path| {
            OverwriteScope::Approved(
                [(engine::publish::path_key(p), (p.to_path_buf(), sha.clone()))].into(),
            )
        }
    };
    let (s, kept, ..) = run(&|_| OverwriteScope::None);
    assert!(kept, "no scope keeps it");
    assert_eq!(phase(&s, Phase::Vanilla).not_written.len(), 1, "{s:#?}");
    let (s, kept, ..) = run(&|_| OverwriteScope::Foreign);
    assert!(!kept, "foreign writes it");
    assert!(phase(&s, Phase::Vanilla).not_written.is_empty(), "{s:#?}");
    assert_eq!(s.copied, 2, "{s:#?}");
    let (s, kept, ..) = run(&approval(foreign));
    assert!(!kept, "its own hash, by its exact path, writes it");
    assert!(phase(&s, Phase::Vanilla).not_written.is_empty(), "{s:#?}");
    let (s, kept, copy, _d) = run(&approval(b"other"));
    assert!(kept, "an approval of another hash keeps it");
    let v = phase(&s, Phase::Vanilla);
    assert_eq!(v.not_written.len(), 1, "{s:#?}");
    assert_eq!(v.not_written[0].path, copy);
    assert_eq!(
        v.not_written[0].reason,
        engine::publish::NotWrittenReason::ChangedSinceApproved
    );
}

/// P1: a record from before hashes (no `output_sha256`) vouches for a copy whose size and mtime still match it.
#[test]
fn a_hashless_vanilla_record_with_a_matching_stamp_is_replaced() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    also(request(&m, &loc), &sp).0.unwrap();
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let mut rec: ManifestRecord = serde_json::from_value(record(&van, CUP_N).raw).unwrap();
    assert!(rec.output_sha256.is_some() && rec.output_stamp.is_some());
    rec.output_sha256 = None;
    Manifest::at(&van).append(&rec).unwrap();
    let before = std::fs::read(van.join(CUP_N)).unwrap();
    change_cup_n_source(&m);
    let s = also(request(&m, &loc), &sp).0.unwrap();
    let v = phase(&s, Phase::Vanilla);
    assert!(v.not_written.is_empty(), "{s:#?}");
    assert_eq!(s.copied, 1, "{s:#?}");
    let now = std::fs::read(van.join(CUP_N)).unwrap();
    assert!(now != before, "the copy was written again");
    assert!(std::fs::read(pbr.join(CUP_N)).unwrap() == now);
    let after = record(&van, CUP_N);
    assert_eq!(
        after.output_sha256.as_deref(),
        Some(engine::publish::sha256_hex(&now).as_str())
    );
}

/// Catches a copy that looks at its destination again after reading its twin: a file that appeared during the twin read
/// is there by then, and `overwrite` would replace it. The first look found the path absent, so it is published
/// no-clobber.
#[test]
fn a_file_that_appears_during_the_twin_read_is_kept_even_under_overwrite() {
    let (_d, m, loc) = project(cup);
    let copy = loc.join("Mod Vanilla/textures/clutter/cup.dds");
    let late = copy.clone();
    let _hook = engine::publish::on_before_copy_read(&copy, move || {
        std::fs::create_dir_all(late.parent().unwrap()).unwrap();
        std::fs::write(&late, b"late").unwrap();
    });
    let mut req = request(&m, &loc);
    req.on_existing = OnExisting::Overwrite;
    let s = also(req, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), b"late");
    let v = phase(&s, Phase::Vanilla);
    assert_eq!(v.not_written.len(), 1, "{s:#?}");
    assert_eq!(v.not_written[0].path, copy);
    assert_eq!(
        v.not_written[0].reason,
        engine::publish::NotWrittenReason::AppearedDuringExport
    );
}

/// FS-C2: a copy whose record holds neither a hash nor a stamp cannot be shown to be Tessalith's, so it is kept and
/// listed `Unproven`. Catches the refusal listed as `Unrecorded` (as if the copy had no record at all).
#[test]
fn a_vanilla_record_with_neither_hash_nor_stamp_lists_the_copy_unproven() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    also(request(&m, &loc), &sp).0.unwrap();
    let van = loc.join("Mod Vanilla");
    let mut rec: ManifestRecord = serde_json::from_value(record(&van, CUP_N).raw).unwrap();
    rec.output_sha256 = None;
    rec.output_stamp = None;
    Manifest::at(&van).append(&rec).unwrap();
    let before = std::fs::read(van.join(CUP_N)).unwrap();
    change_cup_n_source(&m);
    let s = also(request(&m, &loc), &sp).0.unwrap();
    assert_eq!(std::fs::read(van.join(CUP_N)).unwrap(), before, "kept");
    let v = phase(&s, Phase::Vanilla);
    assert_eq!(v.not_written.len(), 1, "{s:#?}");
    assert_eq!(v.not_written[0].path, van.join(CUP_N));
    assert_eq!(
        v.not_written[0].reason,
        engine::publish::NotWrittenReason::Unproven
    );
}

/// Replaces the Vanilla manifest with a folder when the refused copy's skip event goes out, so the Vanilla run fails
/// before its `batch_done`.
struct BreakManifest {
    inner: Arc<VecSink>,
    key: String,
    manifest: std::path::PathBuf,
}

impl EventSink for BreakManifest {
    fn emit(&self, ev: &EngineEvent) {
        if ev.job.as_deref() == Some(self.key.as_str())
            && matches!(
                ev.kind,
                EventKind::FileSkipped {
                    kind: SkipKind::UnknownExisting,
                    ..
                }
            )
        {
            std::fs::remove_file(&self.manifest).unwrap();
            std::fs::create_dir(&self.manifest).unwrap();
        }
        self.inner.emit(ev);
    }
}

/// A copy's refusal reaches a terminal event even when the Vanilla run then fails before its `batch_done` (its manifest
/// cannot be read): the `ALSO-PHASE-FAILED` warning's `data.not_written` lists it once. Catches the carried list put
/// back into the summary only.
#[test]
fn a_copy_refusal_reaches_the_phase_failure_when_the_vanilla_run_fails() {
    let Edited {
        _dir, m, loc, copy, ..
    } = an_edited_copy_and_a_new_twin();
    let inner = Arc::new(VecSink::default());
    let sink = Arc::new(BreakManifest {
        inner: inner.clone(),
        key: format!("Mod Vanilla/{CUP_N}"),
        manifest: Manifest::at(&loc.join("Mod Vanilla")).path().to_path_buf(),
    });
    let s = also_with(
        request(&m, &loc),
        &spec(&loc, &[AlsoTarget::Vanilla]),
        sink,
        &CancelToken::default(),
    )
    .unwrap();
    let ev = inner.take();
    assert_eq!(
        s.error.as_ref().map(|e| e.0),
        Some(Phase::Vanilla),
        "{s:#?}"
    );
    let rows: Vec<_> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == engine::codes::Code::AlsoPhaseFailed => {
                Some(w.data["not_written"].clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 1, "one phase failure");
    let rows = rows[0].as_array().expect("the failure lists the refusal");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        rows[0]["path"].as_str().unwrap().ends_with(CUP_N),
        "{rows:?}"
    );
    assert_eq!(
        rows[0]["reason"],
        engine::publish::NotWrittenReason::Changed.to_string()
    );
    assert_eq!(s.combined().not_written.len(), 1, "{s:#?}");
    assert_eq!(s.combined().not_written[0].path, copy);
}

#[path = "currency/wire.rs"]
mod wire;

/// The raw record fields a copy keeps from its twin: all but the copy's own metadata and the encoder tags.
fn kept_fields(raw: &serde_json::Value) -> serde_json::Value {
    let mut raw = raw.clone();
    for key in [
        "output",
        "spelling",
        "ts",
        "copied_from",
        "output_stamp",
        "output_sha256",
        "encode_version",
        "encoders",
    ] {
        raw.as_object_mut().unwrap().remove(key);
    }
    raw
}

/// Today's bare encoder names for a copy that took the `std` route (Note NL5), typed here.
fn bare_std_encoders() -> serde_json::Value {
    serde_json::json!({
        "bc7enc_rdo": "b943862",
        "ispctc": "79ddbc9",
        "ispc": "1.32.0",
        "bc7e_patch": "0001-exact-opaque-alpha",
        "rgbcx_patch": "bc4-round-to-nearest+bc4-search+bc1-dual+bc4-guard-cut+bc1-alpha+bc1-perceptual",
        "bc7e_fixes": "bc7e-r1-std",
    })
}

/// The copy records its own bytes and exact spelling even when its current twin has a legacy record, and today's bare
/// encoder names (Note NL5). The twins are stock (`textures/terrain/` takes no direction weights, R2-2), so they are
/// copied: a BC7 `_n` under the released Remove profile whose tags are 3.3 spellings of today's names, and a BC1 whose
/// tags are the 3.3 cut's literals (its `0005-bc7e-fixes` is ignored off BC7). Each twin's `encoders` also holds a
/// member this build does not know, which the copy keeps beside the three names it rewrites.
#[test]
fn a_copy_records_the_hash_of_its_own_bytes() {
    const TERRAIN_N: &str = "textures/terrain/clutter/cup_n.dds";
    const TERRAIN_BC1: &str = "textures/terrain/clutter/cup.dds";
    const PATCH: &str = "0001-exact-opaque-alpha@sha256:a15f9db48ec502a0fefb0d93a40b7e9e704f099fc2a0e94fb1d136c57b3809d4";
    const RGBCX: &str = "bc4-round-to-nearest+bc4-search+bc1-dual+bc4-guard-cut+bc1-alpha+bc1-perceptual@sha256:14b2900111525b03f1fec6c3d1ae2df6e0024ab34818e3da6dd9dc035f963135";
    const UNKNOWN: (&str, &str) = ("later_tool", "x1");
    let released = include_str!("currency/released-bc7-normal-v330.json");
    let (_d, m, loc) = project(|m| {
        let d = m.join("textures/terrain/clutter");
        gradient(&d.join("cup.png"));
        png(&d.join("cup_n.png"), 16, 16, [128, 128, 255, 255]);
    });
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    // The released normal fixture has no alpha data.
    req.overrides.extend([
        parse_set("file:**/cup_n.png.alpha.policy=remove").unwrap(),
        parse_set("file:**/cup.png.format=bc1").unwrap(),
    ]);
    also(req.clone(), &sp).0.unwrap();
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let manifest = Manifest::at(&pbr);
    let mut records = manifest.read().unwrap();
    let old: serde_json::Value =
        serde_json::from_str(include_str!("currency/legacy-effort.json")).unwrap();
    let old = &old["records"]["bc7-normal-v330"];
    let other = engine::publish::sha256_hex(b"not the twin's bytes");
    {
        let twin = &mut records.get_mut(TERRAIN_N).unwrap().raw;
        let canonical: engine::config::Profile =
            serde_json::from_value(old["profile"].clone()).unwrap();
        assert_eq!(serde_json::to_value(&canonical).unwrap(), twin["profile"]);
        for key in [
            "profile",
            "profile_sha256",
            "engine_version",
            "encode_version",
        ] {
            twin[key] = old[key].clone();
        }
        // The twin stays current: an older arm would keep it and stop the copy (the `normal` arm moved in 3.5, NR3b).
        twin["encode_version"] =
            engine::manifest::encode_version(engine::config::Subtype::Normal).into();
        // A 3.2 record has no hash, so a copy that kept the twin's field would have none; one that names other bytes is
        // never copied (Note NS20).
        twin.as_object_mut()
            .unwrap()
            .remove("output_sha256")
            .unwrap();
        twin.as_object_mut().unwrap().remove("spelling").unwrap();
        twin["encoders"]["bc7e_patch"] = PATCH.into();
        twin["encoders"]["rgbcx_patch"] = RGBCX.into();
        twin["encoders"]["bc7e_fixes"] = format!("bc7e-r1-std@sha256:{other}").into();
        twin["encoders"][UNKNOWN.0] = UNKNOWN.1.into();
    }
    {
        let twin = &mut records.get_mut(TERRAIN_BC1).unwrap().raw;
        assert_eq!(twin["profile"]["format"], "bc1");
        twin["encoders"]["bc7e_patch"] = PATCH.into();
        twin["encoders"]["rgbcx_patch"] = RGBCX.into();
        twin["encoders"]["bc7e_fixes"] =
            "0005-bc7e-fixes@sha256:09482c99b3e37e7f06b6565f7932bf21042a68fdf0ce135db07e8bab09b0740d"
                .into();
        twin["encoders"][UNKNOWN.0] = UNKNOWN.1.into();
    }
    let twins: std::collections::BTreeMap<String, serde_json::Value> = [TERRAIN_N, TERRAIN_BC1]
        .map(|k| (k.to_string(), records[k].raw.clone()))
        .into_iter()
        .collect();
    let lines: String = records
        .into_values()
        .map(|entry| {
            if entry.output == TERRAIN_N {
                wire::seed(&entry.raw, released)
            } else {
                format!("{}\n", entry.raw)
            }
        })
        .collect();
    std::fs::write(manifest.path(), lines).unwrap();
    for key in [TERRAIN_N, TERRAIN_BC1] {
        std::fs::remove_file(van.join(key)).unwrap();
    }
    let s = also(req, &sp).0.unwrap();
    assert_eq!(phase(&s, Phase::Pbr).converted, 0, "the twins are current");
    assert_eq!(s.copied, 2, "{s:#?}");
    let lines = std::fs::read_to_string(Manifest::at(&van).path()).unwrap();
    for key in [TERRAIN_N, TERRAIN_BC1] {
        let now = std::fs::read(van.join(key)).unwrap();
        let (line, copy) = lines
            .lines()
            .rev()
            .map(|line| {
                (
                    line,
                    serde_json::from_str::<serde_json::Value>(line).unwrap(),
                )
            })
            .find(|(_, entry)| entry["output"] == key)
            .unwrap();
        assert_eq!(copy["spelling"], "exact", "{key}");
        let mut encoders = bare_std_encoders();
        encoders[UNKNOWN.0] = UNKNOWN.1.into();
        assert_eq!(copy["encoders"], encoders, "{key}");
        assert_eq!(kept_fields(&copy), kept_fields(&twins[key]), "{key}");
        assert!(!copy["copied_from"].is_null(), "{key}");
        let got = copy["output_sha256"].as_str();
        assert_eq!(got, Some(engine::publish::sha256_hex(&now).as_str()));
        if key == TERRAIN_N {
            wire::assert_members(line, released);
            assert_eq!(copy["profile"], old["profile"]);
            assert_eq!(copy["profile_sha256"], old["profile_sha256"]);
        }
    }
}

/// Note NL5, NR3b: a cs `_n` with its alpha removed at Default takes the weights (`bc7e-r1-nm`), and so does its
/// vanilla twin, so the twin is copied again. A vanilla export alone writes the same bytes. The same `_n` with data
/// alpha (`n_spec`, stock on both targets) is copied too.
#[test]
fn a_cs_normal_twin_is_copied_to_vanilla_again() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    req.overrides.extend([
        parse_set("file:**/cup_n.png.alpha.policy=remove").unwrap(),
        parse_set("file:**/cup_n.png.encoder.effort=default").unwrap(),
    ]);
    req.on_existing = OnExisting::IfChanged;
    also(req.clone(), &sp).0.unwrap();
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let twin = record(&pbr, CUP_N);
    assert_eq!(twin.raw["encoders"]["bc7e_fixes"], "bc7e-r1-nm");
    assert_eq!(twin.raw["profile"]["alpha"]["policy"], "remove");
    let copy = record(&van, CUP_N);
    assert!(!copy.raw["copied_from"].is_null(), "the twin is copied");
    assert_eq!(copy.raw["encoders"]["bc7e_fixes"], "bc7e-r1-nm");
    // A second run finds the twin current, and still encodes nothing from it.
    let s = also(req.clone(), &sp).0.unwrap();
    assert_eq!(phase(&s, Phase::Pbr).converted, 0, "the twin is current");
    assert!(!record(&van, CUP_N).raw["copied_from"].is_null());
    // A vanilla export alone writes the same bytes.
    let alone = tempfile::tempdir().unwrap();
    let mut vreq = req.clone();
    vreq.target = Some(Target::Vanilla.into());
    vreq.output_root = alone.path().to_path_buf();
    let engine = Engine::new().unwrap();
    let rep = Reporter::new(Arc::new(VecSink::default()), "vanilla alone");
    let cancel = CancelToken::default();
    let plan = engine.plan(vreq, &rep, &cancel).unwrap();
    engine.run(plan, &rep, &cancel).unwrap();
    assert!(
        std::fs::read(van.join(CUP_N)).unwrap() == std::fs::read(alone.path().join(CUP_N)).unwrap(),
        "the copy equals a vanilla export"
    );

    // Control: data alpha is `n_spec`, stock on both targets, so the twin is copied with its bytes.
    let (_d, m, loc) = project(cup);
    let mut req = request(&m, &loc);
    req.overrides
        .push(parse_set("file:**/cup_n.png.encoder.effort=default").unwrap());
    also(req, &sp_for(&loc)).0.unwrap();
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let twin = record(&pbr, CUP_N);
    assert_ne!(twin.raw["profile"]["alpha"]["policy"], "remove");
    assert_eq!(twin.raw["encoders"]["bc7e_fixes"], "bc7e-r1-std");
    assert!(
        !record(&van, CUP_N).raw["copied_from"].is_null(),
        "a stock twin is copied"
    );
    assert!(std::fs::read(van.join(CUP_N)).unwrap() == std::fs::read(pbr.join(CUP_N)).unwrap());
}

/// Note NN5 (plan D9): an Also copy keeps its twin's `bc6h_max` verbatim beside the names it rewrites (NL5). A BC6H
/// output itself is never copied: BC6H is written only under cs, so its Vanilla job is refused (`CFG-UNAVAILABLE`). So
/// this pins the copy on a stock BC7 twin whose record carries the member; BC7 currency never reads it.
#[test]
fn an_also_copy_carries_the_twin_tag() {
    // Never today's names: a copy that rewrote the tag with them would differ.
    const TAG: &str = "fork-bc6h-r0-ir+fork-bc6h-r0-hdr";
    let (_d, m, loc) = project(cup);
    let mut req = request(&m, &loc);
    req.overrides
        .push(parse_set("file:**/cup_n.png.encoder.effort=default").unwrap());
    let sp = sp_for(&loc);
    also(req.clone(), &sp).0.unwrap();
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let manifest = Manifest::at(&pbr);
    let mut records = manifest.read().unwrap();
    records.get_mut(CUP_N).unwrap().raw["encoders"]["bc6h_max"] = TAG.into();
    let lines: String = records
        .into_values()
        .map(|entry| format!("{}\n", entry.raw))
        .collect();
    std::fs::write(manifest.path(), lines).unwrap();
    std::fs::remove_file(van.join(CUP_N)).unwrap();
    let s = also(req, &sp).0.unwrap();
    assert_eq!(phase(&s, Phase::Pbr).converted, 0, "the twin is current");
    assert!(s.copied > 0, "{s:#?}");
    let copy = record(&van, CUP_N);
    assert!(!copy.raw["copied_from"].is_null());
    let mut encoders = bare_std_encoders();
    encoders["bc6h_max"] = TAG.into();
    assert_eq!(copy.raw["encoders"], encoders);
}

fn sp_for(loc: &Path) -> AlsoSpec {
    spec(loc, &[AlsoTarget::Vanilla])
}

#[test]

fn a_marked_bc1_diffuse_keeps_its_request_in_the_also_copy() {
    use engine::dds::{read_dds, DdsPixelFormat};

    let (_d, m, loc) = project(cup);
    let mut req = request(&m, &loc);
    req.overrides.extend([
        parse_set("file:cup.png.format=bc3").unwrap(),
        parse_set("file:cup.png.alpha.policy=remove").unwrap(),
    ]);
    let (summary, events) = also(req, &spec(&loc, BOTH));
    let s = summary.unwrap();
    assert_eq!(s.copied, 2, "{s:#?}");
    let key = "textures/clutter/cup.dds";
    for output_key in [key.to_string(), format!("Mod Vanilla/{key}")] {
        assert_eq!(
            events
                .iter()
                .filter(|e| {
                    e.job.as_deref() == Some(output_key.as_str())
                        && matches!(
                            &e.kind, EventKind::Warning(w)
                                if w.code == engine::codes::Code::FmtBc3AsBc1
                                    && w.severity == engine::codes::Severity::Info
                        )
                })
                .count(),
            1,
            "{output_key}"
        );
    }
    let (pbr, van) = (loc.join("Mod PBR"), loc.join("Mod Vanilla"));
    let bytes = std::fs::read(pbr.join(key)).unwrap();
    assert_eq!(bytes, std::fs::read(van.join(key)).unwrap());
    assert_eq!(
        read_dds(&bytes).unwrap().format,
        DdsPixelFormat::Bc1 { srgb: false }
    );
    let (twin, copy) = (record(&pbr, key), record(&van, key));
    assert!(!copy.raw["copied_from"].is_null());
    assert_eq!(
        copy.raw["copied_from"],
        serde_json::to_value(twin.output_stamp).unwrap()
    );
    for rec in [twin, copy] {
        assert_eq!(rec.raw["profile"]["format"], "bc1");
        assert_eq!(rec.raw["profile"]["format_requested"], "bc3");
    }
}

/// Note IP2: a BC5 PBR `_n` does not hand its format to the Vanilla `_n`. The export writes the PBR `_n` as BC5
/// UNORM and the Vanilla `_n` as BC7 UNORM with the bytes (specular alpha included) it has without the override.
#[test]
fn a_bc5_pbr_n_leaves_the_vanilla_n_bc7_with_its_specular_alpha() {
    use engine::dds::{read_dds, DdsPixelFormat};
    let van_n = |overrides: &[&str]| {
        let (_d, m, loc) = project(steel);
        let mut r = request(&m, &loc.join("Mod PBR"));
        r.overrides
            .extend(overrides.iter().map(|s| parse_set(s).unwrap()));
        let s = also(r, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
        assert!(
            s.error.is_none() && s.phases.iter().all(|(_, b)| b.failed == 0),
            "{s:#?}"
        );
        let pbr = std::fs::read(loc.join("Mod PBR/textures/pbr/arm/steel_n.dds")).unwrap();
        let van = std::fs::read(loc.join("Mod Vanilla/textures/arm/steel_n.dds")).unwrap();
        (pbr, van)
    };
    let bc7 = DdsPixelFormat::Bc7 { srgb: false };
    let (own, base) = van_n(&["file:**/steel_n.png.format=bc7"]);
    assert_eq!(read_dds(&own).unwrap().format, bc7);
    // The default (Note SG) and a chosen BC5.
    for overrides in [&[][..], &["file:**/steel_n.png.format=bc5"]] {
        let (own, van) = van_n(overrides);
        assert_eq!(read_dds(&own).unwrap().format, DdsPixelFormat::Bc5);
        assert_eq!(read_dds(&van).unwrap().format, bc7);
        assert_eq!(
            van, base,
            "the specular alpha and every byte are the preset's"
        );
    }
}

/// Note IP2 (T1-R2-02): a format aimed at the Vanilla output's own folded path (the PBR source does not match it) is
/// the destination's choice, so an acknowledged BC5 is written there.
#[test]
fn a_format_aimed_at_the_vanilla_n_alone_is_written() {
    use engine::dds::{read_dds, DdsPixelFormat};
    let (_d, m, loc) = project(steel);
    let mut r = request(&m, &loc.join("Mod PBR"));
    r.overrides
        .push(parse_set("file:textures/arm/steel_n.png.format=bc5").unwrap());
    r.allow.extend([
        engine::codes::Code::FmtBc5Normal,
        engine::codes::Code::LossAlphaData,
    ]);
    let s = also(r, &spec(&loc, &[AlsoTarget::Vanilla])).0.unwrap();
    assert!(s.error.is_none(), "{s:#?}");
    let van = std::fs::read(loc.join("Mod Vanilla/textures/arm/steel_n.dds")).unwrap();
    assert_eq!(read_dds(&van).unwrap().format, DdsPixelFormat::Bc5);
}

/// Note PY7: a pack refused for its `[files]` key failed, so Also makes nothing of its set (Note HS6). Catches a white
/// metallic that ends as a nonmetallic diffuse and a CM map without metal. The control is the set under a name that
/// clashes with none.
#[test]
fn a_set_refused_for_its_key_is_not_derived() {
    let texel = |p: &Path| {
        let f = std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let f = engine::dds::read_dds(&f).unwrap();
        let (w, h, range) = f.levels[0].clone();
        match engine::decode::decode_level(f.format, w, h, &f.data[range]).unwrap() {
            engine::decode::Decoded::Ldr(px) => px[0],
            engine::decode::Decoded::Hdr(_) => panic!("{}: not LDR", p.display()),
        }
    };
    for (base, clash) in [("rock", true), ("wall", false)] {
        let (_d, m, loc) = project(|m| {
            let at = |f: &str| m.join("textures/pbr").join(f);
            for f in ["src/rock.png", "src/other.png"] {
                png(&at(f), 16, 16, [200, 200, 200, 255]);
            }
            for f in ["src/rock_n.png", "src/other_n.png"] {
                png(&at(f), 16, 16, [128, 128, 255, 255]);
            }
            for f in ["src/rock_roughness.png", "maps/stone_roughness.png"] {
                png(&at(f), 16, 16, [128, 128, 128, 255]);
            }
            png(&at("src/rock_metallic.png"), 16, 16, [0, 0, 0, 255]);
            png(&at("maps/stone_metallic.png"), 16, 16, [255, 255, 255, 255]);
            let read_as = |f: &str, to: &str| {
                format!("[inputs.\"textures/pbr/src/{f}.png\"]\nas = \"textures/pbr/b/{to}.png\"\n")
            };
            let toml = read_as("other", base) + &read_as("other_n", &format!("{base}_n"));
            std::fs::write(m.join("sdc.toml"), toml).unwrap();
        });
        let mut req = request(&m, &loc);
        req.set_edits = ["roughness", "metallic"]
            .map(|r| engine::sets::SetEdit::Move {
                file: format!("textures/pbr/maps/stone_{r}.png"),
                to: format!("textures/pbr/b/{base}"),
            })
            .into();
        let (s, _) = also(req, &spec(&loc, BOTH));
        let s = s.unwrap();
        assert_eq!(s.exit_code() != 0, clash, "{base}: {:?}", s.combined());
        let derived = |folder: &str| dds_files(&loc.join(folder));
        let (van, cm) = (derived("Mod Vanilla"), derived("Mod CM"));
        let diffuse = |set: &str| texel(&loc.join(format!("Mod Vanilla/textures/{set}.dds")));
        let metal = |set: &str| texel(&loc.join(format!("Mod CM/textures/{set}_m.dds")))[2];
        assert!(metal("src/rock") < 8, "{base}: {}", metal("src/rock"));
        if clash {
            let of_set =
                |f: &&String| f.contains("/b/") || f.contains("stone") || f.contains("other");
            let made: Vec<_> = van.iter().chain(&cm).filter(of_set).collect();
            let cm_metal = cm
                .contains("textures/b/rock_m.dds")
                .then(|| metal("b/rock"));
            assert!(made.is_empty(), "{made:?}, metal {cm_metal:?}");
            let why = |n: &SetNote| n.id.ends_with("b/rock") && n.why.contains("1 map failed");
            assert!(s.sets.iter().any(why), "{:?}", s.sets);
        } else {
            assert!(metal("b/wall") > 247, "{}", metal("b/wall"));
            assert_ne!(diffuse("b/wall"), diffuse("src/rock"));
        }
    }
}

/// `--on-existing skip` keeps what the export before it wrote, on purpose: no file gets the not-written note.
#[test]
fn outputs_kept_by_on_existing_skip_get_no_note() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    let mut req = request(&m, &loc);
    req.on_existing = OnExisting::Skip;
    let s = also(req, &spec(&loc, BOTH)).0.unwrap();
    assert_eq!(s.combined().converted, 0, "{s:#?}");
    let noted: Vec<_> = (s.notes.iter())
        .filter(|n| n.ends_with(NOT_WRITTEN))
        .collect();
    assert!(noted.is_empty(), "{noted:#?}");
}

/// Two maps of a set on one output path: one is skipped, and the set is not derived from a default in its place.
#[test]
fn a_set_that_lost_a_map_to_a_taken_path_is_not_derived() {
    let (_d, m, loc) = project(steel);
    let mut req = request(&m, &loc);
    let key = engine::sets::OutputKey::File("textures/pbr/arm/steel_rmaos.png".into());
    req.output_paths
        .insert(key, "textures/pbr/arm/steel.dds".into());
    let s = also(req, &spec(&loc, BOTH)).0.unwrap();
    let pbr = phase(&s, Phase::Pbr);
    assert_eq!(pbr.failed, 0, "premise: {s:#?}");
    assert!(
        (s.sets.iter()).any(|n| n.why.starts_with("not derived: ") && n.why.contains("failed")),
        "{:#?}",
        s.sets
    );
    let van = dds_files(&loc.join("Mod Vanilla"));
    assert!(van.iter().all(|f| !f.contains("steel")), "{van:?}");
}

/// Two files for one slot are both skipped, so the set is not derived without that map either.
#[test]
fn a_set_with_two_files_for_a_slot_is_not_derived() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        raw_tga(&m.join("textures/pbr/arm/steel_n.tga"));
    });
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    let van = dds_files(&loc.join("Mod Vanilla"));
    assert!(van.is_empty(), "{van:?} {:#?}", s.sets);
}

/// The derivation reads no `_g`, so two files for it take nothing from the derived set.
#[test]
fn a_set_with_two_emissive_files_is_still_derived() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        png(
            &m.join("textures/pbr/arm/steel_g.png"),
            16,
            16,
            [90, 90, 90, 255],
        );
        raw_tga(&m.join("textures/pbr/arm/steel_g.tga"));
    });
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    let van = dds_files(&loc.join("Mod Vanilla"));
    assert!(
        van.iter().any(|f| f.ends_with("steel.dds")),
        "{van:?} {:#?}",
        s.sets
    );
}

/// Each of two folders that cannot be read is listed once over the three phases.
#[test]
fn two_unreadable_folders_are_listed_once_each() {
    let (_d, m, loc) = project(cup);
    let locked = ["locked", "shut"].map(|n| m.join("textures").join(n));
    for l in &locked {
        std::fs::create_dir_all(l).unwrap();
    }
    let icacls = |p: &Path, args: &[&str]| {
        let ok = std::process::Command::new("icacls")
            .arg(p)
            .args(args)
            .status()
            .unwrap();
        assert!(ok.success());
    };
    for l in &locked {
        icacls(l, &["/deny", "*S-1-1-0:(OI)(CI)(RX)"]);
    }
    let effective = locked.iter().all(|l| std::fs::read_dir(l).is_err());
    let r = also(request(&m, &loc), &spec(&loc, BOTH)).0;
    for l in &locked {
        icacls(l, &["/remove:d", "*S-1-1-0"]);
    }
    if !effective {
        eprintln!("skipped: ACL deny had no effect for this account");
        return;
    }
    let s = r.unwrap();
    let listed: Vec<&str> = (s.unmade.iter())
        .chain(s.phases.iter().flat_map(|(_, p)| &p.unmade))
        .filter(|u| u.why == engine::unmade::Why::Unreadable)
        .map(|u| u.reason.split_once(": ").unwrap().0)
        .collect();
    assert_eq!(listed.len(), 2, "{listed:#?}");
}

#[test]
fn skipped_helper_targets_distinguish_folders() {
    use std::fmt::Write as _;
    let (_d, m, loc) = project(|m| {
        let mut config = String::new();
        for name in ["a", "b"] {
            let folder = m.join("textures").join(name);
            gradient(&folder.join("cup.png"));
            png(&folder.join("cup_mask.png"), 16, 16, [90, 90, 90, 255]);
            writeln!(
                config,
                "[files.\"textures/{name}/cup_mask\"]\nhelper.role = \"specular\"\nhelper.fills = [\"diffuse.a\", \"rmaos.a\"]"
            ).unwrap();
        }
        std::fs::write(m.join("sdc.toml"), config).unwrap();
    });
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    assert!(s.error.is_none(), "{s:#?}");
    let lines = s.helper_lines;
    assert_eq!(lines.len(), 2, "{lines:?}");
    for name in ["a", "b"] {
        let target = format!("{name}/cup_mask.png: rmaos.a not filled:");
        assert!(lines.iter().any(|l| l.contains(&target)), "{lines:?}");
    }
}

/// Note NW4: a hand-set fill target that only the Vanilla plan has no job for is said once, as the PBR plan's are.
#[test]
fn a_fill_target_the_vanilla_phase_skips_is_named() {
    let (_d, m, loc) = project(|m| {
        cup(m);
        let d = m.join("textures/clutter");
        png(&d.join("cup_mask.png"), 16, 16, [90, 90, 90, 255]);
        std::fs::write(
            m.join("sdc.toml"),
            "[files.\"textures/clutter/cup_mask\"]\nhelper.role = \"specular\"\nhelper.fills = [\"diffuse.a\", \"rmaos.a\"]\n",
        )
        .unwrap();
    });
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    let lines = &s.helper_lines;
    let want = "helper cup_mask.png: rmaos.a not filled: the vanilla target packs no _rmaos";
    assert_eq!(lines.iter().filter(|l| *l == want).count(), 1, "{lines:#?}");
    assert_eq!(lines.len(), 1, "{lines:#?}");
}

#[test]
fn also_inside_nested_textures_keeps_the_first_layout() {
    let d = tempfile::tempdir().unwrap();
    let m = d.path().join("Mod/textures/armor");
    gradient(&m.join("cup.png"));
    let loc = m.join("textures/build");
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    for pass in 1..=2 {
        let req = request(&m, &loc);
        assert!(req.own_exports.is_empty());
        let s = also(req, &sp).0.unwrap();
        assert_eq!(s.exit_code(), 0, "{s:#?}");
        for folder in &s.folders[..2] {
            let root = folder.join("textures/armor");
            assert!(root.join("cup.dds").is_file(), "pass {pass}: {folder:?}");
            assert!(Manifest::at(&root).path().is_file());
            assert!(!folder.join("cup.dds").exists());
        }
        if pass == 2 {
            assert_eq!(s.combined().up_to_date, 2, "{s:#?}");
        }
    }
}

#[test]
fn also_inside_nested_textures_keeps_existing_manifest_roots() {
    for split in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let m = d.path().join("Mod/textures/armor");
        gradient(&m.join("cup.png"));
        let loc = m.join("textures/build");
        std::fs::create_dir_all(&loc).unwrap();
        let other = m.join("textures/other.txt");
        std::fs::write(&other, b"other").unwrap();
        let sp = spec(&loc, &[AlsoTarget::Vanilla]);
        let mut req = request(&m, &loc);
        req.overrides.clear();
        let s = also(req.clone(), &sp).0.unwrap();
        assert_eq!(s.exit_code(), 0);
        std::fs::remove_file(other).unwrap();
        // A first convert could leave only PBR under the prefix. A later one used flat roots.
        if split {
            let pbr = &s.folders[0];
            let prefixed = pbr.join("textures/armor");
            std::fs::create_dir_all(&prefixed).unwrap();
            for name in ["_sdc", "cup.dds"] {
                std::fs::rename(pbr.join(name), prefixed.join(name)).unwrap();
            }
        }
        let before = dds_files(&loc);
        let s = also(req, &sp).0.unwrap();
        assert_eq!(s.exit_code(), 0, "{s:#?}");
        assert_eq!(s.combined().up_to_date, 2, "{s:#?}");
        assert_eq!(dds_files(&loc), before);
    }
}

/// A second export writes nothing and lists no file of its own as a leftover.
#[test]
fn a_second_export_lists_no_file_of_its_own() {
    // `cup` is copied between folders, `steel` derived.
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
    });
    also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
    let own = |n: &&String| n.contains(engine::also::NOT_WRITTEN);
    assert_eq!(s.notes.iter().filter(own).count(), 0, "{:#?}", s.notes);
}

/// Note SW2: a duplicate's role is the one `[inputs]` gives it.
#[test]
fn a_duplicates_role_is_the_one_inputs_gives_it() {
    let steel_set = |from: &str, to: &str, packed: bool| {
        let (_d, m, loc) = project(|m| {
            steel(m);
            let d = m.join("textures/pbr/arm");
            if !packed {
                std::fs::remove_file(d.join("steel_rmaos.png")).unwrap();
            }
            png(
                &d.join(format!("steel_{from}.png")),
                16,
                16,
                [90, 90, 90, 255],
            );
            raw_tga(&d.join(format!("steel_{from}.tga")));
            let entry = |ext: &str| {
                format!("[inputs.\"textures/pbr/arm/steel_{from}.{ext}\"]\nas = \"textures/pbr/arm/steel_{to}.{ext}\"\n")
            };
            std::fs::write(m.join("sdc.toml"), entry("png") + &entry("tga")).unwrap();
        });
        let s = also(request(&m, &loc), &spec(&loc, BOTH)).0.unwrap();
        let van = dds_files(&loc.join("Mod Vanilla"));
        (
            van.iter().any(|f| f.ends_with("steel.dds")),
            format!("{:#?}", s.sets),
        )
    };
    let (derived, sets) = steel_set("g", "rmaos", false);
    assert!(!derived, "two packed maps read as such: {sets}");
    let (derived, sets) = steel_set("ao", "g", true);
    assert!(derived, "two emissive maps read as such: {sets}");
}

#[test]
fn trial_cancelled_dry_copy() {
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let mut req = request(&m, &loc);
    assert_eq!(also(req.clone(), &sp).0.unwrap().exit_code(), 0);
    req.dry_run = true;
    let copies = also(req.clone(), &sp).0.unwrap().copied;
    assert!(copies > 0);
    let cancel = CancelToken::default();
    let token = cancel.clone();
    let _hook = engine::publish::on_before_copies(&loc.join("Mod Vanilla"), move || token.cancel());
    let s = also_with(req, &sp, Arc::new(VecSink::default()), &cancel).unwrap();
    let van = &s.phases[1].1;
    assert!(van.cancelled.len() >= copies as usize);
    assert_eq!((s.copied, van.ready), (0, 0));
}
