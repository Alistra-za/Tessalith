//! The JSON beside an exported hair normal that tells PGPatcher (PR 905) whether the normal holds the flow or which flow
//! map to use (Note PP). It describes the `_n.dds` on disk, never the plan: the plan only names the files to look at.
//! No egui types.
use super::cs_skin_json::rebased_game_path;
use super::helpers::is_hair;
use super::history::{normalized_records, one_regular_file, record_for, under_root};
use super::json_finish::Due;
use super::sets::{slot_kind, views, SlotKind};
use super::xpmf_json::data_rel;
use super::{AppModel, TextureItem};
use engine::api::EngineError;
use engine::config::{Subtype, Target};
use engine::manifest::{written_subtype, Manifest, ManifestEntry};
use engine::outcome::{FileKind, FileOutcome, FileState, Omission};
use engine::policy::{JobStatus, ResolvedJob};
use engine::publish::{path_key, sha256_hex};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// What the normal on disk is to PGPatcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HairState {
    /// Its blue and alpha hold the flow.
    Packed,
    /// An ordinary normal; `flow` is the path of the separate flow map (`flow_path`).
    Separate { flow: String },
    /// An ordinary normal with no flow map to name, where Tessalith wrote a JSON before.
    Cleared,
}

/// The file's text. PR 905's key names are here and nowhere else: they may still change.
pub fn sidecar_text(s: &HairState) -> String {
    let doc = match s {
        HairState::Packed => json!({ "normal_flow": true }),
        HairState::Separate { flow } => json!({ "flow_map": flow }),
        HairState::Cleared => json!({ "normal_flow": false }),
    };
    let mut s = serde_json::to_string_pretty(&doc).expect("JSON values serialise");
    s.push('\n');
    s
}

/// One normal whose JSON an export may write.
#[derive(Debug, Clone, PartialEq)]
pub struct HairRow {
    /// `None` for a JSON known only from a record or the manifest, until `name_sets` finds the set that writes its normal.
    /// Shared: Review copies the rows each second.
    set: Option<Arc<str>>,
    json: PathBuf,
    normal: PathBuf,
    /// The key of the texture whose output has `normal`'s name, up to its case.
    writer: Option<String>,
    /// A recorded JSON with no writer of its exact name: the textures whose output differs from it only in the fold, for
    /// `as_on_disk` to verify.
    aliases: Vec<(String, PathBuf)>,
    /// No texture of the project writes `normal` (a recorded JSON of an earlier export).
    gone: bool,
    /// The separate flow's output and its game path, or why it has none.
    flow: Option<(PathBuf, Result<String, String>)>,
    /// Review lists it: the plan leads to a JSON, or one is recorded.
    expected: bool,
    /// Not `expected` only because the JSON cannot name its flow map.
    refused: bool,
}

impl HairRow {
    /// The set's omission when the refusal leaves it without this JSON.
    fn refusal(&self) -> Option<Omission> {
        let (Some(set), Some((_, Err(why)))) = (&self.set, &self.flow) else {
            return None;
        };
        let name = self.json.file_name()?.to_string_lossy();
        let why = || format!("{name}: its flow map cannot be named: {why}");
        self.refused
            .then(|| Omission::failure(FileKind::Hair, set, why()))
    }
}

/// Values by path, looked up through the fold and matched by exact name, else by file: two folders the fold joins (the
/// Greek sigmas) stay two (FS-C31).
#[derive(Debug, Clone, PartialEq)]
struct Alike<T>(HashMap<String, Vec<(PathBuf, T)>>);

impl<T> Default for Alike<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T> Alike<T> {
    fn push(&mut self, p: &Path, value: T) {
        let same_fold = self.0.entry(path_key(p)).or_default();
        same_fold.push((p.to_path_buf(), value));
    }

    fn get(&self, p: &Path) -> Option<&T> {
        let same_fold = self.0.get(&path_key(p))?;
        let exact = same_fold.iter().find(|(o, _)| o == p);
        let file = || {
            let same = |(o, _): &&(PathBuf, T)| one_regular_file(o, p).unwrap_or(false);
            same_fold.iter().find(same)
        };
        exact.or_else(file).map(|(_, v)| v)
    }
}

fn build_plan(m: &AppModel) -> Vec<HairRow> {
    let Some(doc) = m.sets_doc.as_ref() else {
        return vec![];
    };
    let root = m.output_root();
    let shas = normalized_records(&doc.hair_shas());
    let mut rows = vec![];
    let mut seen = HashSet::new();
    if m.target == Target::Cs {
        set_rows(m, &root, &shas, &mut rows, &mut seen);
    }
    if shas.is_empty() {
        return rows;
    }
    let mut writers: HashMap<String, Vec<(&String, &PathBuf)>> = HashMap::new();
    for i in &m.items {
        if let Some(j) = &i.job {
            let same_fold = writers.entry(path_key(&j.output)).or_default();
            same_fold.push((&i.key, &j.output));
        }
    }
    let under = under_root(&root);
    for json in shas.keys().filter_map(|k| under(k)) {
        // The user can edit the record: a key naming a DDS would have it overwritten with JSON text.
        let names_json = below(&root, &json) && json.extension().is_some_and(|e| e == "json");
        if !names_json || !seen.insert(json.clone()) {
            continue;
        }
        let normal = json.with_extension("dds");
        let same_fold = writers
            .get(&path_key(&normal))
            .map_or(&[][..], Vec::as_slice);
        let writer = same_fold.iter().find(|(_, o)| **o == normal);
        let aliases = match writer {
            Some(_) => vec![],
            None => same_fold
                .iter()
                .map(|(k, o)| (k.to_string(), o.to_path_buf()))
                .collect(),
        };
        rows.push(HairRow {
            set: None,
            gone: writer.is_none(),
            json,
            normal,
            writer: writer.map(|(k, _)| k.to_string()),
            aliases,
            flow: None,
            expected: true,
            refused: false,
        });
    }
    rows
}

