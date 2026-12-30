//! Note PT: one plain list of the inputs and outputs a plan or a run did not make, and why. The events do not say it all:
//! a failed recipe, the other maps of a refused one, an unreadable folder entry and the ready files of a run that stops
//! have none of their own.
use crate::api::{unresolved_code, FailedFile, Plan, SkippedFile};
use crate::codes::{Code, Warning};
use crate::events::{SkipKind, Stage};
use crate::manifest::{planned_record, Manifest};
use crate::pack::{file_name, RecipeKind};
use crate::policy::{allow_lifts, JobStatus, ResolvedJob, SourceStamp};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// A folder entry discovery could not read.
    Unreadable,
    Failed,
    /// A packed output whose recipe could not run.
    Recipe,
    /// It waits for a decision of the user.
    NotConverted,
    /// Left out on purpose, or a map whose recipe failed.
    LeftOut,
    /// The run stopped before it.
    NotRun,
}

/// The reason of an entry the user's cancel stopped.
pub(crate) const CANCELLED: &str = "cancelled";

/// One input or output that was not made. In no event and not in `BatchSummary`'s JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unmade {
    pub why: Why,
    /// `None`: a failed recipe (its output says it), or an unreadable entry (`reason` is discovery's `<path>: <why>`).
    #[serde(serialize_with = "crate::command_wire::unicode")]
    pub input: Option<PathBuf>,
    /// The output that was due. `None` for an input no output was due from.
    #[serde(serialize_with = "crate::command_wire::unicode")]
    pub output: Option<PathBuf>,
    pub code: Option<Code>,
    pub reason: String,
}

impl Unmade {
    pub(crate) fn unreadable(entry: String) -> Unmade {
        Unmade {
            why: Why::Unreadable,
            input: None,
            output: None,
            code: None,
            reason: entry,
        }
    }

    pub(crate) fn failed(input: &Path, output: &Path, stage: Stage, error: &str) -> Unmade {
        Unmade {
            why: Why::Failed,
            input: Some(input.to_path_buf()),
            output: Some(output.to_path_buf()),
            code: None,
            reason: format!("{stage:?}: {error}"),
        }
    }

    /// An existing output `--on-existing skip` kept.
    pub(crate) fn kept(job: &ResolvedJob, reason: &str) -> Unmade {
        Unmade {
            why: Why::LeftOut,
            input: Some(job.input.clone()),
            output: Some(job.output.clone()),
            code: None,
            reason: reason.to_owned(),
        }
    }

    /// Whether a cancel stopped it while it was planned.
    pub fn is_cancelled(&self) -> bool {
        self.reason == CANCELLED
    }

    /// The input of an entry that says no output uses it.
    pub(crate) fn unused_input(&self) -> Option<&Path> {
        let unused = self.why == Why::LeftOut && self.output.is_none();
        self.input.as_deref().filter(|_| unused)
    }

    fn not_run(input: &Path, output: Option<&Path>, reason: &str) -> Unmade {
        Unmade {
            why: Why::NotRun,
            input: Some(input.to_path_buf()),
            output: output.map(Path::to_path_buf),
            code: None,
            reason: reason.to_owned(),
        }
    }
}

/// A recipe that failed while planning, with every file it reads.
pub struct FailedRecipe {
    pub set_key: String,
    pub kind: RecipeKind,
    pub sources: Vec<PathBuf>,
    /// The packed output and the report's reason, when no job, skip or failure names that output.
    pub unnamed: Option<(PathBuf, String)>,
}

/// Each entry of `cancelled`, with the output it was to become where `to` has one for it. `cancelled` decides how many
/// there are, so an entry `to` lacks is not lost.
pub fn cancelled_files<'a>(
    cancelled: &'a [PathBuf],
    to: &'a [(PathBuf, PathBuf)],
) -> Vec<(&'a Path, Option<&'a Path>)> {
    let mut outputs: BTreeMap<&Path, Vec<&Path>> = BTreeMap::new();
    for (input, output) in to {
        outputs.entry(input).or_default().push(output);
    }
    let output = |p: &Path| outputs.get_mut(p).and_then(Vec::pop);
    (cancelled.iter().map(PathBuf::as_path))
        .scan(output, |output, p| Some((p, output(p))))
        .collect()
}

/// Every file `j` reads, its input included.
pub(crate) fn files_of(j: &ResolvedJob) -> impl Iterator<Item = &Path> {
    let pack = j
        .pack
        .iter()
        .flat_map(|p| p.sources.iter().map(|s| &s.path));
    let derive = (j.derive.iter()).flat_map(|d| d.sources.iter().map(|s| &s.path));
    let cube = j
        .cube
        .iter()
        .flat_map(|c| c.sources.iter().map(|s| &s.path));
    let fill = j.fill.iter().map(|f| &f.source.path);
    std::iter::once(&j.input)
        .chain(pack)
        .chain(derive)
        .chain(cube)
        .chain(fill)
        .map(PathBuf::as_path)
}

