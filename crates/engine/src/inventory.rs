//! Note PX: a read-only list of every file an export would write, with what is known of each before the run.
use crate::also::{AlsoSpec, Phase};
use crate::api::{
    read_verdict, refuse_plan_only, scoped, BatchRequest, CancelToken, Engine, EngineError, Judged,
    OnExisting, Ownership, Plan, PreviewVerdict, Stopped, SKIPPED_EXISTING,
};
use crate::codes::Code;
use crate::cube::plan::face_tag;
use crate::events::{new_batch_id, NullSink, Reporter, SkipKind};
use crate::manifest::Manifest;
use crate::policy::{JobStatus, ResolvedJob, SourceStamp};
use crate::publish::{observe, path_key, NotWrittenReason, Observation};
use crate::session::AnalysisCache;
use crate::unmade::{outcome, Why};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// One output of an export. Two rows with one `output` are two owners of one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedOutput {
    /// `Pbr` for a plain export.
    pub phase: Phase,
    /// The set's id (`sets::set_id`), the same in every folder; empty where the plan names no set.
    pub set: String,
    /// The first file the output is made from; empty for a recipe that failed.
    pub source: PathBuf,
    /// The phase's output root, which holds its manifest.
    pub root: PathBuf,
    pub output: PathBuf,
    /// The file in the PBR folder this Vanilla file is a copy of, or will be when that file is written first. Never the
    /// old file a renamed output is copied from (Note RE): such an output is `WillWrite`.
    pub copied_from: Option<PathBuf>,
    pub state: OutputState,
}

/// What the run will make of an output. An encode that fails is not foreseen, for any file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputState {
    /// `exists`: a file there is replaced.
    WillWrite { exists: bool },
    /// Everything the run counts as up to date, an output kept for an older encode version or a lower quality target
    /// (Note JA) included.
    Current,
    /// Refused, with why: the file there is not Tessalith's or is a link, `--on-existing skip` keeps it, or the file an
    /// approval names is gone.
    Kept(String),
    /// Another output has this path. When both are `Duplicate`, neither is written.
    Duplicate,
    /// The plan makes no file here.
    NotMade { code: Option<Code>, reason: String },
    /// A Vanilla file that is there, and whose fate depends on the new bytes of the PBR file it is a copy of.
    DecidedByRun(String),
    /// The look failed, or the write is known to: a manifest, a twin or a destination that can't be read.
    Failed(String),
}

/// The files `req` would write, in order of phase and path; with `also`, those of the Also export's folders. Reads the
/// inputs, the manifests and the outputs, and writes nothing, whatever `req.dry_run` says. No events.
///
/// - A set outside the run (`write_only`, no set) has no row, and neither has one an Also folder leaves out.
/// - A folder whose manifest can't be read has its ready outputs as `Failed`, and the folders after it are missing: the
///   run would stop there.
/// - `Err`: the request is refused, a folder can't be planned, a manifest can't be read and nothing would show it, or a
///   cancel.
pub fn inventory(
    engine: &Engine,
    cache: &AnalysisCache,
    mut req: BatchRequest,
    also: Option<&AlsoSpec>,
    cancel: &CancelToken,
) -> Result<Vec<PlannedOutput>, Stopped> {
    refuse_plan_only(&req)?;
    req.dry_run = true;
    let checked = engine.check(req)?;
    let mut list = Listing::default();
    if let Some(spec) = also {
        crate::also::list_phases(engine, cache, checked, spec, &mut list, cancel)?;
    } else {
        let rep = Reporter::new(Arc::new(NullSink), new_batch_id());
        let plan = engine.plan_checked(checked, &rep, cancel, cache)?;
        list.plan(engine, Phase::Pbr, &plan, cancel)?;
    }
    if cancel.is_cancelled() {
        return Err(cancelled().into());
    }
    let mut rows = list.rows;
    rows.sort_by(|a, b| {
        let key = |r: &PlannedOutput| r.phase as u8;
        (key(a), &a.output, &a.source).cmp(&(key(b), &b.output, &b.source))
    });
    Ok(rows)
}

