//! `--verbose`'s line per file on stderr (spec §8: human output on stderr; `--json` keeps stdout for JSON Lines only).
use engine::api::BatchSummary;
use engine::codes::{Code, Severity, Warning};
use engine::events::{copied_name, EngineEvent, EventKind, EventSink, SkipKind};
use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::Write;
use std::sync::{Arc, Mutex};

/// Turns a text of the engine into the words of a command. The code says which text it is: many hold a file's name, and a
/// name can look like advice.
pub type Words = fn(Option<Code>, &str) -> Cow<'_, str>;

pub fn words(code: Option<Code>, text: &str) -> Cow<'_, str> {
    // The event and the final JSON error share the phase spelling on the wire.
    if code == Some(Code::AlsoPhaseFailed) {
        if let Some((phase @ ("Pbr" | "Cm"), why)) = text.split_once(" phase failed: ") {
            return Cow::Owned(format!(
                "{} phase failed: {why}",
                phase.to_ascii_uppercase()
            ));
        }
    }
    Cow::Borrowed(text)
}

pub struct HumanSink {
    err: Mutex<std::io::Stderr>,
    /// Note JA6: the counts of the run-level `OUT-KEPT-OLDER-ENCODE` and `OUT-KEPT-LOWER-TARGET` events, which come
    /// before `batch_done` (it carries no kept counts); the done line reads and clears them, once per phase.
    kept: Mutex<(u32, u32)>,
    /// Whether the run validates (`sdc convert --validate`); the done line names the validation count accordingly.
    validated: bool,
    words: Words,
}

impl HumanSink {
    pub fn new() -> Self {
        HumanSink {
            err: Mutex::new(std::io::stderr()),
            kept: Mutex::new((0, 0)),
            validated: false,
            words,
        }
    }

    pub fn wording(mut self, words: Words) -> Self {
        self.words = words;
        self
    }

    /// Sets whether the run validates its outputs (`new()` means not validating).
    pub fn validating(mut self, on: bool) -> Self {
        self.validated = on;
        self
    }
}

/// The done line's validation clause: the count when the run validates; `validation off` when it does not, or the
/// count of the always-validated types (complex material and grass) that failed.
fn validation_clause(validated: bool, failed: u32) -> String {
    if validated {
        format!("{failed} failed validation")
    } else if failed > 0 {
        format!("{failed} failed validation (complex types only)")
    } else {
        "validation off".to_string()
    }
}

/// `, {k} kept from an older encode version (--ev re-encodes), {t} kept at a higher target`, naming only the counts
/// above 0 (nothing when both are 0).
fn kept_clause(older: u32, lower: u32) -> String {
    let mut s = String::new();
    if older > 0 {
        let _ = write!(
            s,
            ", {older} kept from an older encode version (--ev re-encodes)"
        );
    }
    if lower > 0 {
        let _ = write!(s, ", {lower} kept at a higher target");
    }
    s
}

/// The totals of a real run. `cancelled` is passed on its own: the event has the files as text, and `s.cancelled` is not
/// read.
pub fn done_line(validated: bool, s: &BatchSummary, cancelled: usize) -> String {
    let checked = if s.checked > 0 {
        format!(
            ", {} checked in place ({} failed)",
            s.checked, s.checked_failed
        )
    } else {
        String::new()
    };
    // Note RE.
    let copied = if s.copied > 0 {
        format!(" ({} copied instead of encoded)", s.copied)
    } else {
        String::new()
    };
    format!(
        "done: {} converted{copied}, {} up to date, {} skipped ({} on purpose), {} failed, {}{checked}, {} cancelled{}",
        s.converted,
        s.up_to_date,
        s.skipped,
        s.skipped_intentional,
        s.failed,
        validation_clause(validated, s.validation_failed),
        cancelled,
        kept_clause(s.kept_older_encode, s.kept_lower_target)
    )
}

