//! The five guarded JSON finishers (CS PBR, complex material, CS skin, XPMF, hair) as one (Note FW). Each kind says how it
//! reads and writes its files and which Also phase gates it; the gate, the guarded write, the hash record and the Also
//! walk's file list are here once.
use super::export::{Finishing, NotWrittenRow, RowKind};
use super::review::JsonKind;
use super::{also, AppModel};
use engine::also::Phase;
use engine::outcome::{FileKind, FileOutcome, FileState, Omission};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Note LY: an export's overwrite approvals, `publish::path_key` to the exact path approved and its disk hash.
pub type Approvals = BTreeMap<String, (PathBuf, String)>;

impl From<JsonKind> for FileKind {
    fn from(k: JsonKind) -> Self {
        match k {
            JsonKind::PgPatcher => Self::PgPatcher,
            JsonKind::CsPbr => Self::CsPbr,
            JsonKind::ComplexMaterial => Self::ComplexMaterial,
            JsonKind::Xpmf => Self::Xpmf,
            JsonKind::CsSkin => Self::CsSkin,
            JsonKind::Hair => Self::Hair,
        }
    }
}

/// The hash approved for overwriting `path`, only when the approval was made for this exact path (FS-C18). The only
/// approval of a JSON write (spec C9): Review's preview and the finishers both ask this, and it alone decides (FS-C35).
pub(super) fn approved_for<'a>(approvals: &'a Approvals, path: &Path) -> Option<&'a str> {
    if approvals.is_empty() {
        return None;
    }
    // shortcut: FS-T1 R3 - approvals for two case-distinct files on a case-sensitive folder share a key.
    approvals
        .get(&engine::publish::path_key(path))
        .filter(|(exact, _)| exact == path)
        .map(|(_, sha)| sha.as_str())
}

/// The Export details line of a JSON that was kept.
pub(super) fn kept_note(path: &Path, why: &engine::publish::NotWrittenReason) -> String {
    match why {
        engine::publish::NotWrittenReason::Unreadable(e) => {
            format!("{} kept: it could not be read ({e})", path.display())
        }
        // A file that is gone or a link was not edited by anyone.
        why @ (engine::publish::NotWrittenReason::ChangedSinceApproved
        | engine::publish::NotWrittenReason::Link) => {
            format!("{} not written ({why})", path.display())
        }
        why => format!(
            "{} kept as edited outside Tessalith ({why})",
            path.display()
        ),
    }
}

/// One guarded JSON write, for every kind (Note LY): `publish` writes `text` when the file is absent, holds these
/// bytes, hashes to the record written for this very file in `out` (spec C1, FS-C31: `history::record_for`) or to
/// `approved`, which alone decides; the record then gets the hash of `text` under the exact path (C3). A file kept
/// (not Tessalith's, changed during the export, unreadable) adds its note and a `kind` row to `refused`, and its
/// record stays. A case-only rename (O6, C14) is settled only
/// after the write: the old spelling, when it is the same regular file, gets the new name; a link or another file
/// is kept with a note (FS-C29, `history::fix_case`). Returns what became of the file.
pub(super) fn guarded_write(
    path: &Path,
    text: &str,
    kind: JsonKind,
    set: Option<&str>,
    approved: Option<&str>,
    out: &mut BTreeMap<String, String>,
    fin: &mut Finishing,
) -> FileOutcome {
    use super::history::{case_twin, fix_case, put_record, record_for};
    use engine::publish::{publish, Claim, Outcome};
    // FS-C31: only a record written for this very file is a claim.
    let last = record_for(out, path).map(str::to_owned);
    let twin = case_twin(path);
    let claim = Claim {
        recorded_sha256: last.as_deref(),
        approved_sha256: approved,
        ..Claim::default()
    };
    let outcome = |state| FileOutcome::new(kind.into(), set, path, state);
    if let Some(why) = fin.refuses(path) {
        fin.notes
            .push(format!("{} not written. {why}", path.display()));
        return outcome(FileState::Failed).because(why);
    }
    match publish(path, text.as_bytes(), &claim, None) {
        Ok(Outcome::Done {
            kind: how, sha256, ..
        }) => {
            if let Some(old) = twin {
                if let Err(e) = fix_case(&old, path) {
                    fin.notes.push(format!(
                        "{}: its old spelling was left: {e}",
                        path.display()
                    ));
                }
            }
            put_record(out, path, sha256);
            outcome(how.into())
        }
        Ok(Outcome::NotWritten(entry)) => {
            fin.notes.push(kept_note(path, &entry.reason));
            let kept = outcome(FileState::Kept).because(entry.reason.to_string());
            fin.refused.push(NotWrittenRow {
                kind: RowKind::Json { kind },
                entry,
                selected: false,
            });
            kept
        }
        Err(e) => {
            fin.notes.push(format!("JSON not written: {e}"));
            outcome(FileState::Failed).because(e.to_string())
        }
    }
}

/// Whether a preview says `publish` writes `text` at `path` (`engine::dds::may_replace`, with `ours` the ownership
/// test). FS-C99 (Note NS1): a link, live, dangling or holding equal bytes, is never written or adopted, because
/// `publish` refuses every link first; Review then lists it as a link.
pub(super) fn preview_writes(
    path: &Path,
    text: &[u8],
    link: bool,
    ours: impl FnOnce(&[u8]) -> bool,
) -> bool {
    if link {
        return false;
    }
    engine::dds::may_replace(path, text, ours).is_ok()
}