/// Give the rows made from records the sets that write their normals. For an export only: it visits every set.
fn name_sets(m: &AppModel, rows: &mut [HairRow]) {
    let unnamed = rows.iter_mut().filter(|r| r.set.is_none() && !r.gone);
    let mut unnamed: HashMap<String, &mut Option<Arc<str>>> = unnamed
        .filter_map(|r| Some((r.writer.clone()?, &mut r.set)))
        .collect();
    if unnamed.is_empty() {
        return;
    }
    for v in views(m).iter() {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::HairOwnerVisits);
        for (_, key, _) in &v.outputs {
            if let Some(set) = unnamed.remove(key) {
                *set = Some(v.id.as_str().into());
            }
        }
    }
}

/// A normal that can hold or name a flow; a model-space one has no room for it.
fn takes_flow(st: Subtype) -> bool {
    slot_kind(st) == Some(SlotKind::Normal) && st != Subtype::Msn
}

/// The rows of the sets on cs: each own `_n` of a Hair set that has a separate flow, and each output typed Hair normal +
/// flow whatever its set's shader. One planned as a model-space normal has a row too: a blocked file keeps the type
/// it has on disk. A Hair normal with neither gets a JSON only for what an earlier export left, which
/// `write` finds in the manifest and `build_plan` in the hash record.
fn set_rows(
    m: &AppModel,
    root: &Path,
    shas: &BTreeMap<String, String>,
    rows: &mut Vec<HairRow>,
    seen: &mut HashSet<PathBuf>,
) {
    let job = |k: &str| m.item(k).and_then(|i| i.job.as_ref());
    for v in views(m).iter().filter(|v| !v.is_group()) {
        let flow = is_hair(v)
            .then(|| {
                let mut jobs = v
                    .members
                    .iter()
                    .filter_map(|k| job(k))
                    .filter(|j| j.offer.extra.is_none());
                jobs.find(|j| j.profile.subtype.is_hair_flow())
            })
            .flatten();
        // `outputs` holds the set's own files, also one a borrow hides, and never a borrowed one.
        for (kind, key, _) in &v.outputs {
            let Some(j) = job(key).filter(|_| *kind == Some(SlotKind::Normal)) else {
                continue;
            };
            let packed = j.profile.subtype.is_packed_hair();
            if !packed && flow.is_none() {
                continue;
            }
            let json = j.output.with_extension("json");
            if !seen.insert(json.clone()) {
                continue;
            }
            let flow = flow.map(|f| (f.output.clone(), flow_path(root, f)));
            let known = packed || record_for(shas, &json).is_some();
            let takes = takes_flow(j.profile.subtype);
            rows.push(HairRow {
                set: Some(v.id.as_str().into()),
                expected: known || (takes && matches!(flow, Some((_, Ok(_))))),
                refused: !known && takes && matches!(flow, Some((_, Err(_)))),
                json,
                normal: j.output.clone(),
                writer: Some(key.clone()),
                aliases: vec![],
                gone: false,
                flow,
            });
        }
    }
}

/// Whether the hash recorded for a JSON is that of `HairState::Packed`'s text.
fn was_packed(recorded: Option<&str>) -> bool {
    recorded == Some(&sha256_hex(sidecar_text(&HairState::Packed).as_bytes()))
}

/// Note SX2: whether the JSON at `json` says its normal holds the flow. Read for a note only (PP10).
fn says_packed(json: &Path) -> bool {
    let text = std::fs::read(json).ok();
    let doc = text.and_then(|t| serde_json::from_slice::<serde_json::Value>(&t).ok());
    doc.is_some_and(|d| d["normal_flow"] == true)
}

/// Whether `p` is a path under `root` without `..`.
fn below(root: &Path, p: &Path) -> bool {
    p.strip_prefix(root)
        .is_ok_and(|r| r.components().all(|c| matches!(c, Component::Normal(_))))
}

/// The flow map's path as PGPatcher reads it: relative to the `textures` folder or starting with it, ASCII only.
fn flow_path(root: &Path, flow: &ResolvedJob) -> Result<String, String> {
    let g = rebased_game_path(root, flow)?;
    let safe = |c: &str| !c.is_empty() && c != "." && c != "..";
    if g.is_ascii() && g.ends_with(".dds") && g.split('/').all(safe) {
        Ok(g.replace('/', "\\"))
    } else {
        Err(format!("{g} is not a relative ASCII .dds path"))
    }
}

