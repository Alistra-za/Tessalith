//! The headless UI driver: runs the real app on a generated project, replays a JSON-lines step script and writes a
//! screenshot and the AccessKit tree after every step. It opens no window: file dialogs are answered by a fake
//! backend and Explorer requests are recorded (Note HM3). Every run starts from a fresh fixture (Note HM2).
//!
//! Usage:
//!   cargo test --offline -p sdc-gui --test ui_drive -- --fixture <name> --script <steps.jsonl> --out <dir>
//!       [--size <W>x<H>] [--theme dark|light] [--goal '<one expect or check line>']
//!   cargo test --offline -p sdc-gui --test ui_drive -- --list      fixture names, then `check <name>` lines
//!   Any other arguments (cargo test's own, e.g. --skip render_): prints one line and exits 0.
//! The `archives` fixture reads two environment variables, here and nowhere else (Note IM1): SDC_ARCHIVES_BSA, a
//! folder whose .bsa files are copied into the fixture's bsa/ (only read), and SDC_ARCHIVES_CRAFTED, a folder that must
//! not exist yet: it is created and filled with the fixture's generated files for the CLI before the run.
//! SDC_ARCHIVES_BSA copies every .bsa of whatever folder it names (read only).
//! Exit 0: every step ran. 1: a step failed (its frame and run.json are still written). 2: bad arguments or fixture,
//! or a frame could not be written (run.json is still written, with that step marked failed).
//!
//! Steps, one JSON object per line (`op` picks the kind; a target names exactly one of `label`, `starts`,
//! `placeholder`, plus optional `role` and `index`, 0 = first in reading order):
//!   {"op":"click","at":{"label":"Open"},"mods":"Ctrl+Shift"}   also double_click, right_click, hover
//!   {"op":"type","text":"abc","at":{"placeholder":"Search"}}   `at` clicks the field first
//!   {"op":"key","key":"Ctrl+K"}        {"op":"drag","from":{..},"to":{..}}
//!   {"op":"scroll","at":{..},"dir":"up|down|left|right|into_view","times":3}
//!   {"op":"resize","w":1100,"h":700}   {"op":"settle","frames":4}
//!   {"op":"pick","path":"textures"}    queue the answer of the next file dialog (a path inside the fixture folder;
//!                                      no answer queued = Cancel)
//!   {"op":"expect","fact":"/selection","equals":"set:architecture/stone/stonewall"}   also "contains": v, "absent": true
//!   {"op":"check","name":"sets_pills_match_their_counts"}   a named Rust check (oracles.rs; `--list` names them)
//! `fact` is a JSON Pointer (RFC 6901) into the frame's state.json; a `/` inside a set id or item key is written `~1`
//! (`/items/architecture~1stone~1stonewall.png/status`). Exactly one of equals, contains, absent. `contains` on an
//! array means an element equals it, on a string a substring, on an object a key.
//!
//! state.json, per frame: dialog (variant name or null), review_open, selection ("none" | "item:<key>" | "set:<id>"),
//! selected_sets [id], expanded, dirty, counts {items, visible_items, sets, visible_sets, problems}, sets_filter
//! {search, attention, ready, no_json, shader}, textures_filter {search, needs_decision, warnings, failed,
//! not_in_set, subtype, format, set}, sets {<id>: {key, shader, visible, selected, members, slots: {<SlotKind>:
//! "empty" | "own:<item key>" | "borrowed:<set id>"}}}, items {<key>: {name, set, status, visible, output}} (output
//! relative to the export folder), problems [{level, at, text}].
//!
//! `--goal '<line>'` is one expect or check line read on every frame (00 included) without failing the run: the first
//! frame where it passes prints `GOAL REACHED at step n` and sets run.json `goal: {line, reached_at: n}`; never
//! passing gives `reached_at: null`. A check that only notes ("not checked") does not reach the goal.
//!
//! Output in --out: `00` is the settled start, `NN` follows step NN. Per frame `NN.tree.txt` (the AccessKit tree, with
//! focused/disabled/hovered/clipped/offscreen marks), `NN.state.json`, `NN.checks.json` (the mechanical checks of
//! checks.rs plus a `filter` finding for a check step's note) and `NN.png`; run.json `findings` counts them per check. `steps.jsonl` is the script;
//! `run.json` holds {fixture, size (at the start, after --size), final_size, theme, adapter, comparable, ms_fixture, ms_total, steps: [{n, line, ok, ms,
//! error, note}], dialogs, shell: [{step, request}], goal, owned}. `ms_fixture` is the fixture build, app start and first settle. Screenshots are comparable with the doc shots only when the adapter is the
//! one in shots.toml; the driver says so when it is not.
//! `owned` lists each file the run wrote with its hash. A later run deletes only listed files that are unchanged and
//! never replaces another file in --out: one already there is kept and stops the run (exit 2) with its name. --out and
//! --script must lie outside %APPDATA%\sdc and %LOCALAPPDATA%\sdc (the real ones, read before the run redirects them).

