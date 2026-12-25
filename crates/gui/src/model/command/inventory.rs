//! Every file the export of a settled model would write, as it is on the disk now (Note PX).
use super::super::json_finish::Guarded;
use super::super::review::{is_link, look_at, DiskState};
use super::super::{
    cm_json, cs_pbr_export, cs_skin_json, hair_json, history, pbr_export, xpmf_json, AppModel,
};
use crate::sets_doc::SetsDoc;
use engine::api::CancelToken;
use engine::inventory::PlannedOutput;
use engine::outcome::FileKind;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub struct Inspected {
    pub outputs: Vec<PlannedOutput>,
    pub json: Vec<ObservedFile>,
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
}

/// Empty when the export stops before it may look at its folders (`check::usage`) or has no plan. `Err`: the engine
/// refuses the run, or `cancel` is set.
pub fn inspect(m: &AppModel, cancel: &CancelToken) -> Result<Inspected, String> {
    if m.plan_failed || super::check::usage(m).is_some() {
        return Ok(Inspected::default());
    }
    let (Some(session), Some(req)) = (&m.session, m.export_request()) else {
        return Err("no project is open".into());
    };
    let also = m.also_runs().then(|| m.also_spec());
    let (engine, cache) = (session.engine(), session.cache());
    let outputs = engine::inventory::inventory(engine, cache, req, also.as_ref(), cancel)
        .map_err(|stopped| stopped.error.to_string())?;
    let json = m.sets_doc.as_ref().map(|d| json(m, d));
    Ok(Inspected {
        outputs,
        json: json.unwrap_or_default(),
    })
}

type Files = Vec<(Option<String>, PathBuf)>;

fn json(m: &AppModel, d: &SetsDoc) -> Vec<ObservedFile> {
    let mut out = vec![];
    if let Some(p) = pbr_export::prepare_for(m, true) {
        // Delete sections alone make no file.
        if p.entries.iter().any(|(_, _, e)| !e.section) {
            let files = vec![(None, p.path)];
            observe(FileKind::PgPatcher, &d.pgp_json_shas(), files, &mut out);
        }
        let copies = p.copies.into_iter().map(|(_, to, _, set)| (Some(set), to));
        observe(FileKind::Copy, &d.copy_shas(), copies.collect(), &mut out);
    }
    guarded(d, cs_pbr_export::prepare_for(m, true), &mut out);
    guarded(d, cm_json::prepare_for(m, true), &mut out);
    guarded(d, xpmf_json::prepare_for(m, true), &mut out);
    guarded(d, cs_skin_json::prepare_for(m, true), &mut out);
    if let Some(p) = hair_json::prepare(m, true) {
        observe(FileKind::Hair, &d.hair_shas(), p.foreseen(), &mut out);
    }
    out
}

fn guarded<P: Guarded>(d: &SetsDoc, p: Option<P>, out: &mut Vec<ObservedFile>) {
    if let Some(p) = p {
        observe(P::KIND.into(), &d.recorded_shas(P::TABLE), p.targets(), out);
    }
}

fn observe(
    kind: FileKind,
    recorded: &BTreeMap<String, String>,
    files: Files,
    out: &mut Vec<ObservedFile>,
) {
    // As the finishers read them: a relative record grants nothing (FS-C38).
    let shas = history::normalized_records(recorded);
    out.extend(files.into_iter().map(|(set, path)| {
        let recorded = history::record_for(&shas, &path);
        let (state, sha256) = look_at(&path, recorded, is_link(&path));
        ObservedFile {
            kind,
            set,
            path,
            state,
            sha256,
        }
    }));
}
