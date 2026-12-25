//! Note RE: an output that only got a new name is copied from its old file instead of being encoded again. "Nothing is
//! encoded" is read from the events: the encoder reports `Progress` at `Compress` for each mip it writes.
use engine::api::*;
use engine::codes::Code;
use engine::config::Target;
use engine::edge_evidence::EdgeEvidence;
use engine::events::*;
use engine::manifest::Manifest;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, SourceStamp};
use engine::publish::{path_key, sha256_hex, NotWrittenReason};
use engine::visits::{self, Row};
use image::{ImageBuffer, Rgb};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const OLD: &str = "textures/a/bake_1001_n.dds";
const NEW: &str = "textures/a/head_n.dds";

/// A bumpy 32x32 image; `seed` moves its bytes.
fn put(dir: &Path, rel: &str, seed: u32) -> PathBuf {
    let path = dir.join("in").join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(32, 32, |x, y| {
        let at = |v: u32| 96 + ((v * 7 + seed * 13) % 64) as u8;
        Rgb([at(x + y / 3), at(y), 220])
    })
    .save(&path)
    .unwrap();
    path
}

fn rename(dir: &Path, from: &str, to: &str) {
    let at = |rel: &str| dir.join("in").join(rel);
    std::fs::create_dir_all(at(to).parent().unwrap()).unwrap();
    std::fs::rename(at(from), at(to)).unwrap();
}