#[path = "../support/app_data_guard.rs"]
mod app_data_guard;
#[path = "../app_harness/mod.rs"]
mod app_harness;
mod checks;
mod fixtures;
mod frame;
#[allow(
    dead_code,
    reason = "this driver reads the doc-shot manifest's render settings and adapter, but not its shot and exempt lists, the render fonts or `Manifest::png`; the doc_shots test does"
)]
#[path = "../doc_shots/manifest.rs"]
mod manifest;
mod oracles;
mod owned;
mod state;
mod steps;
#[path = "../support/mod.rs"]
mod support;

use app_data_guard::ProtectedRoots;
use app_harness::{adapter_name, redirect_app_data, H};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Instant;
use steps::Step;

struct Args {
    fixture: String,
    script: PathBuf,
    out: PathBuf,
    size: Option<(f32, f32)>,
    light: Option<bool>,
    goal: Option<String>,
}

enum Parsed {
    Passthrough,
    List,
    Run(Args),
}

fn parse_size(s: &str) -> Result<(f32, f32), String> {
    let (w, h) = s
        .split_once('x')
        .ok_or_else(|| format!("--size \"{s}\" is not <W>x<H>"))?;
    let n = |v: &str| {
        v.parse::<f32>()
            .ok()
            .filter(|v| *v >= 200.0)
            .ok_or_else(|| format!("--size \"{s}\" is not <W>x<H>"))
    };
    Ok((n(w)?, n(h)?))
}

