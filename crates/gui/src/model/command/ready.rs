//! What the next export will make of each file (Note PX): the look of `inspect`, read by the finishers' own rules. It writes
//! nothing, and reads only the textures that a copy or a JSON text is made from.
use super::super::export::{Row, RowState};
use super::super::json_finish::{approved_for, phase_gate, Approvals, Due, Guarded};
use super::super::review::DiskState;
use super::super::{
    cm_json, cs_pbr_export, cs_skin_json, hair_json, pbr_export, xpmf_json, AppModel,
};
use super::inventory::{Inspected, ObservedFile};
use super::run::approvals;
use crate::pgp::writer::entry_node;
use engine::also::Phase;
use engine::command_wire::{EntryPreview, PlannedFile};
use engine::events::SkipKind;
use engine::inventory::{kept, replaces, OutputState, PlannedOutput};
use engine::manifest::output_key;
use engine::outcome::FileKind;
use engine::publish::{judge, path_key, sha256_hex, Claim, NotWrittenReason};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// What the run puts in a file of the finishers, as far as it is known.
enum Content {
    Known(Due),
    /// A copy of bytes with this hash.
    Copy(String),
    /// New bytes: a file that isn't there yet is made, and one that is there is replaced only when they differ from its own.
    New(String),
    /// The run decides, for this reason, whether the file is written.
    Run(String),
}

/// Only `iter` gives them out, so that the tests count each row a search goes past.
#[derive(Default)]
struct Rows(Vec<Row>);

impl Rows {
    fn iter(&self) -> impl Iterator<Item = &Row> {
        self.0.iter().inspect(|_| pbr_export::key_look())
    }
}

/// The run as `seen` foretells it, for the finishers' rules.
struct Foretold<'a> {
    outputs: HashMap<String, &'a OutputState>,
    /// The rows the run will have for the outputs of its first folder.
    rows: Rows,
    /// Each folder with files, and whether one of them counts as failed: surely, and at worst.
    failed: Vec<(Phase, bool, bool)>,
    also: bool,
}

/// One row per output, JSON file and copy of the next export, and what becomes of each set's entry in the PGPatcher JSON.
/// Status lists the inspected outputs even with blocks. A file the finishers were to
/// look at only, and are not to write, has no row. The entries are those the JSON gets, in its order, then the sets without
/// one; an entry with a `why` too is one the run decides about. Delete sections belong to no set and are not there. `None`
/// when `stopped` says so, which is asked before each writer's preparation and each texture that is read.
pub fn plan(
    m: &AppModel,
    seen: &Inspected,
    stopped: &dyn Fn() -> bool,
) -> Option<(Vec<PlannedFile>, Vec<EntryPreview>)> {
    let named = |p: &PathBuf| (!p.as_os_str().is_empty()).then(|| p.clone());
    let output = |o: &PlannedOutput| PlannedFile {
        kind: FileKind::Dds,
        phase: o.phase,
        set: (!o.set.is_empty()).then(|| o.set.clone()),
        source: named(&o.source),
        root: o.root.clone(),
        output: o.output.clone(),
        state: o.state.clone(),
    };
    let mut out: Vec<PlannedFile> = seen.outputs.iter().map(output).collect();
    let (mut contents, mut entries) = contents(m, seen, &Foretold::new(m, seen), stopped)?;
    if m.export_scope().is_some() {
        entries.retain(|e| m.in_run_id(&e.set));
    }
    let approved = approved_files(m, seen);
    let vanilla = m.also_runs().then(|| m.also_folders()[1].clone());
    let root = m.output_root();
    out.extend(seen.json.iter().filter_map(|f| {
        let (source, content) = contents.remove(&(f.kind, f.path.clone()))?;
        let state = state(f, content, &approved)?;
        let vanilla = vanilla.as_ref().filter(|v| f.path.starts_with(v));
        Some(PlannedFile {
            kind: f.kind,
            phase: vanilla.map_or(Phase::Pbr, |_| Phase::Vanilla),
            set: f.set.clone(),
            source,
            root: vanilla.unwrap_or(&root).clone(),
            output: f.path.clone(),
            state,
        })
    }));
    Some((out, entries))
}

fn approved_files(m: &AppModel, seen: &Inspected) -> Approvals {
    let foreign = m.export_mode.as_ref().is_some_and(|mode| mode.foreign);
    match foreign {
        true => approvals(seen),
        false => Approvals::new(),
    }
}