fn request(dir: &Path) -> BatchRequest {
    let mut r = BatchRequest::new(vec![dir.join("in")], dir.join("out"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.overrides = vec![
        parse_set("file:**/*_d.png.subtype=diffuse").unwrap(),
        parse_set("encoder.effort=ultrafast").unwrap(),
    ];
    r
}

fn set(mut r: BatchRequest, sets: &[&str]) -> BatchRequest {
    r.overrides
        .extend(sets.iter().map(|s| parse_set(s).unwrap()));
    r
}

fn run(req: BatchRequest) -> (BatchSummary, Vec<EngineEvent>) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    let s = e.run(plan, &rep, &CancelToken::default()).unwrap();
    (s, sink.take())
}

/// The outputs the encoder compressed a mip of.
fn encoded(ev: &[EngineEvent]) -> BTreeSet<&str> {
    ev.iter()
        .filter(|e| {
            matches!(
                e.kind,
                EventKind::Progress {
                    stage: Stage::Compress,
                    ..
                }
            )
        })
        .filter_map(|e| e.job.as_deref())
        .collect()
}

/// Each copied output and the file name it was copied from, as the JSON stream says it.
fn copied(ev: &[EngineEvent]) -> Vec<(String, String)> {
    let mut all: Vec<_> = ev
        .iter()
        .filter(|e| matches!(e.kind, EventKind::FileDone { .. }))
        .filter_map(|e| {
            let v = serde_json::to_value(e).unwrap();
            let from = v.get("copied_from")?.as_str()?.to_owned();
            let name = from.rsplit('/').next().unwrap().to_owned();
            Some((e.job.clone()?, name))
        })
        .collect();
    all.sort();
    all
}

fn copies(s: &BatchSummary) -> u64 {
    serde_json::to_value(s).unwrap()["copied"]
        .as_u64()
        .unwrap_or(0)
}

fn out(dir: &Path, rel: &str) -> PathBuf {
    dir.join("out").join(rel)
}

fn read(dir: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(out(dir, rel)).unwrap()
}

fn record(dir: &Path, rel: &str) -> Value {
    Manifest::at(&dir.join("out")).read().unwrap()[rel]
        .raw
        .clone()
}

/// Rewrites `rel`'s record with `edit`, as another version or a hand edit would have left it.
fn edit_record(dir: &Path, rel: &str, edit: impl Fn(&mut Value)) {
    let path = dir.join("out/_sdc/manifest.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut found = false;
    let lines: String = text
        .lines()
        .map(|l| {
            let mut v: Value = serde_json::from_str(l).unwrap();
            if v["output"] == rel {
                found = true;
                edit(&mut v);
            }
            format!("{v}\n")
        })
        .collect();
    assert!(found, "no record of {rel}");
    std::fs::write(path, lines).unwrap();
}

/// `bake_1001_n` exported by `first`, then its source renamed to `head_n`.
fn renamed_with(first: impl Fn(BatchRequest) -> BatchRequest) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/a/bake_1001_n.png", 1);
    let (s, ev) = run(first(request(d.path())));
    assert_eq!((s.converted, s.failed), (1, 0), "{ev:#?}");
    rename(
        d.path(),
        "textures/a/bake_1001_n.png",
        "textures/a/head_n.png",
    );
    d
}

fn renamed() -> tempfile::TempDir {
    renamed_with(|r| r)
}

type Case = (&'static str, tempfile::TempDir, BatchRequest);

/// Each case encodes `head_n` and leaves `bake_1001_n.dds` as it is. All run, so a failure names every wrong one.
fn assert_encoded(cases: Vec<Case>) {
    let wrong: Vec<_> = cases
        .into_iter()
        .filter_map(|(what, d, req)| {
            let old = std::fs::read(out(d.path(), OLD)).ok();
            let (s, ev) = run(req);
            let seen = (s.converted, s.failed, copies(&s), encoded(&ev));
            let kept = std::fs::read(out(d.path(), OLD)).ok() == old;
            (seen != (1, 0, 0, [NEW].into()) || !kept).then_some(what)
        })
        .collect();
    assert!(wrong.is_empty(), "not encoded as before: {wrong:?}");
}

/// `renamed()` after `change`, exported again by the plain request.
fn case(what: &'static str, change: impl FnOnce(&Path)) -> Case {
    let d = renamed();
    change(d.path());
    let req = request(d.path());
    (what, d, req)
}

#[test]
fn a_renamed_set_is_copied_not_encoded() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    put(d, "textures/a/bake_1001_d.png", 1);
    put(d, "textures/a/bake_1001_n.png", 2);
    let (s, _) = run(request(d));
    assert_eq!((s.converted, copies(&s)), (2, 0));
    let olds = ["textures/a/bake_1001_d.dds", OLD];
    let news = ["textures/a/head_d.dds", NEW];
    let before = olds.map(|o| (read(d, o), SourceStamp::of(&out(d, o)), record(d, o)));
    for map in ["d", "n"] {
        let at = |set: &str| format!("textures/a/{set}_{map}.png");
        rename(d, &at("bake_1001"), &at("head"));
    }
    let (s, ev) = run(request(d));
    assert_eq!(encoded(&ev), BTreeSet::new(), "nothing is encoded");
    assert_eq!(
        (s.converted, copies(&s), s.up_to_date, s.exit_code()),
        (2, 2, 0, 0)
    );
    assert_eq!(
        copied(&ev),
        [
            (news[0].to_owned(), "bake_1001_d.dds".to_owned()),
            (news[1].to_owned(), "bake_1001_n.dds".to_owned())
        ]
    );
    for ((old, new), (bytes, stamp, was)) in olds.iter().zip(news).zip(&before) {
        assert!(read(d, new) == *bytes, "{new} holds the old bytes");
        assert!(read(d, old) == *bytes, "{old} is untouched");
        assert_eq!(SourceStamp::of(&out(d, old)), *stamp, "{old} is untouched");
        assert_eq!(record(d, old), *was, "{old} keeps its record");
        let r = record(d, new);
        let source = r["source"].as_str().unwrap();
        assert!(source.contains("/head_"), "{source}");
        assert_eq!(r["output_sha256"], sha256_hex(bytes));
        assert_eq!(
            r["output_stamp"],
            serde_json::to_value(SourceStamp::of(&out(d, new))).unwrap()
        );
        // `copied_from` marks an Also copy, which follows its PBR twin.
        assert!(r["copied_from"].is_null(), "{r:#}");
        for same in ["profile_sha256", "source_sha256", "encoders", "isa"] {
            assert_eq!(r[same], was[same], "{same}");
        }
    }
    let (s, ev) = run(request(d));
    assert_eq!((s.converted, s.up_to_date), (0, 2), "{ev:#?}");
}

#[test]
fn two_outputs_are_copied_from_one_old_file() {
    let d = renamed();
    let d = d.path();
    let from = d.join("in/textures/a/head_n.png");
    std::fs::copy(&from, d.join("in/textures/a/body_n.png")).unwrap();
    let (s, ev) = run(request(d));
    assert_eq!(encoded(&ev), BTreeSet::new());
    assert_eq!((s.converted, copies(&s)), (2, 2));
    assert!(read(d, NEW) == read(d, OLD));
    assert!(read(d, "textures/a/body_n.dds") == read(d, OLD));
}

/// The old file is read inside the export folder also where the project is opened inside `textures`, whose output root
/// lies below it (Note HQ1).
#[test]
fn an_output_beside_the_output_root_is_copied() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    put(d, "textures/a/bake_1001_n.png", 1);
    let req = |input: &str, output: &str| {
        let mut r = BatchRequest::new(vec![d.join("in/textures/a")], d.join("out"), Target::Cs);
        r.recursive = true;
        r.accept = AcceptSuggestions::High;
        r.output_paths
            .insert(engine::sets::OutputKey::File(input.into()), output.into());
        assert!(r.export_root.is_some());
        set(r, &["encoder.effort=ultrafast"])
    };
    let old = "textures/pbr/bake_1001_n.dds";
    run(req("bake_1001_n.png", old));
    let bytes = read(d, old);
    rename(d, "textures/a/bake_1001_n.png", "textures/a/head_n.png");
    let (s, ev) = run(req("head_n.png", "textures/pbr/head_n.dds"));
    assert_eq!((s.converted, copies(&s)), (1, 1), "{ev:#?}");
    assert_eq!(encoded(&ev), BTreeSet::new());
    assert!(read(d, "textures/pbr/head_n.dds") == bytes);
}