/// The normals whose JSON an export may write, cached with the set views.
fn plan(m: &AppModel) -> Arc<Vec<HairRow>> {
    super::cached(
        m,
        |c| c.hair_json.clone(),
        |c, v| c.hair_json = Some(v),
        || Arc::new(build_plan(m)),
    )
}

/// The set of each JSON that is due but outside the run.
pub(super) fn left_out(m: &AppModel) -> Vec<Arc<str>> {
    let outside = |r: &HairRow| {
        let writer = r.writer.as_deref().and_then(|k| m.item(k));
        let normal = |i: &&TextureItem| i.job.as_ref().is_some_and(is_normal);
        let out = writer.filter(normal).is_some_and(|i| !m.item_in_run(i));
        out && (r.expected || r.refused)
    };
    let plan = plan(m);
    let rows = plan.iter().cloned().map(as_on_disk);
    let mut rows: Vec<HairRow> = rows.filter(outside).collect();
    name_sets(m, &mut rows);
    rows.into_iter().filter_map(|r| r.set).collect()
}

/// Beside a texture planned as another type the JSON is another kind's (a complex material's).
fn is_normal(j: &ResolvedJob) -> bool {
    slot_kind(j.profile.subtype) == Some(SlotKind::Normal)
}

/// What an export about to start looks at once it has ended.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingHair {
    /// The main export folder: game paths and records are read under it.
    pub root: PathBuf,
    /// The folder of the run's manifest: below `root` for a project opened inside `textures`.
    manifest_root: PathBuf,
    rows: Vec<HairRow>,
    /// The outputs whose JSON stays as it is (`leaves_json`). Only an export has them: the normals it finds in the
    /// manifest have no texture to ask.
    left_out: Alike<()>,
    /// The normals a texture of the run writes.
    owned: Alike<()>,
    /// The run leaves sets out, so a recorded JSON of no texture may belong to one of them.
    partial: bool,
    /// The JSON files Review lists; an export has none.
    listed: Vec<PathBuf>,
    /// The normals the manifest had as packed when the export began (Note SX2).
    packed_before: Vec<PathBuf>,
    /// The export has no JSON to write; only the note of SX2 is left to give.
    note_only: bool,
}

// Hard links share a file, but each directory entry can have its own JSON.
fn same_entry(a: &Path, b: &Path) -> bool {
    one_regular_file(a, b).unwrap_or(false)
        && std::fs::canonicalize(a).is_ok_and(|x| std::fs::canonicalize(b).is_ok_and(|y| x == y))
}

// Either file can be missing. Distinct hard links can each need their own JSON (TQ4, VY4).
#[derive(Default)]
struct Destinations<'a>(HashMap<String, Vec<(&'a HairRow, usize)>>);

impl<'a> Destinations<'a> {
    // Keep the last spelling and its result together, in the first place this destination appeared.
    fn push<T>(&mut self, out: &mut Vec<T>, r: &'a HairRow, value: T) {
        let near = self.0.entry(path_key(&r.json)).or_default();
        if let Some((old, i)) = near.iter_mut().find(|(old, _)| {
            old.json == r.json
                || same_entry(&old.json, &r.json)
                || same_entry(&old.normal, &r.normal)
        }) {
            *old = r;
            out[*i] = value;
        } else {
            near.push((r, out.len()));
            out.push(value);
        }
    }
}

/// A recorded JSON whose name differs from a writer's output only in the fold takes that writer and its spelling, which
/// the manifest has, when both name one file; otherwise it is another file's, which no texture writes. Asked per export,
/// not in the cached plan: the disk decides.
fn as_on_disk(mut r: HairRow) -> HairRow {
    // By the DDS too: the JSON may be deleted.
    let same = |a: &Path, b: &Path| one_regular_file(a, b).unwrap_or(false);
    r.aliases.sort_by_cached_key(|(_, o)| {
        let json = same_entry(&r.json, &o.with_extension("json"));
        let dds = same_entry(&r.normal, o);
        (!json, !dds, o.parent() != r.json.parent())
    });
    let alias = std::mem::take(&mut r.aliases)
        .into_iter()
        .find(|(_, o)| same(&r.normal, o) || same(&r.json, &o.with_extension("json")));
    if let Some((key, output)) = alias {
        r.json = output.with_extension("json");
        r.normal = output;
        r.writer = Some(key);
        r.gone = false;
    }
    r
}