/// The rows of the phases seen so far.
#[derive(Default)]
pub(crate) struct Listing {
    rows: Vec<PlannedOutput>,
    /// The outputs of the PBR folder this run writes.
    pbr_writes: HashSet<PathBuf>,
}

impl Listing {
    fn row(
        &mut self,
        phase: Phase,
        req: &BatchRequest,
        set: Option<&str>,
        (source, output): (&Path, &Path),
        state: OutputState,
    ) {
        let root = &req.output_root;
        self.rows.push(PlannedOutput {
            phase,
            set: set.map_or_else(String::new, |key| crate::sets::set_id(root, key)),
            source: source.to_path_buf(),
            root: root.clone(),
            output: output.to_path_buf(),
            copied_from: None,
            state,
        });
    }

    /// `job`'s output, with its twin when it is an Also copy.
    pub(crate) fn job(
        &mut self,
        phase: Phase,
        req: &BatchRequest,
        job: &ResolvedJob,
        twin: Option<&Path>,
        state: OutputState,
    ) {
        if phase == Phase::Pbr && matches!(state, OutputState::WillWrite { .. }) {
            self.pbr_writes.insert(job.output.clone());
        }
        let files = (job.input.as_path(), job.output.as_path());
        self.row(phase, req, Some(&job.set_key), files, state);
        if let Some(row) = self.rows.last_mut() {
            row.copied_from = twin.map(Path::to_path_buf);
        }
    }

    /// Whether this run writes `twin`, the PBR file of the Vanilla `job`: then `job` gets its row here, because the run
    /// asks for the twin's record again once it is written.
    pub(crate) fn await_twin(
        &mut self,
        req: &BatchRequest,
        job: &ResolvedJob,
        twin: &Path,
    ) -> bool {
        let waits = self.pbr_writes.contains(twin);
        if waits {
            let why = "its PBR file is written first, and copied when it can be".to_string();
            // A missing file is written either way, as a copy or an encode, and what stops the one stops the other.
            let state = match job.output.exists() {
                true => OutputState::DecidedByRun(why),
                false => to_write(req, &job.output),
            };
            self.job(Phase::Vanilla, req, job, Some(twin), state);
        }
        waits
    }

    /// Every output of `plan`. `false`: its manifest can't be read, so the run would end with this folder.
    pub(crate) fn plan(
        &mut self,
        engine: &Engine,
        phase: Phase,
        plan: &Plan,
        cancel: &CancelToken,
    ) -> Result<bool, EngineError> {
        let req = &plan.request;
        let manifest = Manifest::at(&req.output_root);
        let existing = match manifest.read() {
            Ok(existing) => existing,
            Err(e) => {
                let text = format!("manifest {}: {e}", manifest.path().display());
                self.unreadable(phase, plan, EngineError::Fatal(text))?;
                return Ok(false);
            }
        };
        let judged = engine.judge_ready(plan, &existing, cancel)?;
        // Each look can read a whole file.
        let states: Vec<OutputState> = judged
            .par_iter()
            .map(|j| (!cancel.is_cancelled()).then(|| ready_state(req, j)))
            .collect::<Option<_>>()
            .ok_or_else(cancelled)?;
        for (j, state) in judged.iter().zip(states) {
            self.job(phase, req, j.job, None, state);
        }
        self.not_ready(phase, plan);
        Ok(true)
    }

    /// The rows of a plan whose folder has a manifest that can't be read. The error itself when no output shows it.
    pub(crate) fn unreadable(
        &mut self,
        phase: Phase,
        plan: &Plan,
        e: EngineError,
    ) -> Result<(), EngineError> {
        let before = self.rows.len();
        for job in plan.ready_jobs() {
            let state = OutputState::Failed(e.to_string());
            self.job(phase, &plan.request, job, None, state);
        }
        if self.rows.len() == before {
            return Err(e);
        }
        self.not_ready(phase, plan);
        Ok(())
    }

