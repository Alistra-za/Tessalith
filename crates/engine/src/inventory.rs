//! Note PX: a read-only list of every file an export would write, with what is known of each before the run.
use crate::also::{AlsoSpec, Phase};
use crate::api::{
    due_check, read_verdict, refuse_plan_only, scoped, BatchRequest, CancelToken, Engine,
    EngineError, FailedFile, Judged, OnExisting, Ownership, Plan, PreviewVerdict, SkippedFile,
    Stopped, SKIPPED_EXISTING,
};
use crate::codes::Code;
use crate::events::{new_batch_id, NullSink, Reporter, SkipKind};
use crate::manifest::{Manifest, ManifestEntry};
use crate::outcome::{ExportRow, FileKind};
use crate::policy::{JobStatus, ResolvedJob, SourceStamp};
use crate::publish::{observe, path_key, NotWrittenReason, Observation};
use crate::session::AnalysisCache;
use crate::unmade::{lost_path, told, Why};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// One output of an export. Two rows with one `output` are two owners of one path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputState {
    /// `exists`: a file there is replaced.
    WillWrite { exists: bool },
    /// Everything the run counts as up to date, an output kept for an older encode version or a lower quality target
    /// (Note JA) included.
    Current,
    /// Refused, with why: the file there is not Tessalith's or is a link, `--on-existing skip` keeps it, or the file an
    /// approval names is gone.
    Kept(String),
    /// This owner lost its path, or the one detail slot of its set (Note GW1). The others that want it, those with no row
    /// included; six faces are one owner.
    Duplicate(Vec<Owner>),
    /// The plan makes no file here. `failed`: the run counts it as failed, which holds back the JSON files that need a
    /// folder without a failure.
    NotMade {
        code: Option<Code>,
        reason: String,
        failed: bool,
    },
    /// The new bytes decide, of a file that is there and that nothing known stops or settles: a Vanilla file whose PBR
    /// file is written first, or a read-only file, which the run can keep when the bytes are equal and can't write.
    DecidedByRun(String),
    /// The look failed, or the write is known to: a manifest, a twin or a destination that can't be read.
    Failed(String),
}

impl OutputState {
    /// An intentional skip leaves the export complete, unlike an ownership refusal.
    pub fn succeeds(&self, kind: FileKind) -> bool {
        matches!(
            self,
            Self::WillWrite { .. } | Self::Current | Self::DecidedByRun(_)
        ) || ExportRow::Planned(kind, self).skipped_existing()
    }
}

/// Another owner of a path or a detail slot, named by the one that lost it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    /// As [`PlannedOutput::set`].
    pub set: String,
    #[serde(serialize_with = "crate::command_wire::unicode")]
    pub source: PathBuf,
    /// Why the run does not write it there; `None` for the one that keeps the path, whose own row has its state.
    pub not_written: Option<String>,
}

/// The files `req` would write, in order of phase and path; with `also`, those of the Also export's folders. Reads the
/// inputs, the manifests and the outputs, and writes nothing, whatever `req.dry_run` says. No events.
///
/// - A set outside the run (`write_only`, no set) has no row, and neither has one an Also folder leaves out. A file in no
///   set that can't be read has one, because the run lists its failure.
/// - A folder that can't be made, or whose manifest can't be read, has its ready outputs as `Failed`, and the folders
///   after it are missing: the run would stop there.
/// - A cache with a disk store is not used: a plan writes its analyses there.
/// - `Err`: the request is refused, a folder can't be planned, a manifest can't be read and nothing would show it, or a
///   cancel.
pub fn inventory(
    engine: &Engine,
    cache: &AnalysisCache,
    req: BatchRequest,
    also: Option<&AlsoSpec>,
    cancel: &CancelToken,
) -> Result<Inventory, Stopped> {
    collect(engine, cache, req, also, cancel, true)
}

/// Only the project's competing paths and detail slots. Do not look for a manifest
/// or any output under the temporary root used by the window's plan.
pub fn project_conflicts(
    engine: &Engine,
    cache: &AnalysisCache,
    req: BatchRequest,
    cancel: &CancelToken,
) -> Result<Inventory, Stopped> {
    collect(engine, cache, req, None, cancel, false)
}