/// A validating run checks the copy as it checks an encode, and an old file nobody validated is no candidate for it.
#[test]
fn a_validating_run_checks_the_copy() {
    let validating = |mut r: BatchRequest| {
        r.validate = true;
        r
    };
    let summary = |ev: &[EngineEvent]| {
        ev.iter()
            .find_map(|e| match &e.kind {
                EventKind::FileDone { validation, .. } => Some(validation.clone()),
                _ => None,
            })
            .unwrap()
    };
    let d = renamed_with(validating);
    let (s, ev) = run(validating(request(d.path())));
    assert_eq!((copies(&s), encoded(&ev).len()), (1, 0), "{ev:#?}");
    let checked = summary(&ev);
    assert!(checked.passed && !checked.skipped && checked.min_mip_psnr_db.is_some());
    assert_eq!(
        serde_json::to_value(&checked).unwrap(),
        record(d.path(), OLD)["validation"]
    );
    // Without `--validate` the copy is recorded as unchecked, as an encode is.
    std::fs::remove_file(out(d.path(), NEW)).unwrap();
    let (s, ev) = run(request(d.path()));
    assert_eq!(copies(&s), 1);
    let unchecked = summary(&ev);
    assert!(unchecked.skipped);
    assert_eq!(unchecked.levels, checked.levels);

    let d = renamed();
    let req = validating(request(d.path()));
    assert_encoded(vec![("never validated", d, req)]);
}

#[test]
fn a_copy_still_warns_about_low_detail() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    let mut s = 7u64;
    let small: Vec<u8> = (0..512 * 512 * 3)
        .map(|_| {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (s >> 56) as u8
        })
        .collect();
    std::fs::create_dir_all(d.join("in")).unwrap();
    ImageBuffer::from_fn(1024, 1024, |x, y| {
        let i = ((y / 2 * 512 + x / 2) * 3) as usize;
        Rgb([small[i], small[i + 1], small[i + 2]])
    })
    .save(d.join("in/bake_1001_d.png"))
    .unwrap();
    let req = || {
        let mut r = request(d);
        r.low_detail = LowDetailMode::Warn;
        r
    };
    let warned = |ev: &[EngineEvent]| {
        ev.iter()
            .filter(|e| matches!(&e.kind, EventKind::Warning(w) if w.code == Code::ChkLowDetail))
            .count()
    };
    assert_eq!(warned(&run(req()).1), 1);
    rename(d, "bake_1001_d.png", "head_d.png");
    let (s, ev) = run(req());
    assert_eq!((copies(&s), encoded(&ev).len()), (1, 0), "{ev:#?}");
    assert_eq!(warned(&ev), 1);
}

#[test]
fn an_old_file_that_is_not_the_recorded_one_is_encoded() {
    assert_encoded(vec![
        // Still a whole DDS of the same size.
        case("edited", |d| {
            let mut bytes = read(d, OLD);
            *bytes.last_mut().unwrap() ^= 1;
            std::fs::write(out(d, OLD), bytes).unwrap();
        }),
        case("missing", |d| std::fs::remove_file(out(d, OLD)).unwrap()),
        case("a folder", |d| {
            std::fs::remove_file(out(d, OLD)).unwrap();
            std::fs::create_dir(out(d, OLD)).unwrap();
        }),
    ]);
}

