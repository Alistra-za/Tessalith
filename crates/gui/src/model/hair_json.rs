//! The JSON beside an exported hair normal that tells PGPatcher (PR 905) whether the normal holds the flow or which flow
//! map to use (Note PP). It describes the `_n.dds` on disk, never the plan: the plan only names the files to look at.
//! No egui types.
use super::cs_skin_json::rebased_game_path;
use super::helpers::is_hair;
use super::history::{normalized_records, one_regular_file, record_for, under_root};
use super::sets::{slot_kind, views, SlotKind};
use super::xpmf_json::data_rel;
use super::AppModel;
use engine::config::{Subtype, Target};
use engine::manifest::{written_subtype, Manifest, ManifestEntry};
use engine::policy::ResolvedJob;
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
    json: PathBuf,
    normal: PathBuf,
    /// The item that writes `normal`; `None` when no texture of the project does (a recorded JSON of an earlier export).
    item: Option<String>,
    /// The separate flow's output and its game path, or why it has none.
    flow: Option<(PathBuf, Result<String, String>)>,
    /// Review lists it: the plan leads to a JSON, or one is recorded.
    expected: bool,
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
    let writers: HashMap<String, (&str, &ResolvedJob)> = m
        .items
        .iter()
        .filter_map(|i| {
            let j = i.job.as_ref()?;
            Some((path_key(&j.output), (i.key.as_str(), j)))
        })
        .collect();
    let under = under_root(&root);
    for json in shas.keys().filter_map(|k| under(k)) {
        // The user can edit the record: a key naming a DDS would have it overwritten with JSON text.
        let names_json = below(&root, &json) && json.extension().is_some_and(|e| e == "json");
        if !names_json || !seen.insert(path_key(&json)) {
            continue;
        }
        let normal = json.with_extension("dds");
        let writer = writers.get(&path_key(&normal));
        rows.push(HairRow {
            item: writer.map(|(k, _)| k.to_string()),
            json,
            normal: writer.map_or(normal, |(_, j)| j.output.clone()),
            flow: None,
            expected: writer
                .is_none_or(|(_, j)| slot_kind(j.profile.subtype) == Some(SlotKind::Normal)),
        });
    }
    rows
}

/// A normal that can hold or name a flow; a model-space one has no room for it.
fn takes_flow(st: Subtype) -> bool {
    slot_kind(st) == Some(SlotKind::Normal) && st != Subtype::Msn
}

/// The rows of the sets on cs: each own `_n` of a Hair set that has a separate flow, and each output typed Hair normal +
/// flow whatever its set's shader. One planned as a type that takes no flow has a row too: a blocked file keeps the type
/// it has on disk. A Hair normal with neither gets a JSON only for what an earlier export left, which
/// `write` finds in the manifest and `build_plan` in the hash record.
fn set_rows(
    m: &AppModel,
    root: &Path,
    shas: &BTreeMap<String, String>,
    rows: &mut Vec<HairRow>,
    seen: &mut HashSet<String>,
) {
    let job = |k: &str| m.item(k).and_then(|i| i.job.as_ref());
    for v in views(m).iter() {
        let flow = is_hair(v)
            .then(|| {
                let mut jobs = v.members.iter().filter_map(|k| job(k));
                jobs.find(|j| j.profile.subtype == Subtype::Flow)
            })
            .flatten();
        // `outputs` holds the set's own files, also one a borrow hides, and never a borrowed one.
        for (kind, key, _) in &v.outputs {
            let Some(j) = job(key).filter(|_| *kind == Some(SlotKind::Normal)) else {
                continue;
            };
            let packed = j.profile.subtype == Subtype::HairNormalFlow;
            if !packed && flow.is_none() {
                continue;
            }
            let json = j.output.with_extension("json");
            if !seen.insert(path_key(&json)) {
                continue;
            }
            let flow = flow.map(|f| (f.output.clone(), flow_path(root, f)));
            rows.push(HairRow {
                expected: packed
                    || record_for(shas, &json).is_some()
                    || (takes_flow(j.profile.subtype) && matches!(flow, Some((_, Ok(_))))),
                json,
                normal: j.output.clone(),
                item: Some(key.clone()),
                flow,
            });
        }
    }
}