fn collect(
    engine: &Engine,
    cache: &AnalysisCache,
    mut req: BatchRequest,
    also: Option<&AlsoSpec>,
    cancel: &CancelToken,
    compare: bool,
) -> Result<Inventory, Stopped> {
    refuse_plan_only(&req)?;
    req.dry_run = true;
    req.keep_lost = true;
    let manual = req.manual.is_some();
    let checked = engine.check(req)?;
    let target = checked.target();
    let memory = cache.disk.is_some().then(|| cache.in_memory());
    let cache = memory.as_ref().unwrap_or(cache);
    let mut list = Listing {
        pbr_writes: also.map(|_| HashSet::new()),
        ..Default::default()
    };
    let mut unread = vec![];
    let mut notices = if let Some(spec) = also {
        crate::also::list_phases(engine, cache, checked, spec, &mut list, cancel)?
    } else {
        let rep = Reporter::new(Arc::new(NullSink), new_batch_id());
        let plan = engine.plan_checked(checked, &rep, cancel, cache)?;
        if plan.request.manual.is_some() {
            unread.extend(plan.unread.iter().map(|(_, s)| s.clone()));
        }
        list.note_claims(Phase::Pbr, &plan);
        if compare {
            list.plan(engine, Phase::Pbr, &plan, cancel)?;
        } else {
            list.not_ready(Phase::Pbr, &plan);
            list.rows
                .retain(|o| matches!(o.state, OutputState::Duplicate(_)));
            for row in &mut list.rows {
                if let Ok(relative) = row.output.strip_prefix(&row.root) {
                    row.output = relative.to_owned();
                }
            }
        }
        plan.notices
    };
    if !manual {
        notices.retain(|line| line.starts_with("warning: --set "));
    }
    if cancel.is_cancelled() {
        return Err(cancelled().into());
    }
    let mut rows = list.rows;
    rows.sort_by(|a, b| {
        let key = |r: &PlannedOutput| r.phase as u8;
        (key(a), &a.output, &a.source).cmp(&(key(b), &b.output, &b.source))
    });
    Ok(Inventory {
        target,
        outputs: rows,
        unread,
        notices,
        lost_details: list.lost_details,
        unreadable: list.unreadable,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub struct Inventory {
    /// Target the checked request selected, including a manual dry run.
    pub target: crate::target_file::Chosen,
    /// A whole phase could not be compared. Its jobs carry the reason.
    pub unreadable: bool,
    pub outputs: Vec<PlannedOutput>,
    /// Manual inputs discovery could not read. The project model has its own list.
    pub unread: Vec<String>,
    /// Globs that missed every phase (Note PT), and sources omitted from a manual walk.
    pub notices: Vec<String>,
    /// The detail maps competing for one slot per set in this run, across all its folders (Note GW1).
    pub lost_details: BTreeMap<String, BTreeSet<PathBuf>>,
}

/// The rows of the phases seen so far.
#[derive(Default)]
pub(crate) struct Listing {
    unreadable: bool,
    rows: Vec<PlannedOutput>,
    /// Vanilla copies that require an append, including a refresh reported as current.
    copy_records: Vec<usize>,
    /// The outputs of the PBR folder this run writes; `None` without Also folders, which alone ask.
    pbr_writes: Option<HashSet<PathBuf>>,
    /// Who wants each path that some owner lost in the phase at hand, by `path_key`.
    claims: BTreeMap<String, Vec<Claim>>,
    /// Those who want the one detail slot of their set in that phase and get none, a list per set.
    details: Vec<Vec<Owner>>,
    lost_details: BTreeMap<String, BTreeSet<PathBuf>>,
}

/// An owner of a contested path.
struct Claim {
    owner: Owner,
    /// It lost the path, so it can be the one whose row names the others.
    lost: bool,
    /// A cube of six faces, named by the first one skipped.
    cube: bool,
}

fn duplicate(s: &SkippedFile) -> bool {
    s.code == Some(Code::InDuplicate)
}

fn failure(f: &FailedFile) -> String {
    format!("{:?}: {}", f.stage, f.error)
}

fn claimant(plan: &Plan) -> impl Fn(Option<&String>, &Path, Option<String>) -> Owner + '_ {
    let req = &plan.request;
    move |set: Option<&String>, source: &Path, own: Option<String>| {
        let only = req.write_only.as_ref();
        let not_written = match set {
            Some(s) if plan.no_set_sets.contains(s) => Some("in no set".into()),
            Some(s) if only.is_some_and(|w| !w.contains(s)) => Some("excluded".into()),
            _ => own,
        };
        Owner {
            set: set.map_or_else(String::new, |key| {
                crate::sets::set_id(&req.output_root, key)
            }),
            source: source.to_path_buf(),
            not_written,
        }
    }
}

impl Listing {
    /// Must come before the phase drops the jobs it does not run, because one of those can hold a path.
    pub(crate) fn note_claims(&mut self, phase: Phase, plan: &Plan) {
        let claim = claimant(plan);
        self.claims.clear();
        let own = |s: &SkippedFile| claim(s.set.as_ref(), &s.path, Some(s.reason.clone()));
        for s in plan.skipped.iter().filter(|s| duplicate(s)) {
            let cube = plan.lost_cubes.get(&s.path);
            let due = path_key(cube.unwrap_or(&s.output));
            let claims = self.claims.entry(due).or_default();
            if cube.is_none() || !claims.iter().any(|c| c.cube) {
                claims.push(Claim {
                    owner: own(s),
                    lost: true,
                    cube: cube.is_some(),
                });
            }
        }
        for job in &plan.jobs {
            if let Some(due) = lost_path(job) {
                let claims = self.claims.entry(path_key(&due)).or_default();
                claims.push(Claim {
                    owner: claim(Some(&job.set_key), &job.input, Some(told(job).1)),
                    lost: true,
                    cube: false,
                });
            }
        }
        if self.claims.is_empty() {
            return;
        }
        for job in &plan.jobs {
            if matches!(job.status, JobStatus::PackingInput { .. }) || lost_path(job).is_some() {
                continue;
            }
            if let Some(claims) = self.claims.get_mut(&path_key(&job.output)) {
                let own = match job.status {
                    JobStatus::Ready if phase == Phase::Cm && job.derive.is_none() => {
                        Some("the CM folder holds files of PBR sets only".into())
                    }
                    JobStatus::Ready => None,
                    _ => Some(told(job).1),
                };
                claims.push(Claim {
                    owner: claim(Some(&job.set_key), &job.input, own),
                    lost: false,
                    cube: false,
                });
            }
        }
        for f in &plan.failed {
            if let Some(claims) = self.claims.get_mut(&path_key(&f.output)) {
                claims.push(Claim {
                    owner: claim(f.set.as_ref(), &f.path, Some(failure(f))),
                    lost: false,
                    cube: false,
                });
            }
        }
    }

    /// The state of `source`, which lost `due`; `cube`: it is a face of the cube that did.
    fn lost(&self, due: &Path, source: &Path, cube: bool) -> OutputState {
        let claims = self
            .claims
            .get(&path_key(due))
            .map_or(&[][..], Vec::as_slice);
        // One source can own a path twice, so one claim alone is its own.
        let own = claims
            .iter()
            .position(|c| c.lost && c.cube == cube && (cube || c.owner.source == source));
        let others = claims.iter().enumerate().filter(|(i, _)| Some(*i) != own);
        let mut others: Vec<Owner> = others.map(|(_, c)| c.owner.clone()).collect();
        let slots = (self.details.iter()).filter(|maps| maps.iter().any(|o| o.source == source));
        for o in slots.flatten().filter(|o| o.source != source) {
            if !others.contains(o) {
                others.push(o.clone());
            }
        }
        OutputState::Duplicate(others)
    }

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
            if let Some(writes) = &mut self.pbr_writes {
                writes.insert(job.output.clone());
            }
        }
        // Asked last: what is known without a write goes first.
        let state = match state {
            OutputState::WillWrite { exists: true } => replaces(&job.output),
            state => state,
        };
        let files = (job.input.as_path(), job.output.as_path());
        self.row(phase, req, Some(&job.set_key), files, state);
        if let Some(row) = self.rows.last_mut() {
            row.copied_from = twin.map(Path::to_path_buf);
        }
    }

    /// Whether this run writes `twin`, a PBR file.
    pub(crate) fn writes(&self, twin: &Path) -> bool {
        self.pbr_writes.as_ref().is_some_and(|w| w.contains(twin))
    }

    /// Mark the next copy row before it is added. A lock error must leave the skips alone.
    pub(crate) fn copy_record(&mut self) {
        self.copy_records.push(self.rows.len());
    }

    /// The Vanilla `job`, whose PBR file `twin` this run writes and copies when it can. A missing file is written either
    /// way, as a copy or an encode, and what stops the one stops the other. `stands`: the copy's record would still fit
    /// the PBR file written again, so the run would keep the copy without opening it.
    pub(crate) fn await_twin(
        &mut self,
        req: &BatchRequest,
        job: &ResolvedJob,
        twin: &Path,
        stands: impl FnOnce() -> bool,
    ) {
        let output = &job.output;
        let can_stand = matches!(
            req.on_existing,
            OnExisting::IfChanged | OnExisting::Reencode
        ) && stands();
        let read = req.on_existing != OnExisting::Skip && !can_stand;
        let state = match (req.on_existing, destination(req, output, read)) {
            (OnExisting::Skip, _) if std::fs::metadata(output).is_ok() => {
                OutputState::Kept(SKIPPED_EXISTING.into())
            }
            (OnExisting::Overwrite, state) => state,
            (_, OutputState::WillWrite { exists: true }) => {
                let why = "its PBR file is written first, and copied when it can be";
                OutputState::DecidedByRun(why.into())
            }
            (_, state) => state,
        };
        let state = match state {
            OutputState::Failed(_) if can_stand => {
                let why =
                    "its PBR file is written first; the copy stays if that gives the old bytes";
                OutputState::DecidedByRun(why.into())
            }
            state => state,
        };
        let skipped = ExportRow::Planned(FileKind::Dds, &state).skipped_existing();
        if !skipped && !can_stand {
            self.copy_record();
        }
        self.job(Phase::Vanilla, req, job, Some(twin), state);
    }

    /// Every output of `plan`. `false`: the run would end with this folder, as in [`Listing::judge`] or because the
    /// manifest can't be read.
    pub(crate) fn plan(
        &mut self,
        engine: &Engine,
        phase: Phase,
        plan: &Plan,
        cancel: &CancelToken,
    ) -> Result<bool, EngineError> {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let manifest = Manifest::for_request(&plan.request);
        match manifest.read() {
            Ok(existing) => self.judge(engine, phase, plan, &existing, cancel),
            Err(e) => {
                let text = format!("manifest {}: {e}", manifest.path().display());
                self.unreadable(phase, plan, EngineError::Fatal(text))?;
                Ok(false)
            }
        }
    }

    /// Every output of `plan` by the records in `existing`. `false`: the folder can't be made, so the run would end with
    /// it.
    pub(crate) fn judge(
        &mut self,
        engine: &Engine,
        phase: Phase,
        plan: &Plan,
        existing: &BTreeMap<String, ManifestEntry>,
        cancel: &CancelToken,
    ) -> Result<bool, EngineError> {
        let req = &plan.request;
        let root = &req.output_root;
        if let Some(file) = file_on_the_way(root) {
            let (root, file) = (root.display(), file.display());
            let text = format!("output root {root}: {file} is not a folder");
            self.unreadable(phase, plan, EngineError::Fatal(text))?;
            return Ok(false);
        }
        let judged: Vec<Judged> = engine.judge_ready(plan, existing, cancel, |j| j)?;
        let needs_record = |j: &Judged| match j.verdict {
            PreviewVerdict::Current => due_check(req, j.record).is_some(),
            PreviewVerdict::WillWrite
            | PreviewVerdict::WillWriteIfUnchanged
            | PreviewVerdict::ChangedSinceApproved => true,
            _ => false,
        };
        let copies = std::mem::take(&mut self.copy_records);
        if !copies.is_empty() || judged.iter().any(needs_record) {
            let manifest = Manifest::for_request(req);
            if let Err(e) = manifest.check_appendable() {
                self.unreadable = true;
                let text = format!("manifest {}: {e}", manifest.path().display());
                for &index in &copies {
                    self.rows[index].state = OutputState::Failed(text.clone());
                }
                for j in &judged {
                    // A copy failure stops the phase before the encode run. Otherwise the run already
                    // reported its skips before asking for the lock.
                    let state = if !copies.is_empty() || needs_record(j) {
                        OutputState::Failed(text.clone())
                    } else {
                        ready_state(req, j)
                    };
                    self.job(phase, req, j.job, None, state);
                }
                self.not_ready(phase, plan);
                return Ok(false);
            }
        }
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

    /// The rows of a plan the run ends with before it writes a file of it. The error itself when no output shows it.
    pub(crate) fn unreadable(
        &mut self,
        phase: Phase,
        plan: &Plan,
        e: EngineError,
    ) -> Result<(), EngineError> {
        self.unreadable = true;
        for job in plan.ready_jobs() {
            let state = OutputState::Failed(e.to_string());
            self.job(phase, &plan.request, job, None, state);
        }
        let shown =
            |r: &PlannedOutput| r.phase == phase && matches!(r.state, OutputState::Failed(_));
        if !self.rows.iter().any(shown) {
            return Err(e);
        }
        self.not_ready(phase, plan);
        Ok(())
    }

    /// The outputs `plan` names and does not make.
    fn not_ready(&mut self, phase: Phase, plan: &Plan) {
        let req = &plan.request;
        // Unlike path claims, a detail slot belongs to one set. Only the members this phase still lists count.
        let claim = claimant(plan);
        let own = |s: &SkippedFile| claim(s.set.as_ref(), &s.path, Some(s.reason.clone()));
        let losers = |maps: &Vec<PathBuf>| {
            let of = |s: &&SkippedFile| {
                duplicate(s) && plan.lists(s.set.as_ref()) && maps.contains(&s.path)
            };
            let lost = plan.skipped.iter().filter(of).map(own);
            // One that can't be read wants the slot too, and the run fails it instead of skipping it.
            let failed = plan
                .failed
                .iter()
                .filter(|f| plan.lists(f.set.as_ref()) && maps.contains(&f.path));
            let failed = failed.map(|f| claim(f.set.as_ref(), &f.path, Some(failure(f))));
            lost.chain(failed).collect()
        };
        self.details = plan.lost_details.iter().map(losers).collect();
        for s in &plan.skipped {
            // The other kinds are inputs no output was due from.
            if s.kind() != SkipKind::Duplicate || !plan.lists(s.set.as_ref()) {
                continue;
            }
            let cube = plan.lost_cubes.get(&s.path).filter(|_| duplicate(s));
            let output = cube.unwrap_or(&s.output);
            let state = if duplicate(s) {
                self.lost(output, &s.path, cube.is_some())
            } else {
                let (code, reason) = (s.code, s.reason.clone());
                OutputState::NotMade {
                    code,
                    reason,
                    failed: false,
                }
            };
            self.row(phase, req, s.set.as_deref(), (&s.path, output), state);
        }
        for f in plan.failed.iter().filter(|f| plan.lists(f.set.as_ref())) {
            let state = OutputState::NotMade {
                code: None,
                reason: failure(f),
                failed: true,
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
            // The second owner of a path in the Vanilla and CM folders.
            if let Some(due) = lost_path(job) {
                let state = self.lost(&due, &job.input, false);
                self.row(phase, req, Some(&job.set_key), (&job.input, &due), state);
                continue;
            }
            let (code, reason) = told(job);
            let state = OutputState::NotMade {
                code: code.or(codes),
                reason,
                failed: matches!(job.status, JobStatus::Error { .. }),
            };
            self.job(phase, req, job, None, state);
        }
        for maps in self.details.drain(..) {
            if let [first, _, ..] = &maps[..] {
                let files = self.lost_details.entry(first.set.clone()).or_default();
                files.extend(maps.into_iter().map(|m| m.source));
            }
        }
        for u in plan.unmade.iter().filter(|u| u.why == Why::Recipe) {
            if let Some(output) = &u.output {
                let state = OutputState::NotMade {
                    code: u.code,
                    reason: u.reason.clone(),
                    failed: false,
                };
                self.row(phase, req, None, (Path::new(""), output), state);
            }
        }
    }
}

pub(crate) fn cancelled() -> EngineError {
    EngineError::Fatal("cancelled".into())
}

/// What the run makes of a ready job. A file due a write whose size and date match its record has been read by no
/// verdict, and the run keeps it when its bytes are not the recorded ones, so it is read here, unless any file there is
/// replaced. A current file the run checks in place must open.
fn ready_state(req: &BatchRequest, j: &Judged) -> OutputState {
    let output = &j.job.output;
    if j.verdict == PreviewVerdict::Current && due_check(req, j.record).is_some() {
        if let Observation::Unreadable(e) = observe(output) {
            return kept(NotWrittenReason::Unreadable(e));
        }
    }
    let state = state_of(req, output, j.verdict, j.ownership.as_ref(), None);
    // The run reads every destination it writes over, whatever the scope allows. One neither classification nor
    // `state_of` read is read here.
    let unread = j.ownership.is_none()
        && j.verdict != PreviewVerdict::WillWriteIfUnchanged
        && state == OutputState::WillWrite { exists: true };
    if !unread {
        return state;
    }
    let (stamp, seen) = (SourceStamp::of(output), observe(output));
    if let Observation::Unreadable(e) = &seen {
        return kept(NotWrittenReason::Unreadable(e.clone()));
    }
    let any = req.on_existing == OnExisting::Overwrite || scoped(req, output).foreign;
    match j.record.filter(|_| !any) {
        Some(e) => {
            let (verdict, ownership) = read_verdict(req, output, Some(e), stamp, seen.clone());
            state_of(req, output, verdict, ownership.as_ref(), Some(seen))
        }
        None => state,
    }
}

/// What the run makes of a ready output with this verdict. `seen`: what the caller read there, so that it is not read
/// again.
pub(crate) fn state_of(
    req: &BatchRequest,
    output: &Path,
    verdict: PreviewVerdict,
    ownership: Option<&Ownership>,
    seen: Option<Observation>,
) -> OutputState {
    let seen = || seen.unwrap_or_else(|| observe(output));
    match verdict {
        PreviewVerdict::Current | PreviewVerdict::Kept { .. } => OutputState::Current,
        PreviewVerdict::OnExistingSkip => OutputState::Kept(SKIPPED_EXISTING.into()),
        PreviewVerdict::ChangedSinceApproved => kept(NotWrittenReason::ChangedSinceApproved),
        PreviewVerdict::ChangedExisting => match ownership {
            Some(Ownership::NotOurs { reason, .. }) => kept(reason.clone()),
            _ => kept(NotWrittenReason::Changed),
        },
        // The run reads it, through a link too, and writes a file that is gone.
        PreviewVerdict::UnknownExisting => match seen() {
            Observation::Present { .. } => kept(NotWrittenReason::Unrecorded),
            Observation::Absent => to_write(req, output),
            Observation::Unreadable(e) => kept(NotWrittenReason::Unreadable(e)),
        },
        PreviewVerdict::WillWriteIfUnchanged => match seen() {
            Observation::Present { sha256 }
                if scoped(req, output).approved != Some(sha256.as_str()) =>
            {
                kept(NotWrittenReason::ChangedSinceApproved)
            }
            Observation::Unreadable(e) => kept(NotWrittenReason::Unreadable(e)),
            _ => to_write(req, output),
        },
        PreviewVerdict::WillWrite => to_write(req, output),
    }
}

/// A file that is there and that nothing keeps from being replaced.
pub fn replaces(output: &Path) -> OutputState {
    match std::fs::metadata(output).is_ok_and(|m| m.permissions().readonly()) {
        true => OutputState::DecidedByRun("the file is read-only".into()),
        false => OutputState::WillWrite { exists: true },
    }
}

/// A file that stays; one that could not be read is a failed look.
pub fn kept(reason: NotWrittenReason) -> OutputState {
    match reason {
        NotWrittenReason::Unreadable(_) => OutputState::Failed(reason.to_string()),
        _ => OutputState::Kept(reason.to_string()),
    }
}

/// `WillWrite`, unless what is at `output` is known to stop the write: the refusals and errors of `publish` that need no
/// claim.
pub(crate) fn to_write(req: &BatchRequest, output: &Path) -> OutputState {
    destination(req, output, false)
}

/// A waiting copy that cannot stay current is read in full even under an overwrite scope.
fn destination(req: &BatchRequest, output: &Path, read: bool) -> OutputState {
    let unreadable = |e: std::io::Error| kept(NotWrittenReason::Unreadable(e.to_string()));
    match std::fs::symlink_metadata(output) {
        Ok(m) if m.is_symlink() => kept(NotWrittenReason::Link),
        Ok(m) if m.is_dir() => OutputState::Failed("a folder has this name".into()),
        Ok(_) if read => match observe(output) {
            Observation::Unreadable(e) => kept(NotWrittenReason::Unreadable(e)),
            Observation::Present { .. } => OutputState::WillWrite { exists: true },
            Observation::Absent => OutputState::WillWrite { exists: false },
        },
        Ok(_) => match open(output) {
            Ok(_) => OutputState::WillWrite { exists: true },
            Err(e) => unreadable(e),
        },
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => unreadable(e),
        Err(_) if scoped(req, output).approved.is_some() => {
            kept(NotWrittenReason::ChangedSinceApproved)
        }
        Err(_) => match output.parent().and_then(file_on_the_way) {
            Some(file) => OutputState::Failed(format!("{} is not a folder", file.display())),
            None => OutputState::WillWrite { exists: false },
        },
    }
}

/// An open alone, seen by `publish::on_read` as a read is.
fn open(output: &Path) -> std::io::Result<std::fs::File> {
    crate::publish::reading(output);
    std::fs::File::open(output)
}

/// The nearest thing that exists at or above `folder`, when it is no folder.
pub fn file_on_the_way(folder: &Path) -> Option<&Path> {
    // Without a trailing separator, which hides a file.
    let mut above = folder.components().as_path().ancestors();
    let (path, found) = above.find_map(|p| Some((p, std::fs::metadata(p).ok()?)))?;
    (!found.is_dir()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Target;

    /// Two detail maps of one slot, and a cube of six faces beside a file with its name: a plan that is not made for the
    /// list says no more of them than their skips do.
    #[test]
    fn only_the_list_has_a_plan_keep_who_lost_what() {
        let d = tempfile::tempdir().unwrap();
        let at = |f: &str| d.path().join("in/textures").join(f);
        for folder in ["landscape", "cubemaps"] {
            std::fs::create_dir_all(at(folder)).unwrap();
        }
        let grey = |f: &str, w: u32| {
            let px = image::Rgb([128, 128, 255]);
            image::RgbImage::from_pixel(w, 16, px).save(at(f)).unwrap();
        };
        for f in ["dirt", "dirt_detail", "dirt_detailnorm"] {
            grey(&format!("landscape/{f}.png"), 16);
        }
        for f in ["posx", "negx", "posy", "negy", "posz", "negz"] {
            grey(&format!("cubemaps/chrome_e_{f}.png"), 16);
        }
        grey("cubemaps/chrome_e.png", 96);
        let input = vec![d.path().join("in")];
        let mut req = BatchRequest::new(input, d.path().join("out"), Target::Cs);
        req.recursive = true;
        let engine = Engine::new().unwrap();
        let rep = Reporter::new(Arc::new(NullSink), new_batch_id());
        let plan = engine.plan(req, &rep, &CancelToken::default()).unwrap();
        assert_eq!(plan.skipped.iter().filter(|s| duplicate(s)).count(), 9);
        assert!(plan.lost_cubes.is_empty(), "{:?}", plan.lost_cubes);
        assert!(plan.lost_details.is_empty(), "{:?}", plan.lost_details);
    }
}