/// A finish that needs a record at a path the project cannot record (Note TS4).
/// Unknown bytes can still mean a certain record: both replacing our file and finding it current record its hash.
pub(super) fn unrecordable<'a>(
    m: &AppModel,
    seen: &'a Inspected,
    blocked: impl Fn(&Path) -> bool,
) -> Option<&'a Path> {
    let run = Foretold::new(m, seen);
    let (mut files, _) = contents(m, seen, &run, &|| m.command_cancelled())?;
    let approved = approved_files(m, seen);
    let uncertain: std::collections::HashSet<_> = seen
        .outputs
        .iter()
        .filter(|o| matches!(o.state, OutputState::DecidedByRun(_)))
        .map(|o| o.set.as_str())
        .collect();
    let mut hair = None;
    seen.json.iter().filter(|f| blocked(&f.path)).find_map(|f| {
        let (_, content) = files.remove(&(f.kind, f.path.clone()))?;
        let settled = || {
            f.set
                .as_deref()
                .map_or(uncertain.is_empty(), |set| !uncertain.contains(set))
        };
        let bytes_only = match content {
            Content::New(_) => true,
            Content::Run(_) if f.kind == FileKind::CsSkin => settled(),
            // A manifest-only normal may require no correction. Only count JSON the hair writer expects.
            Content::Run(_) if f.kind == FileKind::Hair && settled() => hair
                .get_or_insert_with(|| {
                    hair_json::prepare(m, true)
                        .map(|p| {
                            p.rows_due()
                                .map(Path::to_owned)
                                .collect::<std::collections::HashSet<_>>()
                        })
                        .unwrap_or_default()
                })
                .contains(&f.path),
            _ => false,
        };
        let records = match state(f, content, &approved)? {
            OutputState::WillWrite { .. } | OutputState::Current => true,
            OutputState::DecidedByRun(_) if bytes_only => match f.state {
                DiskState::New | DiskState::Ours => true,
                DiskState::Edited => approved_for(&approved, &f.path).is_some(),
                _ => false,
            },
            _ => false,
        };
        records.then_some(f.path.as_path())
    })
}

fn without(set: &str, why: &str, failed: bool) -> EntryPreview {
    EntryPreview {
        set: set.to_string(),
        entry: None,
        why: Some(why.to_string()),
        failed,
    }
}

impl<'a> Foretold<'a> {
    fn new(m: &AppModel, seen: &'a Inspected) -> Self {
        let mut run = Foretold {
            outputs: HashMap::new(),
            rows: Rows::default(),
            failed: vec![(Phase::Pbr, false, false)],
            also: m.also_runs(),
        };
        // The path of a duplicate is another owner's, which is a block (`check::shared_paths`) unless that one is outside
        // the run.
        let own = |o: &&PlannedOutput| !matches!(o.state, OutputState::Duplicate(_));
        for o in seen.outputs.iter().filter(own) {
            run.outputs.insert(path_key(&o.output), &o.state);
            let fails = matches!(&o.state, OutputState::NotMade { failed: true, .. });
            let can_fail = fails || matches!(&o.state, OutputState::DecidedByRun(_));
            match run.failed.iter_mut().find(|(phase, ..)| *phase == o.phase) {
                Some((_, surely, at_worst)) => {
                    *surely |= fails;
                    *at_worst |= can_fail;
                }
                None => run.failed.push((o.phase, fails, can_fail)),
            }
            if o.phase == Phase::Pbr {
                run.rows.0.push(Row {
                    also: false,
                    job_key: output_key(&o.root, &o.output),
                    path: String::new(),
                    state: row_state(&o.state),
                    warnings: vec![],
                });
            }
        }
        run
    }

    fn output(&self, p: &Path) -> Option<&'a OutputState> {
        self.outputs.get(&path_key(p)).copied()
    }

    /// The run writes new bytes there, or may.
    fn changes(&self, p: &Path) -> bool {
        use OutputState::{DecidedByRun, WillWrite};
        matches!(self.output(p), Some(WillWrite { .. } | DecidedByRun(_)))
    }

    /// On the disk once the run has ended well.
    fn exists(&self, p: &Path) -> bool {
        self.changes(p) || p.is_file()
    }

    /// The first of `files` that is for the run to decide, with why.
    fn decided<'f>(&self, files: impl IntoIterator<Item = &'f Path>) -> Option<String> {
        files.into_iter().find_map(|p| match self.output(p) {
            Some(OutputState::DecidedByRun(why)) => Some(format!("{}: {why}", name(p))),
            _ => None,
        })
    }

    /// What the finisher of kind `P` makes of its files at all: `Err` when a failed texture holds them back, or can.
    fn gate<P: Guarded>(&self) -> Result<(), Content> {
        let ask = |at_worst: bool| {
            let phases = self.failed.iter();
            let phases =
                phases.map(|(p, surely, worst)| (*p, if at_worst { *worst } else { *surely }));
            let phases: Vec<_> = phases.collect();
            // `failed` starts with the first folder, the only one of a plain export.
            let (also, plain) = (if self.also { &phases[..] } else { &[] }, phases[0].1);
            phase_gate(P::GATE, also, plain)
        };
        if let Err((_, why)) = ask(false) {
            return Err(Content::Known(Due::Not(why)));
        }
        ask(true).map_err(|_| {
            const WHY: &str = "it is written only when no texture fails, and the run decides that";
            Content::Run(WHY.into())
        })
    }
}