    /// The outputs `plan` names and does not make.
    fn not_ready(&mut self, phase: Phase, plan: &Plan) {
        let req = &plan.request;
        // As `run` filters them: an entry with no set is a fact of the whole project.
        let in_run = |set: Option<&String>| {
            let only = req.write_only.as_ref();
            only.is_none_or(|only| set.is_none_or(|s| only.contains(s)))
        };
        let duplicate = |code| code == Some(Code::InDuplicate);
        let mut lost: BTreeMap<String, u32> = BTreeMap::new();
        for s in plan.skipped.iter().filter(|s| duplicate(s.code)) {
            *lost.entry(path_key(&s.output)).or_default() += 1;
        }
        for s in &plan.skipped {
            // The other kinds are inputs no output was due from.
            if s.kind() != SkipKind::Duplicate || !in_run(s.set.as_ref()) {
                continue;
            }
            let (state, cube) = if duplicate(s.code) {
                (OutputState::Duplicate, cube_path(&s.output, &lost))
            } else {
                let (code, reason) = (s.code, s.reason.clone());
                (OutputState::NotMade { code, reason }, None)
            };
            let output = cube.as_deref().unwrap_or(&s.output);
            self.row(phase, req, s.set.as_deref(), (&s.path, output), state);
        }
        for f in plan.failed.iter().filter(|f| in_run(f.set.as_ref())) {
            let state = OutputState::NotMade {
                code: None,
                reason: format!("{:?}: {}", f.stage, f.error),
            };
            let files = (f.path.as_path(), f.output.as_path());
            self.row(phase, req, f.set.as_deref(), files, state);
        }
        for job in plan.scoped_jobs() {
            let codes = match &job.status {
                JobStatus::Ready | JobStatus::PackingInput { .. } => continue,
                JobStatus::Error { codes } => codes.first().copied(),
                JobStatus::Unresolved { .. } | JobStatus::Blocked { .. } => None,
            };
            // The second owner of a path in the Vanilla and CM folders: its job has a path of its own, and the warning
            // the one it wanted.
            let conflict = job.warnings.iter().find_map(|w| {
                let due = w.data.get("output").and_then(|o| o.as_str());
                due.filter(|_| w.code == Code::DerivePathConflict)
            });
            if let Some(due) = conflict {
                let due: PathBuf = Path::new(due).components().collect();
                let files = (job.input.as_path(), due.as_path());
                self.row(
                    phase,
                    req,
                    Some(&job.set_key),
                    files,
                    OutputState::Duplicate,
                );
                continue;
            }
            let (code, reason) = outcome(job);
            let state = OutputState::NotMade {
                code: code.or(codes),
                reason,
            };
            self.job(phase, req, job, None, state);
        }
        for u in plan.unmade.iter().filter(|u| u.why == Why::Recipe) {
            if let Some(output) = &u.output {
                let state = OutputState::NotMade {
                    code: u.code,
                    reason: u.reason.clone(),
                };
                self.row(phase, req, None, (Path::new(""), output), state);
            }
        }
    }
}

/// Six faces make one cube, but a clash over the cube's path skips each face under a name of its own. The path both
/// wanted, when `output` is such a face: the name without its face tag, which another skip in `lost` has.
fn cube_path(output: &Path, lost: &BTreeMap<String, u32>) -> Option<PathBuf> {
    let (base, _) = face_tag(output.file_stem()?.to_str()?)?;
    if lost.get(&path_key(output)) != Some(&1) {
        return None;
    }
    let cube = output.with_file_name(format!("{base}.dds"));
    lost.contains_key(&path_key(&cube)).then_some(cube)
}

fn cancelled() -> EngineError {
    EngineError::Fatal("cancelled".into())
}