/// [`prepare`] for a run that writes: it notes what the manifest says before the run changes it.
pub(super) fn prepare_export(m: &AppModel) -> Option<PendingHair> {
    let mut p = prepare(m, true);
    // Without a row to look at (vanilla), a packed normal of an earlier export still counts.
    let root = m.output_root();
    let manifest_root = m.planned_root(&root)?;
    let Ok(entries) = Manifest::at(&manifest_root).read() else {
        return p;
    };
    let packed = |e: &ManifestEntry| e.subtype().is_some_and(Subtype::is_packed_hair);
    let mut before: Vec<_> = entries
        .values()
        .filter(|e| packed(e))
        .map(|e| manifest_root.join(&e.output))
        .filter(|n| below(&root, n) && n.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds")))
        .collect();
    if before.is_empty() {
        return p;
    }
    // A third spelling can revive a stale packed record. Only competing layouts need a hash before the run.
    let folds: HashSet<_> = before.iter().map(|n| path_key(n)).collect();
    let mut ordinary = Alike::default();
    for e in entries.values().filter(|e| !packed(e)) {
        let n = manifest_root.join(&e.output);
        if below(&root, &n)
            && folds.contains(&path_key(&n))
            && matches!(written_subtype(&entries, &manifest_root, &n), Ok(Some(_)))
        {
            ordinary.push(&n.with_extension("json"), ());
        }
    }
    before.retain(|n| ordinary.get(&n.with_extension("json")).is_none());
    if p.is_none() && !before.is_empty() {
        p = m.sets_doc.as_ref().map(|_| PendingHair {
            root: root.clone(),
            manifest_root,
            rows: vec![],
            left_out: Alike::default(),
            owned: Alike::default(),
            partial: !m.reports_orphans(),
            listed: vec![],
            packed_before: vec![],
            note_only: true,
        });
    }
    if let Some(p) = &mut p {
        p.packed_before = before;
    }
    p
}

/// `None` when the export can neither write nor meet a hair normal's JSON, and for Review (`for_export` false), which asks
/// each second, when it has none to list.
pub(super) fn prepare(m: &AppModel, for_export: bool) -> Option<PendingHair> {
    m.sets_doc.as_ref()?;
    let plan = plan(m);
    // On vanilla the run writes no packed normal, so only a recorded JSON (a row) can be wrong after it. On cs the
    // manifest may name a packed one that no row does.
    if plan.is_empty() && m.target != Target::Cs {
        return None;
    }
    let all = !m.leaves_sets_out();
    let leaves_json =
        |i: &TextureItem, j: &ResolvedJob| !is_normal(j) || !(all || m.item_in_run(i));
    let mut left_out = Alike::default();
    let mut owned = Alike::default();
    if for_export {
        #[cfg(feature = "test-hooks")]
        super::count_item_scans(m.items.len());
        let jobs = (m.items.iter()).filter_map(|i| Some((i, i.job.as_ref()?)));
        let kept = jobs.filter(|(i, j)| leaves_json(i, j));
        kept.for_each(|(_, j)| left_out.push(&j.output, ()));
        let jobs = (m.items.iter()).filter_map(|i| Some((i, i.job.as_ref()?)));
        let written = jobs.filter(|(i, j)| !leaves_json(i, j));
        written.for_each(|(_, j)| owned.push(&j.output, ()));
    }
    let root = m.output_root();
    let partial = !m.reports_orphans();
    let shas = normalized_records(&m.sets_doc.as_ref()?.hair_shas());
    let rows = plan.iter().cloned().map(as_on_disk).map(|mut r| {
        // The JSON of a gone texture is due only when `state` would correct it: any other stays as it is in a partial
        // run, and Review must not promise it. With neither file left there is nothing to correct.
        if r.gone {
            r.expected = (!partial || was_packed(record_for(&shas, &r.json)))
                && (r.json.try_exists().unwrap_or(true) || r.normal.try_exists().unwrap_or(true));
        }
        r
    });
    // A record under another spelling of a set row's file is that row.
    let mut seen = HashSet::new();
    let mut rows: Vec<HairRow> = rows
        .filter(|r| seen.insert(r.json.clone()))
        .filter(|r| {
            let writer = r.writer.as_deref().and_then(|k| m.item(k));
            !writer.is_some_and(|i| i.job.as_ref().is_some_and(|j| leaves_json(i, j)))
        })
        .collect();
    if for_export {
        name_sets(m, &mut rows);
    }
    let mut pending = PendingHair {
        manifest_root: m.planned_root(&root)?,
        rows,
        left_out,
        owned,
        partial,
        listed: vec![],
        packed_before: vec![],
        note_only: false,
        root,
    };
    if !for_export {
        let entries = records_seen(m, &pending);
        pending.list(m, &shas, &entries);
    }
    Some(pending)
}

/// The manifest's path, length and time, and what it held then.
pub(super) type RecordsSeen = (
    (PathBuf, Option<(u64, std::time::SystemTime)>),
    Arc<BTreeMap<String, ManifestEntry>>,
);

/// The manifest's records, read again only when the file changed: Review asks each second.
fn records_seen(m: &AppModel, p: &PendingHair) -> Arc<BTreeMap<String, ManifestEntry>> {
    let path = Manifest::at(&p.manifest_root).path().to_path_buf();
    let meta = std::fs::metadata(&path).ok();
    let stamp = (path, meta.and_then(|d| Some((d.len(), d.modified().ok()?))));
    if let Some((s, entries)) = &*m.hair_records.borrow() {
        if *s == stamp {
            return entries.clone();
        }
    }
    let Ok(entries) = p.records() else {
        return Default::default();
    };
    let entries = Arc::new(entries);
    *m.hair_records.borrow_mut() = Some((stamp, entries.clone()));
    entries
}

/// Files to look at, each with its set where that is known.
pub(super) type Files = Vec<(Option<String>, PathBuf)>;

impl PendingHair {
    /// Only a write in the main folder can change a layout, including one discovered after Review.
    pub(super) fn after_run(mut self, export: &super::export::ExportModel) -> Self {
        use super::export::RowState;
        if !self.packed_before.is_empty() {
            let mut packed = Alike::default();
            for n in self.packed_before.drain(..) {
                packed.push(&n.with_extension("json"), ());
            }
            let written = export.rows.iter().filter(|r| {
                !r.also && matches!(r.state, RowState::Done { .. } | RowState::Copied(_))
            });
            let paths = written.filter_map(|r| export.outputs.get(&r.job_key).map(Path::new));
            let changed = paths.filter(|n| packed.get(&n.with_extension("json")).is_some());
            self.packed_before.extend(changed.map(Path::to_path_buf));
        }
        self
    }

    /// The JSON files Review lists, relative to `root`.
    pub(super) fn expected(&self) -> Vec<String> {
        let listed = self.listed.iter();
        listed.filter_map(|p| data_rel(&self.root, p)).collect()
    }

    /// Set `listed`: every JSON the run may write or fail, each decided at the end of the export. It reads no DDS: a file
    /// is taken for the type the manifest records at it, or for the one its texture is planned as, since the run may
    /// write it or leave it (refused, cancelled, or another program's).
    pub(super) fn list(
        &mut self,
        m: &AppModel,
        shas: &BTreeMap<String, String>,
        entries: &BTreeMap<String, ManifestEntry>,
    ) {
        let certain = |r: &HairRow| r.expected && !r.gone;
        let mut planned: Alike<Subtype> = Alike::default();
        let mut recorded = HashMap::new();
        let mut packed = self.recorded_packed(entries.values());
        if !self.rows.iter().all(certain) || !packed.is_empty() {
            #[cfg(feature = "test-hooks")]
            super::count_item_scans(m.items.len());
            let all = !m.leaves_sets_out();
            for i in &m.items {
                let Some(j) = &i.job else {
                    continue;
                };
                let in_run = all || m.item_in_run(i);
                match is_normal(j) && in_run {
                    true => self.owned.push(&j.output, ()),
                    false => self.left_out.push(&j.output, ()),
                }
                if in_run && matches!(j.status, JobStatus::Ready) {
                    planned.push(&j.output, j.profile.subtype);
                }
            }
            // Review only knows the excluded outputs after the item scan. Keep the first manifest sweep.
            packed.retain(|r| self.left_out.get(&r.normal).is_none());
            let at = |e: &ManifestEntry| -> PathBuf {
                self.manifest_root.join(&e.output).components().collect()
            };
            recorded.extend(entries.values().filter_map(|e| Some((at(e), e.subtype()?))));
        }
        let may = |r: &HairRow| {
            let last = record_for(shas, &r.json);
            // A gone texture's DDS may have been replaced even where the recorded type would leave its JSON alone.
            let unknown = || self.due(&mut |_| Ok(None), r, last, &mut vec![]);
            if r.gone && !matches!(unknown(), Due::Nothing) {
                return true;
            }
            // Whether the normal, and the flow, are the planned one.
            [(false, false), (false, true), (true, false), (true, true)]
                .into_iter()
                .any(|(new_normal, new_flow)| {
                    let mut on_disk = |p: &Path| {
                        let new = if p == r.normal { new_normal } else { new_flow };
                        let old = || recorded.get(p).filter(|_| p.exists());
                        Ok(planned.get(p).filter(|_| new).or_else(old).copied())
                    };
                    let due = self.due(&mut on_disk, r, last, &mut vec![]);
                    !matches!(due, Due::Nothing)
                })
        };
        let mut listed = vec![];
        let mut destinations = Destinations::default();
        for r in self.rows.iter().chain(&packed) {
            if certain(r) || may(r) {
                destinations.push(&mut listed, r, r.json.clone());
            }
        }
        self.listed = listed;
    }

    /// Each JSON the export can write as far as the disk tells before the run, with its set (Note PX): those Review
    /// ([`Self::list`], asked first) is sure or unsure of for a texture, that of each normal on disk with a packed flow,
    /// one only the manifest names included, and for a normal no texture writes what the finisher would do now. A normal
    /// that can't be read counts, since the run can still read it. `None` when `stopped` says so, which is asked before
    /// each normal that is read.
    pub(super) fn foreseen(
        &self,
        entries: &BTreeMap<String, ManifestEntry>,
        shas: &BTreeMap<String, String>,
        stopped: &dyn Fn() -> bool,
    ) -> Option<Files> {
        let recorded = self.recorded_packed(entries.values());
        let mut read = self.reader(entries);
        let mut out = vec![];
        let mut destinations = Destinations::default();
        for r in self.rows.iter().chain(&recorded) {
            if r.gone || !self.listed.contains(&r.json) {
                if stopped() {
                    return None;
                }
                // The run writes no such normal, so what is on disk now decides.
                let keep = match r.gone {
                    true => {
                        let last = record_for(shas, &r.json);
                        let due = self.due(&mut read, r, last, &mut vec![]);
                        !matches!(due, Due::Nothing)
                    }
                    false => matches!(read(&r.normal), Ok(Some(Subtype::HairNormalFlow)) | Err(_)),
                };
                if !keep {
                    continue;
                }
            }
            let file = (r.set.as_deref().map(str::to_owned), r.json.clone());
            destinations.push(&mut out, r, file);
        }
        Some(out)
    }

    /// The records of the folder the normals are in; `Err` in the engine's words.
    pub(super) fn records(&self) -> Result<BTreeMap<String, ManifestEntry>, EngineError> {
        let manifest = Manifest::at(&self.manifest_root);
        let failed = |e| EngineError::Fatal(format!("manifest {}: {e}", manifest.path().display()));
        manifest.read().map_err(failed)
    }

    /// The refusal of each JSON that can't name its flow map, with that map's output (Note PX).
    pub(super) fn refusals(&self) -> impl Iterator<Item = (Omission, &Path)> {
        self.rows
            .iter()
            .filter_map(|r| Some((r.refusal()?, r.flow.as_ref()?.0.as_path())))
    }

    /// The JSON of each row one is expected of.
    pub(super) fn rows_due(&self) -> impl Iterator<Item = &Path> {
        let due = self.rows.iter().filter(|r| r.expected);
        due.map(|r| r.json.as_path())
    }

    /// Packed normals the manifest records that no row names: one the run found after Review, or one an earlier export
    /// left beside a set that has no flow any more. Not one that another record of the same file (a name that differs only
    /// in case) calls another type with the same bytes: the hash cannot tell which of the two was written last.
    fn recorded_packed<'a>(
        &self,
        entries: impl Iterator<Item = &'a ManifestEntry> + Clone,
    ) -> Vec<HairRow> {
        if self.note_only {
            return vec![];
        }
        let mut known = Alike::default();
        self.rows.iter().for_each(|r| known.push(&r.normal, ()));
        let path = |e: &ManifestEntry| self.manifest_root.join(&e.output);
        let packed = |e: &ManifestEntry| e.subtype().is_some_and(Subtype::is_packed_hair);
        let mut others = None;
        entries
            .clone()
            .filter(|e| packed(e))
            .filter_map(|e| {
                let p: PathBuf = path(e).components().collect();
                let looked_at = below(&self.root, &p)
                    && known.get(&p).is_none()
                    && self.left_out.get(&p).is_none();
                if !looked_at {
                    return None;
                }
                // The fold can join distinct files. Only a matching spelling or file identity rules a candidate out.
                let index = others.get_or_insert_with(|| {
                    let mut index = HashMap::new();
                    for o in entries.clone().filter(|o| !packed(o)) {
                        let other = path(o);
                        let key = (path_key(&other), o.output_sha256.as_deref());
                        index.entry(key).or_insert_with(Vec::new).push(other);
                    }
                    index
                });
                let key = (path_key(&p), e.output_sha256.as_deref());
                let ambiguous = index.get(&key).is_some_and(|paths| {
                    paths
                        .iter()
                        .any(|o| *o == p || one_regular_file(o, &p).unwrap_or(false))
                });
                (!ambiguous).then_some(p)
            })
            .map(|normal| HairRow {
                set: None,
                json: normal.with_extension("json"),
                normal,
                writer: None,
                aliases: vec![],
                gone: true,
                flow: None,
                expected: false,
                refused: false,
            })
            .collect()
    }

    /// The sub-type Tessalith wrote at `p`, for a file below the main export folder.
    fn on_disk(
        &self,
        entries: &BTreeMap<String, ManifestEntry>,
        p: &Path,
    ) -> std::io::Result<Option<Subtype>> {
        if !below(&self.root, p) {
            return Ok(None);
        }
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::HairFileReads);
        written_subtype(entries, &self.manifest_root, p)
    }

    /// What row `r`'s JSON must say for the files on disk now, or `None` to leave it. `recorded`: the hash of the JSON
    /// Tessalith wrote there before.
    fn state(
        &self,
        on_disk: &mut dyn FnMut(&Path) -> Result<Option<Subtype>, String>,
        r: &HairRow,
        recorded: Option<&str>,
        notes: &mut Vec<String>,
    ) -> Result<Option<HairState>, String> {
        // A partial run cannot tell whether a JSON of no texture still names its flow, but a "packed" one is wrong here.
        let clears = recorded.is_some() && (!r.gone || !self.partial || was_packed(recorded));
        let cleared = clears.then_some(HairState::Cleared);
        match on_disk(&r.normal)? {
            // A partial run starts no flag for a normal no set owns: it only corrects an old one (PP10).
            Some(Subtype::HairNormalFlow)
                if r.gone
                    && self.partial
                    && self.owned.get(&r.normal).is_none()
                    && !was_packed(recorded) =>
            {
                return Ok(None)
            }
            Some(Subtype::HairNormalFlow) => return Ok(Some(HairState::Packed)),
            Some(st) if takes_flow(st) => {}
            // It takes no flow, whatever Tessalith's JSON said before.
            Some(Subtype::Msn) => return Ok(cleared),
            // Beside any other type (a complex material) the JSON is another kind's.
            Some(_) => return Ok(None),
            None => {
                if !r.gone && recorded.is_some() && r.json.exists() {
                    notes.push(format!(
                        "{}: hair JSON left as it is: {} is missing or not the file Tessalith recorded writing",
                        r.json.display(),
                        r.normal.display()
                    ));
                }
                return Ok(None);
            }
        }
        if let Some((output, game_path)) = &r.flow {
            if on_disk(output)?.is_some_and(Subtype::is_hair_flow) {
                match game_path {
                    Ok(flow) => return Ok(Some(HairState::Separate { flow: flow.clone() })),
                    Err(why) => notes.push(format!(
                        "{}: flow map not named in the hair JSON: {why}",
                        output.display()
                    )),
                }
            }
        }
        Ok(cleared)
    }

    /// What the export makes of row `r`'s JSON, as [`Self::state`].
    fn due(
        &self,
        on_disk: &mut dyn FnMut(&Path) -> Result<Option<Subtype>, String>,
        r: &HairRow,
        recorded: Option<&str>,
        notes: &mut Vec<String>,
    ) -> Due {
        const WHY: &str = "its normal or flow map is not on disk as Tessalith exported it";
        match self.state(on_disk, r, recorded, notes) {
            Ok(Some(state)) => Due::Text(sidecar_text(&state)),
            Ok(None) => {
                // Beside another type of file that a gone texture left, the JSON is another kind's; with no JSON there is
                // nothing left to correct.
                let other = r.gone
                    && (matches!(on_disk(&r.normal), Ok(Some(_)))
                        || matches!(r.json.try_exists(), Ok(false)));
                match r.expected && !other {
                    true => Due::Not(WHY.into()),
                    false => Due::Nothing,
                }
            }
            Err(e) => Due::Unread(e),
        }
    }

    /// [`Self::on_disk`] that hashes each file once: the normals of one set share its flow map.
    fn reader<'a>(
        &'a self,
        entries: &'a BTreeMap<String, ManifestEntry>,
    ) -> impl FnMut(&Path) -> Result<Option<Subtype>, String> + 'a {
        let mut types: HashMap<PathBuf, Result<Option<Subtype>, String>> = HashMap::new();
        move |p: &Path| {
            let read = || self.on_disk(entries, p).map_err(|e| e.to_string());
            types.entry(p.to_path_buf()).or_insert_with(read).clone()
        }
    }

    /// What the next export makes of each JSON (Note PX), with the [`Self::records`] that [`Self::foreseen`] had and the
    /// hashes `recorded`. `None`: it follows a texture that `changes`, so that run decides. All of it is `None` when
    /// `stopped` says so, which is asked before each texture that is read; the run's own finisher never asks (Note PP).
    pub(super) fn dues(
        &self,
        entries: &BTreeMap<String, ManifestEntry>,
        recorded: &BTreeMap<String, String>,
        changes: &dyn Fn(&Path) -> bool,
        stopped: &dyn Fn() -> bool,
    ) -> Option<Vec<(PathBuf, Option<Due>)>> {
        let shas = normalized_records(recorded);
        let mut read = self.reader(entries);
        let mut out = vec![];
        let mut destinations = Destinations::default();
        let packed = self.recorded_packed(entries.values());
        for r in self.rows.iter().chain(&packed) {
            let mut by_run = false;
            let mut on_disk = |p: &Path| match changes(p) {
                true => {
                    by_run = true;
                    Ok(None)
                }
                // The row this makes is wrong, and goes with the rest.
                false if stopped() => Ok(None),
                false => read(p),
            };
            let last = record_for(&shas, &r.json);
            let due = self.due(&mut on_disk, r, last, &mut vec![]);
            // A spelling with nothing due must not replace the one foreseen for this file.
            if by_run || !matches!(due, Due::Nothing) {
                destinations.push(&mut out, r, (r.json.clone(), (!by_run).then_some(due)));
            }
            if stopped() {
                return None;
            }
        }
        Some(out)
    }
}

