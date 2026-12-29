//! M3b Task 2–3: GUI set edits and output paths (spec §2.1). The CLI never sets them.
use engine::api::*;
use engine::codes::Code;
use engine::config::Target;
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::AcceptSuggestions;
use engine::sets::*;
use image::{ImageBuffer, Luma, Rgb};
use std::path::Path;
use std::sync::Arc;
use tempfile::TempDir;

fn rgb(dir: &Path, rel: &str, c: [u8; 3]) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| Rgb([c[0].wrapping_add(x as u8), c[1], c[2]]))
        .save(p)
        .unwrap();
}

fn gray(dir: &Path, rel: &str, v: u8) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| Luma([v.wrapping_add(x as u8)]))
        .save(p)
        .unwrap();
}

/// `in/landscape/rock01{,_n}.png`, `in/landscape/rock02{,_n}.png`, and loose `in/stone/stone_roughness.png` +
/// `stone_ao.png` (they pack `stone/stone_rmaos` on their own).
fn fixture() -> TempDir {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("in");
    rgb(&r, "landscape/rock01.png", [90, 60, 30]);
    rgb(&r, "landscape/rock01_n.png", [128, 128, 255]);
    rgb(&r, "landscape/rock02.png", [60, 90, 30]);
    rgb(&r, "landscape/rock02_n.png", [128, 128, 255]);
    gray(&r, "stone/stone_roughness.png", 120);
    gray(&r, "stone/stone_ao.png", 200);
    d
}

fn req(d: &TempDir) -> BatchRequest {
    let mut r = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
    r.recursive = true;
    r
}

#[path = "common/plan_events.rs"]
mod plan_events;
use plan_events::plan_events;

fn set_of(p: &Plan, tail: &str) -> String {
    p.jobs
        .iter()
        .find(|j| j.input.to_string_lossy().replace('\\', "/").ends_with(tail))
        .unwrap_or_else(|| panic!("no job for {tail}"))
        .set_key
        .clone()
}

fn packed_outputs_of(p: &Plan) -> Vec<String> {
    let mut v: Vec<String> = p
        .jobs
        .iter()
        .filter(|j| j.pack.is_some())
        .map(|j| j.output.to_string_lossy().replace('\\', "/"))
        .collect();
    v.sort();
    v
}

#[test]
fn ids_and_keys_round_trip() {
    let root = Path::new("C:/Out");
    let key = set_key(root, "Landscape/Rock01");
    assert_eq!(key, "c:/out/landscape/rock01");
    assert_eq!(set_id(root, &key), "landscape/rock01");
    // A key not under the root is its own id.
    assert_eq!(set_id(root, "d:/x/y"), "d:/x/y");
}

/// Ids fold as keys do (Unicode lower case), so the GUI compares them with `same_id` (final review I3).
#[test]
fn ids_fold_as_keys_do() {
    let root = Path::new("C:/Out");
    assert_eq!(set_key(root, r"Landscape\Öl/"), "c:/out/landscape/öl");
    assert_eq!(fold_id("/Äpfel/Stein/"), "äpfel/stein");
    assert!(same_id("landscape/Öl", "landscape/öl"));
    assert!(same_id(r"Äpfel\stein", "äpfel/Stein"));
    assert!(!same_id("landscape/öl", "landscape/ol"));
}

#[test]
fn no_edits_change_nothing() {
    let d = fixture();
    let (a, _) = plan_events(req(&d));
    let mut r = req(&d);
    r.set_edits = vec![];
    let (b, _) = plan_events(r);
    let outs = |p: &Plan| {
        let mut v: Vec<_> = p
            .jobs
            .iter()
            .map(|j| (j.output.clone(), j.set_key.clone()))
            .collect();
        v.sort();
        v
    };
    assert_eq!(outs(&a), outs(&b));
}