/// What the run makes of a ready job. A file due a write whose size and date match its record has been read by no
/// verdict, and the run keeps it when its bytes are not the recorded ones, so it is read here, unless any file there is
/// replaced.
fn ready_state(req: &BatchRequest, j: &Judged) -> OutputState {
    let output = &j.job.output;
    let state = state_of(req, output, j.verdict, j.ownership.as_ref());
    let any = req.on_existing == OnExisting::Overwrite || scoped(req, output).foreign;
    let unread = j.ownership.is_none() && state == OutputState::WillWrite { exists: true };
    match j.record {
        Some(e) if unread && !any => {
            let (stamp, seen) = (SourceStamp::of(output), observe(output));
            let (verdict, ownership) = read_verdict(req, output, Some(e), stamp, seen);
            state_of(req, output, verdict, ownership.as_ref())
        }
        _ => state,
    }
}

/// What the run makes of a ready output with this verdict.
pub(crate) fn state_of(
    req: &BatchRequest,
    output: &Path,
    verdict: PreviewVerdict,
    ownership: Option<&Ownership>,
) -> OutputState {
    match verdict {
        PreviewVerdict::Current | PreviewVerdict::Kept { .. } => OutputState::Current,
        PreviewVerdict::OnExistingSkip => OutputState::Kept(SKIPPED_EXISTING.into()),
        PreviewVerdict::ChangedSinceApproved => kept(NotWrittenReason::ChangedSinceApproved),
        PreviewVerdict::ChangedExisting => match ownership {
            Some(Ownership::NotOurs { reason, .. }) => kept(reason.clone()),
            _ => kept(NotWrittenReason::Changed),
        },
        // The run looks again, and writes a file that is gone.
        PreviewVerdict::UnknownExisting => match to_write(req, output) {
            OutputState::WillWrite { exists: true } => kept(NotWrittenReason::Unrecorded),
            state => state,
        },
        PreviewVerdict::WillWriteIfUnchanged => match observe(output) {
            Observation::Present { sha256 }
                if scoped(req, output).approved != Some(sha256.as_str()) =>
            {
                kept(NotWrittenReason::ChangedSinceApproved)
            }
            _ => to_write(req, output),
        },
        PreviewVerdict::WillWrite => to_write(req, output),
    }
}

/// A file that stays; one that could not be read is a failed look.
fn kept(reason: NotWrittenReason) -> OutputState {
    match reason {
        NotWrittenReason::Unreadable(_) => OutputState::Failed(reason.to_string()),
        _ => OutputState::Kept(reason.to_string()),
    }
}

/// `WillWrite`, unless what is at `output` is known to stop the write: the refusals and errors of `publish` that need no
/// claim.
pub(crate) fn to_write(req: &BatchRequest, output: &Path) -> OutputState {
    let unreadable = |e: std::io::Error| kept(NotWrittenReason::Unreadable(e.to_string()));
    match std::fs::symlink_metadata(output) {
        Ok(m) if m.is_symlink() => kept(NotWrittenReason::Link),
        Ok(m) if m.is_dir() => OutputState::Failed("a folder has this name".into()),
        Ok(_) => match std::fs::File::open(output) {
            Ok(_) => OutputState::WillWrite { exists: true },
            Err(e) => unreadable(e),
        },
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => unreadable(e),
        Err(_) if scoped(req, output).approved.is_some() => {
            kept(NotWrittenReason::ChangedSinceApproved)
        }
        Err(_) => match file_on_the_way(output) {
            Some(file) => OutputState::Failed(format!("{} is not a folder", file.display())),
            None => OutputState::WillWrite { exists: false },
        },
    }
}

/// The nearest thing that exists above `output`, when it is no folder.
fn file_on_the_way(output: &Path) -> Option<&Path> {
    let mut above = output.ancestors().skip(1);
    let (path, found) = above.find_map(|p| Some((p, std::fs::metadata(p).ok()?)))?;
    (!found.is_dir()).then_some(path)
}