impl super::json_finish::Guarded for PendingHair {
    const NAME: &'static str = "Hair JSON";
    const KIND: super::review::JsonKind = super::review::JsonKind::Hair;
    const GATE: Option<engine::also::Phase> = None;
    const AFTER_ANY_END: bool = true;
    fn targets(&self) -> Vec<(Option<String>, PathBuf)> {
        vec![]
    }
    // shortcut: hashing hair DDS files can pause the UI at export end. Small hair projects pay once per distinct
    // path and Review reads no DDS bytes. Move hashing to the worker when a project has hundreds of hair sets.
    fn write(
        &self,
        recorded: &BTreeMap<String, String>,
        approvals: &super::json_finish::Approvals,
        fin: &mut super::export::Finishing,
        done: &mut Vec<PathBuf>,
    ) -> BTreeMap<String, String> {
        use super::json_finish::{approved_for, guarded_write};
        let mut out = normalized_records(recorded);
        let failed = |r: &HairRow, why: &str| {
            let set = r.set.as_deref();
            FileOutcome::new(FileKind::Hair, set, &r.json, FileState::Failed).because(why)
        };
        let manifest = Manifest::at(&self.manifest_root);
        let entries = match manifest.read() {
            Err(_) if self.note_only => return out,
            Ok(e) => e,
            Err(e) => {
                let why = format!("{}: {e}", manifest.path().display());
                fin.notes.push(format!("Hair JSON not written: {why}"));
                let expected = self.rows.iter().filter(|r| r.expected);
                let before = fin.files.len();
                fin.files.extend(expected.map(|r| failed(r, &why)));
                fin.omissions
                    .extend(self.rows.iter().filter_map(HairRow::refusal));
                // A JSON that only the manifest names is unknown now, so the manifest stands for it.
                if fin.files.len() == before {
                    let path = manifest.path();
                    fin.files.push(
                        FileOutcome::new(FileKind::Hair, None, path, FileState::Failed)
                            .because(why),
                    );
                }
                return out;
            }
        };
        let mut on_disk = self.reader(&entries);
        let before = done.len();
        for r in self
            .rows
            .iter()
            .chain(&self.recorded_packed(entries.values()))
        {
            let last = record_for(&out, &r.json).map(str::to_owned);
            let text = match self.due(&mut on_disk, r, last.as_deref(), &mut fin.notes) {
                Due::Text(text) => text,
                due @ (Due::Not(_) | Due::Nothing) => {
                    if let Due::Not(why) = due {
                        fin.files.push(failed(r, &why));
                    }
                    // Not at the export's start: a packed normal on disk still gets its JSON.
                    fin.omissions.extend(r.refusal());
                    continue;
                }
                Due::Unread(e) => {
                    fin.notes
                        .push(format!("{}: hair JSON not written: {e}", r.json.display()));
                    fin.files.push(failed(r, &e));
                    continue;
                }
            };
            let approved = approved_for(approvals, &r.json);
            let kind = super::review::JsonKind::Hair;
            let set = r.set.as_deref();
            let file = guarded_write(&r.json, &text, kind, set, approved, &mut out, fin);
            fin.add(file, done);
        }
        for normal in &self.packed_before {
            let json = normal.with_extension("json");
            let ordinary = matches!(
                on_disk(normal),
                Ok(Some(st)) if !st.is_packed_hair() && slot_kind(st) == Some(SlotKind::Normal)
            );
            if ordinary && record_for(&out, &json).is_none() && says_packed(&json) {
                fin.notes.push(format!(
                    "{}: it says normal_flow, but {} no longer holds the flow. Tessalith has no record of writing it, so it is left as it is",
                    json.display(),
                    normal.display()
                ));
            }
        }
        let written = done.len() - before;
        if written > 0 {
            fin.notes.push(format!(
                "Hair JSON written: {written} file{} under {}",
                if written == 1 { "" } else { "s" },
                self.root.display()
            ));
        }
        out
    }
    fn current(&self) -> Vec<PathBuf> {
        vec![]
    }
    const TABLE: crate::sets_doc::HashTable = crate::sets_doc::HashTable::Hair;
    fn planned(&self, _: &dyn Fn(&Path) -> bool) -> Vec<super::json_finish::PlannedFolder> {
        // The run decides every text: it follows what the run leaves on disk.
        let files = self.listed.iter().map(|p| (p.clone(), None)).collect();
        vec![(self.root.clone(), files)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(root: &Path) -> PendingHair {
        PendingHair {
            root: root.into(),
            manifest_root: root.into(),
            rows: vec![],
            left_out: Alike::default(),
            owned: Alike::default(),
            partial: false,
            listed: vec![],
            packed_before: vec![],
            note_only: false,
        }
    }

    #[test]
    fn dues_keep_one_result_per_removed_json_and_skip_a_spelling_with_nothing_due() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut p = pending(root);
        let [a, b] = ["X_n.json", "x_n.json"].map(|name| root.join(name));
        std::fs::write(&a, "{}").unwrap();
        let separate = !b.try_exists().unwrap();
        if separate {
            std::fs::write(&b, "{}").unwrap();
        }
        for json in [&a, &b] {
            p.rows.push(HairRow {
                set: None,
                json: json.clone(),
                normal: json.with_extension("dds"),
                writer: None,
                aliases: vec![],
                gone: true,
                flow: None,
                expected: true,
                refused: false,
            });
        }
        let due = |p: &PendingHair| {
            p.dues(&BTreeMap::new(), &BTreeMap::new(), &|_| false, &|| false)
                .unwrap()
        };
        assert_eq!(due(&p).len(), if separate { 2 } else { 1 });
        // In a partial run only the first record says packed.
        p.partial = true;
        p.rows[1].expected = false;
        let files = due(&p);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, a);
        assert!(matches!(files[0].1, Some(Due::Not(_))));
    }

