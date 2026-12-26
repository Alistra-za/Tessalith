use engine::api::*;
use engine::codes::Code;
use engine::config::Target;
use engine::overrides::parse_set;
use engine::policy::{JobStatus, ResolvedJob};
use image::{ImageBuffer, Rgb};
use std::path::Path;

/// A `w`×`w` RGB PNG with no alpha at `dir/rel`.
fn png(dir: &Path, rel: &str, w: u32) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(w, w, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 90]))
        .save(p)
        .unwrap();
}

#[path = "common/plan_req.rs"]
mod plan_req;
use plan_req::plan_req as plan;

fn job<'a>(p: &'a Plan, rel: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.input.to_string_lossy().replace('\\', "/").ends_with(rel))
        .unwrap_or_else(|| panic!("no job for {rel}"))
}

/// DIM-SMALL is blocking; acknowledging it for `a/x.png` must leave `b/x.png` blocked.
#[test]
fn a_per_file_allow_acknowledges_one_file_only() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("in");
    png(&root, "a/x.png", 3);
    png(&root, "b/x.png", 3);
    let mut req = BatchRequest::new(vec![root.clone()], d.path().join("out"), Target::Cs);
    req.recursive = true;
    req.overrides = vec![parse_set("file:**/x.png.subtype=diffuse").unwrap()];
    req.file_allow
        .insert("a/x.png".into(), [Code::DimSmall].into_iter().collect());
    let p = plan(req);
    assert_eq!(job(&p, "a/x.png").status, JobStatus::Ready);
    assert!(matches!(
        &job(&p, "b/x.png").status,
        JobStatus::Blocked { codes } if codes.contains(&Code::DimSmall)
    ));
}

/// Note PT: a `--set file:` glob that names nothing is on the plan, never an event.
#[test]
fn a_set_glob_that_matches_nothing_is_on_the_plan() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("in");
    for f in [
        "iron.png",
        "iron_n.png",
        "iron_roughness.png",
        "iron_metallic.png",
        "iron_ao.png",
    ] {
        png(&root, &format!("textures/pbr/a/{f}"), 8);
    }
    for f in ["posx", "negx", "posy", "negy", "posz", "negz"] {
        png(&root, &format!("textures/cubemaps/sky_{f}.png"), 8);
    }
    std::fs::write(root.join("textures/pbr/a/old.dds"), b"x").unwrap();
    let mut req = BatchRequest::new(vec![root], d.path().join("out"), Target::Cs);
    req.recursive = true;
    req.overrides = [
        "file:**/sky_*.png.subtype=cubemap",
        "file:**/nope*.png.format=bc7",
        "file:**/nope*.png.resize=half",
        // Drops the very job it names.
        "file:**/iron_rmaos.png.packing.enabled=false",
        "file:OLD.dds.format=bc7",
        // The second wins; both match.
        "file:iron_n.png.format=bc7",
        "file:**/iron_n.png.format=bc5",
        // Neither a path from the input folder nor one from textures/.
        "file:a/iron.png.format=bc7",
        // The merged cube's name: no face has it, so the setting reaches nothing.
        "file:**/sky.png.format=bc7",
    ]
    .map(|s| parse_set(s).unwrap())
    .to_vec();
    let sink = std::sync::Arc::new(engine::events::VecSink::default());
    let rep = engine::events::Reporter::new(sink.clone(), "b");
    let p = Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap();
    assert!(
        p.jobs.iter().any(|j| j.cube.is_some()),
        "the faces must merge, or `sky.png` proves nothing"
    );
    let globs: Vec<&str> = p
        .notices
        .iter()
        .map(|n| n.split('"').nth(1).unwrap())
        .collect();
    assert_eq!(
        globs,
        ["file:**/nope*.png", "file:a/iron.png", "file:**/sky.png"]
    );
    assert!(!serde_json::to_string(&sink.take())
        .unwrap()
        .contains("nope"));
}