impl Default for HumanSink {
    fn default() -> Self {
        Self::new()
    }
}

/// `severity CODE message`; with a `label` (a file or set) the severity is padded and the label leads:
/// `warning label: CODE message`.
pub fn warning_line(label: Option<&str>, w: &Warning) -> String {
    // The serde form, as the JSON events carry it.
    let sev = match serde_json::to_value(w.severity) {
        Ok(serde_json::Value::String(s)) => s,
        _ => "-".to_string(),
    };
    match label {
        Some(l) => format!("{sev:<5} {l}: {} {}", w.code.as_str(), w.message),
        None => format!("{sev} {} {}", w.code.as_str(), w.message),
    }
}

/// `[CODE ]reason`, the tail of a skip line.
pub fn skip_line(code: Option<Code>, reason: &str) -> String {
    format!(
        "{}{reason}",
        code.map(|c| format!("{} ", c.as_str())).unwrap_or_default()
    )
}

/// Whether the text log prints a file's or the run's warning: every one from `warning` up, and the Info codes that
/// change what the user gets (ignored filters, an ignored key, textures RDO leaves alone, BC3-to-BC1 storage; Notes
/// LZ2, NH, NQ9, NR2) or say that an entry names nothing (Note PT).
pub fn shown(w: &Warning) -> bool {
    w.severity >= Severity::Warning
        || matches!(
            w.code,
            Code::CfgFilterIgnored
                | Code::CfgInheritDropped
                | Code::CfgFilterRange
                | Code::CfgKeyIgnored
                | Code::RdoNoLevel
                | Code::FmtTargetReplaced
                | Code::FmtBc3AsBc1
                | Code::CfgFileUnmatched
                | Code::SetEditStale
                | Code::InAliasStale
        )
}

impl HumanSink {
    /// The text of `ev`, if it has one.
    pub fn line(&self, ev: &EngineEvent) -> Option<String> {
        let path = ev.path.as_deref().unwrap_or_default();
        let kept = || self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let warned = |label, w: &Warning| match (self.words)(Some(w.code), &w.message) {
            Cow::Borrowed(_) => warning_line(label, w),
            Cow::Owned(message) => {
                let w = w.clone();
                warning_line(label, &Warning { message, ..w })
            }
        };
        match &ev.kind {
            EventKind::Warning(w)
                if matches!(w.code, Code::OutKeptOlderEncode | Code::OutKeptLowerTarget) =>
            {
                let n = w.data["count"].as_u64().unwrap_or(0) as u32;
                let mut k = kept();
                if w.code == Code::OutKeptOlderEncode {
                    k.0 += n;
                } else {
                    k.1 += n;
                }
                None
            }
            EventKind::FilePlanned { job } => crate::verbs::normal_pack(job),
            EventKind::FileDone {
                output,
                validation,
                copied_from,
            } => Some(format!(
                "ok    {path} -> {output}{}{}",
                copied_from
                    .as_deref()
                    .map(|from| format!(" (copied from {})", copied_name(output, from)))
                    .unwrap_or_default(),
                if validation.passed {
                    ""
                } else {
                    "  [VALIDATION FAILED]"
                }
            )),
            // A raw map consumed by a recipe is reported by its packed output; the log stays as it was.
            EventKind::FileSkipped {
                kind: SkipKind::PackedSource,
                ..
            } => None,
            EventKind::FileSkipped { code, reason, .. } => {
                let reason = (self.words)(*code, reason);
                Some(format!("skip  {path}: {}", skip_line(*code, &reason)))
            }
            // A failed recipe's `path` is its first source, which another set may own: the output names what failed.
            EventKind::FileFailed { stage, error } => Some(match ev.job.as_deref() {
                Some(output) => format!(
                    "FAIL  {path} -> {} at {stage:?}: {error}",
                    engine::events::job_label(output)
                ),
                None => format!("FAIL  {path} at {stage:?}: {error}"),
            }),
            // Note PT: the event also names the key of an output that failed to plan, so `convert` prints these lines from
            // `Plan::unmatched_keys`.
            EventKind::Warning(w) if w.code == Code::CfgFileUnmatched => None,
            // The run-level notes have no path label.
            EventKind::Warning(w) if shown(w) => {
                Some(warned((!path.is_empty()).then_some(path), w))
            }
            // A set's SHADER-* warnings, as `inspect` lists them; the set takes the file's place.
            EventKind::SetResolved {
                warnings,
                shader,
                shader_name,
                ..
            } => {
                let set = ev.set.as_deref().unwrap_or("");
                let group = shader_name
                    .as_ref()
                    .zip(shader.as_ref())
                    .map(|(name, p)| format!("{set}: {name} ({})", p.shader.id()));
                let lines: Vec<String> = group
                    .into_iter()
                    .chain(
                        warnings
                            .iter()
                            .filter(|w| w.severity >= Severity::Warning)
                            .map(|w| warned(Some(set), w)),
                    )
                    .collect();
                (!lines.is_empty()).then(|| lines.join("\n"))
            }
            EventKind::BatchDone {
                converted,
                copied,
                up_to_date,
                skipped,
                skipped_intentional,
                failed,
                validation_failed,
                checked,
                checked_failed,
                cancelled,
                ..
            } => {
                let (kept_older_encode, kept_lower_target) = std::mem::take(&mut *kept());
                let sum = BatchSummary {
                    converted: *converted,
                    copied: *copied,
                    up_to_date: *up_to_date,
                    checked: *checked,
                    checked_failed: *checked_failed,
                    kept_older_encode,
                    kept_lower_target,
                    skipped: *skipped,
                    skipped_intentional: *skipped_intentional,
                    failed: *failed,
                    validation_failed: *validation_failed,
                    ..Default::default()
                };
                Some(done_line(self.validated, &sum, cancelled.len()))
            }
            _ => None,
        }
    }
}