/// E7 (ruling 3c-50): what `guarded_write` does at `path`, asked of the disk now and written nowhere. `text`: the text it
/// writes, known before the run; `out` then gets the hash it records. `None`: this run decides whether the file is
/// written and with what, so nothing is recorded here. Returns whether the file is listed (`Some(marked)`) and whether
/// the run decides a hash record. `approved`: the export's approval for this exact path, which alone decides, as in
/// `guarded_write` (FS-C17). Ruling 3c-48: a case-only rename (`fix_case` gives the published file the new spelling,
/// `history::renamed_twin`) changes the file's name on disk, so it is a change, and the old spelling counts under this
/// entry; an old spelling that is a link or another file is never touched (FS-C29). Spec C14: the rename follows the
/// write, so a file `may_replace` keeps keeps its old spelling too, and is not listed. The third value: the publish step settles the file now (writes or adopts it), so the
/// finisher names its record (FS-C61, FS-C63).
fn guarded_plan(
    names: &mut super::history::FolderNames,
    path: &Path,
    text: Option<&str>,
    out: &mut BTreeMap<String, String>,
    approved: Option<&str>,
    link: bool,
) -> (Option<bool>, bool, bool) {
    use super::history::{put_record, record_for, recorded};
    let last = record_for(out, path).map(str::to_owned);
    let claim = approved.or(last.as_deref());
    // On a case-insensitive disk `path` reads the twin, so `may_replace` answers for that file.
    let renamed = names.renames(path);
    let Some(text) = text else {
        // FS-C47, FS-C99: `publish` refuses a link before it hashes, so a link is neither listed nor recorded.
        let changes = !link && (renamed || super::review::may_change(path, claim));
        return (changes.then_some(true), !link, false);
    };
    // Spec C14: a kept file is left as it is, old spelling included. A link is kept too (FS-C99).
    if !preview_writes(path, text.as_bytes(), link, recorded(claim)) {
        return (None, false, false);
    }
    put_record(out, path, engine::publish::sha256_hex(text.as_bytes()));
    let changes = renamed || std::fs::read(path).map_or(true, |b| b != text.as_bytes());
    (changes.then_some(false), false, true)
}

/// E7 (ruling 3c-50): `Guarded::write` asked instead of done, under the approvals the export would run with: the
/// record it returns for the files decided before the run, whether the run decides some record, and in `list` each
/// file it may change, marked when the run decides it. `done` gets each file decided before the run that the publish
/// step writes or adopts, as `Guarded::write`'s (FS-C63).
pub(super) fn plan_guarded<P: Guarded>(
    p: &P,
    recorded: &BTreeMap<String, String>,
    approvals: &Approvals,
    written: &dyn Fn(&Path) -> bool,
    list: &mut Vec<(PathBuf, bool)>,
    done: &mut Vec<PathBuf>,
) -> (BTreeMap<String, String>, bool) {
    let mut out = super::history::normalized_records(recorded);
    let mut run = false;
    let mut names = super::history::FolderNames::default();
    for (_, files) in p.planned(written) {
        for (path, text) in files {
            let approved = approved_for(approvals, &path);
            // FS-C47: the entry itself, as `publish` asks it (once per planned file and build).
            let link = matches!(engine::publish::link_at(&path), Ok(true));
            let (listed, by_run, settled) =
                guarded_plan(&mut names, &path, text.as_deref(), &mut out, approved, link);
            run |= by_run;
            if settled {
                done.push(path.clone());
            }
            if let Some(marked) = listed {
                list.push((path, marked));
            }
        }
    }
    (out, run)
}

/// One folder of a guarded export's planned files: its root, and each file with its text (`None`: this run decides
/// whether it is written, or its text).
pub(super) type PlannedFolder = (PathBuf, Vec<(PathBuf, Option<String>)>);

/// What a finisher makes of one file for the textures on disk. The run writes by it and a dry run lists it (Note PX).
pub(super) enum Due {
    Text(String),
    /// None, and that is a failure of the export: why.
    Not(String),
    /// None, because a texture could not be read.
    Unread(String),
    /// None, and none was due.
    Nothing,
}

/// The rule of `AppModel::json_gate` for an export that reached its end: `failed` and `also` say whether the plain run and
/// each Also phase that ran had a failure.
pub(super) fn phase_gate(
    gate: Option<Phase>,
    also: &[(Phase, bool)],
    failed: bool,
) -> Result<(), (FileState, String)> {
    let Some(gate) = gate else {
        return Ok(());
    };
    if also.is_empty() {
        return match failed {
            true => Err((FileState::Failed, UNFINISHED.into())),
            false => Ok(()),
        };
    }
    let own = match also.iter().any(|(p, _)| *p == gate) {
        true => gate,
        false => Phase::Pbr,
    };
    match also.iter().find(|(p, _)| *p == own) {
        Some((_, true)) => Err((
            FileState::Failed,
            format!("the {} phase failed", also::phase_name(own)),
        )),
        _ => Ok(()),
    }
}

const UNFINISHED: &str = "the export did not finish";