/// Note PT: a failed recipe has no job, so whether a key names its output is not known, and the plan does not say.
#[test]
fn a_key_is_not_called_a_pattern_when_a_recipe_failed() {
    for (rough_is_bad, key, want) in [
        (false, "iron[1]_rmaos", 0),
        (false, "iron[2]_rmaos", 1),
        (true, "iron[1]_rmaos", 0),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("in");
        for f in ["", "_roughness", "_metallic", "_ao"] {
            png(&root, &format!("textures/pbr/a/iron[1]{f}.png"), 8);
        }
        if rough_is_bad {
            std::fs::write(root.join("textures/pbr/a/iron[1]_roughness.png"), b"x").unwrap();
        }
        let toml = format!("[files.\"textures/pbr/a/{key}\"]\nformat = \"bc7\"\n");
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        let mut req = BatchRequest::new(vec![root], d.path().join("out"), Target::Cs);
        req.recursive = true;
        let p = plan(req);
        assert_eq!(p.failed.is_empty(), !rough_is_bad);
        assert_eq!(p.notices.len(), want, "{key}: {:?}", p.notices);
        assert_eq!(p.unmatched_keys.len(), want, "{key}");
    }
}

/// `source.png` is read as `iron.png`, so its derived `_m` takes the entry `iron_m`. One under the name on disk sets
/// nothing, and the summary lists it.
#[test]
fn an_entry_with_the_name_on_disk_of_an_aliased_m_is_listed() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("in");
    for f in ["source", "iron_n", "iron_rmaos"] {
        png(&root, &format!("textures/pbr/a/{f}.png"), 8);
    }
    let listed = |name: &str| {
        let toml = format!(
            "[export]\nalso = [\"cm\"]\n[inputs.\"textures/pbr/a/source.png\"]\nas = \"textures/pbr/a/iron.png\"\n[files.\"textures/pbr/a/{name}\"]\nalpha.threshold = 150\n"
        );
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        let mut req = BatchRequest::new(vec![root.clone()], d.path().join("out"), Target::Cs);
        req.recursive = true;
        req.dry_run = true;
        req.accept = engine::policy::AcceptSuggestions::High;
        let e = Engine::new().unwrap();
        let spec = engine::also::AlsoSpec {
            cfg: e.check(req.clone()).unwrap().export(),
            location: d.path().join("out"),
            scanned: false,
            pbr_only: Default::default(),
        };
        let cache = engine::session::AnalysisCache::default();
        let sink = std::sync::Arc::new(engine::events::NullSink);
        let cancel = CancelToken::default();
        let s = engine::also::run_also(&e, &cache, req, &spec, sink, &cancel).unwrap();
        assert!(s.error.is_none() && s.phases.len() == 3, "{:?}", s.error);
        s.helper_lines
    };
    assert_eq!(
        listed("iron_m"),
        [""; 0],
        "control: the entry the `_m` takes"
    );
    let lines = listed("source_m");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("'textures/pbr/a/source_m'"), "{lines:?}");
}

/// Note PT: a set left out of an Also export costs its plans nothing while every entry has matched, and one name a plan
/// otherwise, however many maps it has.
#[test]
fn a_left_out_set_is_named_only_for_an_unmatched_entry() {
    use engine::visits::{get, Row};
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("in");
    for s in ["iron", "brass"] {
        for f in ["", "_n", "_rmaos"] {
            png(&root, &format!("textures/pbr/a/{s}{f}.png"), 8);
        }
    }
    let named = |sets: &[&str], toml: &str| {
        let toml = format!("[export]\nalso = [\"cm\"]\nskip = [\"textures/pbr/a/brass\"]\n{toml}");
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        let mut req = BatchRequest::new(vec![root.clone()], d.path().join("out"), Target::Cs);
        req.recursive = true;
        req.dry_run = true;
        req.accept = engine::policy::AcceptSuggestions::High;
        req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
        let e = Engine::new().unwrap();
        let spec = engine::also::AlsoSpec {
            cfg: e.check(req.clone()).unwrap().export(),
            location: d.path().join("out"),
            scanned: false,
            pbr_only: Default::default(),
        };
        let before = get(Row::LeftOutNames);
        let s = engine::also::run_also(
            &e,
            &engine::session::AnalysisCache::default(),
            req,
            &spec,
            std::sync::Arc::new(engine::events::NullSink),
            &CancelToken::default(),
        )
        .unwrap();
        assert!(s.error.is_none() && s.phases.len() == 3, "{:?}", s.error);
        assert!(s.sets.iter().any(|n| n.id.ends_with("brass")));
        get(Row::LeftOutNames) - before
    };
    assert_eq!(named(&["format=bc7"], ""), 0);
    assert_eq!(named(&["file:**/nope.png.format=bc7"], ""), 2);
    let key = "[files.\"textures/pbr/a/brass_m\"]\nalpha.threshold = 150\n";
    assert_eq!(named(&[], key), 2);
}