fn parse_args(args: &[String]) -> Result<Parsed, String> {
    const OURS: [&str; 7] = [
        "--fixture",
        "--script",
        "--out",
        "--size",
        "--theme",
        "--goal",
        "--list",
    ];
    if !args.iter().any(|a| OURS.contains(&a.as_str())) {
        return Ok(Parsed::Passthrough);
    }
    if args.iter().any(|a| a == "--list") {
        return Ok(Parsed::List);
    }
    let (mut fixture, mut script, mut out, mut size, mut light, mut goal) =
        (None, None, None, None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--fixture" => fixture = Some(value()?),
            "--script" => script = Some(PathBuf::from(value()?)),
            "--out" => out = Some(PathBuf::from(value()?)),
            "--size" => size = Some(parse_size(&value()?)?),
            "--goal" => goal = Some(value()?),
            "--theme" => {
                light = Some(match value()?.as_str() {
                    "light" => true,
                    "dark" => false,
                    t => return Err(format!("--theme \"{t}\" is not dark or light")),
                })
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    fn need<T>(o: Option<T>, n: &str) -> Result<T, String> {
        o.ok_or_else(|| format!("{n} is required"))
    }
    Ok(Parsed::Run(Args {
        fixture: need(fixture, "--fixture")?,
        script: need(script, "--script")?,
        out: need(out, "--out")?,
        size,
        light,
        goal,
    }))
}

/// Findings per check over the whole run, for run.json.
type Counts = std::collections::BTreeMap<&'static str, usize>;

/// A check step's note as a finding of this frame.
fn oracle_finding(step: &Step, note: &str) -> Option<checks::Finding> {
    let Step::Check { name } = step else {
        return None;
    };
    Some(checks::Finding {
        check: "filter",
        rule: format!("oracle {name}"),
        subject: checks::Subject::default(),
        other: None,
        detail: note.to_string(),
    })
}

fn write_frame(
    h: &mut H,
    out: &Path,
    n: usize,
    extra: Option<checks::Finding>,
    counts: &mut Counts,
    own: &mut owned::Manifest,
) -> Result<(), String> {
    let snap = frame::snapshot(h);
    let mut found = checks::run_checks(&snap);
    found.extend(extra);
    for f in &found {
        *counts.entry(f.check).or_default() += 1;
    }
    let json = serde_json::to_string_pretty(&found).unwrap();
    owned::write_frame(out, &format!("{n:02}.checks.json"), json.as_bytes(), own)?;
    let text = frame::tree_text(&snap);
    owned::write_frame(out, &format!("{n:02}.tree.txt"), text.as_bytes(), own)?;
    let state = serde_json::to_string_pretty(&state::state_json(&h.state().model)).unwrap();
    owned::write_frame(out, &format!("{n:02}.state.json"), state.as_bytes(), own)?;
    let mut png = std::io::Cursor::new(Vec::new());
    h.render()?
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    owned::write_frame(out, &format!("{n:02}.png"), png.get_ref(), own)
}

fn run(a: Args, roots: &ProtectedRoots) -> Result<i32, String> {
    // Every path the caller chose, before its first access (FS audit Important 10).
    roots.check(&a.out).map_err(|e| format!("--out: {e}"))?;
    roots
        .check(&a.script)
        .map_err(|e| format!("--script: {e}"))?;
    let text = std::fs::read_to_string(&a.script)
        .map_err(|e| format!("cannot read {}: {e}", a.script.display()))?;
    let script = steps::parse_script(&text)?;
    fixtures::lookup(&a.fixture)?;
    let goal = match &a.goal {
        None => None,
        Some(line) => match steps::parse_script(line)?.as_slice() {
            [(_, s @ (Step::Expect { .. } | Step::Check { .. }))] => {
                Some((line.clone(), s.clone()))
            }
            _ => return Err("--goal must be exactly one expect or check line".into()),
        },
    };
    archives_environment(&a.fixture, roots)?;
    let mut reached: Option<usize> = None;
    std::fs::create_dir_all(&a.out).map_err(|e| e.to_string())?;
    // Only what the last run wrote goes; anything else in `out` is the caller's and stops the run if it is in the way.
    let mut own = owned::clear(&a.out);
    owned::copy_script(&a.out, &a.script, &text, &mut own)?;

    let t0 = Instant::now();
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    // The fixture folder (the project) is the temp dir; refuse it before anything is built there.
    roots
        .check(tmp.path())
        .map_err(|e| format!("project: {e}"))?;
    redirect_app_data(tmp.path());
    let dir = tmp.path().join("fixture");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (mut h, run) = fixtures::start(&a.fixture, &dir, true)?;
    let ms_fixture = t0.elapsed().as_millis();
    if let Some((w, hh)) = a.size {
        h.set_size(eframe::egui::vec2(w, hh));
        fixtures::settled(&mut h, 4)?;
    }
    let start = h.ctx.content_rect().size(); // run.json `size`: what -Replay and -Collect start from
    let render = manifest::load(&manifest::repo_root().join("docs/img/gui/shots.toml")).render;
    let light = a.light.unwrap_or(render.theme == "light");
    if a.light.is_some() {
        h.ctx.set_theme(if light {
            eframe::egui::Theme::Light
        } else {
            eframe::egui::Theme::Dark
        });
        fixtures::settled(&mut h, 2)?;
    }
    let adapter = adapter_name();
    let comparable = adapter == render.adapter;
    if !comparable {
        println!("screenshots not comparable: adapter {adapter}");
    }
    let (mut rows, mut shell, mut code) = (vec![], vec![], 0);
    let mut counts = Counts::new();
    let mut start_error = write_frame(&mut h, &a.out, 0, None, &mut counts, &mut own).err();
    if start_error.is_some() {
        code = 2;
    }
    // the goal is read on every frame, 00 included, and never fails the run
    let mut see_goal = |h: &H, n: usize| {
        if let (Some((_, g)), None) = (&goal, reached) {
            if fixtures::evaluate(h, g) == Ok(None) {
                reached = Some(n);
                println!("GOAL REACHED at step {n}");
            }
        }
    };
    see_goal(&h, 0);
    for (i, (line, step)) in script.iter().enumerate() {
        if code != 0 {
            break;
        }
        let n = i + 1;
        let t = Instant::now();
        let res = fixtures::app_step(&mut h, &run, step);
        let ms = t.elapsed().as_millis();
        let log = h.state_mut().shell_log.as_mut().map(std::mem::take);
        for r in log.into_iter().flatten() {
            shell.push(json!({"step": n, "request": format!("{r:?}")}));
        }
        let extra = match &res {
            Ok(Some(note)) => oracle_finding(step, note),
            _ => None,
        };
        let written = write_frame(&mut h, &a.out, n, extra, &mut counts, &mut own);
        see_goal(&h, n);
        let (mut ok, mut error, note) = match res {
            Ok(note) => (true, None, note),
            Err(e) => (false, Some(e), None),
        };
        if !ok {
            code = 1;
        }
        if let Err(e) = written {
            // exit 2 outranks a failed step: the frame, not the script, is what broke
            ok = false;
            code = 2;
            error = Some(match error {
                Some(s) => format!("{s}; frame not written: {e}"),
                None => format!("frame not written: {e}"),
            });
        }
        println!("{n:02} {} {line}", if ok { "ok" } else { "FAIL" });
        if let Some(e) = &error {
            println!("    {e}");
        }
        rows.push(json!({"n": n, "line": line, "ok": ok, "ms": ms, "error": error, "note": note}));
        if !ok {
            break;
        }
    }
    if let Some(e) = &start_error {
        eprintln!("ui_drive: frame 00 not written: {e}");
    }
    let end = h.ctx.content_rect().size();
    let summary = json!({
        "fixture": a.fixture,
        "size": [start.x, start.y],
        "final_size": [end.x, end.y],
        "theme": if light { "light" } else { "dark" },
        "adapter": adapter,
        "comparable": comparable,
        "ms_fixture": ms_fixture,
        "ms_total": t0.elapsed().as_millis(),
        "steps": rows,
        "dialogs": *run.picker.asked.lock().unwrap(),
        "shell": shell,
        "findings": counts,
        "goal": goal.as_ref().map(|(line, _)| json!({"line": line, "reached_at": reached})),
        "error": start_error.take(),
        "owned": owned::record(&own),
    });
    owned::write_frame(
        &a.out,
        "run.json",
        serde_json::to_string_pretty(&summary).unwrap().as_bytes(),
        &mut own,
    )?;
    Ok(code)
}

/// The two variables of the `archives` fixture, read here and nowhere else (Note IM1). `SDC_ARCHIVES_BSA` is a folder
/// of real `.bsa` files, only read. `SDC_ARCHIVES_CRAFTED` is a new folder that gets the fixture's generated files.
fn archives_environment(fixture: &str, roots: &ProtectedRoots) -> Result<(), String> {
    let read = |name| {
        (fixture == "archives")
            .then(|| std::env::var_os(name))
            .flatten()
    };
    let plan = fixtures::archives_env_plan(
        fixture,
        read("SDC_ARCHIVES_BSA"),
        read("SDC_ARCHIVES_CRAFTED"),
    );
    if let Some(src) = plan.bsa {
        std::fs::read_dir(&src).map_err(|e| format!("SDC_ARCHIVES_BSA {}: {e}", src.display()))?;
        fixtures::set_real_archives(src);
    }
    if let Some(out) = plan.crafted {
        roots
            .check(&out)
            .map_err(|e| format!("SDC_ARCHIVES_CRAFTED: {e}"))?;
        fixtures::export_crafted(&out)
            .map_err(|e| format!("SDC_ARCHIVES_CRAFTED {}: {e}", out.display()))?;
    }
    Ok(())
}

fn main() {
    // First, before `run` redirects the app-data variables.
    let roots = ProtectedRoots::capture();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match parse_args(&args) {
        Ok(Parsed::Passthrough) => {
            println!("ui_drive: no --fixture given, nothing to run (see the header of tests/ui_drive/main.rs)");
            0
        }
        Ok(Parsed::List) => {
            for (n, _) in fixtures::FIXTURES {
                println!("{n}");
            }
            for (n, _) in oracles::ORACLES {
                println!("check {n}");
            }
            0
        }
        Ok(Parsed::Run(a)) => run(a, &roots).unwrap_or_else(|e| {
            eprintln!("ui_drive: {e}");
            2
        }),
        Err(e) => {
            eprintln!("ui_drive: {e}");
            2
        }
    };
    std::process::exit(code);
}