/// The entries of `recipes`, judged once every job, skip and failure of the plan is known: a source that any of them
/// names gets none. All of them are the ones in the run: a file only another set's output reads is not made here.
pub(crate) fn of_recipes<'a>(
    recipes: &'a [FailedRecipe],
    jobs: impl Iterator<Item = &'a ResolvedJob>,
    skipped: impl Iterator<Item = &'a SkippedFile>,
    failed: impl Iterator<Item = &'a FailedFile>,
    cancelled: &'a [PathBuf],
) -> Vec<Unmade> {
    let mut out = vec![];
    if recipes.is_empty() {
        return out;
    }
    let mut ended: BTreeSet<&Path> = jobs
        .flat_map(files_of)
        .chain(skipped.map(|s| s.path.as_path()))
        .chain(failed.map(|f| f.path.as_path()))
        .chain(cancelled.iter().map(PathBuf::as_path))
        .collect();
    for r in recipes {
        if let Some((output, reason)) = &r.unnamed {
            out.push(Unmade {
                why: Why::Recipe,
                input: None,
                output: Some(output.clone()),
                code: None,
                reason: reason.clone(),
            });
        }
        for p in &r.sources {
            if ended.insert(p) {
                out.push(Unmade {
                    why: Why::LeftOut,
                    input: Some(p.clone()),
                    output: None,
                    code: Some(Code::DeriveNotConverted),
                    reason: recipe_failed(p, r.kind),
                });
            }
        }
    }
    out
}

/// Why a source of a failed recipe is not converted.
pub(crate) fn recipe_failed(source: &Path, kind: RecipeKind) -> String {
    format!(
        "{} is not converted: its {} recipe failed",
        file_name(source),
        kind.suffix()
    )
}

fn list(codes: &[Code]) -> String {
    let ids: Vec<_> = codes.iter().map(|c| c.as_str()).collect();
    ids.join(", ")
}

/// The code and text of the event that ends a job which is not `Ready`; the text of a failure is its error.
pub(crate) fn outcome(job: &ResolvedJob) -> (Option<Code>, String) {
    match &job.status {
        JobStatus::Ready => (None, String::new()),
        JobStatus::Unresolved { reasons, .. } => (Some(unresolved_code(job)), reasons.join("; ")),
        // Spec §4.4/§6.4 (DECISIONS Note M4): a raw map that is not packed is reported with its IN-PACKING-INPUT or
        // PACK-UNUSED-INPUT warning.
        JobStatus::PackingInput { role } => {
            let w = job
                .warnings
                .iter()
                .find(|w| matches!(w.code, Code::InPackingInput | Code::PackUnusedInput));
            (
                Some(w.map_or(Code::InPackingInput, |w| w.code)),
                w.map_or_else(
                    || format!("raw {} map, not converted on its own", role.id()),
                    |w| w.message.clone(),
                ),
            )
        }
        JobStatus::Blocked { codes } => (
            codes.first().copied(),
            format!(
                "blocked by {}; acknowledge with --allow <code> or change the setting",
                list(codes)
            ),
        ),
        JobStatus::Error { codes } => {
            // Note PY7: only the text names the two files.
            let clash = job.warnings.iter().find(|w| w.code == Code::InDuplicate);
            let why = clash.map_or_else(|| list(codes), |w| w.message.clone());
            (None, format!("resolve error: {why}"))
        }
    }
}

/// [`outcome`] for a list the user reads: a blocked file is offered `--allow` only when that helps. The event's text
/// offers it for every code; the text of an event does not change.
pub(crate) fn told(job: &ResolvedJob) -> (Option<Code>, String) {
    match &job.status {
        JobStatus::Blocked { codes } if codes.iter().any(|c| !allow_lifts(job, *c)) => (
            codes.first().copied(),
            format!("blocked by {}; change the setting", list(codes)),
        ),
        _ => outcome(job),
    }
}

/// The path a derived job lost to another job. Its own `output` is not it, because it is keyed apart from the job that
/// keeps the path; its warning says it, with `/` separators.
pub(crate) fn lost_path(job: &ResolvedJob) -> Option<PathBuf> {
    let conflict = |w: &&Warning| w.code == Code::DerivePathConflict;
    let due = job.warnings.iter().find(conflict)?.data["output"].as_str()?;
    Some(Path::new(due).components().collect())
}

/// Where a refused job was to write.
fn due_output(job: &ResolvedJob) -> PathBuf {
    lost_path(job).unwrap_or_else(|| job.output.clone())
}