/// What a kind of guarded JSON export hands the shared finisher.
pub(super) trait Guarded {
    /// How the kind's notes start: `<NAME> not written: <why>`.
    const NAME: &'static str;
    const KIND: JsonKind;
    /// The Also phase whose own summary must have `failed == 0` (Note FW1). `None`: only a cancel or an error holds
    /// the write back.
    const GATE: Option<Phase>;
    /// Note PP: the files are written whatever ended the export (a cancel, an error, a failed texture), because `write`
    /// reads what is on disk. `GATE` is then not asked.
    const AFTER_ANY_END: bool = false;
    /// The files `write` is to write, each with its set: what the gate holds back. Never asked of an `AFTER_ANY_END`
    /// kind.
    fn targets(&self) -> Vec<(Option<String>, PathBuf)>;
    /// Write what may be written, each file under its approval in `approvals`; returns the new hash record. Each file
    /// adds its outcome to `fin`, and one kept because it is not Tessalith's its row too. `done` gets each file whose
    /// publish step wrote or adopted it (FS-C61), the files whose records are asked of the sidecar (FS-C54).
    fn write(
        &self,
        recorded: &BTreeMap<String, String>,
        approvals: &Approvals,
        fin: &mut Finishing,
        done: &mut Vec<PathBuf>,
    ) -> BTreeMap<String, String>;
    /// Files of this export that now hold their text (for the Also walk). An `AFTER_ANY_END` kind knows them only from
    /// its run, so the walk gets `write`'s `done` instead.
    fn current(&self) -> Vec<PathBuf>;
    /// The table `write`'s record goes to.
    const TABLE: crate::sets_doc::HashTable;
    /// E7 (ruling 3c-50): the files `write` may go through, per folder in its order, each with its text when that and
    /// whether it is written are decided before the run, else `None`. `written` says whether this run may write a file
    /// (a DDS output).
    fn planned(&self, written: &dyn Fn(&Path) -> bool) -> Vec<PlannedFolder>;
}

/// Every file `p` is to write (`Guarded::targets`). Not `planned`, which copies the texts and looks for textures.
pub(super) fn files<P: Guarded>(p: &Option<P>) -> impl Iterator<Item = PathBuf> + '_ {
    p.iter().flat_map(|p| p.targets()).map(|(_, path)| path)
}

/// `root` joined to each path of `files`, with the set `sets` names for it: `Guarded::targets` of a kind with one text
/// per file.
pub(super) fn with_sets(
    root: &Path,
    files: &[(String, String)],
    sets: &BTreeMap<String, String>,
) -> Vec<(Option<String>, PathBuf)> {
    files
        .iter()
        .map(|(rel, _)| (sets.get(rel).cloned(), root.join(rel)))
        .collect()
}

/// Note PX: the sets whose own JSON files or copies this run leaves out because the user excluded them, and those with a
/// complex material block that is switched off. PGPatcher entries are not here: an excluded set can keep its own.
pub(super) fn left_out(m: &AppModel) -> Vec<Omission> {
    use super::sets::{views, SlotFill, SlotKind};
    use engine::config::Target;
    const EXCLUDED: &str = "left out of this export";
    let Some(doc) = m.sets_doc.as_ref() else {
        return vec![];
    };
    let mut out = vec![];
    let mut add = |kind, set: &str, why: &str| {
        out.push(Omission {
            kind,
            set: set.to_owned(),
            why: why.to_owned(),
            failure: false,
        })
    };
    let cs = m.target == Target::Cs;
    let mut seen = std::collections::HashSet::new();
    for e in doc.entries().iter() {
        let excluded = !m.in_run_id(&e.id);
        let records = [&e.cs_txst, &e.cs_mato];
        // The CS PBR files are those of every entry; for the other kinds the first with an id decides, as in their own
        // `prepare`.
        if excluded && cs && records.into_iter().flatten().any(|b| !b.edids.is_empty()) {
            add(FileKind::CsPbr, &e.id, EXCLUDED);
        }
        if !seen.insert(engine::sets::fold_id(&e.id)) {
            continue;
        }
        match &e.cm {
            Some(b) if !b.export => add(FileKind::ComplexMaterial, &e.id, "its export is off"),
            Some(_) if excluded => add(FileKind::ComplexMaterial, &e.id, EXCLUDED),
            _ => {}
        }
        if excluded && e.xpmf.is_some() {
            add(FileKind::Xpmf, &e.id, EXCLUDED);
        }
    }
    for v in views(m).iter().filter(|v| !m.in_run(&v.key)) {
        let own = matches!(v.slots.get(&SlotKind::Diffuse), Some(SlotFill::Own { .. }));
        let borrows = |f: &SlotFill| matches!(f, SlotFill::Borrowed { .. });
        if !cs && own && v.slots.values().any(borrows) {
            add(FileKind::Copy, &v.id, EXCLUDED);
        }
    }
    for id in super::cs_skin_json::left_out(m) {
        add(FileKind::CsSkin, &id, EXCLUDED);
    }
    for id in super::hair_json::left_out(m) {
        add(FileKind::Hair, &id, EXCLUDED);
    }
    out
}

