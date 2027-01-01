//! Every file the export of a settled model would write, as it is on the disk now (Note PX).
use super::super::hair_json::Files;
use super::super::json_finish::Guarded;
use super::super::review::{is_link, look_at, DiskState};
use super::super::{
    cm_json, cs_pbr_export, cs_skin_json, hair_json, history, pbr_export, xpmf_json, AppModel,
};
use super::check::{may_write, stops_for, target};
use super::refusals::{refusal, Foreseen};
use crate::sets_doc::SetsDoc;
use crate::worker::PlanFailure;
use engine::api::CancelToken;
use engine::command_wire::Issue;
use engine::inventory::{file_on_the_way, OutputState, PlannedOutput};
use engine::manifest::ManifestEntry;
use engine::outcome::FileKind;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct Inspected {
    /// The folder of a file may not be written to (exit 2). Then nothing else is listed.
    pub usage: Option<String>,
    pub notices: Vec<String>,
    pub outputs: Vec<PlannedOutput>,
    pub lost_details: BTreeMap<String, BTreeSet<PathBuf>>,
    pub json: Vec<ObservedFile>,
    /// The files that no run of the model as it is can write, though a set in the run is to have them.
    pub refused: Vec<Issue>,
    /// Why the outputs could not be looked at, when none of them says it.
    pub failed: Option<PlanFailure>,
    /// A folder could not be compared and its outputs carry the reason.
    pub unreadable: bool,
    /// The records the hair JSON in `json` were found by. The plan asks them again, since a second read can fail.
    pub hair_records: BTreeMap<String, ManifestEntry>,
}

/// A JSON file or a borrowed copy, which the export's finishers write after the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedFile {
    pub kind: FileKind,
    /// `None` for the PGPatcher JSON, and for a file whose set isn't known.
    pub set: Option<String>,
    pub path: PathBuf,
    pub state: DiskState,
    /// Of the bytes `state` was judged by; `None` when there were none to read.
    pub sha256: Option<String>,
    /// Why there were none, when the file can't be read.
    pub error: Option<String>,
    /// The hash of what Tessalith last wrote there.
    pub recorded: Option<String>,
    /// What stands where the file must go, so that a write fails: a folder of its name, or a file above it.
    pub in_the_way: Option<PathBuf>,
}

/// Why the look at the files ends early.
enum Halt {
    Cancelled,
    Usage(String),
}

/// Asked before each further look at the files.
pub(super) fn stopped(_m: &AppModel, cancel: &CancelToken) -> bool {
    #[cfg(feature = "test-hooks")]
    if let Some(before) = _m.before_look {
        before(_m);
    }
    cancel.is_cancelled()
}

/// Empty when the export stops before it may look at its folders (`check::usage`) or has no plan. `Err`: `cancel` is set,
/// which is asked before each preparation and each file, and once more behind the last one.
pub fn inspect(m: &AppModel, cancel: &CancelToken) -> Result<Inspected, String> {
    inspect_for(m, cancel, true)
}

pub(super) fn inspect_for(
    m: &AppModel,
    cancel: &CancelToken,
    destination: bool,
) -> Result<Inspected, String> {
    if m.plan_failed || super::check::usage_for(m, destination).is_some() {
        return Ok(Inspected::default());
    }
    let (Some(session), Some(req)) = (&m.session, m.export_request()) else {
        return Err("no project is open".into());
    };
    let (engine, cache) = (session.engine(), session.cache());
    let mut seen = Inspected::default();
    let list = if destination {
        let also = m.also_runs().then(|| m.also_spec());
        engine::inventory::inventory(engine, cache, req, also.as_ref(), cancel)
    } else {
        engine::inventory::project_conflicts(engine, cache, req, cancel)
    };
    match list {
        Ok(list) => {
            seen.unreadable = list.unreadable;
            seen.notices = list.notices;
            seen.outputs = list.outputs;
            seen.lost_details = list.lost_details;
        }
        Err(stopped) if cancel.is_cancelled() => return Err(stopped.error.to_string()),
        Err(stopped) if stopped.error.exit_code() == 2 => {
            // Inventory planned again. A settings error stops the command before any file checks.
            seen.usage = Some(stopped.error.to_string());
            return Ok(seen);
        }
        Err(stopped) => seen.failed = Some(stopped.error.into()),
    }
    if !destination {
        return Ok(seen);
    }
    let stopped = || stopped(m, cancel);
    let done = match &m.sets_doc {
        Some(d) => json(m, d, &mut seen, &stopped),
        None => Ok(()),
    };
    match done {
        Err(Halt::Usage(why)) => Ok(Inspected {
            usage: Some(why),
            ..Inspected::default()
        }),
        Ok(()) if !stopped() => Ok(seen),
        _ => Err("cancelled".into()),
    }
}