#[test]
fn moving_raw_maps_moves_the_packed_output_into_the_target_set() {
    let d = fixture();
    let (before, _) = plan_events(req(&d));
    assert!(packed_outputs_of(&before)
        .iter()
        .any(|o| o.ends_with("stone/stone_rmaos.dds")));
    let mut r = req(&d);
    r.set_edits = vec![
        SetEdit::Move {
            file: "stone/stone_roughness.png".into(),
            to: "landscape/rock02".into(),
        },
        SetEdit::Move {
            file: "stone/stone_ao.png".into(),
            to: "landscape/rock02".into(),
        },
    ];
    let (after, ev) = plan_events(r);
    let rock02 = set_of(&after, "landscape/rock02.png");
    let packed: Vec<_> = after.jobs.iter().filter(|j| j.pack.is_some()).collect();
    assert_eq!(packed.len(), 1);
    assert_eq!(
        packed[0].set_key, rock02,
        "the recipe now belongs to rock02's set"
    );
    // The set_resolved event of rock02 lists the moved raw maps.
    let members = ev
        .iter()
        .find_map(|e| match &e.kind {
            EventKind::SetResolved { members, .. } if e.set.as_deref() == Some(rock02.as_str()) => {
                Some(members.clone())
            }
            _ => None,
        })
        .unwrap();
    assert!(members
        .iter()
        .any(|m| m.ends_with("stone/stone_roughness.png")));
    assert!(ev
        .iter()
        .all(|e| !matches!(&e.kind, EventKind::Warning(w) if w.code == Code::SetEditStale)));
}

#[test]
fn create_then_move_builds_a_new_set_and_remove_splits_a_member_off() {
    let d = fixture();
    let mut r = req(&d);
    r.set_edits = vec![
        SetEdit::Create {
            set: "mine/boulder".into(),
        },
        SetEdit::Move {
            file: "landscape/rock01.png".into(),
            to: "mine/boulder".into(),
        },
        SetEdit::Remove {
            file: "landscape/rock02_n.png".into(),
        },
    ];
    let (p, _) = plan_events(r);
    let root = d.path().join("out");
    assert_eq!(
        set_id(&root, &set_of(&p, "landscape/rock01.png")),
        "mine/boulder"
    );
    let n2 = set_of(&p, "landscape/rock02_n.png");
    assert_ne!(n2, set_of(&p, "landscape/rock02.png"));
    assert_eq!(set_id(&root, &n2), "landscape/rock02_n");
}

#[test]
fn rename_keeps_members_and_changes_the_key() {
    let d = fixture();
    let mut r = req(&d);
    r.set_edits = vec![SetEdit::Rename {
        from: "landscape/rock01".into(),
        to: "landscape/boulder".into(),
    }];
    let (p, _) = plan_events(r);
    let root = d.path().join("out");
    assert_eq!(
        set_id(&root, &set_of(&p, "landscape/rock01.png")),
        "landscape/boulder"
    );
    assert_eq!(
        set_id(&root, &set_of(&p, "landscape/rock01_n.png")),
        "landscape/boulder"
    );
}

