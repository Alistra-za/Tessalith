//! Note NR9: a mesh's clamp mode (`BatchRequest::edge_evidence`) beats the seam ratio under `mips.edge = auto`, on every
//! plan path, and an explicit `[files] mips.edge` plans and writes what the hint did (the GUI records it).
mod also_support;

use engine::api::*;
use engine::config::{MipEdge, Target};
use engine::edge_evidence::EdgeEvidence;
use engine::events::{NullSink, Reporter};
use engine::policy::AcceptSuggestions;
use engine::presets::ConfigFile;
use engine::session::{AnalysisCache, Session};
use image::{ImageBuffer, Rgb};
use std::path::Path;

const GAME_PATH: &str = "textures/a/wall.png";
const KEY: &str = "textures/a/wall.dds";

const CLAMP: EdgeEvidence = EdgeEvidence {
    u_wrap: Some(false),
    v_wrap: Some(false),
};

/// A 32x32 sine in both axes, three cycles: it tiles, so the seam ratio says wrap and only the meshes can say clamp.
fn put_tiling(root: &Path) {
    let p = root.join("in").join(GAME_PATH);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let wave =
        |i: u32| (127.5 + 100.0 * (f64::from(i) * 3.0 * std::f64::consts::TAU / 32.0).sin()) as u8;
    ImageBuffer::from_fn(32, 32, |x, y| Rgb([wave(x), wave(y), wave(x + y)]))
        .save(p)
        .unwrap();
}