impl AppModel {
    /// Test evidence for a prepared guarded JSON: did its phase pass this export's gate?
    #[cfg(feature = "test-hooks")]
    pub fn guarded_json_phase_passed(&self, kind: super::review::JsonKind) -> bool {
        use super::review::JsonKind;
        match kind {
            JsonKind::CsPbr => self.kind_gate::<super::cs_pbr_export::PendingCs>(),
            JsonKind::ComplexMaterial => self.kind_gate::<super::cm_json::PendingCm>(),
            JsonKind::Xpmf => self.kind_gate::<super::xpmf_json::PendingXpmf>(),
            JsonKind::CsSkin => self.kind_gate::<super::cs_skin_json::PendingCsSkin>(),
            JsonKind::Hair => self.kind_gate::<super::hair_json::PendingHair>(),
            JsonKind::PgPatcher => return false,
        }
        .is_ok()
    }

    /// Why this export writes no JSON of kind `P`, or `Ok`.
    fn kind_gate<P: Guarded>(&self) -> Result<(), (FileState, String)> {
        if P::AFTER_ANY_END {
            return Ok(());
        }
        self.json_gate(P::GATE)
    }

    /// Why the JSON of a kind gated on `gate` is not written, or `Ok`. A cancel (of the run, or of the command that
    /// runs this model, Note PX21) or an error always holds it back. After that a plain export needs `failed == 0`; an
    /// Also export needs it for `gate`'s phase alone (a CM gate falls back to the PBR phase when no CM phase ran: the
    /// file sits in the PBR folder). The state is that of each file held back.
    pub(super) fn json_gate(&self, gate: Option<Phase>) -> Result<(), (FileState, String)> {
        let summary = self.export.summary.as_ref();
        let unfinished = |state| Err((state, UNFINISHED.to_string()));
        match summary.filter(|_| self.export.error.is_none()) {
            None => return unfinished(FileState::Failed),
            // The token too (`export.cancelled`): a Cancel between two Also folders or after the last file leaves
            // the summary's list empty.
            Some(s)
                if !s.cancelled.is_empty() || self.export.cancelled || self.command_cancelled() =>
            {
                return unfinished(FileState::Cancelled)
            }
            Some(_) => {}
        }
        phase_gate(
            gate,
            &self.also_phases,
            summary.is_none_or(|s| s.failed != 0),
        )
    }

