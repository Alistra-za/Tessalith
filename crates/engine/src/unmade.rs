//! Note PT: one plain list of the inputs and outputs a plan or a run did not make, and why. The events do not say it all:
//! a failed recipe, the other maps of a refused one, an unreadable folder entry and the ready files of a run that stops
//! have none of their own.
use crate::api::{unresolved_code, FailedFile, Plan, SkippedFile};
use crate::codes::Code;
use crate::events::{SkipKind, Stage};
use crate::manifest::{output_record, Manifest};
use crate::pack::{file_name, RecipeKind};
use crate::policy::{JobStatus, ResolvedJob, SourceStamp};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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

/// One input or output that was not made. Never serialised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmade {
    pub why: Why,
    /// `None`: a failed recipe (its output says it), or an unreadable entry (`reason` is discovery's `<path>: <why>`).
    pub input: Option<PathBuf>,
    /// The output that was due. `None` for an input no output was due from.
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

    /// The input of an entry that says no output uses it, which a whole Also export can tell but one folder can't.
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
    /// The packed output and the report's reason, when no job, skip or failure names that output. `None`: one does, and
    /// it names one source only.
    pub unnamed: Option<(PathBuf, String)>,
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
/// names gets none.
pub(crate) fn of_recipes<'a>(
    recipes: &'a [FailedRecipe],
    jobs: impl Iterator<Item = &'a ResolvedJob>,
    skipped: &'a [SkippedFile],
    failed: &'a [FailedFile],
    cancelled: &'a [PathBuf],
) -> Vec<Unmade> {
    let mut out = vec![];
    if recipes.is_empty() {
        return out;
    }
    let mut ended: BTreeSet<&Path> = jobs
        .flat_map(files_of)
        .chain(skipped.iter().map(|s| s.path.as_path()))
        .chain(failed.iter().map(|f| f.path.as_path()))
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
            continue;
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

/// The code and text of the event that ends a job which is not `Ready`; the text of a failure is its error.
pub(crate) fn outcome(job: &ResolvedJob) -> (Option<Code>, String) {
    let list = |codes: &[Code]| {
        let ids: Vec<_> = codes.iter().map(|c| c.as_str()).collect();
        ids.join(", ")
    };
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
        JobStatus::Error { codes } => (None, format!("resolve error: {}", list(codes))),
    }
}

impl Plan {
    /// Note HF9: whether a skip or failure of `set` is in the run; one with no set is a project-wide fact.
    fn lists(&self, set: Option<&String>) -> bool {
        let only = self.request.write_only.as_ref();
        only.is_none_or(|only| set.is_none_or(|s| only.contains(s)))
    }

    /// The skips the run reports one by one. Note BC2 (review M3): an in-place re-run finds its own earlier outputs as
    /// DDS inputs; one whose manifest record still matches the file on disk is left out. The manifest is read leniently:
    /// the run reads it again and fails there if it is unreadable.
    pub(crate) fn reported_skips(&self) -> Vec<&SkippedFile> {
        let root = &self.request.output_root;
        let dds = |s: &SkippedFile| s.code == Some(Code::InDdsSkipped);
        let recorded = if self.skipped.iter().any(dds) {
            Manifest::at(root).read().unwrap_or_default()
        } else {
            Default::default()
        };
        self.skipped
            .iter()
            .filter(|s| self.lists(s.set.as_ref()))
            .filter(|s| {
                !(dds(s)
                    && output_record(&recorded, root, &s.path).is_some_and(|e| {
                        e.output_stamp.is_some() && e.output_stamp == SourceStamp::of(&s.path)
                    }))
            })
            .collect()
    }

    /// Everything this plan already knows is not made, `skips` being its [`Plan::reported_skips`]. Files cancelled while
    /// planning are not in it.
    pub(crate) fn not_made(&self, skips: &[&SkippedFile]) -> Vec<Unmade> {
        let mut out = self.unmade.clone();
        // A source of a failed recipe, or a member of a derived set, can also be the input of a job or a failure (a
        // pre-packed file with a job of its own, the first source of a refused derived output). Those say what became of
        // it, so its skip would list it twice, or list a file that is made.
        let not_converted = |s: &SkippedFile| s.code == Some(Code::DeriveNotConverted);
        let named: BTreeSet<&Path> = if skips.iter().any(|s| not_converted(s)) {
            self.scoped_jobs()
                .flat_map(files_of)
                .chain(self.failed.iter().map(|f| f.path.as_path()))
                .collect()
        } else {
            BTreeSet::new()
        };
        for s in skips {
            if not_converted(s) && named.contains(s.path.as_path()) {
                continue;
            }
            let waits = s.kind() == SkipKind::Duplicate;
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
                        &job.output,
                        Stage::Resolve,
                        &error,
                    ));
                    continue;
                }
                JobStatus::PackingInput { .. } => Why::LeftOut,
                JobStatus::Unresolved { .. } | JobStatus::Blocked { .. } => Why::NotConverted,
            };
            let (code, reason) = outcome(job);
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

    /// Adds what a run that stops before its first file leaves: each ready output, and each input cancelled while
    /// planning, once.
    pub(crate) fn add_not_run(&self, out: &mut Vec<Unmade>) {
        out.extend(
            self.ready_jobs()
                .map(|j| Unmade::not_run(&j.input, Some(&j.output), "not started")),
        );
        let cancelled: BTreeSet<&PathBuf> = self.cancelled.iter().collect();
        out.extend(
            cancelled
                .into_iter()
                .map(|p| Unmade::not_run(p, None, "cancelled")),
        );
    }

    /// The list of a plan that never reaches `run`, as a run that stops before its first file gives it.
    pub fn not_run(&self) -> Vec<Unmade> {
        let mut out = self.not_made(&self.reported_skips());
        self.add_not_run(&mut out);
        out
    }
}