/// Whether the hash recorded for a JSON is that of `HairState::Packed`'s text.
fn was_packed(recorded: Option<&str>) -> bool {
    recorded == Some(&sha256_hex(sidecar_text(&HairState::Packed).as_bytes()))
}

/// Whether `json` holds the very text of `HairState::Packed`: one whose hash record timed out (Note LY13), or the user's.
fn says_packed(json: &Path) -> bool {
    let text = sidecar_text(&HairState::Packed);
    std::fs::metadata(json).is_ok_and(|m| m.len() == text.len() as u64)
        && std::fs::read(json).is_ok_and(|b| b == text.as_bytes())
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

/// What an export about to start looks at once it has ended.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingHair {
    /// The main export folder: game paths and records are read under it.
    pub root: PathBuf,
    /// The folder of the run's manifest: below `root` for a project opened inside `textures`.
    manifest_root: PathBuf,
    rows: Vec<HairRow>,
    /// `path_key` of the outputs of textures outside the run, whose JSON stays as it is.
    left_out: HashSet<String>,
    /// The run leaves sets out, so a recorded JSON of no texture may belong to one of them.
    partial: bool,
}

/// A recorded JSON whose name differs from its writer's output only in the fold takes the writer's spelling, which the
/// manifest has, when both name one file; otherwise it is another file's, which no texture writes. Asked per export, not
/// in the cached plan: the disk decides.
fn as_on_disk(mut r: HairRow) -> HairRow {
    let named = r.normal.with_extension("json");
    if named != r.json {
        if one_regular_file(&r.json, &named).unwrap_or(false) {
            r.json = named;
        } else {
            r.normal = r.json.with_extension("dds");
            r.item = None;
            r.expected = true;
        }
    }
    r
}

/// `None` without an opened folder or its project document.
pub(super) fn prepare(m: &AppModel) -> Option<PendingHair> {
    let opened = m.root.as_ref()?;
    m.sets_doc.as_ref()?;
    let plan = plan(m);
    let left_out = if m.leaves_sets_out() {
        let out = m.items.iter().filter(|i| !m.item_in_run(i));
        out.filter_map(|i| Some(path_key(&i.job.as_ref()?.output)))
            .collect()
    } else {
        HashSet::new()
    };
    let root = m.output_root();
    let partial = !m.reports_orphans();
    let shas = normalized_records(&m.sets_doc.as_ref()?.hair_shas());
    let rows = plan.iter().cloned().map(as_on_disk).map(|mut r| {
        // A gone texture's deleted JSON comes back only when `state` would write it: Review must not promise it.
        if r.item.is_none() && !r.json.exists() {
            r.expected = r.normal.exists() && (!partial || was_packed(record_for(&shas, &r.json)));
        }
        r
    });
    let rows = rows.filter(|r| match &r.item {
        Some(k) => m.item(k).is_some_and(|i| m.item_in_run(i)),
        None => true,
    });
    Some(PendingHair {
        manifest_root: engine::discover::effective_output_root(opened, &root),
        rows: rows.collect(),
        left_out,
        partial,
        root,
    })
}

impl PendingHair {
    /// The JSON files Review lists, relative to `root`.
    pub(super) fn expected(&self) -> Vec<String> {
        let rows = self.rows.iter().filter(|r| r.expected);
        rows.filter_map(|r| data_rel(&self.root, &r.json)).collect()
    }

