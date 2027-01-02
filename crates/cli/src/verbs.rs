//! The `inspect` and `validate` verbs (spec §8): read-only analysis of inputs and of existing DDS files.
//!
//! Both are result verbs (DECISIONS Note J): their report goes to stdout. With `--json`, stdout carries only
//! JSON (`inspect`: the plan's events and one `dds_info` object per DDS; `validate`: one `dds_validation`
//! object per file) and `validate`'s human report moves to stderr.
use crate::args::*;
use crate::human::{skip_line, warning_line, TeeSink};
use crate::summary::{dds_files_text, Outcome, Progress, Summary, LIST_MAX};
use engine::api::{unmatched_key_line, BatchRequest, CancelToken, Engine, EngineError, Plan};
use engine::codes::{Code, Warning};
use engine::config::*;
use engine::dds::{check_header, DdsFile, DdsPixelFormat};
#[cfg(test)]
use engine::dds_report::WHOLE_READS;
use engine::dds_report::{carries_alpha, dds_info, dds_issues, format_name, read_file, DdsFiles};
use engine::decode::{decode_level, Decoded};
use engine::discover::{game_path, Found, InputKind};
use engine::events::{
    new_batch_id, EngineEvent, EventKind, EventSink, JsonLinesSink, NullSink, Reporter, SkipKind,
    VecSink,
};
use engine::group::split_suffix_with;
use engine::manifest::output_key;
use engine::policy::{availability_with, Availability, JobStatus, ResolvedJob};
use engine::presets::{default_preset_for, AlphaContent, PresetFile};
use engine::reports::{
    DdsInfo, DdsValidation, DdsValidationKind, DdsValidationUnreadable, DdsVerdict, REPORT_SCHEMA,
};
use engine::schemas::SchemaKind;
use engine::suggest::{suggest, SuggestContext};
use engine::target_file::{Chosen, NewestFormat, TargetId, TargetRules, Targets};
use engine::type_file::Types;
use engine::validate::alpha::alpha_stats;
use engine::validate::{validate, ValidationReport, ValidationSummary};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn pct(n: u64, of: u64) -> String {
    format!(
        "{:.1}%",
        if of == 0 {
            0.0
        } else {
            n as f64 * 100.0 / of as f64
        }
    )
}

/// The serde string form of an enum value (`"bc7"`, `"high"`), as the JSON events carry it.
macro_rules! tag {
    ($v:expr) => {
        match serde_json::to_value($v) {
            Ok(serde_json::Value::String(t)) => t,
            _ => "-".to_string(),
        }
    };
}

pub(crate) use tag;

fn print_dds_info(info: &DdsInfo) {
    out_raw!("{}", dds_text(info));
}

pub(crate) fn dds_text(info: &DdsInfo) -> String {
    use std::fmt::Write;
    let mut t = String::new();
    let h = match info {
        DdsInfo::Unreadable(u) => {
            let _ = writeln!(t, "{}", u.path);
            let _ = writeln!(t, "  cannot be read: {}", u.error);
            return t;
        }
        DdsInfo::Info(h) => h,
    };
    let _ = writeln!(t, "{}", h.path);
    let srgb = match h.srgb {
        Some(true) => " srgb",
        Some(false) => " unorm",
        None => "",
    };
    let _ = writeln!(
        t,
        "  format {}{srgb}  {}x{}  {} mips  {} header  cubemap {}",
        h.format,
        h.width,
        h.height,
        h.mip_count,
        tag!(&h.header),
        h.cubemap
    );
    for issue in &h.header_issues {
        let _ = writeln!(t, "  header issue: {issue}");
    }
    for (i, m) in h.mips.iter().enumerate() {
        let alpha = match (&m.alpha, &m.decode_error) {
            (Some(a), _) => format!(
                "  alpha min {} =255 {} =254 {} <254 {}",
                a.min,
                pct(a.eq255, a.pixels),
                pct(a.eq254, a.pixels),
                pct(a.below254, a.pixels)
            ),
            (None, Some(e)) => format!("  decode failed: {e}"),
            (None, None) => String::new(),
        };
        let _ = writeln!(t, "  mip {i} {}x{}{alpha}", m.width, m.height);
    }
    t
}

pub(crate) fn normal_pack(job: &ResolvedJob) -> Option<String> {
    let p = &job.profile;
    if p.category != Category::Normal
        || job.status != JobStatus::Ready
        || p.alpha.policy == AlphaPolicy::Remove
        || p.channels.swizzle.as_deref().unwrap_or("rgba") != "rgba"
    {
        return None;
    }
    let alpha = job.provenance.get("fill.a")?;
    let output = job.output.to_string_lossy().replace('\\', "/");
    let normal = job.input.file_name()?.to_string_lossy();
    let subtype = p.subtype.id();
    let flip = if p.channels.flip_green { "1-" } else { "" };
    let blue = match job.provenance.get("fill.b") {
        Some(source) => source.to_string(),
        None if p.channels.reconstruct_z => "rebuilt".into(),
        None => format!("source:{normal}:B"),
    };
    Some(format!(
        "  pack {output} ({subtype}) run\n    R source:{normal}:R  G source:{flip}{normal}:G  B {blue}  A {alpha}"
    ))
}