#[test]
fn a_stale_edit_is_reported_and_skipped() {
    let d = fixture();
    let mut r = req(&d);
    r.set_edits = vec![
        SetEdit::Move {
            file: "landscape/gone.png".into(),
            to: "landscape/rock01".into(),
        },
        SetEdit::Move {
            file: "landscape/rock02.png".into(),
            to: "nowhere/set".into(),
        },
        SetEdit::Rename {
            from: "landscape/rock01".into(),
            to: "landscape/rock02".into(),
        },
    ];
    let (p, ev) = plan_events(r);
    let stale: Vec<_> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == Code::SetEditStale => Some(w.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(stale.len(), 3, "{stale:?}");
    assert_eq!(stale[0].data["edit"]["op"], "move");
    assert!(stale[0].data["reason"]
        .as_str()
        .unwrap()
        .contains("gone.png"));
    // Nothing moved.
    assert_ne!(
        set_of(&p, "landscape/rock02.png"),
        set_of(&p, "landscape/rock01.png")
    );
}

use std::collections::BTreeMap;
use std::path::PathBuf;

fn outputs(p: &Plan) -> Vec<String> {
    let mut v: Vec<String> = p
        .jobs
        .iter()
        .map(|j| j.output.to_string_lossy().replace('\\', "/"))
        .collect();
    v.sort();
    v
}

#[test]
fn output_paths_rewrite_files_and_packed_outputs_but_not_set_keys() {
    let d = fixture();
    let (before, _) = plan_events(req(&d));
    let key_before = set_of(&before, "landscape/rock01.png");
    let mut r = req(&d);
    r.set_edits = vec![
        SetEdit::Move {
            file: "stone/stone_roughness.png".into(),
            to: "landscape/rock01".into(),
        },
        SetEdit::Move {
            file: "stone/stone_ao.png".into(),
            to: "landscape/rock01".into(),
        },
    ];
    r.output_paths = BTreeMap::from([
        (
            OutputKey::File("landscape/rock01.png".into()),
            PathBuf::from("textures/pbr/landscape/rock01.dds"),
        ),
        (
            OutputKey::File("landscape/rock01_n.png".into()),
            PathBuf::from("textures/pbr/landscape/rock01_n.dds"),
        ),
        (
            OutputKey::Packed {
                set: "landscape/rock01".into(),
                suffix: "rmaos".into(),
            },
            PathBuf::from("textures/pbr/landscape/rock01_rmaos.dds"),
        ),
    ]);
    let (p, _) = plan_events(r);
    let o = outputs(&p);
    for tail in [
        "out/textures/pbr/landscape/rock01.dds",
        "out/textures/pbr/landscape/rock01_n.dds",
        "out/textures/pbr/landscape/rock01_rmaos.dds",
    ] {
        assert!(
            o.iter().any(|x| x.ends_with(tail)),
            "{tail} missing from {o:?}"
        );
    }
    assert_eq!(
        set_of(&p, "landscape/rock01.png"),
        key_before,
        "keys never follow output paths"
    );
}

#[test]
fn two_files_given_one_output_path_are_duplicates() {
    let d = fixture();
    let mut r = req(&d);
    r.output_paths = BTreeMap::from([
        (
            OutputKey::File("landscape/rock01.png".into()),
            PathBuf::from("textures/pbr/x/rock.dds"),
        ),
        (
            OutputKey::File("landscape/rock02.png".into()),
            PathBuf::from("textures/pbr/x/rock.dds"),
        ),
    ]);
    let (p, _) = plan_events(r);
    let dup: Vec<_> = p
        .skipped
        .iter()
        .filter(|s| s.code == Some(Code::InDuplicate))
        .collect();
    assert_eq!(dup.len(), 2, "{:?}", p.skipped);
}

/// A `[files]` key also names a file whose name without its last extension it is. An output path is for one file, so the
/// other keeps its own output: at one path both would be skipped as duplicates.
#[test]
fn an_output_path_is_for_the_file_of_that_exact_name() {
    let d = fixture();
    rgb(
        &d.path().join("in"),
        "landscape/rock01_n.png.png",
        [128, 128, 255],
    );
    let mut r = req(&d);
    let to = |key: &str| {
        let to = PathBuf::from("textures/pbr/landscape/rock01_n.dds");
        BTreeMap::from([(OutputKey::File(key.into()), to)])
    };
    r.output_paths = to("landscape/Rock01_n.png");
    let (p, _) = plan_events(r.clone());
    let o = outputs(&p);
    for tail in [
        "out/textures/pbr/landscape/rock01_n.dds",
        "out/landscape/rock01_n.png.dds",
    ] {
        assert!(o.iter().any(|x| x.ends_with(tail)), "{tail}: {o:?}");
    }
    r.output_paths = to("landscape/rock02_n");
    let (p, _) = plan_events(r.clone());
    let o = outputs(&p);
    assert!(!o.iter().any(|x| x.ends_with("/rock02_n.dds")), "{o:?}");
    let moved = "textures/pbr/landscape/rock01_n.dds";
    assert_eq!(written(r.clone(), "landscape/rock02_n.png"), [moved]);
    r.output_paths = to("landscape/Rock01_n.png");
    assert_eq!(written(r.clone(), "landscape/rock01_n.png"), [moved]);
    let other = "landscape/rock01_n.png.png";
    r.overrides = vec![parse_set(&format!("file:**/{other}.subtype=normal")).unwrap()];
    assert_eq!(written(r, other), ["landscape/rock01_n.png.dds"]);
}

/// Exports `r` and gives the files that its records say were written from `source`, each of which is there with the bytes
/// recorded.
fn written(mut r: BatchRequest, source: &str) -> Vec<String> {
    r.accept = AcceptSuggestions::High;
    r.on_existing = OnExisting::Overwrite;
    let out = r.output_root.clone();
    std::fs::remove_dir_all(&out).ok();
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let rep = Reporter::new(Arc::new(VecSink::default()), "t");
    let plan = engine.plan(r, &rep, &cancel).unwrap();
    engine.run(plan, &rep, &cancel).unwrap();
    let records = engine::manifest::Manifest::at(&out).read().unwrap();
    let from = |e: &&engine::manifest::ManifestEntry| {
        (e.raw["source"].as_str()).is_some_and(|s| s.ends_with(source))
    };
    let mine = records.values().filter(from).map(|e| {
        let bytes = std::fs::read(out.join(&e.output)).unwrap();
        let sha = engine::publish::sha256_hex(&bytes);
        assert_eq!(e.output_sha256, Some(sha), "{}", e.output);
        e.output.clone()
    });
    mine.collect()
}

/// Audit 2026-10-14 finding 4: a packed output path equal to another job's output is a duplicate, not two jobs
/// racing for one file.
#[test]
fn a_packed_output_path_equal_to_a_file_output_is_a_duplicate() {
    let d = fixture();
    let mut r = req(&d);
    r.set_edits = vec![
        SetEdit::Move {
            file: "stone/stone_roughness.png".into(),
            to: "landscape/rock01".into(),
        },
        SetEdit::Move {
            file: "stone/stone_ao.png".into(),
            to: "landscape/rock01".into(),
        },
    ];
    r.output_paths = BTreeMap::from([(
        OutputKey::Packed {
            set: "landscape/rock01".into(),
            suffix: "rmaos".into(),
        },
        PathBuf::from("landscape/ROCK01_N.dds"),
    )]);
    let (p, events) = plan_events(r);
    let o = outputs(&p);
    assert_eq!(
        o.iter()
            .filter(|x| x.to_lowercase().ends_with("landscape/rock01_n.dds"))
            .count(),
        1,
        "one job writes rock01_n.dds: {o:?}"
    );
    let dup: Vec<_> = p
        .skipped
        .iter()
        .filter(|s| s.code == Some(Code::InDuplicate))
        .collect();
    assert_eq!(dup.len(), 1, "{:?}", p.skipped);
    assert!(dup[0].reason.contains("rock01_n.png"), "{}", dup[0].reason);
    let failed = events.iter().any(|e| match &e.kind {
        EventKind::SetResolved { recipes, .. } => recipes.iter().any(|r| {
            r.status == RecipeStatus::Failed
                && r.reason
                    .as_deref()
                    .is_some_and(|s| s.contains("also written by"))
        }),
        _ => false,
    });
    assert!(failed, "the recipe reports why it did not run");
}

#[test]
fn an_output_path_for_a_missing_file_is_ignored() {
    let d = fixture();
    let (a, _) = plan_events(req(&d));
    let mut r = req(&d);
    r.output_paths = BTreeMap::from([(OutputKey::File("gone.png".into()), PathBuf::from("x.dds"))]);
    let (b, _) = plan_events(r);
    assert_eq!(outputs(&a), outputs(&b));
}

/// Final review Minor 3: an output path is joined under the output root, so one that is absolute or climbs out with
/// `..` is ignored (file and packed outputs alike): nothing is written outside the export folder.
#[test]
fn an_output_path_outside_the_output_root_is_ignored() {
    let d = fixture();
    let (a, _) = plan_events(req(&d));
    let mut bad = vec![
        PathBuf::from("../escape/rock01.dds"),
        PathBuf::from("textures/../../escape/rock01.dds"),
        d.path().join("elsewhere/rock01.dds"),
    ];
    if cfg!(windows) {
        bad.push(PathBuf::from(r"\escape\rock01.dds"));
        bad.push(PathBuf::from("C:escape/rock01.dds"));
    } else {
        bad.push(PathBuf::from("/escape/rock01.dds"));
    }
    for rel in bad {
        let mut r = req(&d);
        r.output_paths = BTreeMap::from([
            (OutputKey::File("landscape/rock01.png".into()), rel.clone()),
            (
                OutputKey::Packed {
                    set: "stone/stone".into(),
                    suffix: "rmaos".into(),
                },
                rel.clone(),
            ),
        ]);
        let (b, _) = plan_events(r);
        assert_eq!(outputs(&a), outputs(&b), "{}", rel.display());
    }
}

/// Audit 2026-10-13b C-I1 (DECISIONS AF7): an explicit packed path equal to another recipe's default output is a
/// duplicate in either planning order (`landscape/rock01` plans before `stone/stone`).
#[test]
fn an_explicit_packed_path_equal_to_another_recipes_default_is_a_duplicate_in_either_order() {
    for (set, path, clash) in [
        (
            "landscape/rock01",
            "stone/stone_rmaos.dds",
            "stone_rmaos.dds",
        ),
        (
            "stone/stone",
            "landscape/rock01_rmaos.dds",
            "rock01_rmaos.dds",
        ),
    ] {
        let d = fixture();
        gray(&d.path().join("in"), "landscape/rock01_roughness.png", 90);
        let mut r = req(&d);
        r.output_paths = BTreeMap::from([(
            OutputKey::Packed {
                set: set.into(),
                suffix: "rmaos".into(),
            },
            PathBuf::from(path),
        )]);
        let (p, _) = plan_events(r);
        let packed = packed_outputs_of(&p);
        assert_eq!(
            packed.iter().filter(|o| o.ends_with(clash)).count(),
            1,
            "{set}: one job writes {clash}: {packed:?}"
        );
        let dup = p
            .skipped
            .iter()
            .filter(|s| s.code == Some(Code::InDuplicate))
            .count();
        assert_eq!(dup, 1, "{set}: {:?}", p.skipped);
    }
}

/// Audit 2026-10-13b C minor (DECISIONS AF7): only jobs that write are compared; a raw packing input of another set
/// (consumed into its own recipe) writes nothing at its own path.
#[test]
fn an_explicit_packed_path_on_a_raw_inputs_path_is_not_a_duplicate() {
    let d = fixture();
    gray(&d.path().join("in"), "landscape/rock01_roughness.png", 90);
    let mut r = req(&d);
    r.output_paths = BTreeMap::from([(
        OutputKey::Packed {
            set: "landscape/rock01".into(),
            suffix: "rmaos".into(),
        },
        PathBuf::from("stone/stone_roughness.dds"),
    )]);
    let (p, _) = plan_events(r);
    assert!(
        !p.skipped.iter().any(|s| s.code == Some(Code::InDuplicate)),
        "{:?}",
        p.skipped
    );
    assert!(
        packed_outputs_of(&p)
            .iter()
            .any(|o| o.ends_with("stone/stone_roughness.dds")),
        "{:?}",
        packed_outputs_of(&p)
    );
}

/// Review round 1 M3 (DECISIONS AF7): a recipe that writes nothing (packing off, or failed: sources differ in aspect ratio)
/// does not hold its default path against an explicit packed path.
#[test]
fn a_recipe_that_writes_nothing_is_not_a_duplicate_of_an_explicit_path() {
    for case in ["disabled", "failed", "unreadable"] {
        let d = fixture();
        let r_in = d.path().join("in");
        gray(&r_in, "landscape/rock01_roughness.png", 90);
        let mut r = req(&d);
        if case == "disabled" {
            r.overrides =
                vec![
                    engine::overrides::parse_set("file:**/stone_rmaos.png.packing.enabled=false")
                        .unwrap(),
                ];
        } else if case == "unreadable" {
            std::fs::write(r_in.join("stone/stone_ao.png"), b"no image").unwrap();
        } else {
            image::ImageBuffer::from_fn(64, 32, |_, _| Luma([200u8]))
                .save(r_in.join("stone/stone_ao.png"))
                .unwrap();
        }
        r.output_paths = BTreeMap::from([(
            OutputKey::Packed {
                set: "landscape/rock01".into(),
                suffix: "rmaos".into(),
            },
            PathBuf::from("stone/stone_rmaos.dds"),
        )]);
        let (p, _) = plan_events(r);
        assert!(
            !p.skipped.iter().any(|s| s.code == Some(Code::InDuplicate)),
            "{case}: {:?}",
            p.skipped
        );
        assert!(
            packed_outputs_of(&p)
                .iter()
                .any(|o| o.ends_with("stone/stone_rmaos.dds")),
            "{case}: {:?}",
            packed_outputs_of(&p)
        );
    }
}

/// A pre-packed image its raw maps replace (`packing.prefer = raw`) holds its path for the recipes planned before its
/// set, not for those after it; its own recipe never counts it; and paths compare in any case.
#[test]
fn a_packed_path_beside_a_replaced_pre_packed_image() {
    let pre_path = "file:**/rock01_rmaos.png.packing.prefer=raw";
    let stone_path = "file:**/stone_rmaos.png.packing.prefer=raw";
    // A specular beside a flat-alpha image (Note HC1): the recipe reads the image, so its own job is removed (CO104).
    let channel_source = (
        Some(("landscape/rock01_rmaos.png", "")),
        Some("landscape/moved_rmaos.dds"),
        "landscape/rock01_rmaos.dds",
        &[][..],
    );
    // (pre-packed image, its override, rock01's explicit path, stone's, the writers named by each duplicate)
    let cases = [
        (
            Some(("landscape/rock01_rmaos.png", pre_path)),
            Some("landscape/moved_rmaos.dds"),
            "landscape/rock01_rmaos.dds",
            &[][..],
        ),
        (
            Some(("stone/stone_rmaos.png", stone_path)),
            Some("stone/stone_rmaos.dds"),
            "stone/moved_rmaos.dds",
            &["stone_rmaos.png"][..],
        ),
        (None, None, "Landscape/ROCK02.dds", &["rock02.png"][..]),
        (
            Some(("stone/stone_rmaos.png", stone_path)),
            Some("stone/stone_rmaos.dds"),
            "stone/stone_rmaos.dds",
            &["stone_rmaos.png", "rock01_roughness.png"][..],
        ),
        channel_source,
    ];
    for (i, (pre, rock, stone, named)) in cases.into_iter().enumerate() {
        let d = fixture();
        let r_in = d.path().join("in");
        let mut r = req(&d);
        // No override: the image is a channel source beside the specular. Otherwise it is replaced by the raw maps.
        let read = pre.is_some_and(|(_, set)| set.is_empty());
        let beside = if read { "specular" } else { "roughness" };
        gray(&r_in, &format!("landscape/rock01_{beside}.png"), 90);
        if let Some((image, set)) = pre {
            rgb(&r_in, image, [90, 60, 30]);
            r.overrides = (!set.is_empty())
                .then(|| engine::overrides::parse_set(set).unwrap())
                .into_iter()
                .collect();
        }
        let mut paths = vec![("stone/stone", stone)];
        paths.extend(rock.map(|p| ("landscape/rock01", p)));
        r.output_paths = (paths.into_iter())
            .map(|(set, p)| {
                let key = OutputKey::Packed {
                    set: set.into(),
                    suffix: "rmaos".into(),
                };
                (key, PathBuf::from(p))
            })
            .collect();
        let (p, _) = plan_events(r);
        let reasons: Vec<&str> = (p.skipped.iter())
            .filter(|s| s.code == Some(Code::InDuplicate))
            .map(|s| s.reason.as_str())
            .collect();
        assert_eq!(reasons.len(), named.len(), "case {i}: {:?}", p.skipped);
        if read {
            let of = |end: &str| (p.jobs.iter()).filter(|j| j.input.ends_with(end)).count();
            assert_eq!(of("rock01_rmaos.png"), 1, "one packed job reads the image");
            let packed = packed_outputs_of(&p);
            for path in ["landscape/moved_rmaos.dds", stone] {
                assert!(
                    packed.iter().any(|o| o.ends_with(path)),
                    "{path}: {packed:?}"
                );
            }
        }
        for (reason, name) in reasons.iter().zip(named) {
            assert!(reason.contains(name), "case {i}: {reason}");
        }
    }
}

/// Note PY7: a raw map moved to another set packs under that set's name, so the set it left still writes its own file.
#[test]
fn a_moved_raw_map_leaves_both_sets_their_own_packed_path() {
    let d = fixture();
    let mut r = req(&d);
    r.set_edits = vec![SetEdit::Move {
        file: "stone/stone_roughness.png".into(),
        to: "landscape/rock02".into(),
    }];
    let (p, _) = plan_events(r);
    let packed = packed_outputs_of(&p);
    for own in ["landscape/rock02_rmaos.dds", "stone/stone_rmaos.dds"] {
        assert!(packed.iter().any(|o| o.ends_with(own)), "{packed:?}");
    }
    assert_eq!(packed.len(), 2, "{packed:?}");
    assert!(!p.skipped.iter().any(|s| s.code == Some(Code::InDuplicate)));
}

/// Audits 08d-1 / 08e-3 (Note BV2): two recipes on one default packed path (a raw map moved to a set without a diffuse
/// keeps its own name, Note PY7) never both write it: the second is IN-DUPLICATE.
#[test]
fn two_recipes_on_one_default_packed_path_are_duplicates() {
    let d = fixture();
    rgb(
        &d.path().join("in"),
        "landscape/rock03_n.png",
        [128, 128, 255],
    );
    let mut r = req(&d);
    r.set_edits = vec![SetEdit::Move {
        file: "stone/stone_roughness.png".into(),
        to: "landscape/rock03".into(),
    }];
    let (p, _) = plan_events(r);
    let packed = packed_outputs_of(&p);
    assert_eq!(
        packed
            .iter()
            .filter(|o| o.ends_with("stone/stone_rmaos.dds"))
            .count(),
        1,
        "{packed:?}"
    );
    assert_eq!(
        p.skipped
            .iter()
            .filter(|s| s.code == Some(Code::InDuplicate))
            .count(),
        1,
        "{:?}",
        p.skipped
    );
}

/// An export folder that is a drive or the root itself, whose path ends in a separator, and one typed with `.` parts: the
/// sets of the files at its top and below have the ids and take the edits and the packed paths that they do in any folder.
#[test]
fn the_sets_at_the_top_of_a_drive_take_edits_and_packed_paths() {
    let drive = if cfg!(windows) { "Q:\\" } else { "/" };
    for root in [drive, "out/.", "./out//./of/"] {
        a_set_takes_edits_and_packed_paths(Path::new(root));
    }
}

fn a_set_takes_edits_and_packed_paths(root: &Path) {
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("in");
    rgb(&input, "rock.png", [90, 60, 30]);
    rgb(&input, "rock_n.png", [128, 128, 255]);
    gray(&input, "stone_roughness.png", 120);
    rgb(&input, "arch/door.png", [90, 60, 30]);
    let mut r = BatchRequest::new(vec![input], root.into(), Target::Cs);
    r.recursive = true;
    r.set_edits = vec![
        SetEdit::Create { set: "rock".into() },
        SetEdit::Move {
            file: "stone_roughness.png".into(),
            to: "rock".into(),
        },
        SetEdit::Remove {
            file: "rock_n.png".into(),
        },
    ];
    r.output_paths = BTreeMap::from([(
        OutputKey::Packed {
            set: "rock".into(),
            suffix: "rmaos".into(),
        },
        PathBuf::from("textures/pbr/rock_rmaos.dds"),
    )]);
    let (p, events) = plan_events(r);
    let ids = |tail| set_id(root, &set_of(&p, tail));
    assert_eq!(ids("in/rock.png"), "rock", "{root:?}");
    assert_eq!(ids("in/arch/door.png"), "arch/door", "{root:?}");
    assert_eq!(ids("in/rock_n.png"), "rock_n");
    assert_eq!(ids("in/stone_roughness.png"), "rock");
    let stale =
        |e: &EngineEvent| matches!(&e.kind, EventKind::Warning(w) if w.code == Code::SetEditStale);
    assert!(!events.iter().any(stale), "{events:?}");
    let packed = packed_outputs_of(&p);
    assert!(
        packed.len() == 1 && packed[0].ends_with("/textures/pbr/rock_rmaos.dds"),
        "{packed:?}"
    );
}

/// HF2: every file a no-set key names is in no set, so none of them is written.
#[test]
fn a_no_set_key_that_names_two_files_keeps_both_unwritten() {
    let d = fixture();
    let r = d.path().join("in");
    rgb(&r, "stone/rock.png", [90, 60, 30]);
    rgb(&r, "stone/rock.tga", [60, 90, 30]);
    rgb(&r, "stone/rock_n.png", [128, 128, 255]);
    let mut q = req(&d);
    q.set_edits = vec![SetEdit::NoSet {
        file: "stone/rock".into(),
    }];
    q.accept = AcceptSuggestions::High;
    assert!(written(q.clone(), "stone/rock.png").is_empty());
    assert!(written(q.clone(), "stone/rock.tga").is_empty());
    assert!(!written(q, "stone/rock_n.png").is_empty(), "guard");
}

/// HF2: a set whose files are all out by `no_set` writes nothing, so its recipe holds no packed output's path.
#[test]
fn a_no_set_recipe_does_not_block_another_packed_path() {
    let d = fixture();
    // A kept DDS twin of the AO map: the key names both, and each gets a set of its own.
    std::fs::write(d.path().join("in/stone/stone_ao.dds"), b"kept").unwrap();
    let mut q = req(&d);
    q.set_edits = vec![SetEdit::NoSet {
        file: "stone/stone_ao".into(),
    }];
    let key = OutputKey::Packed {
        set: "stone/stone".into(),
        suffix: "rmaos".into(),
    };
    q.output_paths.insert(key, "stone/stone_rmaos.dds".into());
    assert_eq!(
        written(q, "stone/stone_roughness.png"),
        ["stone/stone_rmaos.dds"]
    );
}