fn json(
    m: &AppModel,
    d: &SetsDoc,
    seen: &mut Inspected,
    stopped: &dyn Fn() -> bool,
) -> Result<(), Halt> {
    let Inspected {
        outputs,
        json,
        refused,
        failed,
        hair_records,
        ..
    } = seen;
    // The rows end behind a folder that failed, which is a block of its own.
    let whole =
        failed.is_none() && !(outputs.iter()).any(|o| matches!(o.state, OutputState::Failed(_)));
    let written = m.run_writes(whole.then_some(outputs));
    let ready = |p: &Path| written(p) || p.is_file();
    let foreseen = Foreseen::new(m, &ready);
    let mut look = Look {
        stopped,
        target: target(m).map_err(|why| Halt::Usage(stops_for(why)))?,
        outside: HashSet::new(),
        json,
    };
    use OutputState::{Duplicate, NotMade};
    for o in (outputs.iter()).filter(|o| !matches!(o.state, NotMade { .. } | Duplicate(_))) {
        look.go_on()?;
        look.parent(&o.output)
            .map_err(|why| Halt::Usage(stops_for(why)))?;
    }
    look.go_on()?;
    if let Some(p) = pbr_export::prepare_for(m, true) {
        refused.extend(foreseen.pgpatcher(&p));
        if pgp_due(&p) {
            let files = vec![(None, p.path)];
            look.files(FileKind::PgPatcher, &d.pgp_json_shas(), files)?;
        }
        let dsts = p.copies.iter().map(|(_, to, ..)| to.as_path());
        let recorded = m.copy_records(d.copy_shas(), dsts);
        let copies = p.copies.into_iter().map(|(_, to, _, set)| (Some(set), to));
        look.files(FileKind::Copy, &recorded, copies.collect())?;
    }
    look.go_on()?;
    if let Some(p) = cs_pbr_export::prepare_for(m, true) {
        refused.extend(p.omissions.iter().filter_map(refusal));
        look.guarded(d, &p)?;
    }
    look.go_on()?;
    if let Some(p) = cm_json::prepare_for(m, true) {
        refused.extend(p.omissions.iter().filter_map(refusal));
        look.guarded(d, &p)?;
    }
    look.go_on()?;
    if let Some(p) = xpmf_json::prepare_for(m, true) {
        refused.extend(p.omissions.iter().filter_map(refusal));
        refused.extend(foreseen.xpmf(&p));
        look.guarded(d, &p)?;
    }
    look.go_on()?;
    if let Some(p) = cs_skin_json::prepare_for(m, true) {
        refused.extend(p.omissions.iter().filter_map(refusal));
        look.guarded(d, &p)?;
    }
    look.go_on()?;
    if let Some(mut p) = hair_json::prepare(m, true) {
        refused.extend(foreseen.hair(&p));
        look.go_on()?;
        match p.records() {
            Ok(records) => {
                let shas = history::normalized_records(&d.hair_shas());
                p.list(m, &shas, &records);
                let files = p
                    .foreseen(&records, &shas, stopped)
                    .ok_or(Halt::Cancelled)?;
                look.files(FileKind::Hair, &d.hair_shas(), files)?;
                *hair_records = records;
            }
            Err(e) => {
                failed.get_or_insert(e.into());
            }
        }
    }
    Ok(())
}

/// Whether the PGPatcher JSON of `p` can be due: delete sections alone make no file, nor does an entry of a set outside
/// the run that a broken link leaves out.
pub(super) fn pgp_due(p: &pbr_export::PendingJson) -> bool {
    p.entries.iter().any(|(id, deps, e)| {
        !e.section && !(p.outside.contains(id) && deps.iter().any(|d| d.broken.is_some()))
    })
}

/// `publish` keeps a file that can't be read and fails on this.
fn in_the_way(path: &Path) -> Option<PathBuf> {
    if path.is_dir() {
        return Some(path.to_path_buf());
    }
    path.parent()
        .and_then(file_on_the_way)
        .map(Path::to_path_buf)
}

struct Look<'a> {
    stopped: &'a dyn Fn() -> bool,
    /// The target mod as it resolves.
    target: Option<PathBuf>,
    /// The folders known to be no part of it.
    outside: HashSet<PathBuf>,
    json: &'a mut Vec<ObservedFile>,
}

impl Look<'_> {
    fn go_on(&self) -> Result<(), Halt> {
        match (self.stopped)() {
            true => Err(Halt::Cancelled),
            false => Ok(()),
        }
    }

    fn guarded<P: Guarded>(&mut self, d: &SetsDoc, p: &P) -> Result<(), Halt> {
        self.files(P::KIND.into(), &d.recorded_shas(P::TABLE), p.targets())
    }

    fn files(
        &mut self,
        kind: FileKind,
        recorded: &BTreeMap<String, String>,
        files: Files,
    ) -> Result<(), Halt> {
        // As the finishers read them: a relative record grants nothing (FS-C38).
        let shas = history::normalized_records(recorded);
        for (set, path) in files {
            self.go_on()?;
            self.parent(&path)
                .map_err(|why| Halt::Usage(stops_for(why)))?;
            let recorded = history::record_for(&shas, &path);
            let (state, read) = look_at(&path, recorded, is_link(&path));
            let (sha256, error) = read.map_or_else(|e| (None, Some(e)), |sha| (sha, None));
            let in_the_way = match state {
                DiskState::New | DiskState::Unreadable => in_the_way(&path),
                DiskState::Ours | DiskState::Edited | DiskState::Link => None,
            };
            self.json.push(ObservedFile {
                kind,
                set,
                path,
                state,
                sha256,
                error,
                recorded: recorded.map(str::to_owned),
                in_the_way,
            });
        }
        Ok(())
    }

    /// `Err`: the folder of `path` is part of the target mod, or nobody can say: a link below the export folder can lead
    /// there. A file in the folder's place is `in_the_way`'s.
    fn parent(&mut self, path: &Path) -> Result<(), String> {
        let folder = path.parent().filter(|p| !self.outside.contains(*p));
        let (Some(target), Some(folder)) = (&self.target, folder) else {
            return Ok(());
        };
        if file_on_the_way(folder).is_none() {
            may_write(target, folder)?;
        }
        self.outside.insert(folder.to_path_buf());
        Ok(())
    }
}