/// The bytes behind the link are the recorded ones, so only the link itself keeps the file from being read.
#[cfg(windows)]
#[test]
fn an_old_file_that_is_a_link_is_encoded() {
    let d = renamed();
    let (link, real) = (out(d.path(), OLD), d.path().join("real.dds"));
    std::fs::rename(&link, &real).unwrap();
    match std::os::windows::fs::symlink_file(&real, &link) {
        Ok(()) => {
            let req = request(d.path());
            assert_encoded(vec![("a file link", d, req)]);
        }
        Err(e) => eprintln!("skipped: no file link can be made here: {e}"),
    }
}

/// As above, for a folder on the way to it.
#[cfg(windows)]
#[test]
fn an_old_file_behind_a_junction_is_encoded() {
    let d = renamed();
    rename(d.path(), "textures/a/head_n.png", "textures/b/head_n.png");
    // `mklink` reads a `/` as a switch.
    let (link, real) = (d.path().join(r"out\textures\a"), d.path().join("real"));
    std::fs::rename(&link, &real).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&real)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let (s, ev) = run(request(d.path()));
    assert_eq!((s.converted, copies(&s)), (1, 0), "{ev:#?}");
    assert_eq!(encoded(&ev), ["textures/b/head_n.dds"].into());
}

#[test]
fn a_record_that_would_not_be_current_is_no_candidate() {
    type Edit = fn(&mut Value);
    let edits: [(&str, Edit); 12] = [
        ("encode version", |r| r["encode_version"] = "3.4.0".into()),
        ("no encode version", |r| {
            r.as_object_mut().unwrap().remove("encode_version");
        }),
        ("encoder name", |r| {
            r["encoders"]["bc7e_patch"] = "0000-other".into()
        }),
        ("route", |r| {
            r["encoders"]["bc7e_fixes"] = "bc7e-r1-nm".into()
        }),
        ("RDO", |r| r["rdo"] = "other".into()),
        ("profile", |r| r["profile_sha256"] = "0".repeat(64).into()),
        ("source", |r| r["source_sha256"] = "0".repeat(64).into()),
        (
            "sources",
            |r| {
                r["sources"] =
                    serde_json::json!([{ "path": "x_n.png", "sha256": "0", "bake": "0" }])
            },
        ),
        ("no hash", |r| {
            r.as_object_mut().unwrap().remove("output_sha256");
        }),
        ("failed validation", |r| {
            r["validation"]["passed"] = false.into()
        }),
        ("an Also copy", |r| {
            r["copied_from"] = r["output_stamp"].clone()
        }),
        ("newer schema", |r| r["schema"] = 99.into()),
    ];
    let cases = edits.map(|(what, edit)| case(what, |d| edit_record(d, OLD, edit)));
    assert_encoded(cases.into());
    let d = renamed();
    edit_record(d.path(), OLD, |_| {});
    assert_eq!(copies(&run(request(d.path())).0), 1, "control: no edit");
}

#[test]
fn a_changed_source_or_setting_is_encoded() {
    let with = |what, d: tempfile::TempDir, change: &dyn Fn(BatchRequest) -> BatchRequest| {
        let req = change(request(d.path()));
        (what, d, req)
    };
    let tent = |r| set(r, &["mips.edge=auto", "mips.filter=tent"]);
    assert_encoded(vec![
        case("another source", |d| {
            put(d, "textures/a/head_n.png", 9);
        }),
        with("a rule for the new name", renamed(), &|r| {
            set(r, &["file:**/head_n.png.resize=half"])
        }),
        // Under its own name such an output is kept (Note JA5), but it is not what an encode would write.
        with(
            "a lower target",
            renamed_with(|r| set(r, &["encoder.effort=default"])),
            &|r| r,
        ),
        with("edge evidence", renamed_with(tent), &|r| {
            let mut r = tent(r);
            let clamp = EdgeEvidence {
                u_wrap: Some(false),
                v_wrap: Some(false),
            };
            r.edge_evidence.insert(NEW.to_owned(), clamp);
            r
        }),
    ]);
}

/// `resize_relative_to` measures from the set's diffuse, so the same normal beside another diffuse is another output.
#[test]
fn another_resize_reference_is_encoded() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    let sized = |name: &str, n: u32| {
        let path = d.join("in").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        ImageBuffer::from_pixel(n, n, Rgb([120u8, 90, 60]))
            .save(path)
            .unwrap();
    };
    sized("bake_1001_d.png", 128);
    put(d, "bake_1001_n.png", 1);
    let req = || {
        set(
            request(d),
            &[
                "file:**/*_n.png.resize=half",
                "file:**/*_n.png.resize_floor=32",
                "file:**/*_n.png.resize_relative_to=slot1",
            ],
        )
    };
    run(req());
    std::fs::remove_file(d.join("in/bake_1001_d.png")).unwrap();
    rename(d, "bake_1001_n.png", "head_n.png");
    sized("head_d.png", 256);
    let (s, ev) = run(req());
    assert_eq!((s.converted, copies(&s)), (2, 0), "{ev:#?}");
    assert!(encoded(&ev).contains("head_n.dds"));
}