/// `mips.edge = auto` with a tent filter (the edge only matters off Box); `files` is more project TOML.
fn request(root: &Path, out: &str, files: &str, ev: Option<EdgeEvidence>) -> BatchRequest {
    let mut req = BatchRequest::new(vec![root.join("in")], root.join(out), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.project_config_inline = Some(
        ConfigFile::parse(
            &format!("[defaults]\nmips = {{ edge = \"auto\", filter = \"tent\" }}\n{files}"),
            "edge evidence",
        )
        .unwrap(),
    );
    req.edge_evidence.extend(ev.map(|e| (KEY.to_string(), e)));
    req
}

fn hint(plan: &Plan) -> Option<EdgeEvidence> {
    plan.jobs
        .iter()
        .find(|j| j.game_path == GAME_PATH)
        .expect("the wall job")
        .profile
        .edge_evidence
}

fn reporter() -> Reporter {
    Reporter::new(std::sync::Arc::new(NullSink), "edge-evidence")
}

fn export(req: BatchRequest) -> Vec<u8> {
    let out = req.output_root.clone();
    let engine = Engine::new().unwrap();
    let (rep, cancel) = (reporter(), CancelToken::default());
    let plan = engine.plan(req, &rep, &cancel).unwrap();
    assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
    std::fs::read(out.join(KEY)).unwrap()
}

#[test]
fn the_edge_hint_reaches_every_plan_path() {
    let d = tempfile::tempdir().unwrap();
    put_tiling(d.path());
    let (rep, cancel) = (reporter(), CancelToken::default());
    for ev in [Some(CLAMP), None] {
        let want = ev;
        let req = || request(d.path(), "out", "", ev);
        let engine = Engine::new().unwrap();
        assert_eq!(hint(&engine.plan(req(), &rep, &cancel).unwrap()), want);
        let cached = engine
            .plan_cached(req(), &rep, &cancel, &AnalysisCache::default())
            .unwrap();
        assert_eq!(hint(&cached), want);
        let session = Session::new().unwrap();
        let kept = session.plan_and_keep(req(), &rep, &cancel).unwrap();
        assert_eq!(hint(&kept), want);
        // The fast re-plan: an edit to the file's own `[files]` entry, on the skeleton the full plan stored.
        let edit = vec![(
            "textures/a/wall.png".to_string(),
            Some(toml::from_str("format = \"bc7\"").unwrap()),
        )];
        let mut edited = req();
        edited.project_config_inline.as_mut().unwrap().files.insert(
            edit[0].0.clone(),
            serde_json::to_value(edit[0].1.as_ref().unwrap()).unwrap(),
        );
        let partial = session
            .replan_sets_on(session.skeleton().as_deref(), &edited, &edit, &rep, &cancel)
            .unwrap();
        assert_eq!(hint(&partial.plan), want);
    }
}

/// `Session::export` plans and runs inside; the hint is seen in what it writes: the bytes of the clamp that was sent
/// differ from the same project's without it.
#[test]
fn a_session_export_writes_what_the_hint_says() {
    let d = tempfile::tempdir().unwrap();
    put_tiling(d.path());
    let (rep, cancel) = (reporter(), CancelToken::default());
    let session = Session::new().unwrap();
    let mut bytes = vec![];
    for (out, ev) in [("hinted", Some(CLAMP)), ("plain", None)] {
        let req = request(d.path(), out, "", ev);
        assert_eq!(session.export(req, &rep, &cancel).unwrap().converted, 1);
        bytes.push(std::fs::read(d.path().join(out).join(KEY)).unwrap());
    }
    assert!(bytes[0] != bytes[1], "the hint changed nothing");
    assert!(bytes[0] == export(request(d.path(), "explicit", &explicit("clamp"), None)));
}

const WRAP: EdgeEvidence = EdgeEvidence {
    u_wrap: Some(true),
    v_wrap: Some(true),
};

/// Branch review #3a: the evidence key is the final output's game path. A GUI output path that moves
/// `textures/a/wall.png` to `textures/b/body.dds` reads `textures/b/body.dds`, never the input folder's
/// `textures/a/body.dds`.
#[test]
fn a_mapped_output_reads_the_evidence_of_its_own_path() {
    let d = tempfile::tempdir().unwrap();
    put_tiling(d.path());
    let mut req = request(d.path(), "out", "", None);
    req.output_paths.insert(
        engine::sets::OutputKey::File(GAME_PATH.into()),
        "textures/b/body.dds".into(),
    );
    req.edge_evidence
        .insert("textures/b/body.dds".to_string(), CLAMP);
    req.edge_evidence
        .insert("textures/a/body.dds".to_string(), WRAP);
    let plan = Engine::new()
        .unwrap()
        .plan(req, &reporter(), &CancelToken::default())
        .unwrap();
    let job = &plan.jobs[0];
    assert!(
        job.output.ends_with("textures/b/body.dds"),
        "{:?}",
        job.output
    );
    assert_eq!(job.profile.edge_evidence, Some(CLAMP));
}

/// Branch review #3a, as the GUI plans: its output paths are under the export folder, above the output root when the
/// input root is a `Textures` folder (spelled with a capital on disk) or a folder inside `textures`, so the mapped
/// output lies outside the output root. It still reads `textures/b/body.dds`.
#[test]
fn a_mapped_output_outside_the_output_root_reads_its_own_evidence() {
    for (src, root) in [
        ("in/Textures/a/wall.png", "in/Textures"),
        ("in/textures/a/wall.png", "in/textures/a"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(src);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        ImageBuffer::from_fn(32, 32, |x, y| Rgb([(x * 8) as u8, (y * 8) as u8, 90]))
            .save(&p)
            .unwrap();
        let mut req =
            BatchRequest::new(vec![d.path().join(root)], d.path().join("out"), Target::Cs);
        req.recursive = true;
        req.project_config_inline =
            Some(ConfigFile::parse("[defaults]\nmips = { edge = \"auto\" }\n", "edge").unwrap());
        req.output_paths.insert(
            engine::sets::OutputKey::File(
                if root.ends_with("/a") {
                    "wall.png"
                } else {
                    "a/wall.png"
                }
                .into(),
            ),
            "textures/b/body.dds".into(),
        );
        req.edge_evidence
            .insert("textures/b/body.dds".to_string(), CLAMP);
        let plan = Engine::new()
            .unwrap()
            .plan(req, &reporter(), &CancelToken::default())
            .unwrap();
        let job = &plan.jobs[0];
        assert!(
            job.output.ends_with("textures/b/body.dds"),
            "{root}: {:?}",
            job.output
        );
        assert_eq!(job.profile.edge_evidence, Some(CLAMP), "{root}");
    }
}

/// Branch review #3b: a CS `_fuzz` map typed `pbr_fuzz` is written `<base>_f.dds` (Fuzz-10), and its evidence is read
/// under that final name.
#[test]
fn a_fuzz_map_written_as_f_reads_the_evidence_of_the_f_path() {
    let d = tempfile::tempdir().unwrap();
    put_tiling(d.path());
    let a = d.path().join("in/textures/a");
    std::fs::copy(a.join("wall.png"), a.join("wall_fuzz.png")).unwrap();
    let mut req = request(
        d.path(),
        "out",
        "[files.\"textures/a/wall_fuzz.png\"]\nsubtype = \"pbr_fuzz\"\n",
        None,
    );
    req.edge_evidence
        .insert("textures/a/wall_f.dds".to_string(), CLAMP);
    let plan = Engine::new()
        .unwrap()
        .plan(req, &reporter(), &CancelToken::default())
        .unwrap();
    let job = plan
        .jobs
        .iter()
        .find(|j| j.game_path == "textures/a/wall_fuzz.png")
        .expect("the fuzz job");
    assert!(
        job.output.ends_with("textures/a/wall_f.dds"),
        "{:?}",
        job.output
    );
    assert_eq!(job.profile.edge_evidence, Some(CLAMP));
}

fn explicit(edge: &str) -> String {
    format!("[files.\"textures/a/wall.png\"]\nmips = {{ edge = \"{edge}\" }}\n")
}

/// Parity (Note NR9): the GUI's hinted plan writes the bytes `sdc convert` writes from the recorded `[files]` value,
/// and an unhinted `auto` writes the ratio's (wrap on a tiling texture).
#[test]
fn a_hinted_auto_output_writes_what_the_recorded_edge_writes() {
    let d = tempfile::tempdir().unwrap();
    put_tiling(d.path());
    let hinted = export(request(d.path(), "a", "", Some(CLAMP)));
    let recorded = export(request(d.path(), "b", &explicit("clamp"), None));
    let plain = export(request(d.path(), "c", "", None));
    let wrapped = export(request(d.path(), "d", &explicit("wrap"), None));
    assert!(hinted == recorded, "hinted differs from recorded");
    assert!(hinted != plain, "hint changed nothing");
    assert!(plain == wrapped, "plain auto is not wrap");

    let engine = Engine::new().unwrap();
    let (rep, cancel) = (reporter(), CancelToken::default());
    let a = engine
        .plan(request(d.path(), "a", "", Some(CLAMP)), &rep, &cancel)
        .unwrap();
    let b = engine
        .plan(
            request(d.path(), "b", &explicit("clamp"), None),
            &rep,
            &cancel,
        )
        .unwrap();
    let (ja, jb) = (&a.jobs[0], &b.jobs[0]);
    assert_eq!(
        (ja.profile.mips.edge, jb.profile.mips.edge),
        (MipEdge::Auto, MipEdge::Clamp)
    );
    assert_ne!(
        engine::manifest::profile_sha256(&ja.profile).unwrap(),
        engine::manifest::profile_sha256(&jb.profile).unwrap()
    );
}

/// Currency: an output written without the hint is rewritten by a plain `if-changed` run once the hint appears, and
/// kept while it does not change.
#[test]
fn a_new_hint_rewrites_the_output_on_a_plain_run() {
    let d = tempfile::tempdir().unwrap();
    put_tiling(d.path());
    let run = |ev| {
        let engine = Engine::new().unwrap();
        let (rep, cancel) = (reporter(), CancelToken::default());
        let plan = engine
            .plan(request(d.path(), "out", "", ev), &rep, &cancel)
            .unwrap();
        engine.run(plan, &rep, &cancel).unwrap()
    };
    assert_eq!(run(None).converted, 1);
    let again = run(None);
    assert_eq!((again.converted, again.up_to_date), (0, 1));
    assert_eq!(run(Some(CLAMP)).converted, 1);
    assert_eq!(run(Some(CLAMP)).up_to_date, 1);
}

/// Note NR9: the planner writes `edge_evidence`; a preset or config naming it is refused, and so is `--set`.
#[test]
fn edge_evidence_is_not_a_setting() {
    let d = tempfile::tempdir().unwrap();
    put_tiling(d.path());
    let (rep, cancel) = (reporter(), CancelToken::default());
    let engine = Engine::new().unwrap();
    for toml in [
        "[defaults]\nedge_evidence = { u_wrap = false, v_wrap = false }\n",
        "[files.\"textures/a/wall.png\"]\nedge_evidence = { u_wrap = false, v_wrap = false }\n",
    ] {
        let mut req = request(d.path(), "out", "", None);
        req.project_config_inline = Some(ConfigFile::parse(toml, "refusal").unwrap());
        let err = match engine.plan(req, &rep, &cancel) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("planned with edge_evidence written: {toml}"),
        };
        assert!(err.contains("edge_evidence"), "{err}");
    }
    assert!(engine::overrides::parse_set("edge_evidence.u_wrap=false").is_err());
    assert!(engine::overrides::parse_set("edge_evidence={}").is_err());
}

/// `run_also` clones the request per phase, so the hint reaches the PBR phase's job. The cup is a ramp, which the ratio
/// clamps, so a wrap hint changes its bytes.
#[test]
fn run_also_carries_the_hint() {
    use also_support::*;
    let wrap = EdgeEvidence {
        u_wrap: Some(true),
        v_wrap: Some(true),
    };
    let key = "textures/clutter/cup.dds";
    let mut written: Vec<Vec<u8>> = vec![];
    for ev in [Some(wrap), None] {
        let (_d, m, loc) = project(cup);
        let mut req = request_for_also(&m, &loc);
        req.edge_evidence.extend(ev.map(|e| (key.to_string(), e)));
        let (r, _) = also(req, &spec(&loc, &[]));
        r.unwrap();
        written.push(std::fs::read(loc.join("Mod PBR").join(key)).unwrap());
    }
    assert!(written[0] != written[1], "the hint changed nothing");
}

fn request_for_also(m: &Path, loc: &Path) -> BatchRequest {
    let mut req = also_support::request(m, loc);
    req.project_config_inline = Some(
        ConfigFile::parse(
            "[defaults]\nmips = { edge = \"auto\", filter = \"tent\" }\n",
            "also",
        )
        .unwrap(),
    );
    req
}