    #[test]
    fn packed_candidates_take_at_most_two_passes_over_the_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let manifest = Manifest::at(root);
        std::fs::create_dir_all(manifest.path().parent().unwrap()).unwrap();
        let mut text = String::new();
        for i in 0..300 {
            let subtype = if i % 3 == 0 {
                "hair_normal_flow"
            } else {
                "normal"
            };
            let line = json!({
                "schema": engine::manifest::MANIFEST_SCHEMA, "spelling": "exact",
                "output": format!("hair/{i}_n.dds"), "profile": {"subtype": subtype},
                "output_sha256": "same"
            });
            text.push_str(&line.to_string());
            text.push('\n');
        }
        std::fs::write(manifest.path(), text).unwrap();
        let entries = manifest.read().unwrap();
        let p = pending(root);
        let visits = std::cell::Cell::new(0);
        let rows = p.recorded_packed(entries.values().inspect(|_| visits.set(visits.get() + 1)));
        let got: HashSet<_> = rows.iter().map(|r| r.json.clone()).collect();
        let want = (0..300)
            .step_by(3)
            .map(|i| root.join(format!("hair/{i}_n.json")))
            .collect();
        assert_eq!(got, want);
        assert!(
            visits.get() <= 2 * entries.len(),
            "{} records visited",
            visits.get()
        );
    }
}
