//! M6 Track F3b: `[inputs]` aliases in `sdc.toml` read a source under another name; the file is never touched.
use engine::api::*;
use engine::codes::Code;
use engine::config::{Subtype, Target};
use engine::events::*;
use engine::policy::{AcceptSuggestions, ResolvedJob};
use image::{ImageBuffer, Rgb};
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

/// `in/armor/wall.png` (a diffuse), `in/armor/wallnormal.png` (a normal map saved without `_n`), and
/// `in/armor/other.png`. `toml` is written to `in/sdc.toml`.
fn fixture(toml: &str) -> TempDir {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("in");
    rgb(&r, "armor/wall.png", [90, 60, 30]);
    rgb(&r, "armor/wallnormal.png", [128, 128, 255]);
    rgb(&r, "armor/other.png", [40, 80, 20]);
    std::fs::write(r.join("sdc.toml"), toml).unwrap();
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

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn job<'a>(p: &'a Plan, tail: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| slash(&j.output).ends_with(tail))
        .unwrap_or_else(|| panic!("no job writing {tail}"))
}

fn warnings(events: &[EngineEvent], code: Code) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == code => Some(w.message.clone()),
            _ => None,
        })
        .collect()
}

const WALL_N: &str = "[inputs.\"armor/wallnormal.png\"]\nas = \"armor/wall_n.png\"\n";

#[test]
fn an_alias_renames_the_file_for_grouping_kind_and_output() {
    let d = fixture(WALL_N);
    let (p, events) = plan_events(req(&d));
    let j = job(&p, "out/armor/wall_n.dds");
    assert!(
        slash(&j.input).ends_with("in/armor/wallnormal.png"),
        "decoded from the real file"
    );
    assert_eq!(j.game_path, "armor/wall_n.png");
    assert_eq!(j.profile.subtype, Subtype::Normal);
    assert_eq!(
        job(&p, "out/armor/wall.dds").set_key,
        j.set_key,
        "joins the wall set"
    );
    assert!(!p
        .jobs
        .iter()
        .any(|j| slash(&j.output).ends_with("wallnormal.dds")));
    assert!(warnings(&events, Code::InAliasInvalid).is_empty());
    assert!(warnings(&events, Code::InAliasStale).is_empty());
    assert!(
        d.path().join("in/armor/wallnormal.png").exists(),
        "never renamed on disk"
    );
}

#[test]
fn the_key_matches_without_extension_and_in_any_case_and_the_alias_may_drop_it() {
    let d = fixture("[inputs.\"Armor/WallNormal\"]\nas = 'armor\\wall_n'\n");
    let (p, events) = plan_events(req(&d));
    assert_eq!(
        job(&p, "out/armor/wall_n.dds").profile.subtype,
        Subtype::Normal
    );
    assert!(warnings(&events, Code::InAliasInvalid).is_empty());
}

#[test]
fn a_folder_alias_moves_the_output_and_the_game_path() {
    let d = fixture("[inputs.\"armor/other.png\"]\nas = \"clutter/other.png\"\n");
    let (p, _) = plan_events(req(&d));
    let j = job(&p, "out/clutter/other.dds");
    assert_eq!(j.game_path, "clutter/other.png");
}

#[test]
fn files_settings_stay_keyed_by_the_real_file() {
    let d = fixture(&format!(
        "{WALL_N}[files.\"armor/wallnormal.png\"]\nalpha.threshold = 100\n"
    ));
    let (p, events) = plan_events(req(&d));
    let j = job(&p, "out/armor/wall_n.dds");
    assert_eq!(j.profile.alpha.threshold, 100);
    assert_eq!(j.provenance["alpha.threshold"].to_string(), "project_file");
    assert!(warnings(&events, Code::CfgFileUnmatched).is_empty());
}