#[test]
fn an_explicit_mode_encodes() {
    let modes = [
        ("overwrite", OnExisting::Overwrite),
        ("skip", OnExisting::Skip),
        ("re-encode", OnExisting::Reencode),
    ];
    let cases = modes.map(|(what, mode)| {
        let mut c = case(what, |_| ());
        c.2.on_existing = mode;
        c
    });
    assert_encoded(cases.into());
}

#[test]
fn a_foreign_file_at_the_new_name_is_kept_and_listed() {
    let d = renamed();
    std::fs::write(out(d.path(), NEW), b"mine").unwrap();
    let (s, ev) = run(request(d.path()));
    assert_eq!((s.converted, copies(&s), s.skipped), (0, 0, 1), "{ev:#?}");
    assert_eq!(s.not_written[0].reason, NotWrittenReason::Unrecorded);
    assert_eq!(read(d.path(), NEW), b"mine");
}

/// FS-C82: an approval names a file that was there; gone by the run, nothing is created in its place.
#[test]
fn an_approved_file_that_is_gone_is_refused_not_copied() {
    let d = renamed();
    let new = out(d.path(), NEW);
    let mut r = request(d.path());
    r.overwrite =
        OverwriteScope::Approved([(path_key(&new), (new.clone(), sha256_hex(b"mine")))].into());
    let (s, ev) = run(r);
    assert_eq!((s.converted, copies(&s), s.skipped), (0, 0, 1), "{ev:#?}");
    assert_eq!(
        s.not_written[0].reason,
        NotWrittenReason::ChangedSinceApproved
    );
    assert!(!new.exists());
}

/// Names that move along one place: the old file is written again by the same run, so nobody reads it meanwhile.
#[test]
fn an_old_file_this_run_replaces_is_no_candidate() {
    let d = renamed();
    let d = d.path();
    put(d, "textures/a/bake_1001_n.png", 5);
    let old = read(d, OLD);
    let (s, ev) = run(request(d));
    assert_eq!((s.converted, s.failed, copies(&s)), (2, 0, 0), "{ev:#?}");
    assert_eq!(encoded(&ev), [OLD, NEW].into());
    assert!(read(d, NEW) == old, "the same input gives the same bytes");
    assert!(read(d, OLD) != old);
}

#[test]
fn a_cube_strip_is_copied() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    std::fs::create_dir_all(d.join("in")).unwrap();
    ImageBuffer::from_fn(48, 8, |x, y| Rgb([(x * 5) as u8, (y * 30) as u8, 90]))
        .save(d.join("in/bake_1001_e.png"))
        .unwrap();
    let req = || set(request(d), &["subtype=cubemap"]);
    let (s, ev) = run(req());
    assert_eq!(s.converted, 1, "{ev:#?}");
    rename(d, "bake_1001_e.png", "sky_e.png");
    let (s, ev) = run(req());
    assert_eq!((s.converted, copies(&s)), (1, 1), "{ev:#?}");
    assert_eq!(encoded(&ev), BTreeSet::new());
    assert!(read(d, "sky_e.dds") == read(d, "bake_1001_e.dds"));
}

#[test]
fn the_records_are_indexed_once_and_only_for_a_missing_output() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    for i in 0..4 {
        put(d, &format!("textures/a/bake_{i}_n.png"), i);
    }
    run(request(d));
    let builds = |req| {
        visits::reset();
        run(req);
        visits::get(Row::DonorBuilds)
    };
    assert_eq!(builds(request(d)), 0, "every file is current");
    put(d, "textures/a/bake_0_n.png", 9);
    assert_eq!(builds(request(d)), 0, "a stale output has its file");
    for i in 1..4 {
        rename(
            d,
            &format!("textures/a/bake_{i}_n.png"),
            &format!("textures/a/head_{i}_n.png"),
        );
    }
    let mut forced = request(d);
    forced.on_existing = OnExisting::Reencode;
    forced.dry_run = true;
    assert_eq!(builds(forced), 0, "a dry run reads no record");
    assert_eq!(builds(request(d)), 1, "three names, one index");
}