fn print_planned(job: &ResolvedJob) {
    if let Some(line) = normal_pack(job) {
        out!("{line}");
    }
    out!("{}", job.input.display());
    match job.suggestions.first() {
        Some(g) => out!(
            "  suggested {} ({} confidence: {})",
            g.subtype.id(),
            tag!(&g.confidence),
            g.reason
        ),
        None => out!("  no suggestion"),
    }
    out!(
        "  type {}  format {}  tag {}  alpha {}  output {}",
        job.profile.subtype.id(),
        tag!(&job.profile.format),
        tag!(&job.profile.color.tag),
        tag!(&job.profile.alpha.policy),
        job.output.display()
    );
    let detail: Vec<String> = match &job.status {
        JobStatus::Unresolved { reasons, .. } => reasons.clone(),
        JobStatus::Blocked { codes } | JobStatus::Error { codes } => {
            codes.iter().map(|c| c.as_str().to_string()).collect()
        }
        JobStatus::Ready | JobStatus::PackingInput { .. } => vec![],
    };
    let state = serde_json::to_value(&job.status)
        .ok()
        .and_then(|v| v["state"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "-".into());
    out!("  status {state} {}", detail.join("; "));
    for w in &job.warnings {
        out!("  {}", warning_line(None, w));
    }
}

/// Plan-time events as human text. Warnings are listed under their `file_planned`; skips and failures are
/// the lines `convert` would report for the same files.
fn print_event(ev: &EngineEvent) {
    let path = ev.path.as_deref().unwrap_or("");
    match &ev.kind {
        EventKind::FilePlanned { job } => print_planned(job),
        EventKind::FileSkipped {
            kind: SkipKind::PackedSource,
            ..
        } => {}
        EventKind::FileSkipped { code, reason, .. } => {
            out!("{path}\n  skipped {}", skip_line(*code, reason))
        }
        EventKind::FileFailed { error, .. } => out!("{path}\n  cannot be read: {error}"),
        // A batch-level warning (CFG-PRESET-SKIPPED, CFG-SKIPPED).
        EventKind::Warning(w) => out!("{}", warning_line(None, w)),
        EventKind::SetResolved {
            recipes,
            shader,
            shader_name,
            warnings,
            ..
        } => {
            let shown = shader
                .as_ref()
                .map(|p| match shader_name {
                    Some(name) => format!("  shader {name} ({}) ({})", p.shader.id(), p.provenance),
                    None => format!("  shader {} ({})", p.shader.id(), p.provenance),
                })
                .unwrap_or_default();
            out!("set {}{shown}", ev.set.as_deref().unwrap_or(""));
            for w in warnings {
                out!("  {}", warning_line(None, w));
            }
            for r in recipes {
                let status = serde_json::to_value(r.status)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                let reason = r
                    .reason
                    .as_deref()
                    .map(|x| format!(": {x}"))
                    .unwrap_or_default();
                out!("  pack {} ({}) {status}{reason}", r.output, r.subtype.id());
                let channels: Vec<String> = ["R", "G", "B", "A"]
                    .iter()
                    .zip(&r.channels)
                    .filter(|(_, p)| !p.is_empty())
                    .map(|(c, p)| format!("{c} {p}"))
                    .collect();
                out!("    {}", channels.join("  "));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
thread_local! {
    /// Lower-casings `strip_root`'s general path made on this thread.
    static LOWERINGS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Strips the mapped root off the front of `s`, so a path inside it reads relative to it. `root` is
/// '/'-separated and lower-case; `set` keys are lower-case already, `output` paths keep their case.
fn strip_root(s: &str, root: &str) -> Option<String> {
    let norm = s.replace('\\', "/");
    // An ASCII root against an ASCII candidate prefix of its length needs no lower-casing of the whole string. A
    // non-ASCII char in the prefix ('K' Kelvin lowers to 'k') takes the general path below.
    let n = root.len();
    let end = match norm.as_bytes().get(..n) {
        Some(p) if root.is_ascii() && p.is_ascii() => {
            if !p.eq_ignore_ascii_case(root.as_bytes()) {
                return None;
            }
            n
        }
        // An ASCII string shorter than an ASCII root cannot be under it (a non-ASCII one may: 'K' is 3 bytes, 1 once
        // lowered).
        None if root.is_ascii() && norm.is_ascii() => return None,
        _ => {
            // `root` is the lower-cased form, which can be longer than the original ('İ' lowers to two chars), so
            // grow the candidate prefix a char at a time and lower-case it as a whole string (a final 'Σ' lowers
            // to 'ς', which a per-char lower-casing would miss) until it reaches the root's length.
            let mut head = String::new();
            let mut end = 0;
            for c in norm.chars() {
                if head.len() >= root.len() {
                    break;
                }
                end += c.len_utf8();
                head = norm[..end].to_lowercase();
                #[cfg(test)]
                LOWERINGS.with(|n| n.set(n.get() + 1));
            }
            if head != root {
                return None;
            }
            end
        }
    };
    let rest = &norm[end..];
    // Only whole components: `sdc-inspect-abc` is not under `sdc-inspect-ab`.
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    Some(rest.trim_start_matches('/').to_string())
}

/// The ways `root` begins a path inside an engine message: as spelled, with either separator, and lower-cased as a
/// set key holds it.
fn inside(root: &Path) -> [String; 3] {
    let root = root.to_string_lossy();
    let slashed = root.replace('\\', "/") + "/";
    [slashed.to_lowercase(), slashed, format!("{root}\\")]
}

fn relativise(v: &mut Value, root: &str, inside: &[String; 3]) {
    match v {
        Value::String(s) => {
            if let Some(r) = strip_root(s, root) {
                *s = r;
            }
            for prefix in inside {
                if s.contains(prefix.as_str()) {
                    *s = s.replace(prefix.as_str(), "");
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| relativise(x, root, inside)),
        Value::Object(m) => m.values_mut().for_each(|x| relativise(x, root, inside)),
        _ => {}
    }
}

/// Passes events on with every path under the throw-away output root rewritten relative to it, so the
/// output of `inspect` does not depend on the temp folder it happened to use.
struct RelativeRoot {
    root: String,
    inside: [String; 3],
    inner: Arc<dyn EventSink>,
}

impl EventSink for RelativeRoot {
    fn emit(&self, ev: &EngineEvent) {
        let rewritten = serde_json::to_value(ev)
            .ok()
            .map(|mut v| {
                relativise(&mut v, &self.root, &self.inside);
                v
            })
            .and_then(|v| serde_json::from_value::<EngineEvent>(v).ok());
        self.inner.emit(rewritten.as_ref().unwrap_or(ev));
    }
}

/// What the relative-root adapter of a dry-run `inspect` feeds: in JSON mode the JSON lines alone (nothing reads the
/// plan's events back, so none are kept), otherwise the collecting sink the text report prints from.
fn inspect_inner(
    json: bool,
    events: &Arc<VecSink>,
    out: impl std::io::Write + Send + 'static,
) -> Arc<dyn EventSink> {
    if json {
        Arc::new(JsonLinesSink::new(out))
    } else {
        events.clone()
    }
}

/// `Plan::notices`, on stderr: stdout holds the report.
fn print_notices(notices: &[String]) {
    for n in notices {
        err!("{n}");
    }
}

/// The plan of a request without an image, for its entries that match nothing. Nobody sees its events. `None` when no
/// entry could match nothing (`file_entries`: `Preflight`'s), and when it fails: that is no failure of the DDS report.
fn quiet_plan(
    engine: &Engine,
    req: BatchRequest,
    found: Found,
    file_entries: bool,
) -> Option<Plan> {
    let globs =
        (req.overrides.iter()).any(|o| matches!(o.scope, engine::overrides::Scope::File(_)));
    if !globs && !file_entries {
        return None;
    }
    let rep = Reporter::new(Arc::new(NullSink), new_batch_id());
    engine
        .plan_found(req, found, &rep, &CancelToken::default())
        .ok()
}

/// What a dry run says.
struct DryRun {
    /// `Plan::notices`.
    notices: Vec<String>,
    text: String,
    /// Whether a file could not be read.
    failed: bool,
}

/// The dry run of `req` on `found`, whose outputs go below the temporary folder `root`. The DDS files are left to their
/// own report.
fn dry_run(
    engine: &Engine,
    req: BatchRequest,
    found: Found,
    s: &Arc<Summary>,
    root: &Path,
) -> Result<DryRun, EngineError> {
    let (roots, project) = ([req.output_root.clone()], keys_root(&req));
    let rep = Reporter::new(s.clone(), new_batch_id());
    let cancel = CancelToken::default();
    let mut plan = engine.plan_found(req, found, &rep, &cancel)?;
    let notices = std::mem::take(&mut plan.notices);
    let failed = !plan.failed.is_empty();
    let mut t: String = (engine::helper::report::skipped_lines(&plan.helpers).into_iter())
        .chain(plan.unmatched_keys.iter().map(|k| unmatched_key_line(k)))
        .map(|line| line + "\n")
        .collect();
    // Whatever the reason: a real map can take the place of a generated DDS.
    let is_dds = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds"));
    plan.skipped.retain(|sk| !is_dds(&sk.path));
    let sum = engine.run(plan, &rep, &cancel)?;
    t += &s.render(&Outcome {
        sum: Some(&sum),
        unmade: &sum.unmade,
        out: root,
        roots: &roots,
        project: project.as_deref(),
        dry_run: true,
        validated: false,
        sets: &[],
        copied: 0,
        stopped: None,
    });
    // An engine message can hold a whole output path.
    let root = root.to_string_lossy().replace('\\', "/") + "/";
    Ok(DryRun {
        notices,
        text: t.replace(&root, ""),
        failed,
    })
}

/// `sdc inspect`: DDS headers and mip alpha for `.dds` inputs; a dry-run plan for images. By default a summary, in which
/// a DDS found in a folder is only counted, or listed for its problem (Note PT). Exit 0 unless the command line or a
/// config is invalid (2), or an input could not be read (1, spec §8).
pub fn inspect(a: InspectArgs) -> Result<i32, EngineError> {
    if let Some(p) = a.batch.inputs.iter().find(|p| !p.exists()) {
        return Err(EngineError::Usage(format!(
            "input not found: {}",
            p.display()
        )));
    }
    // The plan maps outputs under a root nothing is written to; a fresh temp folder keeps it unique and is
    // removed when `root` drops.
    let root = tempfile::Builder::new()
        .prefix("sdc-inspect-")
        .tempdir()
        .map_err(|e| EngineError::Fatal(format!("temp folder: {e}")))?;
    // Codex-CLI 2: the shared batch options and every config are checked before any output, even when only DDS
    // files (or nothing) are found.
    let req = build_request(&a.batch, root.path().to_path_buf()).map_err(EngineError::Usage)?;
    inspect_request(req, &a.batch, root.path())
}

/// [`inspect`] once `req` is built for `b`, with the temporary folder `root`.
fn inspect_request(mut req: BatchRequest, b: &BatchArgs, root: &Path) -> Result<i32, EngineError> {
    let json = b.json;
    // A DDS is reported once, by its header below, never also as a re-encode job (DECISIONS S6): every command-line
    // `reencode` is off, and the unscoped `false` outranks any `[files]` opt-in. They stay in the list, so the plan
    // still tells which globs match nothing (Note PT).
    for o in &mut req.overrides {
        if o.field == engine::overrides::REENCODE_FIELD {
            o.value = false.into();
        }
    }
    req.overrides.push(engine::overrides::SetOverride {
        scope: engine::overrides::Scope::All,
        field: engine::overrides::REENCODE_FIELD.into(),
        value: false.into(),
    });
    let engine = Engine::new()?;
    let checked = engine.preflight(&req)?;
    if let Some(r) = checked.target.rules().filter(|_| !json) {
        out!("Target {} ({})", r.name, r.id.as_str());
    }
    // The encoders' tables (bc7e, the BC6H profiles) are global state; set them once, up front.
    encoders_sys::init();
    let summary = (!b.verbose).then(|| Arc::new(Summary::new(&b.inputs, b.recursive)));
    let progress = summary.as_ref().map(Progress::watch);
    let text = summary.as_ref().filter(|_| !json);
    let found = engine.find_inputs(&req)?;
    // The same file can be found in a folder first, under another spelling.
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let named: BTreeSet<PathBuf> = (b.inputs.iter())
        .filter(|p| p.is_file())
        .filter_map(|p| real(p))
        .collect();
    let is_named = |p: &Path| !named.is_empty() && real(p).is_some_and(|p| named.contains(&p));
    let (mut reports, mut in_folders) = (vec![], DdsFiles::default());
    let mut unreadable = 0u32;
    let dds: Vec<&Path> = (found.files.iter())
        .filter(|f| f.kind == InputKind::Dds)
        .map(|f| f.path.as_path())
        .collect();
    for (i, path) in dds.iter().enumerate() {
        if let Some(s) = &summary {
            s.reading_dds(i, dds.len());
        }
        if let Some(s) = text.filter(|_| !is_named(path)) {
            let issues = dds_issues(path);
            unreadable += u32::from(issues.is_err());
            in_folders.add(|| s.file(path), issues);
            continue;
        }
        let mut info = dds_info(path);
        unreadable += u32::from(matches!(info, DdsInfo::Unreadable(_)));
        if json {
            let field = match &mut info {
                DdsInfo::Info(h) => &mut h.target,
                DdsInfo::Unreadable(u) => &mut u.target,
            };
            *field = Some(checked.target.id());
            out!("{}", serde_json::to_value(&info).unwrap_or(Value::Null));
        } else if text.is_some() {
            reports.push(info);
        } else {
            print_dds_info(&info);
        }
    }
    if let Some(s) = summary.as_ref().filter(|_| !found.files.is_empty()) {
        s.planning(found.files.len());
    }
    let print_dds = || {
        reports.iter().for_each(print_dds_info);
        out_raw!("{}", dds_files_text(&in_folders, LIST_MAX));
    };
    if !found.files.iter().any(|f| f.kind.is_image()) {
        let (any_dds, unread) = (!dds.is_empty(), found.unreadable());
        let plan = quiet_plan(&engine, req, found, checked.file_entries);
        let _quiet = progress.as_ref().map(Progress::finish);
        print_notices(plan.as_ref().map_or(&[], |p| &p.notices));
        print_dds();
        // Not with `--json`: the events of a request without an image stay as they are (Note PT).
        for k in plan
            .iter()
            .flat_map(|p| &p.unmatched_keys)
            .filter(|_| !json)
        {
            out!("{}", unmatched_key_line(k));
        }
        // No plan reports the skipped user presets and settings here, so we do.
        // One reporter, so every skip shares one batch id.
        let sink = Arc::new(VecSink::default());
        let rep = if json {
            Reporter::new(
                Arc::new(JsonLinesSink::new(std::io::stdout())),
                new_batch_id(),
            )
        } else {
            Reporter::new(sink.clone(), new_batch_id())
        };
        for w in checked.warnings {
            rep.emit(None, None, EventKind::Warning(w));
        }
        // The summary counts them; with `--json` they are in no event (Note PT6).
        if b.verbose && !json {
            for u in &unread {
                let w = Warning::new(Code::InUnreadable, format!("skipped: {u}"));
                rep.emit(None, None, EventKind::Warning(w));
            }
        }
        sink.take().iter().for_each(print_event);
        if let Some(s) = text {
            out_raw!("{}", s.without_images(any_dds, unread));
        }
        return Ok(i32::from(unreadable > 0));
    }

    req.dry_run = true;
    if let Some(s) = text {
        let run = dry_run(&engine, req, found, s, root);
        let _quiet = progress.as_ref().map(Progress::finish);
        if let Ok(run) = &run {
            print_notices(&run.notices);
        }
        // Before the error of a run that has one, too.
        print_dds();
        let run = run?;
        out_raw!("{}", run.text);
        return Ok(i32::from(unreadable > 0 || run.failed));
    }
    let events = Arc::new(VecSink::default());
    let sink = RelativeRoot {
        root: root.to_string_lossy().replace('\\', "/").to_lowercase(),
        inside: inside(root),
        inner: inspect_inner(json, &events, std::io::stdout()),
    };
    let mut sinks: Vec<Arc<dyn EventSink>> = vec![Arc::new(sink)];
    // For the progress line alone.
    sinks.extend(summary.iter().map(|s| s.clone() as Arc<dyn EventSink>));
    let rep = Reporter::new(Arc::new(TeeSink(sinks)), new_batch_id());
    let plan = engine.plan_found(req, found, &rep, &CancelToken::default())?;
    print_notices(&plan.notices);
    // What `run` would report for the files `plan` set aside. DDS files are inspected above, not skipped.
    for sk in plan
        .skipped
        .iter()
        .filter(|sk| sk.code != Some(Code::InDdsSkipped))
    {
        rep.emit_job(
            Some(&output_key(&plan.request.output_root, &sk.output)),
            sk.set.as_deref(),
            Some(&sk.path),
            EventKind::FileSkipped {
                kind: sk.kind(),
                code: sk.code,
                reason: sk.reason.clone(),
                check_passed: None,
                not_written: None,
            },
        );
    }
    for f in &plan.failed {
        rep.emit_job(
            Some(&output_key(&plan.request.output_root, &f.output)),
            f.set.as_deref(),
            Some(&f.path),
            EventKind::FileFailed {
                stage: f.stage,
                error: f.error.clone(),
            },
        );
    }
    if !json {
        for ev in events.take() {
            // Note PT: the event also names the key of an output that failed to plan.
            let unsaid = matches!(&ev.kind, EventKind::Warning(w) if w.code == Code::CfgFileUnmatched
                && !plan.unmatched_keys.iter().any(|k| w.data["key"] == k.as_str()));
            if !unsaid {
                print_event(&ev);
            }
        }
    }
    Ok(i32::from(unreadable > 0 || !plan.failed.is_empty()))
}

/// Mip-0 decoded alpha below this is "varying" for sub-type inference. DECISIONS Note L: alpha whose minimum
/// is 251 or more is opaque (BC encode noise, Community Shaders' 251 opacity gate), so BC7's 254 is not varying.
const VARYING_ALPHA_BELOW: u8 = engine::analyse::CS_COMPLEX_GATE_CODE;

/// Mip-0 decoded alpha at or above this is flat opaque: the file carries no alpha worth keeping, so it is
/// held to the `remove` guarantee (spec §5.8: decoded alpha >= 254 for BC7, 255 otherwise). It is the
/// guarantee's own bound, so a file that passes it is never judged as `data` by mistake, and one that stores
/// even a single lower texel is treated as storing alpha.
const FLAT_ALPHA_MIN: u8 = 254;

/// Mip-0 decoded alpha: its minimum, and whether the texels below the opaque cutoff are only stray noise (the
/// engine's rule, DECISIONS Note FM34), so such a file is opaque for sub-type inference as its analysis would be.
#[derive(Clone, Copy)]
struct Mip0Alpha {
    min: u8,
    speck: bool,
}

/// The mip-0 alpha that sub-type or alpha-policy inference reads: with `--subtype` and `--alpha-policy` both given
/// nothing infers, so the level is not decoded (validation decodes what it judges on its own).
fn inferred_alpha(
    file: &DdsFile,
    subtype: Option<Subtype>,
    policy: Option<AlphaPolicy>,
) -> Option<Mip0Alpha> {
    if subtype.is_some_and(|st| st.is_custom() || policy.is_some()) {
        return None;
    }
    mip0_alpha(file)
}

#[cfg(test)]
thread_local! {
    /// Mip-0 decodes `mip0_alpha` made on this thread.
    static MIP0_DECODES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Mip-0 alpha, for formats that carry alpha (`None` for others and on decode errors). A cube's `min` is the
/// lowest over all six faces' mip 0 (Note DS12: the marker keeps alpha 0 in faces 1-5); `speck` is face 0's.
fn mip0_alpha(file: &DdsFile) -> Option<Mip0Alpha> {
    if !carries_alpha(file.format) {
        return None;
    }
    let (w, h, r) = file.levels.first()?;
    #[cfg(test)]
    MIP0_DECODES.with(|n| n.set(n.get() + 1));
    match decode_level(file.format, *w, *h, &file.data[r.clone()]) {
        Ok(Decoded::Ldr(px)) => {
            let low = |i: usize| engine::analyse::is_low_alpha(f32::from(px[i][3]) / 255.0);
            let n_low = (0..px.len()).filter(|&i| low(i)).count() as u64;
            let (w, h) = (*w as usize, *h as usize);
            let mut a = Mip0Alpha {
                min: alpha_stats(&px).min,
                speck: n_low > 0
                    && px.len() == w * h
                    && engine::analyse::low_alpha_is_speck_noise(w, h, n_low, low),
            };
            // `levels` is non-empty here, so the step is never 0.
            for (fw, fh, fr) in file
                .surfaces()
                .into_iter()
                .step_by(file.levels.len())
                .skip(1)
            {
                if let Some(Ok(Decoded::Ldr(f))) = file
                    .data
                    .get(fr)
                    .map(|d| decode_level(file.format, fw, fh, d))
                {
                    a.min = a.min.min(alpha_stats(&f).min);
                }
            }
            Some(a)
        }
        _ => None,
    }
}

/// The sub-type a DDS is meant to be when `--subtype` is not given: the top suggestion for its name, path and
/// (for `_m`) stored alpha, else `generic_data`.
fn infer_subtype(path: &Path, file: &DdsFile, target: Target, alpha: Option<Mip0Alpha>) -> Subtype {
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    // No user presets are loaded, so there are no suffix aliases to resolve.
    let suffix = split_suffix_with(&stem, &BTreeMap::new()).suffix;
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let rel = PathBuf::from(path.file_name().unwrap_or_default());
    if file.is_cubemap {
        return Subtype::Cubemap;
    }
    let alpha_class = if !carries_alpha(file.format) {
        AlphaContent::None
    } else if alpha.is_some_and(|a| a.min < VARYING_ALPHA_BELOW && !a.speck) {
        AlphaContent::Varying
    } else {
        AlphaContent::Constant255
    };
    let set = BTreeSet::new();
    let ctx = SuggestContext {
        target,
        suffix: suffix.as_deref(),
        game_path: &game_path(&abs, &rel),
        set_suffixes: &set,
        alpha: alpha_class,
        is_float: matches!(
            file.format,
            DdsPixelFormat::Rgba16f | DdsPixelFormat::Rgba32f | DdsPixelFormat::Bc6hUf16
        ),
        advanced_skin: false,
        // A DDS on its own has no set: its name alone answers.
        may_wait: false,
    };
    suggest(&ctx)
        .first()
        .map_or(Subtype::GenericData, |g| g.subtype)
}

/// An inferred sub-type that the target does not offer is judged as its fallback (as Resolve's
/// `--allow CFG-UNAVAILABLE` would), or as `generic_data` when it has none; the second value says so.
fn available_or_fallback(
    st: Subtype,
    target: Target,
    rules: Option<&TargetRules>,
) -> (Subtype, Option<String>) {
    match availability_with(target, st, rules) {
        Availability::Unavailable { fallback: None } if rules.is_some() => (st, None),
        Availability::Available => (st, None),
        Availability::Unavailable { fallback } => {
            let (to, how) = match fallback {
                Some(fb) => (fb, format!("its fallback {}", fb.id())),
                None => (Subtype::GenericData, "generic_data (no fallback)".into()),
            };
            let note = format!(
                "inferred {} is unavailable under {target:?}; judged as {how}",
                st.id()
            );
            (to, Some(note))
        }
    }
}

/// The alpha policy to judge a file by when `--alpha-policy` is not given. A file whose mip-0 alpha is flat
/// opaque (>= `FLAT_ALPHA_MIN`) is `remove`; one that stores alpha keeps the sub-type's own policy when that
/// keeps alpha, else `data`; a file without alpha keeps the sub-type's policy.
fn infer_alpha_policy(alpha_min: Option<u8>, subtype_default: AlphaPolicy) -> AlphaPolicy {
    match alpha_min {
        Some(m) if m >= FLAT_ALPHA_MIN => AlphaPolicy::Remove,
        Some(_) if subtype_default == AlphaPolicy::Remove => AlphaPolicy::Data,
        _ => subtype_default,
    }
}

/// The report for a file in a format outside the export profiles (BC2, signed BC6H, uncompressed): there is no profile
/// format to judge it against, so only its header is checked.
fn header_only_report(file: &DdsFile) -> ValidationReport {
    let warnings: Vec<Warning> = check_header(file)
        .into_iter()
        .map(|m| Warning::new(Code::ValHeader, m))
        .collect();
    ValidationReport {
        summary: ValidationSummary {
            passed: warnings.is_empty(),
            levels: file.mip_count,
            ..Default::default()
        },
        warnings,
    }
}

/// One report object as a single JSON line.
fn json_line(v: &DdsValidation) -> String {
    serde_json::to_string(v).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
}

/// Result-verb output: stdout, or stderr when stdout is reserved for JSON.
fn say(stderr: bool, line: String) {
    if stderr {
        err!("{line}");
    } else {
        out!("{line}");
    }
}

/// `sdc validate`: the spec §5.8 checks on existing DDS files. The profile comes from the sub-type and the
/// target, but its format, `_SRGB` tag and alpha policy from the file, so third-party files are judged on the
/// header rules and the alpha rules rather than on sdc's preferred format. `alpha.exact_opaque` is off unless
/// `--exact-opaque` is given. A format outside the export profiles only has its header checked. Exit 1 if a file cannot
/// be read, else 4 if one fails validation, else 0.
pub fn validate_files(a: ValidateArgs) -> Result<i32, EngineError> {
    if let Some(p) = a.dds.iter().find(|p| p.is_dir()) {
        return Err(EngineError::Usage(format!(
            "{} is a folder; give .dds files",
            p.display()
        )));
    }
    let files = installation()?;
    let chosen =
        standalone_target(a.target.as_ref(), &files)?.unwrap_or(Chosen::Builtin(Target::Cs));
    let (target, rules) = (chosen.base(), chosen.rules());
    let json = a.json;
    // When the limit adds no restriction, the base decides which third-party files it can judge.
    let rules = rules.filter(|r| match r.newest_format {
        NewestFormat::Bc6h => false,
        NewestFormat::Bc7 => target == Target::Cs,
        NewestFormat::Bc5 | NewestFormat::Bc3 => true,
    });
    // The encoders' tables (bc7e, the BC6H profiles) are global state; set them once, up front.
    encoders_sys::init();
    let reg = Engine::new()?.registry().clone();
    let explicit: Option<Subtype> = a
        .subtype
        .as_ref()
        .map(|id| explicit_type(id, &files.types))
        .transpose()?;
    if let Some(st) = explicit.filter(|&st| {
        !matches!(
            availability_with(target, st, rules),
            Availability::Available
        )
    }) {
        return Err(EngineError::Usage(format!(
            "--subtype {} is unavailable under {} (CFG-UNAVAILABLE)",
            st.id(),
            rules.map_or_else(|| format!("{target:?}"), |r| r.name.clone())
        )));
    }
    let explicit_policy: Option<AlphaPolicy> = a
        .alpha_policy
        .as_ref()
        .map(|id| {
            serde_json::from_value(Value::String(id.clone()))
                .map_err(|_| EngineError::Usage(format!("--alpha-policy {id}: unknown policy")))
        })
        .transpose()?;
    // A late ambiguity is a usage error. Hold just the report lines so each
    // DDS is read once and can be dropped before opening the next one.
    let groups = chosen
        .rules()
        .filter(|r| explicit.is_none() && (!r.groups.is_empty() || !r.extras.is_empty()));
    let mut pending = groups.map(|_| Vec::new());
    let mut emit = |stderr: bool, line: String| {
        if let Some(lines) = &mut pending {
            lines.push((stderr, line));
        } else {
            say(stderr, line);
        }
    };
    if let Some(r) = chosen.rules() {
        emit(json, format!("Target {} ({})", r.name, r.id.as_str()));
    }
    let (mut unreadable, mut failed, mut not_judged) = (0u32, 0u32, 0u32);
    let total = a.dds.len();
    for path in &a.dds {
        let path_s = path.to_string_lossy().replace('\\', "/");
        let (bytes, file) = match read_file(path) {
            Ok(r) => r,
            Err(e) => {
                emit(json, format!("FAIL  {path_s}: cannot be read: {e}"));
                if json {
                    let rec = DdsValidation::Unreadable(DdsValidationUnreadable {
                        target: chosen.id(),
                        kind: DdsValidationKind::DdsValidation,
                        schema: REPORT_SCHEMA,
                        path: path_s,
                        readable: false,
                        passed: false,
                        error: e,
                    });
                    emit(false, json_line(&rec));
                }
                unreadable += 1;
                continue;
            }
        };
        let alpha = inferred_alpha(&file, explicit, explicit_policy);
        let alpha_min = alpha.map(|a| a.min);
        let (st, mut note) = match explicit {
            Some(st) => (st, None),
            None => available_or_fallback(infer_subtype(path, &file, target, alpha), target, rules),
        };
        let st = if let Some(r) = groups.filter(|_| !file.is_cubemap) {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            r.validation_type(&stem, st).ok_or_else(|| {
                EngineError::Usage(format!(
                    "{path_s}: {} uses this ending for several types. Give --subtype <type>.",
                    r.name
                ))
            })?
        } else {
            st
        };
        let mut policy = None;
        let mut judged = true;
        let storage = engine::validate::validation_format(file.format, st);
        let mut report = match storage {
            None if st.is_custom() => {
                let mut report = header_only_report(&file);
                report.summary.passed = false;
                report.warnings.push(Warning::new(
                    Code::ValHeader,
                    format!(
                        "{} cannot be used for {}. Choose a compatible UNORM format.",
                        format_name(file.format).0,
                        st.id()
                    ),
                ));
                report
            }
            None => {
                judged = false;
                let (name, _) = format_name(file.format);
                note = Some(format!(
                    "not judged: format not produced by sdc export ({name})"
                ));
                header_only_report(&file)
            }
            Some((format, srgb)) => {
                let mut p = reg
                    .profile(default_preset_for(target), target, st)
                    .map_err(|e| EngineError::Fatal(e.to_string()))?;
                p.format = format;
                p.color.tag = match (format, srgb) {
                    (f, _) if f.is_hdr() => ColorTag::NotApplicable,
                    (_, true) => ColorTag::Srgb,
                    (_, false) => ColorTag::Unorm,
                };
                p.alpha.policy = explicit_policy.unwrap_or_else(|| {
                    if st.is_custom() {
                        AlphaPolicy::Data
                    } else {
                        infer_alpha_policy(alpha_min, p.alpha.policy)
                    }
                });
                // Codex-CLI 3: exact-opaque is a promise of sdc's own encoder (on by default for `envmask` and
                // `complex_material`), not of the file, so it is not inherited from the sub-type's preset.
                p.alpha.exact_opaque = a.exact_opaque;
                policy = Some(p.alpha.policy);
                validate(&engine::validate::ValidationInput {
                    bytes: &bytes,
                    profile: &p,
                    encoder_input: None,
                    base_coverage: None,
                    source_peak: None,
                    expected_levels: None,
                })
            }
        };
        if let Some(r) = rules {
            // The exporter writes blue first. The target accepts either legacy channel order.
            let format = match file.format {
                DdsPixelFormat::Rgba8 { .. } if file.dx10.is_none() => Some(Format::Rgba8),
                _ => storage.map(|(f, _)| f),
            };
            let problem = if availability_with(target, st, rules) != Availability::Available {
                Some(Warning::new(
                    Code::CfgUnavailable,
                    format!(
                        "{} is unavailable under {}. Choose another type or target.",
                        st.id(),
                        r.name
                    ),
                ))
            } else if format.is_none_or(|f| !r.allows(f)) || r.legacy_only() && file.dx10.is_some()
            {
                let header = if r.legacy_only() {
                    " with a legacy header"
                } else {
                    ""
                };
                Some(Warning::new(
                    Code::FmtTargetForbids,
                    format!(
                        "{} needs one of these formats{header}: {}. Export this file again for {}.",
                        r.name,
                        r.formats_for(st),
                        r.name
                    ),
                ))
            } else {
                None
            };
            if let Some(w) = problem {
                if !judged {
                    judged = true;
                    note = None;
                }
                report.summary.passed = false;
                report.warnings.push(w);
            }
        }
        // A 2D file where a cube is expected fails, as a cube's own issues do (FM).
        for m in engine::cube::checks::inspect_issues(&path_s, &file) {
            report.summary.passed = false;
            report.warnings.push(Warning::new(Code::ValHeader, m));
        }
        let passed = report.summary.passed;
        let alpha_part = match policy {
            Some(p) if carries_alpha(file.format) => format!(", alpha {}", policy_id(p)),
            _ => String::new(),
        };
        let word = match (passed, judged) {
            (false, _) => "FAIL ",
            (true, true) => "ok   ",
            (true, false) => "skip ",
        };
        emit(json, format!("{word} {path_s} ({}{alpha_part})", st.id()));
        if let Some(n) = &note {
            emit(json, format!("  note: {n}"));
        }
        for w in &report.warnings {
            emit(
                json,
                format!(
                    "  {} {} {}",
                    format!("{:?}", w.severity).to_lowercase(),
                    w.code.as_str(),
                    w.message
                ),
            );
        }
        if json {
            let rec = DdsValidation::Validated(DdsVerdict {
                target: chosen.id(),
                kind: DdsValidationKind::DdsValidation,
                schema: REPORT_SCHEMA,
                path: path_s,
                readable: true,
                subtype: st,
                alpha_policy: policy,
                judged,
                note,
                passed,
                summary: report.summary,
                warnings: report.warnings,
            });
            emit(false, json_line(&rec));
        }
        failed += u32::from(!passed);
        not_judged += u32::from(passed && !judged);
    }
    if let Some(lines) = pending {
        for (stderr, line) in lines {
            say(stderr, line);
        }
    }
    let ok = total as u32 - failed - unreadable - not_judged;
    let skipped = if not_judged > 0 {
        format!(", {not_judged} not judged")
    } else {
        String::new()
    };
    say(
        json,
        format!("validated {total}: {ok} ok, {failed} failed validation, {unreadable} unreadable{skipped}"),
    );
    Ok(if unreadable > 0 {
        1
    } else if failed > 0 {
        4
    } else {
        0
    })
}

fn policy_id(p: AlphaPolicy) -> String {
    match serde_json::to_value(p) {
        Ok(Value::String(s)) => s,
        _ => format!("{p:?}"),
    }
}

fn installation() -> Result<Targets, EngineError> {
    let dir = crate::targets_dir().map_err(EngineError::Config)?;
    Ok(Targets::load(Some(&dir)))
}

fn explicit_type(id: &str, types: &Types) -> Result<Subtype, EngineError> {
    types
        .resolve(id)
        .map_err(|why| EngineError::Usage(format!("--subtype {id}: {why}")))
}

fn shown_types(subtype: Option<&str>, types: &Types) -> Result<Vec<Subtype>, EngineError> {
    match subtype {
        Some(id) => Ok(vec![explicit_type(id, types)?]),
        None => Ok(types.all().collect()),
    }
}

fn standalone_target(
    id: Option<&TargetId>,
    files: &Targets,
) -> Result<Option<Chosen>, EngineError> {
    id.map(|id| {
        files
            .choose(id)
            .map_err(|e| EngineError::Config(format!("--target {}: {e}", id.as_str())))
    })
    .transpose()
}

fn shown_target(given: Option<&Chosen>, chain: &[&PresetFile]) -> Target {
    given
        .map(Chosen::base)
        .or_else(|| chain.last().and_then(|p| p.target))
        .unwrap_or(Target::Cs)
}

/// `sdc presets …`. Result verb: the report goes to stdout (DECISIONS Note J); skipped user presets go to stderr.
pub fn presets(args: PresetsArgs) -> Result<i32, EngineError> {
    let engine = Engine::new()?;
    let files = installation()?;
    let mut reg = engine.registry().clone();
    let config = |e: engine::presets::PresetError| EngineError::Config(e.to_string());
    let dir = engine::presets::user_presets_dir();
    let mut warnings = reg
        .add_user(dir.as_deref(), &args.preset_file)
        .map_err(config)?;
    let mut cleaned = Ok(false);
    let mut chosen = None;
    if let PresetsCmd::Show {
        id,
        subtype,
        target,
    } = &args.cmd
    {
        chosen = standalone_target(target.as_ref(), &files)?;
        if let Some(lost) = reg.missing_from(id) {
            warnings = reg.warnings_without(&reg.said_of(lost));
        } else if let (Ok(chain), Ok(types)) =
            (reg.chain(id), shown_types(subtype.as_deref(), &files.types))
        {
            // A `--preset-file` with a fault that only its use finds, as `convert` reads it.
            let target = shown_target(chosen.as_ref(), &chain);
            let ids = chain.iter().map(|p| p.id.clone()).collect();
            let passes = |chain: &[&PresetFile]| {
                let mut types = types.iter();
                types.all(|st| engine::presets::check_type(chain, target, *st).is_ok())
            };
            cleaned = reg.clean_failing(&[ids], passes).map_err(config);
            if let Ok(true) = cleaned {
                warnings = reg.user_warnings();
            }
        }
    }
    for w in warnings {
        err!("{}: {}", w.code.as_str(), w.message);
    }
    cleaned?;
    let reg = &reg;
    match args.cmd {
        PresetsCmd::List { json } => {
            for p in reg.selectable() {
                if json {
                    out!(
                        "{}",
                        json!({
                            "id": p.id, "version": p.version, "target": p.target,
                            "description": p.description, "suffix_aliases": p.suffix_aliases,
                            "source": reg.source(&p.id).unwrap_or("builtin"),
                        })
                    );
                } else {
                    let from = match reg.source(&p.id) {
                        Some(s) if s != engine::presets::SOURCE_BUILTIN => format!("  from {s}"),
                        _ => String::new(),
                    };
                    let aliases = alias_list(&p.suffix_aliases)
                        .map(|a| format!("  aliases: {a}"))
                        .unwrap_or_default();
                    out!(
                        "{:<18} {:<8} {:<8} {}{aliases}{from}",
                        p.id,
                        p.version,
                        p.target
                            .map(|t| format!("{t:?}").to_lowercase())
                            .unwrap_or_default(),
                        p.description
                    );
                }
            }
            Ok(0)
        }
        PresetsCmd::Show {
            id,
            subtype,
            target: _,
        } => {
            let usage = |e: engine::presets::PresetError| EngineError::Usage(e.to_string());
            let chain = reg.chain(&id).map_err(|e| usage(reg.name_refused(e)))?;
            let preset = reg
                .get(&id)
                .ok_or_else(|| EngineError::Usage(format!("unknown preset '{id}'")))?;
            let target = shown_target(chosen.as_ref(), &chain);
            let rules = chosen.as_ref().and_then(Chosen::rules);
            let selected = chosen.as_ref().map_or_else(|| target.into(), Chosen::id);
            if let Some(r) = rules {
                r.check_preset(&id, &chain).map_err(EngineError::Config)?;
            }
            for preset in &chain {
                engine::type_file::check_references(&preset.subtypes, &preset.rules, |st, at| {
                    files.types.resolve(st.id()).map(|_| ()).map_err(|why| {
                        EngineError::Config(format!("preset '{}' {at}: {why}", preset.id))
                    })
                })?;
            }
            let subtypes = shown_types(subtype.as_deref(), &files.types)?;
            let mut profiles = Vec::with_capacity(subtypes.len());
            for st in subtypes {
                let mut profile = reg.profile(&id, target, st).map_err(usage)?;
                if let Some(r) = rules {
                    if availability_with(target, st, rules) != Availability::Available {
                        if subtype.is_none() {
                            continue;
                        }
                        return Err(EngineError::Usage(format!(
                            "{} is unavailable under {} (CFG-UNAVAILABLE)",
                            st.id(),
                            r.name
                        )));
                    }
                    r.apply_preset(&mut profile);
                    if !r.allows(profile.format) {
                        return Err(EngineError::Config(format!("Choose a preset with a format that {} supports for {}. Allowed formats: {}",r.name,st.id(),r.formats_for(st))));
                    }
                }
                let mut prov = BTreeMap::new();
                for (source, patch) in reg.layers(&id, st).map_err(usage)? {
                    let mut paths = vec![];
                    engine::presets::leaf_paths(&patch, "", &mut paths);
                    for p in paths {
                        prov.insert(p, source.to_string());
                    }
                }
                let mut shown = json!({ "target":selected,"subtype": st, "profile": profile, "provenance": prov });
                if let Some(r) = rules {
                    shown["target_name"] = json!(r.name);
                }
                profiles.push(shown);
            }
            if let Some(a) = alias_list(&preset.suffix_aliases) {
                out!("suffix aliases: {a}");
            }
            for shown in profiles {
                out!(
                    "{}",
                    serde_json::to_string_pretty(&shown).unwrap_or_default()
                );
            }
            Ok(0)
        }
        PresetsCmd::Schema {
            which,
            out,
            overwrite,
        } => {
            match (SchemaKind::from(which), out) {
                (SchemaKind::All, Some(dir)) => {
                    let w = engine::schemas::write_all(&dir, overwrite);
                    // The kept files first, then the error that stopped the run: the list survives it (review I5).
                    crate::not_written::print(&w.kept, crate::not_written::OVERWRITE_HINT);
                    if let Some(e) = w.error {
                        return Err(EngineError::Fatal(format!("{}: {e}", dir.display())));
                    }
                    out!(
                        "wrote {} schemas to {}",
                        SchemaKind::FILES.len() - w.kept.len(),
                        dir.display()
                    );
                    return Ok(i32::from(!w.kept.is_empty()));
                }
                (SchemaKind::All, None) => {
                    return Err(EngineError::Usage("schema all needs --out <dir>".into()))
                }
                (kind, Some(dir)) => {
                    let kept = engine::schemas::write_one(&dir, kind, overwrite)
                        .map_err(|e| EngineError::Fatal(format!("{}: {e}", dir.display())))?;
                    match kept {
                        None => out!("wrote {} to {}", kind.file_name(), dir.display()),
                        Some(nw) => {
                            crate::not_written::print(&[nw], crate::not_written::OVERWRITE_HINT);
                            return Ok(1);
                        }
                    }
                }
                (kind, None) => out_raw!("{}", engine::schemas::schema_json(kind)),
            }
            Ok(0)
        }
    }
}

/// `alias→canonical, ...`, or `None` when there are no aliases.
fn alias_list(aliases: &BTreeMap<String, String>) -> Option<String> {
    (!aliases.is_empty()).then(|| {
        aliases
            .iter()
            .map(|(a, c)| format!("{a}\u{2192}{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

/// `sdc cubemap-marker`: 0 written, 1 kept (a file Tessalith did not write), 2 usage, 3 write failed.
pub fn cubemap_marker(a: MarkerArgs) -> Result<i32, EngineError> {
    use engine::cube::marker::{alpha_of, write_marker, MarkerOverwrite};
    if let Some(Chosen::Custom(r)) = standalone_target(a.target.as_ref(), &installation()?)? {
        out!("Target {} ({})", r.name, r.id.as_str());
    }
    let alpha = alpha_of(a.roughness).map_err(EngineError::Usage)?;
    let overwrite = if a.overwrite {
        MarkerOverwrite::Any
    } else {
        MarkerOverwrite::No
    };
    match write_marker(&a.out, a.color, alpha, overwrite).map_err(EngineError::Fatal)? {
        Ok(()) => {
            out!("wrote {}", a.out.display());
            Ok(0)
        }
        Err(nw) => {
            crate::not_written::print(&[nw], crate::not_written::OVERWRITE_HINT);
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_type_flag_uses_the_command_snapshot() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("types");
        std::fs::create_dir(&dir).unwrap();
        for file in [
            None,
            Some("bad=1"),
            Some("schema_version=1\nname='Trial'\nlayout='values'\nformat='bc7'\n[r]\nkind='data'"),
        ] {
            if let Some(s) = file {
                std::fs::write(dir.join("trial.toml"), s).unwrap();
            }
            let files = engine::target_file::Targets::load(Some(&d.path().join("targets")));
            match shown_types(Some("trial"), &files.types) {
                Ok(list) => {
                    assert!(file.unwrap().contains("bc7"));
                    assert_eq!(list[0].id(), "trial");
                }
                Err(e) => {
                    let why = e.to_string();
                    assert!(
                        why.contains("--subtype")
                            && why.contains("trial")
                            && why.contains("diffuse"),
                        "{why}"
                    );
                    if file.is_some() {
                        assert!(why.contains("bad"));
                    }
                }
            }
        }
    }

    #[test]
    fn named_target_inspect_keeps_the_preflight_rules_through_discovery() {
        use clap::Parser;
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let file = root.join("Trial.toml");
        std::fs::write(&file, include_str!("../../../targets/classic-skyrim.toml")).unwrap();
        std::fs::write(root.join("x.dds"), b"not a dds").unwrap();
        let cli = Cli::try_parse_from([
            "sdc",
            "inspect",
            root.to_str().unwrap(),
            "--target",
            "trial",
        ])
        .unwrap();
        let Command::Inspect(a) = cli.cmd else {
            unreachable!()
        };
        let mut req = build_request(&a.batch, root.join("out")).unwrap();
        req.targets_dir = Some(root.into());
        let engine = Engine::new().unwrap();
        let checked = engine.preflight(&req).unwrap();
        let found = engine.find_inputs(&req).unwrap();
        std::fs::write(file, "broken").unwrap();
        let rep = Reporter::new(std::sync::Arc::new(NullSink), "inspect");
        let plan = engine
            .plan_found(req, found, &rep, &CancelToken::default())
            .unwrap();
        let Chosen::Custom(before) = checked.target else {
            unreachable!()
        };
        assert!(std::sync::Arc::ptr_eq(
            &before,
            plan.rules.as_ref().unwrap()
        ));
    }

    /// A plan of a DDS-only folder costs as much as the report, so it runs only when it can have a notice. Counted by the
    /// override lists a plan ranks for each file, on this thread.
    #[test]
    fn a_dds_only_folder_is_planned_only_for_entries_that_can_match_nothing() {
        use engine::visits::{get, Row};
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("x.dds"), b"no dds").unwrap();
        let engine = Engine::new().unwrap();
        let run = |sets: &[&str], toml: Option<&str>| {
            if let Some(toml) = toml {
                std::fs::write(d.path().join("sdc.toml"), toml).unwrap();
            }
            let out = d.path().join("out");
            let mut req = BatchRequest::new(vec![d.path().to_path_buf()], out, Target::Cs);
            req.overrides = (sets.iter())
                .map(|s| engine::overrides::parse_set(s).unwrap())
                .collect();
            let entries = engine.preflight(&req).unwrap().file_entries;
            let before = get(Row::RankedLists);
            let found = engine.find_inputs(&req).unwrap();
            let n = quiet_plan(&engine, req, found, entries).map_or(0, |p| p.notices.len());
            (n, get(Row::RankedLists) > before)
        };
        assert_eq!(run(&["format=bc7"], None), (0, false));
        assert_eq!(
            run(&["format=bc7"], Some("[defaults]\nformat = \"bc7\"\n")),
            (0, false)
        );
        assert_eq!(run(&["file:nope.dds.format=bc7"], None), (1, true));
        let key = "[files.\"*_n.dds\"]\nformat = \"bc7\"\n";
        assert_eq!(run(&["format=bc7"], Some(key)), (1, true));
    }

    /// A file that comes between two walks would be in the plan's counts and in no DDS report.
    #[test]
    fn inspect_looks_for_the_files_once() {
        use engine::visits::{get, Row};
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("in");
        std::fs::create_dir(&input).unwrap();
        std::fs::write(input.join("junk.dds"), b"no dds").unwrap();
        // With a `[files]` entry a folder of DDS files alone is planned too.
        let entry = "[files.\"*_n.dds\"]\nformat = \"bc7\"\n";
        std::fs::write(input.join("sdc.toml"), entry).unwrap();
        for image in [false, true] {
            if image {
                image::RgbImage::new(8, 8)
                    .save(input.join("wall.png"))
                    .unwrap();
            }
            for (json, verbose) in [(false, false), (true, false), (false, true)] {
                let b = BatchArgs {
                    inputs: vec![input.clone()],
                    target: None,
                    preset: None,
                    extra: Default::default(),
                    config: None,
                    set: vec![],
                    accept_suggestions: AcceptArg::None,
                    warnings: Default::default(),
                    recursive: true,
                    json,
                    verbose,
                };
                let mut req = BatchRequest::new(b.inputs.clone(), d.path().join("out"), Target::Cs);
                req.recursive = true;
                let before = get(Row::Discoveries);
                let exit = inspect_request(req, &b, &d.path().join("out")).unwrap();
                assert_eq!(exit, 1);
                let walks = get(Row::Discoveries) - before;
                assert_eq!(walks, 1, "image {image} json {json} verbose {verbose}");
            }
        }
    }

    /// The short check finds what the whole report does, and reads no texels but those of a 1x1 cube.
    #[test]
    fn a_dds_in_a_folder_is_judged_by_its_header() {
        let d = tempfile::tempdir().unwrap();
        // A 4x4 BC2 file, or the six faces of a 1x1 RGBA8 cube whose +Y is `lit`.
        let dds = |cube: Option<bool>| {
            let fourcc = |c: &[u8; 4]| u32::from_le_bytes(*c);
            let mut fields = vec![(0, fourcc(b"DDS ")), (4, 124), (76, 32)];
            fields.extend(match cube {
                Some(lit) => {
                    let size = [(8, 0x100F), (12, 1), (16, 1), (20, 4)];
                    let format = [(80, 0x41), (88, 32), (92, 0xFF), (96, 0xFF00)];
                    let masks = [(100, 0xFF_0000), (104, 0xFF00_0000), (108, 0x1008)];
                    let up = if lit { 0xFF00_00FF } else { 0xFF00_0000 };
                    [&size[..], &format, &masks, &[(112, 0xFE00), (128 + 8, up)]].concat()
                }
                None => {
                    let size = [(8, 0x8_1007), (12, 4), (16, 4), (20, 16)];
                    [&size[..], &[(80, 4), (84, fourcc(b"DXT3")), (108, 0x1000)]].concat()
                }
            });
            let mut b = vec![0u8; 128 + 24];
            for (at, v) in fields {
                b[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            b
        };
        let dx10 = |lit: bool| {
            use engine::dds::{dds_bytes_cube, DdsDesc, ResolvedHeader};
            let desc = DdsDesc {
                width: 1,
                height: 1,
                format: engine::config::Format::Rgba8,
                srgb: false,
                header: ResolvedHeader::Dx10,
            };
            let mut faces = vec![vec![0, 0, 0, 255]; 6];
            faces[2][0] = if lit { 255 } else { 0 };
            dds_bytes_cube(&desc, &faces).unwrap()
        };
        let good = dds(None);
        let mut odd = good.clone();
        odd[10] = 0;
        for (name, bytes, whole, problem) in [
            ("good.dds", &good[..], 0, ""),
            ("a_e.dds", &good, 0, "a cubemap is expected"),
            ("odd.dds", &odd, 0, "LINEARSIZE"),
            ("short.dds", &good[..140], 0, "truncated"),
            ("junk.dds", b"no dds", 0, "not a DDS"),
            ("dark.dds", &dds(Some(false)), 0, ""),
            ("lit.dds", &dds(Some(true)), 0, "non-black +Y"),
            ("dx10-dark.dds", &dx10(false), 0, ""),
            ("dx10-lit.dds", &dx10(true), 0, "non-black +Y"),
        ] {
            let path = d.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            WHOLE_READS.with(|n| n.set(0));
            let issues = dds_issues(&path);
            assert_eq!(WHOLE_READS.with(std::cell::Cell::get), whole, "{name}");
            let said = format!("{issues:?}");
            assert!(said.contains(problem), "{name}: {said}");
            assert_eq!(said == "Ok([])", problem.is_empty(), "{name}: {said}");
            let all = match dds_info(&path) {
                DdsInfo::Info(h) => Ok(h.header_issues),
                DdsInfo::Unreadable(u) => Err(u.error),
            };
            assert_eq!(issues, all, "{name}");
        }
        assert!(dds_issues(&d.path().join("gone.dds")).is_err());
    }

    #[test]
    fn format_name_splits_the_srgb_tag() {
        assert_eq!(
            format_name(DdsPixelFormat::Bc7 { srgb: true }),
            ("Bc7".into(), Some(true))
        );
        assert_eq!(format_name(DdsPixelFormat::Bc5), ("Bc5".into(), None));
        assert_eq!(
            format_name(DdsPixelFormat::Bgra8 { srgb: false }),
            ("Bgra8".into(), Some(false))
        );
    }

    #[test]
    fn alpha_policy_is_inferred_from_the_stored_alpha() {
        use AlphaPolicy::*;
        // Flat opaque (BC7's 254 included) is `remove`, whatever the sub-type's default.
        assert_eq!(infer_alpha_policy(Some(255), Data), Remove);
        assert_eq!(infer_alpha_policy(Some(254), Blend), Remove);
        // A single texel below 254 means the file stores alpha: `data` where the default would remove it.
        assert_eq!(infer_alpha_policy(Some(239), Remove), Data);
        assert_eq!(infer_alpha_policy(Some(253), Remove), Data);
        assert_eq!(infer_alpha_policy(Some(0), Cutout), Cutout);
        assert_eq!(infer_alpha_policy(Some(0), CutoutBlend), CutoutBlend);
        // No alpha in the format: the sub-type's own policy.
        assert_eq!(infer_alpha_policy(None, Remove), Remove);
        assert_eq!(infer_alpha_policy(None, Data), Data);
    }

    #[test]
    fn strip_root_handles_case_separators_and_foreign_paths() {
        let root = "c:/users/x/temp/sdc-inspect-ab";
        let s = |v| strip_root(v, root);
        assert_eq!(
            s("C:\\Users\\X\\Temp\\sdc-inspect-AB\\a\\Rock_N.dds").as_deref(),
            Some("a/Rock_N.dds")
        );
        assert_eq!(
            s("c:/users/x/temp/sdc-inspect-ab/a/rock_n").as_deref(),
            Some("a/rock_n")
        );
        // 'İ' lowers to two chars, so the root is longer than the path's own prefix.
        let root_i = "c:/users/İbrahim/t".to_lowercase();
        assert_eq!(
            strip_root("C:\\Users\\İbrahim\\t\\a.dds", &root_i).as_deref(),
            Some("a.dds")
        );
        // A word-final 'Σ' lower-cases to 'ς' only when the whole string is lowered.
        let root_s = "c:/users/ΟΔΥΣΣΕΑΣ".to_lowercase();
        assert_eq!(
            strip_root("C:\\Users\\ΟΔΥΣΣΕΑΣ\\a.dds", &root_s).as_deref(),
            Some("a.dds")
        );
        assert_eq!(s("in/rock_n.png"), None);
        assert_eq!(s("c:/users/x/temp/sdc-inspect-abc/a"), None);
    }

    /// A message holds the root as a path spells it, or lower-cased as a set key does.
    #[test]
    fn the_root_is_cut_from_the_middle_of_a_message() {
        let spelled = r"C:\Temp\sdc-inspect-Ab";
        let mut v = serde_json::json!({ "reason": [
            r"a (C:\Temp\sdc-inspect-Ab\x.dds)",
            "a (C:/Temp/sdc-inspect-Ab/x.dds)",
            "a (c:/temp/sdc-inspect-ab/x.dds)",
        ]});
        let root = spelled.replace('\\', "/").to_lowercase();
        relativise(&mut v, &root, &inside(Path::new(spelled)));
        assert_eq!(
            v["reason"],
            serde_json::json!(["a (x.dds)", "a (x.dds)", "a (x.dds)"])
        );
    }

    /// With `--subtype` and `--alpha-policy` both given nothing infers, so the mip-0 level is not decoded; with either
    /// one missing it is.
    #[test]
    fn mip0_is_decoded_only_when_an_inference_reads_it() {
        use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
        let desc = DdsDesc {
            width: 8,
            height: 8,
            format: Format::Bc3,
            srgb: false,
            header: ResolvedHeader::Legacy,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rock_d.dds");
        std::fs::write(&path, dds_bytes(&desc, &[vec![0x40; 64]]).unwrap()).unwrap();
        let decodes = |subtype: Option<&str>, policy: Option<&str>| {
            MIP0_DECODES.with(|n| n.set(0));
            let a = ValidateArgs {
                dds: vec![path.clone()],
                target: None,
                subtype: subtype.map(str::to_string),
                alpha_policy: policy.map(str::to_string),
                exact_opaque: false,
                json: true,
            };
            validate_files(a).unwrap();
            MIP0_DECODES.with(std::cell::Cell::get)
        };
        assert_eq!(decodes(Some("diffuse"), Some("remove")), 0);
        assert_eq!(decodes(Some("diffuse"), None), 1);
        assert_eq!(decodes(None, Some("remove")), 1);
        assert_eq!(decodes(None, None), 1);
    }

    struct Buf(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A dry-run plan of one image, with every timestamp fixed: a batch start, a planned job and more, in order.
    fn fixed_events(root: &Path) -> Vec<EngineEvent> {
        let (inp, out) = (root.join("in"), root.join("out"));
        std::fs::create_dir_all(&inp).unwrap();
        image::RgbImage::from_pixel(8, 8, image::Rgb([128, 128, 255]))
            .save(inp.join("rock_n.png"))
            .unwrap();
        let mut req = engine::api::BatchRequest::new(vec![inp], out, Target::Cs);
        req.dry_run = true;
        let rec = Arc::new(VecSink::default());
        let rep = Reporter::new(rec.clone(), "batch");
        Engine::new()
            .unwrap()
            .plan(req, &rep, &CancelToken::default())
            .unwrap();
        let mut events = rec.take();
        events
            .iter_mut()
            .for_each(|e| e.ts = "2026-01-01T00:00:00.000Z".into());
        assert!(
            events
                .iter()
                .any(|e| matches!(e.kind, EventKind::FilePlanned { .. })),
            "the plan must hold a planned job"
        );
        assert!(events.len() > 2);
        events
    }

    /// JSON mode retains no event and writes exactly the bytes a tee of the collector and the JSON lines writes;
    /// text mode collects the events in emission order for the report.
    #[test]
    fn json_inspect_streams_without_keeping_events() {
        let dir = tempfile::tempdir().unwrap();
        let events = fixed_events(dir.path());
        let root = dir
            .path()
            .join("out")
            .to_string_lossy()
            .replace('\\', "/")
            .to_lowercase();
        let feed = |inner: Arc<dyn EventSink>| {
            let sink = RelativeRoot {
                root: root.clone(),
                inside: inside(&dir.path().join("out")),
                inner,
            };
            events.iter().for_each(|e| sink.emit(e));
        };
        let old = {
            let (kept, out) = (Arc::new(VecSink::default()), Arc::default());
            let json: Arc<dyn EventSink> = Arc::new(JsonLinesSink::new(Buf(Arc::clone(&out))));
            feed(Arc::new(crate::human::TeeSink(vec![kept.clone(), json])));
            let bytes = out.lock().unwrap().clone();
            (bytes, kept.take())
        };
        let (kept, out) = (Arc::new(VecSink::default()), Arc::default());
        feed(inspect_inner(true, &kept, Buf(Arc::clone(&out))));
        assert_eq!(kept.take().len(), 0, "JSON mode kept its events");
        let new_bytes = out.lock().unwrap().clone();
        assert_eq!(new_bytes, old.0, "JSON bytes differ from the tee's");
        let text = String::from_utf8(new_bytes).unwrap();
        assert_eq!(text.lines().count(), events.len());
        assert!(text.ends_with('\n') && !text.contains('\r'));
        assert!(text.contains("rock_n"), "the planned job is in the output");
        assert!(!text.to_lowercase().contains(&root), "paths are relative");

        let (kept, out) = (Arc::new(VecSink::default()), Arc::default());
        feed(inspect_inner(false, &kept, Buf(Arc::clone(&out))));
        let collected = kept.take();
        assert!(out.lock().unwrap().is_empty(), "text mode writes no JSON");
        let ser = |v: &[EngineEvent]| {
            v.iter()
                .map(|e| serde_json::to_string(e).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(ser(&collected), ser(&old.1), "text mode order and content");
        let seqs: Vec<u64> = collected.iter().map(|e| e.seq).collect();
        assert!(
            seqs.windows(2).all(|w| w[0] < w[1]),
            "emission order {seqs:?}"
        );
    }

    /// The ASCII fast path gives the general algorithm's answer: a Kelvin sign in the candidate lowers to an ASCII
    /// 'k', a short or foreign path is no match, and the component boundary holds.
    #[test]
    fn strip_root_ascii_fast_path_agrees_with_the_general_path() {
        let root = "c:/tmp/sdc-k";
        let s = |v| strip_root(v, root);
        assert_eq!(s("C:\\tmp\\SDC-K\\a.dds").as_deref(), Some("a.dds"));
        assert_eq!(s("C:/tmp/sdc-\u{212A}/a.dds").as_deref(), Some("a.dds"));
        assert_eq!(s("C:/tmp/sdc-k").as_deref(), Some(""));
        assert_eq!(s("C:/tmp/sdc-kk/a.dds"), None);
        assert_eq!(s("C:/tmp/sdc-"), None);
        assert_eq!(s(""), None);
        assert_eq!(s("D:/tmp/sdc-k/a.dds"), None);
        assert_eq!(strip_root("any/path", ""), None);
        assert_eq!(strip_root("/any/path", "").as_deref(), Some("any/path"));
    }

    /// 100 long matching paths and short event strings under a 64-character ASCII root lower-case nothing.
    #[test]
    fn strip_root_lowercases_nothing_for_an_ascii_root() {
        let root = "c:/users/someone/appdata/local/temp/sdc-inspect-abcdef0123456789";
        assert!(root.len() > 60);
        let path =
            "C:\\Users\\Someone\\AppData\\Local\\Temp\\sdc-inspect-ABCDEF0123456789\\a\\Rock.dds";
        LOWERINGS.with(|n| n.set(0));
        for _ in 0..100 {
            assert_eq!(strip_root(path, root).as_deref(), Some("a/Rock.dds"));
        }
        for short in ["file_planned", "textures/a", "", "c:/users/someone"] {
            assert_eq!(strip_root(short, root), None, "{short}");
        }
        assert_eq!(LOWERINGS.with(std::cell::Cell::get), 0);
        // A non-ASCII prefix still takes the general path (and is counted).
        assert!(strip_root("C:/users/\u{130}x/a", "c:/users/i\u{307}x").is_some());
        assert!(LOWERINGS.with(std::cell::Cell::get) > 0);
    }
}