#[test]
fn two_keys_on_one_file_apply_the_first_and_refuse_the_second() {
    // BTreeMap order puts `armor/wall` before `armor/wall.png`.
    let d = fixture(&format!(
        "{}{}[files.\"armor/wall.png\"]\nalpha.threshold = 100\n",
        "[inputs.\"armor/wall\"]\nas = \"armor/a.png\"\n",
        "[inputs.\"armor/wall.png\"]\nas = \"armor/b.png\"\n"
    ));
    let (p, events) = plan_events(req(&d));
    assert_eq!(
        job(&p, "out/armor/a.dds").profile.alpha.threshold,
        100,
        "[files] still sees the real file"
    );
    assert!(!p
        .jobs
        .iter()
        .any(|j| slash(&j.output).ends_with("armor/b.dds")));
    let w = warnings(&events, Code::InAliasInvalid);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("armor/wall.png"), "{}", w[0]);
}

#[test]
fn a_rule_glob_sees_the_alias() {
    let d = fixture(&format!(
        "{WALL_N}[[rules]]\nmatch = {{ glob = \"**/*_n.png\" }}\noverrides = {{ alpha = {{ threshold = 77 }} }}\n"
    ));
    let (p, _) = plan_events(req(&d));
    assert_eq!(job(&p, "out/armor/wall_n.dds").profile.alpha.threshold, 77);
}

#[test]
fn refused_aliases_leave_the_file_as_it_is() {
    for (alias, why) in [
        ("armor/wall_n.tga", "own extension"),
        ("../wall_n.png", ".."),
        ("C:/wall_n.png", "relative"),
        ("armor/other.png", "already another file"),
        ("", "names no file"),
    ] {
        let d = fixture(&format!(
            "[inputs.\"armor/wallnormal.png\"]\nas = '{alias}'\n"
        ));
        let (p, events) = plan_events(req(&d));
        let w = warnings(&events, Code::InAliasInvalid);
        assert_eq!(w.len(), 1, "{alias}: {w:?}");
        assert!(w[0].contains(why), "{alias}: {}", w[0]);
        job(&p, "out/armor/wallnormal.dds");
    }
}

#[test]
fn two_aliases_onto_one_name_refuse_the_second() {
    let d = fixture(concat!(
        "[inputs.\"armor/other.png\"]\nas = \"armor/wall_n.png\"\n",
        "[inputs.\"armor/wallnormal.png\"]\nas = \"armor/wall_n.png\"\n"
    ));
    let (p, events) = plan_events(req(&d));
    assert_eq!(warnings(&events, Code::InAliasInvalid).len(), 1);
    assert_eq!(
        p.jobs
            .iter()
            .filter(|j| slash(&j.output).ends_with("armor/wall_n.dds"))
            .count(),
        1
    );
}

/// Pin of existing behaviour: a file already in the project holds its name even when its output name drops a suffix
/// (`_basecolor`), so the alias is refused and the aliased file keeps its own name.
#[test]
fn an_alias_onto_a_file_whose_output_name_drops_a_suffix_is_refused() {
    let d = fixture("[inputs.\"armor/other.png\"]\nas = \"armor/wall_basecolor.png\"\n");
    rgb(
        &d.path().join("in"),
        "armor/wall_basecolor.png",
        [10, 20, 30],
    );
    let (p, events) = plan_events(req(&d));
    assert_eq!(warnings(&events, Code::InAliasInvalid).len(), 1);
    job(&p, "out/armor/other.dds");
}

/// Pin of existing behaviour: only files hold names, so a folder named like the alias does not refuse it.
#[test]
fn a_folder_named_like_the_alias_is_not_a_collision() {
    let d = fixture("[inputs.\"armor/other.png\"]\nas = \"armor/folder.png\"\n");
    std::fs::create_dir_all(d.path().join("in/armor/folder.png")).unwrap();
    let (p, events) = plan_events(req(&d));
    assert!(warnings(&events, Code::InAliasInvalid).is_empty());
    job(&p, "out/armor/folder.dds");
}

#[test]
fn a_key_that_matches_no_file_is_stale() {
    let d = fixture("[inputs.\"armor/gone.png\"]\nas = \"armor/gone_n.png\"\n");
    let (_, events) = plan_events(req(&d));
    let w = warnings(&events, Code::InAliasStale);
    assert_eq!(w.len(), 1);
    assert!(w[0].contains("armor/gone.png"));
}

