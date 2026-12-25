//! Every file the export of a settled model would write, as it is on the disk now (Note PX).
use super::super::hair_json::Files;
use super::super::json_finish::Guarded;
use super::super::review::{is_link, look_at, DiskState};
use super::super::{
    cm_json, cs_pbr_export, cs_skin_json, hair_json, history, pbr_export, xpmf_json, AppModel,
};
use super::refusals::{refusal, Foreseen};
use crate::sets_doc::SetsDoc;
use crate::worker::PlanFailure;
use engine::api::CancelToken;
use engine::command_wire::Issue;
use engine::inventory::{file_on_the_way, PlannedOutput};
use engine::outcome::FileKind;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct Inspected {
    pub outputs: Vec<PlannedOutput>,
    pub json: Vec<ObservedFile>,
    /// The files that no run of the model as it is can write, though a set in the run is to have them.
    pub refused: Vec<Issue>,
    /// Why the outputs could not be looked at, when none of them says it.
    pub failed: Option<PlanFailure>,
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
    /// What stands where the file must go, so that a write fails: a folder of its name, or a file above it.
    pub in_the_way: Option<PathBuf>,
}

/// Empty when the export stops before it may look at its folders (`check::usage`) or has no plan. `Err`: `cancel` is set,
/// which is asked before each file.
pub fn inspect(m: &AppModel, cancel: &CancelToken) -> Result<Inspected, String> {
    if m.plan_failed || super::check::usage(m).is_some() {
        return Ok(Inspected::default());
    }
    let (Some(session), Some(req)) = (&m.session, m.export_request()) else {
        return Err("no project is open".into());
    };
    let also = m.also_runs().then(|| m.also_spec());
    let (engine, cache) = (session.engine(), session.cache());
    let mut seen = Inspected::default();
    match engine::inventory::inventory(engine, cache, req, also.as_ref(), cancel) {
        Ok(outputs) => seen.outputs = outputs,
        Err(stopped) if cancel.is_cancelled() => return Err(stopped.error.to_string()),
        Err(stopped) => seen.failed = Some(stopped.error.into()),
    }
    let stopped = || {
        #[cfg(feature = "test-hooks")]
        if let Some(before) = m.before_look {
            before(m);
        }
        cancel.is_cancelled()
    };
    let done = m.sets_doc.as_ref().map(|d| json(m, d, &mut seen, &stopped));
    match done {
        Some(None) => Err("cancelled".into()),
        _ => Ok(seen),
    }
}

/// `None` when `stopped` says so.
fn json(m: &AppModel, d: &SetsDoc, seen: &mut Inspected, stopped: &dyn Fn() -> bool) -> Option<()> {
    let written = m.run_writes();
    let ready = |p: &Path| written(p) || p.is_file();
    let foreseen = Foreseen::new(m, &ready);
    let Inspected {
        json,
        refused,
        failed,
        ..
    } = seen;
    if let Some(p) = pbr_export::prepare_for(m, true) {
        refused.extend(foreseen.pgpatcher(&p));
        // Delete sections alone make no file.
        if p.entries.iter().any(|(_, _, e)| !e.section) {
            let files = vec![(None, p.path)];
            observe(
                FileKind::PgPatcher,
                &d.pgp_json_shas(),
                files,
                json,
                stopped,
            )?;
        }
        let copies = p.copies.into_iter().map(|(_, to, _, set)| (Some(set), to));
        observe(
            FileKind::Copy,
            &d.copy_shas(),
            copies.collect(),
            json,
            stopped,
        )?;
    }
    if let Some(p) = cs_pbr_export::prepare_for(m, true) {
        refused.extend(p.omissions.iter().filter_map(refusal));
        guarded(d, &p, json, stopped)?;
    }
    if let Some(p) = cm_json::prepare_for(m, true) {
        refused.extend(p.omissions.iter().filter_map(refusal));
        guarded(d, &p, json, stopped)?;
    }
    if let Some(p) = xpmf_json::prepare_for(m, true) {
        refused.extend(p.omissions.iter().filter_map(refusal));
        refused.extend(foreseen.xpmf(&p));
        guarded(d, &p, json, stopped)?;
    }
    if let Some(p) = cs_skin_json::prepare_for(m, true) {
        refused.extend(p.omissions.iter().filter_map(refusal));
        guarded(d, &p, json, stopped)?;
    }
    if let Some(p) = hair_json::prepare(m, true) {
        refused.extend(foreseen.hair(&p));
        match p.foreseen(stopped) {
            Ok(files) => observe(FileKind::Hair, &d.hair_shas(), files?, json, stopped)?,
            Err(e) => {
                failed.get_or_insert(e.into());
            }
        }
    }
    Some(())
}

fn guarded<P: Guarded>(
    d: &SetsDoc,
    p: &P,
    out: &mut Vec<ObservedFile>,
    stopped: &dyn Fn() -> bool,
) -> Option<()> {
    let recorded = d.recorded_shas(P::TABLE);
    observe(P::KIND.into(), &recorded, p.targets(), out, stopped)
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

fn observe(
    kind: FileKind,
    recorded: &BTreeMap<String, String>,
    files: Files,
    out: &mut Vec<ObservedFile>,
    stopped: &dyn Fn() -> bool,
) -> Option<()> {
    // As the finishers read them: a relative record grants nothing (FS-C38).
    let shas = history::normalized_records(recorded);
    for (set, path) in files {
        if stopped() {
            return None;
        }
        let recorded = history::record_for(&shas, &path);
        let (state, sha256) = look_at(&path, recorded, is_link(&path));
        let in_the_way = match state {
            DiskState::New | DiskState::Unreadable => in_the_way(&path),
            DiskState::Ours | DiskState::Edited | DiskState::Link => None,
        };
        out.push(ObservedFile {
            kind,
            set,
            path,
            state,
            sha256,
            in_the_way,
        });
    }
    Some(())
}