    /// Normals the manifest records that no row names: a packed one the run found after Review or an earlier export left
    /// beside a set that has no flow any more, and one with an unrecorded JSON that says "packed" (`says_packed`).
    fn recorded_normals(&self, entries: &BTreeMap<String, ManifestEntry>) -> Vec<HairRow> {
        let known: HashSet<String> = self.rows.iter().map(|r| path_key(&r.normal)).collect();
        entries
            .values()
            .filter_map(|e| Some((e.subtype().filter(|st| takes_flow(*st))?, e)))
            .map(|(st, e)| (st, self.manifest_root.join(&e.output)))
            .map(|(st, p)| (st, p.components().collect::<PathBuf>()))
            .filter(|(st, p)| {
                let key = path_key(p);
                below(&self.root, p)
                    && !known.contains(&key)
                    && !self.left_out.contains(&key)
                    && (*st == Subtype::HairNormalFlow || says_packed(&p.with_extension("json")))
            })
            .map(|(_, p)| p)
            .map(|normal| HairRow {
                json: normal.with_extension("json"),
                normal,
                item: None,
                flow: None,
                expected: false,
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
        match on_disk(&r.normal)? {
            Some(Subtype::HairNormalFlow) => return Ok(Some(HairState::Packed)),
            Some(st) if takes_flow(st) => {}
            // It takes no flow, so whatever Tessalith's JSON said before is wrong now.
            Some(Subtype::Msn) => return Ok(recorded.map(|_| HairState::Cleared)),
            // Beside any other type (a complex material) the JSON is another kind's.
            Some(_) => return Ok(None),
            None => {
                if r.item.is_some() && recorded.is_some() && r.json.exists() {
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
            if on_disk(output)? == Some(Subtype::Flow) {
                match game_path {
                    Ok(flow) => return Ok(Some(HairState::Separate { flow: flow.clone() })),
                    Err(why) => notes.push(format!(
                        "{}: flow map not named in the hair JSON: {why}",
                        output.display()
                    )),
                }
            }
        }
        // A partial run cannot tell whether a JSON of no texture still names its flow, but a "packed" one is wrong here.
        let clears = match recorded {
            Some(_) => r.item.is_some() || !self.partial || was_packed(recorded),
            // Never a claim to the file: `guarded_write` refuses it and lists it for Overwrite.
            None => says_packed(&r.json),
        };
        Ok(clears.then_some(HairState::Cleared))
    }
}

impl super::json_finish::Guarded for PendingHair {
    const NAME: &'static str = "Hair JSON";
    const GATE: Option<engine::also::Phase> = None;
    const AFTER_ANY_END: bool = true;
    fn has_files(&self) -> bool {
        !self.rows.is_empty()
    }
    // shortcut: each row's normal and flow are read and hashed on the UI thread, once per export, and each other recorded
    // normal costs one look for a JSON; move it to the export worker when a project has hundreds of hair sets.
    fn write(
        &self,
        recorded: &BTreeMap<String, String>,
        approvals: &super::json_finish::Approvals,
        notes: &mut Vec<String>,
        refused: &mut Vec<super::export::NotWrittenRow>,
        done: &mut Vec<PathBuf>,
    ) -> BTreeMap<String, String> {
        use super::json_finish::{approved_for, guarded_write};
        let mut out = normalized_records(recorded);
        let manifest = Manifest::at(&self.manifest_root);
        let entries = match manifest.read() {
            Ok(e) => e,
            Err(e) => {
                notes.push(format!(
                    "Hair JSON not written: {}: {e}",
                    manifest.path().display()
                ));
                return out;
            }
        };
        // The normals of one set share its flow map: each file is hashed once.
        let mut types: HashMap<PathBuf, Result<Option<Subtype>, String>> = HashMap::new();
        let mut on_disk = |p: &Path| {
            let read = || self.on_disk(&entries, p).map_err(|e| e.to_string());
            types.entry(p.to_path_buf()).or_insert_with(read).clone()
        };
        let before = done.len();
        for r in self.rows.iter().chain(&self.recorded_normals(&entries)) {
            let last = record_for(&out, &r.json).map(str::to_owned);
            let state = match self.state(&mut on_disk, r, last.as_deref(), notes) {
                Ok(Some(s)) => s,
                Ok(None) => continue,
                Err(e) => {
                    notes.push(format!("{}: hair JSON not written: {e}", r.json.display()));
                    continue;
                }
            };
            let approved = approved_for(approvals, &r.json);
            let kind = super::review::JsonKind::Hair;
            let text = sidecar_text(&state);
            if guarded_write(&r.json, &text, kind, approved, &mut out, notes, refused) {
                done.push(r.json.clone());
            }
        }
        let written = done.len() - before;
        if written > 0 {
            notes.push(format!(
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
        let files = self.rows.iter().filter(|r| r.expected);
        // The run decides every text: it follows what the run leaves on disk.
        let files = files.map(|r| (r.json.clone(), None)).collect();
        vec![(self.root.clone(), files)]
    }
}