#[test]
fn no_inputs_table_changes_nothing() {
    let d = fixture("");
    let (p, _) = plan_events(req(&d));
    job(&p, "out/armor/wallnormal.dds");
    assert!(p
        .jobs
        .iter()
        .all(|j| !slash(&j.output).ends_with("wall_n.dds")));
}

#[test]
fn a_user_config_cannot_hold_inputs() {
    let d = fixture("");
    let user = d.path().join("user.toml");
    std::fs::write(&user, WALL_N).unwrap();
    let mut r = req(&d);
    r.user_config = Some(user);
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink, "t");
    let Err(e) = Engine::new()
        .unwrap()
        .plan(r, &rep, &CancelToken::default())
    else {
        panic!("a user config with [inputs] must be refused");
    };
    assert!(e.to_string().contains("[inputs] is only valid"), "{e}");
}

/// Backlog T19: a project config named in another case than the input folder (Windows paths do not care) still
/// applies its aliases.
#[cfg(windows)]
#[test]
fn an_alias_applies_when_root_and_input_differ_only_in_case() {
    let d = fixture(WALL_N);
    let mut r = req(&d);
    let upper = d.path().join("in").to_string_lossy().to_uppercase();
    r.project_config = Some(Path::new(&upper).join("sdc.toml"));
    let (p, events) = plan_events(r);
    assert!(warnings(&events, Code::InAliasInvalid).is_empty());
    assert_eq!(
        job(&p, "out/armor/wall_n.dds").profile.subtype,
        Subtype::Normal
    );
}

/// A doubled separator or a `.` part doesn't hide that the name is another file's, nor does either reach the output.
#[test]
fn an_alias_spelled_with_empty_parts_is_the_plain_name() {
    for alias in ["armor//wall.png", "armor/./wall.png", "armor/.//wall"] {
        let d = fixture(&format!("[inputs.\"armor/other.png\"]\nas = \"{alias}\"\n"));
        let (p, events) = plan_events(req(&d));
        let refused = warnings(&events, Code::InAliasInvalid);
        assert!(
            refused.len() == 1 && refused[0].contains("armor/wall.png is already another"),
            "{alias}: {refused:?}"
        );
        assert!(p.skipped.is_empty(), "{alias}: {:?}", p.skipped);
        assert!(slash(&job(&p, "out/armor/wall.dds").input).ends_with("in/armor/wall.png"));
        job(&p, "out/armor/other.dds");
        let own = [
            ("armor/other.dds", "in/armor/other.png"),
            ("armor/wall.dds", "in/armor/wall.png"),
        ];
        assert_eq!(
            written(&d),
            own.map(|(o, s)| (o.into(), s.into())),
            "{alias}"
        );
    }
    let d = fixture("[inputs.\"armor/other.png\"]\nas = \"clutter//./new.png\"\n");
    let (p, events) = plan_events(req(&d));
    assert!(warnings(&events, Code::InAliasInvalid).is_empty());
    assert_eq!(job(&p, "out/clutter/new.dds").game_path, "clutter/new.png");
    let renamed = ("clutter/new.dds".into(), "in/armor/other.png".into());
    assert!(written(&d).contains(&renamed), "{:?}", written(&d));
}

/// Exports `d` and gives each file written there with the source its record names, but for the file without a type. A
/// record whose file is missing or has other bytes fails.
fn written(d: &TempDir) -> Vec<(String, String)> {
    let mut r = req(d);
    r.accept = AcceptSuggestions::High;
    let out = r.output_root.clone();
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let rep = Reporter::new(Arc::new(VecSink::default()), "t");
    let plan = engine.plan(r, &rep, &cancel).unwrap();
    engine.run(plan, &rep, &cancel).unwrap();
    let root = slash(d.path()) + "/";
    let records = engine::manifest::Manifest::at(&out).read().unwrap();
    let files = records.values().map(|e| {
        let bytes = std::fs::read(out.join(&e.output)).unwrap();
        let sha = engine::publish::sha256_hex(&bytes);
        assert_eq!(e.output_sha256, Some(sha), "{}", e.output);
        let source = e.raw["source"].as_str().unwrap();
        (e.output.clone(), source.replace(&root, ""))
    });
    files.filter(|(o, _)| !o.contains("wallnormal")).collect()
}