/// The row `ExportModel::on_event` makes of what the engine says of such an output. `Kept` is a skip there: the file isn't
/// this export's, so no JSON may count on it.
fn row_state(state: &OutputState) -> RowState {
    match state {
        OutputState::WillWrite { .. } | OutputState::DecidedByRun(_) => {
            RowState::Done { passed: true }
        }
        OutputState::Current => RowState::UpToDate,
        OutputState::Kept(why)
            if engine::outcome::ExportRow::Planned(FileKind::Dds, state).skipped_existing() =>
        {
            RowState::Skipped(SkipKind::OnExistingSkip, why.clone())
        }
        OutputState::Kept(why) => RowState::Skipped(SkipKind::UnknownExisting, why.clone()),
        OutputState::NotMade {
            failed: false,
            reason,
            ..
        } => RowState::Skipped(SkipKind::Unresolved, reason.clone()),
        OutputState::NotMade { reason: why, .. } | OutputState::Failed(why) => {
            RowState::Failed(why.clone())
        }
        OutputState::Duplicate(_) => RowState::Skipped(SkipKind::Duplicate, "duplicate".into()),
    }
}

fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// What the run makes of `f`, in the order of `engine::publish` and by its own judgement of a file that is there; `None` for
/// one it is not to write.
fn state(f: &ObservedFile, content: Content, approved: &Approvals) -> Option<OutputState> {
    match content {
        Content::Known(Due::Nothing) => return None,
        Content::Known(Due::Not(reason)) => {
            return Some(OutputState::NotMade {
                code: None,
                reason,
                failed: true,
            })
        }
        Content::Known(Due::Unread(why)) => return Some(OutputState::Failed(why)),
        _ => {}
    }
    if let Some(at) = &f.in_the_way {
        return Some(OutputState::Failed(format!("{} is there", at.display())));
    }
    if let Some(why) = &f.error {
        let why = NotWrittenReason::Unreadable(why.clone());
        return Some(OutputState::Failed(why.to_string()));
    }
    if f.state == DiskState::Link {
        return Some(kept(NotWrittenReason::Link));
    }
    let sha = match content {
        Content::Known(Due::Text(text)) => Some(sha256_hex(text.as_bytes())),
        Content::Copy(sha) => Some(sha),
        Content::New(why) if f.state != DiskState::New => {
            return Some(OutputState::DecidedByRun(why))
        }
        Content::Run(why) => return Some(OutputState::DecidedByRun(why)),
        _ => None,
    };
    let Some(disk) = &f.sha256 else {
        return Some(OutputState::WillWrite { exists: false });
    };
    if sha.as_ref() == Some(disk) {
        return Some(OutputState::Current);
    }
    let claim = Claim {
        recorded_sha256: f.recorded.as_deref(),
        approved_sha256: approved_for(approved, &f.path),
        ..Claim::default()
    };
    Some(match judge(&f.path, disk, &claim) {
        Ok(_) => replaces(&f.path),
        Err(why) => kept(why),
    })
}

/// Each file of the finishers, with the texture a copy is made of.
type Contents = HashMap<(FileKind, PathBuf), (Option<PathBuf>, Content)>;