impl Plan {
    /// Note HF9: whether a skip or failure of `set` is in the run; one with no set is a project-wide fact.
    pub(crate) fn lists(&self, set: Option<&String>) -> bool {
        let only = self.request.write_only.as_ref();
        only.is_none_or(|only| set.is_none_or(|s| only.contains(s)))
    }

    /// The skips the run reports one by one. Note BC2 (review M3): an in-place re-run finds its own earlier outputs as
    /// DDS inputs; one whose manifest record still matches the file on disk is left out. The manifest is read leniently:
    /// the run reads it again and fails there if it is unreadable.
    pub(crate) fn reported_skips(&self) -> Vec<&SkippedFile> {
        let dds = |s: &SkippedFile| s.code == Some(Code::InDdsSkipped);
        let recorded = if self.skipped.iter().any(dds) {
            Manifest::for_request(&self.request)
                .read()
                .unwrap_or_default()
        } else {
            Default::default()
        };
        self.skipped
            .iter()
            .filter(|s| self.lists(s.set.as_ref()))
            .filter(|s| {
                !(dds(s)
                    && planned_record(&recorded, &self.request, &s.path).is_some_and(|e| {
                        e.output_stamp.is_some() && e.output_stamp == SourceStamp::of(&s.path)
                    }))
            })
            .collect()
    }

    /// Everything this plan already knows is not made, `skips` being its [`Plan::reported_skips`]. Files cancelled while
    /// planning are not in it.
    ///
    /// The Vanilla and CM plans of an Also export list outputs only. Every input goes to the PBR folder first, whose
    /// run made something of it or lists it, so an input these two leave out is made or listed already. An entry that
    /// only their own discovery could not read is theirs to list.
    pub(crate) fn not_made(&self, skips: &[&SkippedFile]) -> Vec<Unmade> {
        let inputs = self.request.derive.is_none();
        let mut out: Vec<Unmade> = (self.unmade.iter())
            .filter(|u| inputs || u.unused_input().is_none())
            .cloned()
            .collect();
        // A source of a failed recipe can have a job of its own (a pre-packed file), which says what became of it; its
        // skip would list a file that is made.
        let not_converted = |s: &SkippedFile| s.code == Some(Code::DeriveNotConverted);
        let named: BTreeSet<&Path> = if inputs && skips.iter().any(|s| not_converted(s)) {
            self.scoped_jobs().flat_map(files_of).collect()
        } else {
            BTreeSet::new()
        };
        for s in skips {
            let waits = s.kind() == SkipKind::Duplicate;
            if !(waits || inputs) || (not_converted(s) && named.contains(s.path.as_path())) {
                continue;
            }
            out.push(Unmade {
                why: if waits {
                    Why::NotConverted
                } else {
                    Why::LeftOut
                },
                input: Some(s.path.clone()),
                output: waits.then(|| s.output.clone()),
                code: s.code,
                reason: s.reason.clone(),
            });
        }
        for f in self.failed.iter().filter(|f| self.lists(f.set.as_ref())) {
            out.push(Unmade::failed(&f.path, &f.output, f.stage, &f.error));
        }
        for job in self.scoped_jobs() {
            let why = match job.status {
                JobStatus::Ready => continue,
                JobStatus::Error { .. } => {
                    let error = outcome(job).1;
                    out.push(Unmade::failed(
                        &job.input,
                        &due_output(job),
                        Stage::Resolve,
                        &error,
                    ));
                    continue;
                }
                JobStatus::PackingInput { .. } if !inputs => continue,
                JobStatus::PackingInput { .. } => Why::LeftOut,
                JobStatus::Unresolved { .. } | JobStatus::Blocked { .. } => Why::NotConverted,
            };
            let (code, reason) = told(job);
            out.push(Unmade {
                why,
                input: Some(job.input.clone()),
                output: (why == Why::NotConverted).then(|| job.output.clone()),
                code,
                reason,
            });
        }
        out
    }

    /// Adds the ready outputs still pending when the run stops, and each file cancelled while planning, once.
    pub(crate) fn add_not_run<'a>(
        &self,
        out: &mut Vec<Unmade>,
        pending: impl Iterator<Item = &'a ResolvedJob>,
    ) {
        out.extend(pending.map(|j| Unmade::not_run(&j.input, Some(&j.output), "not started")));
        let cancelled: BTreeSet<_> = cancelled_files(&self.cancelled, &self.cancelled_to)
            .into_iter()
            .collect();
        out.extend(
            cancelled
                .into_iter()
                .map(|(input, output)| Unmade::not_run(input, output, CANCELLED)),
        );
    }

    /// The list of a plan that never reaches `run`, as a run that stops before its first file gives it.
    pub fn not_run(&self) -> Vec<Unmade> {
        let mut out = self.not_made(&self.reported_skips());
        self.add_not_run(&mut out, self.ready_jobs());
        out
    }
}