impl EventSink for HumanSink {
    fn emit(&self, ev: &EngineEvent) {
        if let Some(l) = self.line(ev) {
            let _ = writeln!(self.err.lock().unwrap_or_else(|e| e.into_inner()), "{l}");
        }
    }
}

/// Fans one event out to several sinks.
pub struct TeeSink(pub Vec<Arc<dyn EventSink>>);

impl EventSink for TeeSink {
    fn emit(&self, ev: &EngineEvent) {
        for s in &self.0 {
            s.emit(ev);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::validation_clause;

    #[test]
    fn refused_recipe_names_the_set_in_verbose_output() {
        use engine::events::{EngineEvent, EventKind, Stage, EVENT_SCHEMA};
        let mut event = EngineEvent {
            schema: EVENT_SCHEMA,
            seq: 1,
            ts: String::new(),
            batch: String::new(),
            set: None,
            path: Some("steel.png".into()),
            job: Some("Vanilla/_sdc/refused/textures/armor/steel/vanilla_diffuse".into()),
            kind: EventKind::FileFailed {
                stage: Stage::Write,
                error: "conflict".into(),
            },
        };
        let sink = super::HumanSink::new();
        assert_eq!(
            sink.line(&event).unwrap(),
            "FAIL  steel.png -> textures/armor/steel (vanilla_diffuse) at Write: conflict"
        );
        event.job = Some("Vanilla/_sdc/refused/textures/armor/steel.dds".into());
        assert!(sink
            .line(&event)
            .unwrap()
            .contains("Vanilla/_sdc/refused/textures/armor/steel.dds"));
    }

    #[test]
    fn the_done_line_validation_clause_has_three_cases() {
        assert_eq!(validation_clause(true, 2), "2 failed validation");
        assert_eq!(validation_clause(false, 0), "validation off");
        assert_eq!(
            validation_clause(false, 1),
            "1 failed validation (complex types only)"
        );
    }
}