    /// The export ended: after a clean one (see `kind_gate`) write the files of `p` under the export's approvals and
    /// record their hashes (saved, like the PGPatcher JSON's), and add each file kept as a not-written row; otherwise
    /// only a note. Each file's outcome is kept either way.
    pub(super) fn finish_guarded<P: Guarded>(&mut self, p: Option<P>) {
        let Some(p) = p else {
            return;
        };
        if let Err((state, why)) = self.kind_gate::<P>() {
            let held = p.targets();
            if !held.is_empty() {
                self.export
                    .notes
                    .push(format!("{} not written: {why}", P::NAME));
            }
            let files = held.iter().map(|(set, path)| {
                FileOutcome::new(P::KIND.into(), set.as_deref(), path, state).because(&why)
            });
            self.export.take_in(Finishing {
                files: files.collect(),
                ..Default::default()
            });
            return;
        }
        let recorded = match self.sets_doc.as_ref() {
            Some(d) => d.recorded_shas(P::TABLE),
            None => return,
        };
        let mut fin = Finishing {
            guard: self.export.guard.clone(),
            ..Default::default()
        };
        let mut done = vec![];
        let shas = p.write(&recorded, &self.export.approvals, &mut fin, &mut done);
        self.export.take_in(fin);
        self.report_unrecordable(&shas, done.iter().map(PathBuf::as_path));
        // FS-C54: the files the run wrote or adopted name their records even when the hashes are the same, so the
        // sidecar is asked whether it holds them (one read under its lock); a record only the document holds is written
        // there. FS-C61: only a publish step's outcome counts, never a file that holds its text but was skipped.
        let touched = super::history::recorded_keys(&shas, &done);
        // Only an Also export walks the list, and `current` reads every file again.
        if self.also_reply.is_some() {
            self.also_json
                .extend(if P::AFTER_ANY_END { done } else { p.current() });
        }
        let changed = shas != recorded;
        if !changed && touched.is_empty() {
            return;
        }
        self.record_run(P::TABLE, &shas, &touched, changed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::publish::{sha256_hex, NotWrittenReason};

    #[test]
    fn json_folder_listings_are_local_to_one_pass() {
        use super::super::{
            cs_pbr_export::PendingCs,
            history::{orphans, LISTS},
        };
        let counts = [100, 200].map(|n| {
            let d = tempfile::tempdir().unwrap();
            let p = PendingCs {
                root: d.path().into(),
                files: (0..n)
                    .map(|i| (format!("a{i}.json"), "new".into()))
                    .collect(),
                ..Default::default()
            };
            let mut records = BTreeMap::new();
            for (name, _) in &p.files {
                records.extend(recorded_at(&d.path().join(name), b"old"));
            }
            LISTS.set(0);
            let mut list = vec![];
            plan_guarded(
                &p,
                &records,
                &Approvals::new(),
                &|_| false,
                &mut list,
                &mut vec![],
            );
            assert_eq!(list.len(), n);
            let preview = LISTS.replace(0);
            assert_eq!(orphans(&records, d.path(), std::iter::empty()).len(), n);
            let report = LISTS.replace(0);
            let path = d.path().join("a0.json");
            std::fs::write(&path, "foreign").unwrap();
            assert!(!write(&path, &mut records).0);
            assert_eq!(std::fs::read(&path).unwrap(), b"foreign");
            assert_eq!(LISTS.get(), 1);
            (preview, report)
        });
        assert_eq!(counts, [(1, 1), (1, 1)]);
    }

    /// `bytes` at `path`, recorded as Tessalith's.
    fn recorded_at(path: &Path, bytes: &[u8]) -> BTreeMap<String, String> {
        std::fs::write(path, bytes).unwrap();
        [(super::super::history::record_key(path), sha256_hex(bytes))].into()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// A name in `dir` that is not valid Unicode, which `to_string_lossy` reads as `<U+FFFD>.json`: an unpaired
    /// surrogate on Windows, a byte that is not UTF-8 elsewhere.
    #[cfg(windows)]
    fn lossy_name(dir: &Path) -> PathBuf {
        use std::os::windows::ffi::OsStringExt;
        let mut name = std::ffi::OsString::from_wide(&[0xD800]);
        name.push(".json");
        dir.join(name)
    }

    #[cfg(not(windows))]
    fn lossy_name(dir: &Path) -> PathBuf {
        use std::os::unix::ffi::OsStrExt;
        dir.join(std::ffi::OsStr::from_bytes(b"\xff.json"))
    }

    /// FS-C39 (T11 r2 review): two native paths never share an exact key. A name holding an unpaired surrogate (or a
    /// byte that is not UTF-8) and the name holding a literal U+FFFD read the same under `to_string_lossy`: the record
    /// of the second never grants a foreign file under the first, and a write to the first stores no record. Catches
    /// an exact key made with `to_string_lossy`.
    #[test]
    fn a_name_that_is_not_unicode_never_shares_a_record() {
        let d = tempfile::tempdir().unwrap();
        let foreign = lossy_name(d.path());
        if let Err(e) = std::fs::write(&foreign, b"old") {
            eprintln!("skipped: this file system refuses a name that is not Unicode ({e})");
            return;
        }
        let ours = d.path().join("\u{fffd}.json");
        let mut out = recorded_at(&ours, b"old");
        assert_eq!(
            foreign.to_string_lossy(),
            ours.to_string_lossy(),
            "guard: one lossy text"
        );
        let (written, refused) = write(&foreign, &mut out);
        assert!(!written);
        assert_eq!(std::fs::read(&foreign).unwrap(), b"old");
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].entry.reason, NotWrittenReason::Unrecorded);
        // A new file under such a name is written, and no record is stored for it.
        std::fs::remove_file(&foreign).unwrap();
        assert!(write(&foreign, &mut out).0);
        assert_eq!(out, recorded_at(&ours, b"old"));
    }

    /// FS-C40 (T11 r3 review): 3.2.0 and earlier made record keys with `to_string_lossy`, so a key saved for a name
    /// holding an unpaired surrogate holds U+FFFD. Such a key never grants, by exact key or by identity: an
    /// independent file at the literal-U+FFFD path holding the recorded bytes is refused as unrecorded and kept, under
    /// the 3.2.0 lower-cased key and under the exact spelling alike. Catches a lookup that trusts a lossy key.
    #[test]
    fn a_lossy_legacy_record_key_never_grants() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("\u{fffd}.json");
        // What 3.2.0's `record_key` saved for `<surrogate>.json` in this folder: the lossy text, lower-cased.
        let lossy = super::super::history::record_key(&file);
        for key in [lossy.to_lowercase(), lossy] {
            std::fs::write(&file, b"old").unwrap();
            let mut out: BTreeMap<String, String> = [(key.clone(), sha256_hex(b"old"))].into();
            let (written, refused) = write(&file, &mut out);
            assert!(!written, "{key}");
            assert_eq!(std::fs::read(&file).unwrap(), b"old");
            assert_eq!(refused.len(), 1);
            assert_eq!(refused[0].entry.reason, NotWrittenReason::Unrecorded);
        }
    }

    /// `guarded_write` of `text` at `path` under the records `out`: whether it wrote, and the rows it refused.
    fn write(path: &Path, out: &mut BTreeMap<String, String>) -> (bool, Vec<NotWrittenRow>) {
        let mut fin = Finishing::default();
        let file = guarded_write(path, "new", JsonKind::CsPbr, None, None, out, &mut fin);
        (!file.state.is_failure(), fin.refused)
    }