fn contents(
    m: &AppModel,
    seen: &Inspected,
    run: &Foretold,
    stopped: &dyn Fn() -> bool,
) -> Option<(Contents, Vec<EntryPreview>)> {
    let go_on = || (!stopped()).then_some(());
    let (mut out, mut entries) = (Contents::new(), vec![]);
    let exists = |p: &Path| run.exists(p);
    let changes = |p: &Path| run.changes(p);
    go_on()?;
    if let Some(p) = pbr_export::prepare_for(m, true) {
        let ran = pbr_export::Ran::new(run.rows.iter());
        if !p.copies.is_empty() {
            let recorded: BTreeMap<_, _> =
                seen.json.iter().map(|f| (&f.path, &f.recorded)).collect();
            let sources = m.dds_sources();
            for (src, dst, owner_key, _) in &p.copies {
                go_on()?;
                let ours =
                    |sha: &str| (recorded.get(dst)).is_some_and(|r| r.as_deref() == Some(sha));
                let content = if let Some(why) = sources.refuses(dst, ours) {
                    Content::Known(Due::Not(why))
                } else if let Some(why) = run.decided([src.as_path()]) {
                    Content::Run(why)
                } else if let Err(why) = pbr_export::copy_ok(&p, &ran, owner_key, src, &exists) {
                    Content::Known(Due::Not(why))
                } else if changes(src) {
                    Content::New(format!("{} is written first, then copied", name(src)))
                } else {
                    go_on()?;
                    match std::fs::read(src) {
                        Ok(bytes) => Content::Copy(sha256_hex(&bytes)),
                        Err(e) => Content::Known(Due::Not(format!("{e}; not exported?"))),
                    }
                };
                out.insert((FileKind::Copy, dst.clone()), (Some(src.clone()), content));
            }
        }
        let mut files = p
            .entries
            .iter()
            .flat_map(|(_, d, _)| pbr_export::files_of(d));
        let decided = files.find_map(|f| run.decided([f]));
        let ok = pbr_export::entries_ok(&p, &ran, &exists);
        let mut omitted = vec![];
        let text = pbr_export::json_text(&p, &ok, &mut vec![], Some(&mut omitted));
        let written = p.entries.iter().zip(&ok).filter(|(_, ok)| ok.is_ok());
        let written = written.filter(|((_, _, e), _)| !e.section);
        entries.extend(written.map(|((set, deps, e), _)| EntryPreview {
            set: set.clone(),
            entry: Some(entry_node(e).to_value()),
            why: run.decided(pbr_export::files_of(deps)),
            failed: false,
        }));
        entries.extend(omitted.iter().map(|o| without(&o.set, &o.why, o.failure)));
        entries.extend(p.held.iter().map(|(set, why)| without(set, why, false)));
        let content = match (text, decided) {
            (Ok(_), Some(why)) => Content::Run(why),
            (Ok((text, _)), None) => Content::Known(Due::Text(text)),
            (Err(Some(why)), _) => Content::Known(Due::Not(why)),
            (Err(None), _) => Content::Known(Due::Nothing),
        };
        out.insert((FileKind::PgPatcher, p.path), (None, content));
    }
    let mut put = |kind, path: PathBuf, content| {
        out.insert((kind, path), (None, content));
    };
    go_on()?;
    if let Some(p) = cs_pbr_export::prepare_for(m, true) {
        for (rel, text) in &p.files {
            let text = Due::Text(text.clone());
            put(FileKind::CsPbr, p.root.join(rel), Content::Known(text));
        }
        let left_out = p.omissions.iter();
        let left_out = left_out.filter(|o| o.kind == FileKind::PgPatcher);
        entries.extend(left_out.map(|o| without(&o.set, &o.why, o.failure)));
    }
    go_on()?;
    if let Some(p) = cm_json::prepare_for(m, true) {
        for (rel, text) in &p.files {
            let path = p.root.join(rel);
            let dds = cm_json::json_dds(&path);
            let content = match (run.gate::<cm_json::PendingCm>(), run.decided([&*dds])) {
                (Err(held), _) => held,
                (Ok(()), Some(why)) => Content::Run(why),
                (Ok(()), None) => Content::Known(match cm_json::not_exported(&dds, &exists) {
                    Some(why) => Due::Not(why),
                    None => Due::Text(text.clone()),
                }),
            };
            put(FileKind::ComplexMaterial, path, content);
        }
    }
    go_on()?;
    if let Some(p) = xpmf_json::prepare_for(m, true) {
        for f in p.folders() {
            for (rel, text) in &f.files {
                let textures = f.own_textures.get(rel).into_iter().flatten();
                let textures: Vec<PathBuf> = textures.map(|t| f.root.join(t)).collect();
                let decided = run.decided(textures.iter().map(PathBuf::as_path));
                let content = match (run.gate::<xpmf_json::PendingXpmf>(), decided) {
                    (Err(held), _) => held,
                    (Ok(()), Some(why)) => Content::Run(why),
                    (Ok(()), None) => {
                        Content::Known(match xpmf_json::not_exported(f, rel, &exists, &changes) {
                            Some(why) => Due::Not(why),
                            None => Due::Text(text.clone()),
                        })
                    }
                };
                put(FileKind::Xpmf, f.root.join(rel), content);
            }
        }
    }
    let by_run = |due: Option<Due>| match due {
        Some(due) => Content::Known(due),
        None => Content::Run("its text is made from a texture this run writes".into()),
    };
    go_on()?;
    if let Some(p) = cs_skin_json::prepare_for(m, true) {
        for (path, due) in p.dues(&changes, stopped)? {
            put(FileKind::CsSkin, path, by_run(due));
        }
    }
    go_on()?;
    if let (Some(p), Some(d)) = (hair_json::prepare(m, true), &m.sets_doc) {
        for (path, due) in p.dues(&seen.hair_records, &d.hair_shas(), &changes, stopped)? {
            put(FileKind::Hair, path, by_run(due));
        }
    }
    Some((out, entries))
}