    /// FS-C31 (T11 r1 Critical): a record found through the conservative fold grants only the file it was written
    /// for. Sigma (U+03C3) and final sigma (U+03C2) are two folders on NTFS that share a fold; a foreign
    /// `<final sigma>/textures.json` holding the bytes Tessalith recorded for `<sigma>/textures.json` is refused as
    /// unrecorded and keeps its bytes.
    #[test]
    fn a_record_for_one_folder_never_grants_a_file_in_its_fold_twin() {
        let d = tempfile::tempdir().unwrap();
        let (sigma, final_sigma) = (d.path().join("\u{3c3}"), d.path().join("\u{3c2}"));
        std::fs::create_dir(&sigma).unwrap();
        if final_sigma.exists() {
            eprintln!("skipped: this volume folds the two sigmas into one folder");
            return;
        }
        std::fs::create_dir(&final_sigma).unwrap();
        let ours = sigma.join("textures.json");
        let mut out = recorded_at(&ours, b"old");
        let foreign = final_sigma.join("textures.json");
        std::fs::write(&foreign, b"old").unwrap();
        let (written, refused) = write(&foreign, &mut out);
        assert!(!written);
        assert_eq!(std::fs::read(&foreign).unwrap(), b"old");
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].entry.reason, NotWrittenReason::Unrecorded);
        // Control: the record still grants the file it was written for.
        assert!(write(&ours, &mut out).0);
        assert_eq!(std::fs::read(&ours).unwrap(), b"new");
    }

    /// FS-C32: a legacy record (a lower-cased key, no exact path) grants only the file its own key names. The old key
    /// of `<U+0130>.json` lower-cases it to `i` + U+0307, which names another file: that file is refused, not replaced.
    /// A legacy sigma (U+03C3) record never grants a separate final-sigma (U+03C2) file holding its bytes, and still
    /// grants its own file.
    #[test]
    fn legacy_records_grant_only_their_own_file() {
        let d = tempfile::tempdir().unwrap();
        let legacy = |p: &Path| super::super::history::record_key(p).to_lowercase();
        let dotted = d.path().join("\u{130}.json");
        std::fs::write(&dotted, b"old").unwrap();
        let mut out: BTreeMap<String, String> = [(legacy(&dotted), sha256_hex(b"old"))].into();
        let (written, refused) = write(&dotted, &mut out);
        assert!(!written);
        assert_eq!(std::fs::read(&dotted).unwrap(), b"old");
        assert_eq!(refused[0].entry.reason, NotWrittenReason::Unrecorded);
        let (sigma, final_sigma) = (d.path().join("\u{3c3}"), d.path().join("\u{3c2}"));
        std::fs::create_dir(&sigma).unwrap();
        if final_sigma.exists() {
            eprintln!("skipped: this volume folds the two sigmas into one folder");
            return;
        }
        std::fs::create_dir(&final_sigma).unwrap();
        let (ours, foreign) = (sigma.join("t.json"), final_sigma.join("t.json"));
        for p in [&ours, &foreign] {
            std::fs::write(p, b"old").unwrap();
        }
        let mut out: BTreeMap<String, String> = [(legacy(&ours), sha256_hex(b"old"))].into();
        let (written, refused) = write(&foreign, &mut out);
        assert!(!written);
        assert_eq!(std::fs::read(&foreign).unwrap(), b"old");
        assert_eq!(refused[0].entry.reason, NotWrittenReason::Unrecorded);
        assert!(write(&ours, &mut out).0, "its own file");
        let key = super::super::history::record_key(&ours);
        assert_eq!(
            out.keys().collect::<Vec<_>>(),
            [&key],
            "the legacy key gives way to the exact one"
        );
    }

    /// Note LY (FS Critical 2): a file replaced between the ownership check and the swap is kept, listed and not
    /// recorded.
    #[test]
    fn a_json_replaced_before_the_swap_is_kept_and_not_recorded() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.json");
        let mut out = recorded_at(&path, b"old");
        let before = out.clone();
        let late = path.clone();
        let _hook = engine::publish::on_before_swap(&path, move || {
            std::fs::write(&late, b"late").unwrap();
        });
        let mut fin = Finishing::default();
        let kind = JsonKind::CsPbr;
        let file = guarded_write(&path, "new", kind, None, None, &mut out, &mut fin);
        let written = !file.state.is_failure();
        let Finishing { notes, refused, .. } = fin;
        assert!(!written, "{notes:?}");
        assert_eq!(out, before, "the record keeps the old hash");
        assert_eq!(refused.len(), 1, "{notes:?}");
        assert_eq!(refused[0].kind, RowKind::Json { kind });
        assert_eq!(refused[0].entry.path, path);
        assert_eq!(
            refused[0].entry.reason,
            NotWrittenReason::ChangedDuringExport
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"late");
    }

    /// FS-C82: an approval names the JSON the list showed; when it is deleted before the write, it is refused and
    /// listed, not created, and nothing is recorded.
    #[test]
    fn an_approved_json_deleted_before_the_write_is_not_created() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.json");
        std::fs::write(&path, b"edited").unwrap();
        let seen = sha256_hex(b"edited");
        std::fs::remove_file(&path).unwrap();
        let mut out = BTreeMap::new();
        let mut fin = Finishing::default();
        let kind = JsonKind::CsPbr;
        let file = guarded_write(&path, "new", kind, None, Some(&seen), &mut out, &mut fin);
        let written = !file.state.is_failure();
        let Finishing { notes, refused, .. } = fin;
        assert!(!written, "{notes:?}");
        assert_eq!(refused.len(), 1, "{notes:?}");
        assert_eq!(
            refused[0].entry.reason,
            NotWrittenReason::ChangedSinceApproved
        );
        assert!(!path.exists());
        assert!(out.is_empty());
    }

    /// Spec C3 (review minor): the record is the hash of the text written, never a re-read of the file.
    #[test]
    fn the_record_is_the_text_even_if_the_file_changes_after_publication() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.json");
        let (dest, later) = (path.clone(), d.path().join("later.tmp"));
        let _hook = engine::publish::on_after_publish(&path, move || {
            // On Windows the published file can be renamed over here, not written.
            std::fs::write(&later, b"later").unwrap();
            std::fs::rename(&later, &dest).unwrap();
        });
        let mut out = BTreeMap::new();
        let mut fin = Finishing::default();
        let kind = JsonKind::ComplexMaterial;
        let file = guarded_write(&path, "text", kind, None, None, &mut out, &mut fin);
        let written = !file.state.is_failure();
        let Finishing { notes, refused, .. } = fin;
        assert!(written, "{notes:?}");
        assert!(refused.is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), b"later", "the file changed");
        let key = super::super::history::record_key(&path);
        assert_eq!(out.get(&key), Some(&sha256_hex(b"text")));
    }

    /// Spec C14, Review's preview: a file the writer keeps is not listed, though its own old spelling is beside it,
    /// since the run leaves both as they are.
    #[test]
    fn the_preview_lists_nothing_for_a_kept_file_beside_its_own_old_spelling() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("silk_m.json");
        // The Kelvin sign lowercases to k, so `case_twin` finds it, but it names a file of its own.
        let twin = d.path().join("SIL\u{212A}_M.json");
        std::fs::write(&twin, b"ours").unwrap();
        let key = super::super::history::record_key(&path);
        let mut out: BTreeMap<String, String> = [(key, sha256_hex(b"ours"))].into();
        std::fs::File::create_new(&path)
            .expect("the current spelling names a separate file")
            .write_all(b"theirs")
            .unwrap();
        let before = out.clone();
        assert_eq!(
            guarded_plan(
                &mut Default::default(),
                &path,
                Some("new"),
                &mut out,
                None,
                false
            ),
            (None, false, false)
        );
        assert_eq!(out, before, "no record for a kept file");
    }

    /// FS-C47: a destination observed as a link previews as not written, whether its text is known (one table row
    /// per kind of answer) or the run decides it. The control rows are the same file observed as a plain file.
    /// Catches a preview that ignores the observation and grants on the recorded or approved hash of the target.
    #[test]
    fn the_preview_lists_nothing_for_a_link() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("rock.json");
        std::fs::write(&path, b"old").unwrap();
        let recorded = || recorded_at(&path, b"old");
        let approved = Some(sha256_hex(b"old"));
        for (text, approved) in [
            (Some("new"), None),
            (Some("new"), approved.as_deref()),
            (None, None),
            (None, approved.as_deref()),
        ] {
            let by_run = text.is_none();
            let mut out = recorded();
            assert_eq!(
                guarded_plan(
                    &mut Default::default(),
                    &path,
                    text,
                    &mut out,
                    approved,
                    false
                ),
                (Some(by_run), by_run, !by_run),
                "control {text:?} {approved:?}"
            );
            let mut out = recorded();
            let before = out.clone();
            assert_eq!(
                guarded_plan(
                    &mut Default::default(),
                    &path,
                    text,
                    &mut out,
                    approved,
                    true
                ),
                (None, false, false),
                "link {text:?} {approved:?}"
            );
            assert_eq!(out, before, "a link gets no record");
        }
        // FS-C49: a dangling link (its target absent) is not a new file: it is not written, and no record is made.
        let dangling = d.path().join("gone.json");
        let mut out = BTreeMap::new();
        assert_eq!(
            guarded_plan(
                &mut Default::default(),
                &dangling,
                Some("new"),
                &mut out,
                None,
                true
            ),
            (None, false, false)
        );
        assert!(out.is_empty());
        assert_eq!(
            guarded_plan(
                &mut Default::default(),
                &dangling,
                None,
                &mut out,
                None,
                true
            ),
            (None, false, false)
        );
        assert!(!preview_writes(&dangling, b"new", true, |_| true));
        assert!(
            preview_writes(&dangling, b"new", false, |_| true),
            "control: absent is new"
        );
        // FS-C99 (Note NS1): a link is never written or adopted, equal bytes included.
        let mut out = BTreeMap::new();
        assert_eq!(
            guarded_plan(
                &mut Default::default(),
                &path,
                Some("old"),
                &mut out,
                None,
                true
            ),
            (None, false, false)
        );
        let key = super::super::history::record_key(&path);
        assert_eq!(out.get(&key), None, "{out:?}");
    }

    /// FS-C99 (Note NS1): a live link to a file holding the exact text previews as a link, as Review's row does.
    /// Catches a preview that adopts equal bytes behind the link.
    #[test]
    fn a_link_to_identical_json_is_listed_by_review_as_a_link() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("target.json");
        std::fs::write(&target, b"old").unwrap();
        let link = d.path().join("rock.json");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&target, &link);
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(&target, &link);
        if let Err(e) = made {
            assert!(
                cfg!(windows) && e.raw_os_error() == Some(1314),
                "cannot create symbolic link: {e}"
            );
            eprintln!("skipped: missing privilege to create a symbolic link ({e})");
            return;
        }
        assert!(!preview_writes(&link, b"old", true, |_| true));
        assert!(super::super::review::is_link(&link));
    }

    /// Control for the link rule: the same text as a plain file with no record is still adopted. Catches a link
    /// branch widened to every file.
    #[test]
    fn a_plain_file_with_the_same_text_is_still_adopted() {
        let d = tempfile::tempdir().unwrap();
        let plain = d.path().join("rock.json");
        std::fs::write(&plain, b"old").unwrap();
        let mut out = BTreeMap::new();
        assert_eq!(
            guarded_plan(
                &mut Default::default(),
                &plain,
                Some("old"),
                &mut out,
                None,
                false
            ),
            (None, false, true)
        );
        let key = super::super::history::record_key(&plain);
        assert_eq!(out.get(&key), Some(&sha256_hex(b"old")), "{out:?}");
    }

    /// FS-C50: the state Review shows for a row. A link, live (even with the recorded hash) or dangling, is `Link`;
    /// the control rows are the same entries as plain files. Catches a row that reads through the link.
    #[test]
    fn a_row_shows_a_link_as_a_link() {
        use super::super::review::{row_state, DiskState};
        let d = tempfile::tempdir().unwrap();
        let live = d.path().join("live.json");
        std::fs::write(&live, b"old").unwrap();
        let gone = d.path().join("gone.json");
        let want = sha256_hex(b"old");
        assert_eq!(row_state(&live, Some(&want), false), DiskState::Ours);
        assert_eq!(row_state(&live, Some(&want), true), DiskState::Link);
        assert_eq!(row_state(&gone, None, false), DiskState::New);
        assert_eq!(row_state(&gone, None, true), DiskState::Link);
    }

    /// FS-C29 (T11 review Critical): an old spelling that is a link to the file just published is never renamed over
    /// it. The published file stays a regular file with its bytes, the link stays, and the old spelling is reported as
    /// left, not cleaned up.
    #[test]
    fn a_linked_old_spelling_never_replaces_the_published_file() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("silk_m.json");
        let mut out = recorded_at(&path, b"old");
        // The Kelvin sign lowercases to k, so the link is the old spelling even in a case-insensitive folder.
        let link = d.path().join("SIL\u{212A}_M.json");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&path, &link);
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(&path, &link);
        if let Err(e) = made {
            assert!(
                cfg!(windows) && e.raw_os_error() == Some(1314),
                "cannot create symbolic link: {e}"
            );
            eprintln!("skipped: missing privilege to create a symbolic link ({e})");
            return;
        }
        let mut fin = Finishing::default();
        let kind = JsonKind::CsPbr;
        let file = guarded_write(&path, "new", kind, None, None, &mut out, &mut fin);
        let written = !file.state.is_failure();
        let notes = fin.notes;
        assert!(written, "{notes:?}");
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert!(
            meta.file_type().is_file(),
            "the published file is a regular file"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(
            notes.iter().any(|n| n.contains("old spelling was left")),
            "{notes:?}"
        );
    }

    /// T11 review minor: an unrecorded old spelling that holds the very text is adopted by `publish` and given the new
    /// spelling by `fix_case`, so the preview lists that rename as a change.
    #[test]
    fn the_preview_lists_the_rename_of_an_adopted_unrecorded_old_spelling() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("IRON_M.json"), b"text").unwrap();
        let path = d.path().join("iron_m.json");
        if !path.exists() {
            eprintln!("skipped: the temp folder is case-sensitive");
            return;
        }
        let mut out = BTreeMap::new();
        assert_eq!(
            guarded_plan(
                &mut Default::default(),
                &path,
                Some("text"),
                &mut out,
                None,
                false
            ),
            (Some(false), false, true)
        );
        // Control: the export adopts the file and renames it.
        let (mut fin, mut rec) = (Finishing::default(), BTreeMap::new());
        let kind = JsonKind::ComplexMaterial;
        let file = guarded_write(&path, "text", kind, None, None, &mut rec, &mut fin);
        let written = !file.state.is_failure();
        let notes = fin.notes;
        assert!(written, "{notes:?}");
        assert_eq!(names(d.path()), ["iron_m.json"], "{notes:?}");
    }

    /// Spec C14: nothing is renamed or removed before publication decides, so a refused publish keeps the old case
    /// twin as it was.
    #[cfg(windows)]
    #[test]
    fn a_refused_publish_keeps_the_old_case_twin() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("A.json");
        let mut out = recorded_at(&old, b"old");
        let path = d.path().join("a.json");
        if !path.exists() {
            eprintln!("skipped: the temp folder is case-sensitive");
            return;
        }
        let other = sha256_hex(b"the bytes the user approved");
        let mut fin = Finishing::default();
        let kind = JsonKind::Xpmf;
        let file = guarded_write(&path, "new", kind, None, Some(&other), &mut out, &mut fin);
        let written = !file.state.is_failure();
        let Finishing { notes, refused, .. } = fin;
        assert!(!written, "{notes:?}");
        assert_eq!(names(d.path()), ["A.json"]);
        assert_eq!(std::fs::read(&old).unwrap(), b"old");
        assert_eq!(refused.len(), 1, "{notes:?}");
        assert_eq!(
            refused[0].entry.reason,
            NotWrittenReason::ChangedSinceApproved
        );
    }
}

#[cfg(test)]
mod kept_note_tests {
    use super::kept_note;
    use engine::publish::NotWrittenReason as Why;
    use std::path::Path;

    #[test]
    fn a_gone_file_or_a_link_is_not_called_edited() {
        let said = |why| kept_note(Path::new("a.json"), &why);
        assert!(said(Why::Changed).contains("kept as edited outside Tessalith"));
        for why in [Why::ChangedSinceApproved, Why::Link] {
            let want = format!("a.json not written ({why})");
            assert_eq!(said(why), want);
        }
    }
}
