//! PGPatcher complex material JSON (complex material design 2026-10-14): the `[sets.cm]` block, which members get
//! `<texture>.json`, its text, the export hooks and the card's warnings. No egui types.
use super::cs_pbr::{valid_value, FieldKind};
use serde_json::{json, Map, Value as Json};
use toml_edit::TableLike;

/// The type PGPatcher reads for a key (`complex_material.schema.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmKind {
    Bool,
    Num,
    Rgb,
}

/// One schema key: its type and the card's hint while it is unset (design §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CmKey {
    pub name: &'static str,
    pub kind: CmKind,
    pub hint: &'static str,
}

const fn k(name: &'static str, kind: CmKind, hint: &'static str) -> CmKey {
    CmKey { name, kind, hint }
}

/// The schema's keys in schema order. `$schema` is written by the writer, never stored.
pub const KEYS: [CmKey; 6] = [
    k(
        "specular_enabled",
        CmKind::Bool,
        "PGPatcher: on if the _m has gloss (G), else the mesh's",
    ),
    k("specular_color", CmKind::Rgb, "PGPatcher: 1, 1, 1"),
    k("specular_strength", CmKind::Num, "PGPatcher: 1"),
    k(
        "glossiness",
        CmKind::Num,
        "PGPatcher: keeps the mesh's value",
    ),
    k("environment_map_scale", CmKind::Num, "PGPatcher: 1"),
    k(
        "dynamic_cubemap",
        CmKind::Bool,
        "PGPatcher: on (dynamic cubemap)",
    ),
];

/// PGPatcher 2.3.1's `disabled` (Note GE9): a known key, read and written when set by hand, with no card control
/// (the card draws `KEYS`).
static DISABLED: CmKey = k("disabled", CmKind::Bool, "PGPatcher: off");

pub fn key(name: &str) -> Option<&'static CmKey> {
    KEYS.iter()
        .chain(std::iter::once(&DISABLED))
        .find(|k| k.name == name)
}

/// Whether `v` has the type PGPatcher reads. A colour is exactly three numbers: 2.x ignores anything else (1.2.0
/// crashed on it).
pub fn valid(kind: CmKind, v: &Json) -> bool {
    match kind {
        CmKind::Bool => v.is_boolean(),
        CmKind::Num => valid_value(FieldKind::Num, v),
        CmKind::Rgb => valid_value(FieldKind::Rgb, v),
    }
}

/// The value a key takes when its box is ticked (design §5). Glossiness 80 is the schema example, never a mesh's (D10).
pub fn first_value(k: &CmKey) -> Json {
    match k.kind {
        CmKind::Bool => json!(true),
        CmKind::Rgb => json!([1.0, 1.0, 1.0]),
        CmKind::Num if k.name == "glossiness" => json!(80.0),
        CmKind::Num => json!(1.0),
    }
}

/// `[sets.cm]` as read (design §3).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CmBlock {
    /// Write the JSON on export. Absent, `false` or not a bool is off.
    pub export: bool,
    /// Set keys with a usable value, as read.
    pub values: Map<String, Json>,
    /// Known keys (`export` included) with the wrong type: kept in the file, warned about, not exported.
    pub bad: Vec<String>,
}

/// Reads a `[sets.cm]` table. Unknown keys stay in the file and are never exported (the schema forbids them).
pub(crate) fn block_of(t: &dyn TableLike) -> CmBlock {
    let mut b = CmBlock::default();
    for (name, item) in t.iter() {
        let v = crate::project::toml_to_json(item);
        if name == "export" {
            match v {
                Some(Json::Bool(on)) => b.export = on,
                _ => b.bad.push(name.to_string()),
            }
        } else if let Some(k) = key(name) {
            match v.filter(|v| valid(k.kind, v)) {
                Some(v) => {
                    b.values.insert(name.to_string(), v);
                }
                None => b.bad.push(name.to_string()),
            }
        }
    }
    b
}

use super::AppModel;
use crate::sets_doc::{first_entries, SetEntry, SetsDoc};
use engine::sets::{fold_id, same_id};

impl AppModel {
    /// Set `set`'s `[sets.cm]` block, as the document holds it.
    pub fn cm_block(&self, set: &str) -> Option<CmBlock> {
        #[cfg(feature = "test-hooks")]
        self.doc_block_reads.set(self.doc_block_reads.get() + 1);
        self.sets_doc
            .as_ref()?
            .entries()
            .iter()
            .find(|e| same_id(&e.id, set))?
            .cm
            .clone()
    }

    /// One undoable edit of `[sets.cm]`. Nothing is planned: the block never changes a job.
    fn cm_edit(
        &mut self,
        set: &str,
        label: &str,
        merge: Option<String>,
        f: impl FnOnce(&mut SetsDoc, &str),
    ) {
        if !self.sets_editable() {
            return;
        }
        let s = set.to_string();
        self.edit_docs(label, merge, false, move |_, d| f(d, &s));
    }

    /// Set (or with `None` remove) key `key` of `[sets.cm]`. Drags of one key merge into one undo step.
    pub fn set_cm_value(&mut self, set: &str, key: &str, v: Option<Json>) {
        let merge = super::history::merge_key(v.as_ref(), format!("{set}:cm:{key}"));
        let k = key.to_string();
        self.cm_edit(set, &format!("Change {key}"), merge, move |d, s| {
            d.set_cm_value(s, &k, v)
        });
    }

    pub fn set_cm_export(&mut self, set: &str, on: bool) {
        let label = if on {
            "Export complex material JSON"
        } else {
            "Stop exporting complex material JSON"
        };
        self.cm_edit(set, label, None, move |d, s| d.set_cm_export(s, on));
    }
}

use super::cs_pbr::floats;
use super::sets::{views, SetView};
use engine::config::Subtype;
use engine::shader::Shader;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The schema's `$id`, written as `$schema` (D6). PGPatcher ignores it; editors use it.
pub const SCHEMA_URL: &str =
    "https://raw.githubusercontent.com/hakasapl/PGPatcher/main/schema/complex_material.schema.json";

/// The file's text (design §6): `$schema`, then the block's well-typed known keys, every number a float. serde_json
/// pretty (2-space indent, keys sorted, so `$schema` comes first) and a final newline.
pub fn to_text(values: &Map<String, Json>) -> String {
    let mut obj = Map::new();
    obj.insert("$schema".into(), json!(SCHEMA_URL));
    for (k, v) in values {
        if key(k).is_some_and(|f| valid(f.kind, v)) {
            obj.insert(k.clone(), floats(v));
        }
    }
    let mut s = serde_json::to_string_pretty(&Json::Object(obj)).expect("JSON values serialise");
    s.push('\n');
    s
}

/// The set's complex `_m` members, as item keys (design §4): resolved `complex_material`, or `envmask` in a set whose
/// shader (the choice, else the engine's pick) is Complex Material.
pub fn cm_members(m: &AppModel, v: &SetView) -> Vec<String> {
    v.members
        .iter()
        .filter(|k| {
            m.item(k)
                .and_then(|i| i.job.as_ref())
                .is_some_and(|j| is_cm_member(v, j.profile.subtype))
        })
        .cloned()
        .collect()
}

pub(super) fn is_cm_member(v: &SetView, subtype: Subtype) -> bool {
    if v.is_group() {
        return false;
    }
    subtype == Subtype::ComplexMaterial
        || (subtype == Subtype::Envmask
            && v.shader_choice
                .as_ref()
                .or_else(|| v.shader.as_ref().map(|p| &p.shader))
                .and_then(|s| s.builtin())
                == Some(Shader::ComplexMaterial))
}

/// Whether the set editor draws the card: a complex `_m` member, or a stored block (never hide the user's values).
pub fn shows_card(_: &AppModel, v: &SetView) -> bool {
    v.shows_cm_card
}

/// One member's JSON (design §6).
#[derive(Debug, Clone, PartialEq)]
pub struct CmTarget {
    pub set: String,
    /// The member's item key.
    pub key: String,
    /// The output's file name without extension (`iron_m`).
    pub name: String,
    /// The JSON's path under the export root, `/`-separated (the hash record's key), or why it is not written.
    pub rel: Result<String, String>,
}

/// The paths, lower-cased, that more than one exporting member writes. Windows file names ignore case.
pub fn clashes<'a>(rels: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    let mut n: BTreeMap<String, usize> = BTreeMap::new();
    for r in rels {
        *n.entry(r.to_lowercase()).or_default() += 1;
    }
    n.into_iter()
        .filter(|(_, c)| *c > 1)
        .map(|(r, _)| r)
        .collect()
}

pub(crate) fn card_targets(m: &AppModel, id: &str) -> std::sync::Arc<Vec<CmTarget>> {
    super::cached(
        m,
        |c| {
            c.cm_targets
                .as_ref()
                .filter(|(set, _)| set == id)
                .map(|(_, ts)| ts.clone())
        },
        |c, t| c.cm_targets = Some((id.to_owned(), t)),
        || {
            // Clashes depend on all exporting sets, even when only one card is open.
            std::sync::Arc::new(
                targets(m)
                    .into_iter()
                    .filter(|t| same_id(&t.set, id))
                    .collect(),
            )
        },
    )
}

/// Every card set's members with their JSON path: the job's output with `.json` (so `_em`, `_envmask`, renames
/// and packed complex `_m` follow). The output is not `item.job_key`, which is case-folded. Members of exporting sets
/// that share a path are refused.
pub fn targets(m: &AppModel) -> Vec<CmTarget> {
    #[cfg(feature = "test-hooks")]
    super::hot(super::Hot::CmTargets);
    let root = m.output_root();
    let mut out = vec![];
    for v in views(m).iter() {
        for key in cm_members(m, v) {
            let Some(job) = m.item(&key).and_then(|i| i.job.as_ref()) else {
                continue;
            };
            let json = job.output.with_extension("json");
            let rel = json
                .strip_prefix(&root)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .map_err(|_| {
                    format!(
                        "{} is outside the export folder {}",
                        json.display(),
                        root.display()
                    )
                });
            out.push(CmTarget {
                set: v.id.clone(),
                name: job
                    .output
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                key,
                rel,
            });
        }
    }
    // Ruling C5: one parse of the document for every target.
    let entries = m.sets_doc.as_ref().map(|d| d.entries()).unwrap_or_default();
    let exporting = exporting_ids(&entries);
    refuse_clashes(&mut out, |s| exporting.contains(&fold_id(s)));
    out
}

/// Whether `set`'s `[sets.cm]` has `export` on. The first entry with the id decides, as in `cm_block`.
pub fn exports(entries: &[SetEntry], set: &str) -> bool {
    entries
        .iter()
        .find(|e| same_id(&e.id, set))
        .is_some_and(|e| e.cm.as_ref().is_some_and(|b| b.export))
}

/// The folded ids of the sets `exports` says export: the first entry of an id decides, so a later duplicate never
/// makes a set export.
pub fn exporting_ids(entries: &[SetEntry]) -> std::collections::HashSet<String> {
    first_entries(entries)
        .filter(|e| e.cm.as_ref().is_some_and(|b| b.export))
        .map(|e| fold_id(&e.id))
        .collect()
}

/// Refuses the targets of exporting sets that share a path with another exporting target. The planner never gives
/// two outputs one path, so this guards hand edits and future planner changes.
pub fn refuse_clashes(out: &mut [CmTarget], exporting: impl Fn(&str) -> bool) {
    let twice = clashes(
        out.iter()
            .filter(|t| exporting(&t.set))
            .filter_map(|t| t.rel.as_deref().ok()),
    );
    for t in out.iter_mut() {
        let clash = exporting(&t.set)
            && t.rel
                .as_ref()
                .is_ok_and(|r| twice.contains(&r.to_lowercase()));
        if clash {
            t.rel = Err(format!(
                "{}.json is written by two complex _m (names ignore case)",
                t.name
            ));
        }
    }
}

use super::history::{normalized_records, orphans};
use engine::outcome::{FileKind, FileOutcome, FileState, Omission};

use std::path::{Path, PathBuf};

/// What an export about to start writes once it has ended (computed when it starts, like the CS PBR files).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PendingCm {
    pub root: PathBuf,
    /// (path under the root, `/`-separated; text).
    pub files: Vec<(String, String)>,
    /// The set of each of `files`, by its path there.
    pub sets: BTreeMap<String, String>,
    /// The sets a refusal leaves without a file.
    pub omissions: Vec<Omission>,
    /// Refused files and left-out keys, for the export report.
    pub notes: Vec<String>,
    /// Paths (as in `files`) refused this run: not orphans.
    pub refused: Vec<String>,
    /// Note HF9: a run that leaves sets out (a scope or an excluded group) reports no orphans.
    pub scoped: bool,
}

/// Design §6: one file per complex `_m` of every set whose export is ticked, on every target (D2). `Some` even when
/// nothing is ticked: the untick/orphan report needs it.
pub fn prepare(m: &AppModel) -> Option<PendingCm> {
    prepare_for(m, false)
}

/// `prepare` for an export (`for_export`), which gets the outcome data too (Note PX): `sets` and `omissions`. Review asks
/// each second and reads neither, so it gets none.
pub(super) fn prepare_for(m: &AppModel, for_export: bool) -> Option<PendingCm> {
    let entries = m.sets_doc.as_ref()?.entries();
    let ts = targets(m);
    let mut by_set: HashMap<String, Vec<&CmTarget>> = HashMap::new();
    for t in &ts {
        by_set.entry(fold_id(&t.set)).or_default().push(t);
    }
    let mut p = PendingCm {
        root: m.output_root(),
        scoped: !m.reports_orphans(),
        ..Default::default()
    };
    // Note HF9: only a set in the run writes its file.
    for e in first_entries(&entries).filter(|e| m.in_run_id(&e.id)) {
        let Some(b) = e.cm.as_ref().filter(|b| b.export) else {
            continue;
        };
        for k in &b.bad {
            p.notes.push(format!(
                "{}: cm.{k} has the wrong type and was left out",
                e.id
            ));
        }
        let mine = by_set.remove(&fold_id(&e.id)).unwrap_or_default();
        let refuse = |why: String| Omission::failure(FileKind::ComplexMaterial, &e.id, why);
        if mine.is_empty() {
            if for_export {
                p.omissions.push(refuse("no complex _m".into()));
            }
            p.notes.push(format!(
                "set {}: no complex _m; complex material JSON not written",
                e.id
            ));
            continue;
        }
        let text = to_text(&b.values);
        let json_of = |key: &str| {
            let job = m.item(key).and_then(|i| i.job.as_ref());
            job.map(|j| j.output.with_extension("json"))
        };
        add_files(&mut p, &e.id, mine, &text, json_of, for_export);
    }
    Some(p)
}

/// Each of set `id`'s targets `mine` gets `text`, or is refused with the reason its `rel` holds; `json_of` then gives
/// the path by the member's item key, so the refused file is no orphan.
fn add_files(
    p: &mut PendingCm,
    id: &str,
    mine: Vec<&CmTarget>,
    text: &str,
    json_of: impl Fn(&str) -> Option<PathBuf>,
    for_export: bool,
) {
    let doc: Json = serde_json::from_str(text).expect("to_text writes JSON");
    // A safety net that should never fire: `to_text` writes only schema keys with their schema types.
    if let Err(errs) = crate::pgp::validate::validate_cm(&doc) {
        let why = errs.join("; ");
        p.notes.push(format!(
            "set {id}: complex material JSON not written: {why}"
        ));
        if for_export {
            p.omissions
                .push(Omission::failure(FileKind::ComplexMaterial, id, why));
        }
        p.refused
            .extend(mine.iter().filter_map(|t| t.rel.clone().ok()));
        return;
    }
    for t in mine {
        match &t.rel {
            Ok(r) => {
                if for_export {
                    p.sets.insert(r.clone(), id.to_string());
                }
                p.files.push((r.clone(), text.to_string()));
            }
            Err(why) => {
                p.refused
                    .extend(json_of(&t.key).and_then(|j| super::xpmf_json::data_rel(&p.root, &j)));
                if for_export {
                    let why = format!("{}: {why}", t.name);
                    p.omissions
                        .push(Omission::failure(FileKind::ComplexMaterial, id, why));
                }
                p.notes.push(format!(
                    "{}: complex material JSON not written: {why}",
                    t.name
                ));
            }
        }
    }
}

/// The `_m` a complex material JSON at `path` belongs to: it is written only while that file is on disk.
pub(super) fn json_dds(path: &Path) -> PathBuf {
    path.with_extension("dds")
}

/// Why the JSON of `dds` is not written; `exists`: a file is on disk once the export has ended.
pub(super) fn not_exported(dds: &Path, exists: &dyn Fn(&Path) -> bool) -> Option<String> {
    let name = || dds.file_name().unwrap_or_default().to_string_lossy();
    (!exists(dds)).then(|| format!("{} was not exported", name()))
}

/// After a clean export (design §6): write each file whose `_m` is on disk, unless it was edited outside Tessalith,
/// then report the recorded files this run did not write (D7: never deleted). `shas` is the record (path → hash of
/// what was last written there); returns the new record. Each file adds its outcome to `fin`, one kept its row too;
/// `approvals` are the export's (Note LY). `done` gets each file the publish step wrote or adopted (FS-C61).
pub fn finish(
    p: &PendingCm,
    shas: &BTreeMap<String, String>,
    approvals: &super::json_finish::Approvals,
    fin: &mut super::export::Finishing,
    done: &mut Vec<PathBuf>,
) -> BTreeMap<String, String> {
    use super::json_finish::{approved_for, guarded_write};
    fin.notes.extend(p.notes.iter().cloned());
    // Audit 08c-1: every record is kept, whatever folder it names and whether its file is there.
    let mut out = normalized_records(shas);
    let mut written = 0;
    for (rel, text) in &p.files {
        let path = p.root.join(rel);
        let set = p.sets.get(rel).map(String::as_str);
        if let Some(why) = not_exported(&json_dds(&path), &|f| f.is_file()) {
            fin.notes
                .push(format!("{}: {why}; JSON not written", path.display()));
            fin.files.push(
                FileOutcome::new(FileKind::ComplexMaterial, set, &path, FileState::Failed)
                    .because(why),
            );
            continue;
        }
        // O6, spec C14 (as in cs_pbr_export): a case-only rename gives sdc's own file the new name; a hand edit stays.
        let approved = approved_for(approvals, &path);
        let kind = super::review::JsonKind::ComplexMaterial;
        let file = guarded_write(&path, text, kind, set, approved, &mut out, fin);
        written += usize::from(fin.add(file, done));
    }
    if written > 0 {
        fin.notes.push(format!(
            "Complex material JSON written: {written} file{} under {}",
            if written == 1 { "" } else { "s" },
            p.root.display()
        ));
    }
    let this_run = p.files.iter().map(|(r, _)| r).chain(&p.refused);
    for path in orphans(&out, &p.root, this_run)
        .into_iter()
        .filter(|_| !p.scoped)
    {
        fin.notes.push(format!(
            "{}: complex material export is off for its set (or the _m left the set); the file was left in \
             place. Delete it to drop the overrides.",
            path.display()
        ));
    }
    out
}

impl AppModel {
    /// The export ended. After a clean export, write the files of `p` (taken from `pending_cm` by the caller) and
    /// record their hashes (saved, like the CS PBR record). Otherwise only add a note.
    pub fn finish_cm_json(&mut self, p: Option<PendingCm>) {
        self.finish_guarded(p);
    }
}

impl super::json_finish::Guarded for PendingCm {
    const NAME: &'static str = "Complex material JSON";
    const KIND: super::review::JsonKind = super::review::JsonKind::ComplexMaterial;
    // Note FW1: its own (CM) phase, not the Vanilla copies' failures.
    const GATE: Option<engine::also::Phase> = Some(engine::also::Phase::Cm);
    fn targets(&self) -> Vec<(Option<String>, PathBuf)> {
        super::json_finish::with_sets(&self.root, &self.files, &self.sets)
    }
    fn write(
        &self,
        recorded: &BTreeMap<String, String>,
        approvals: &super::json_finish::Approvals,
        fin: &mut super::export::Finishing,
        done: &mut Vec<PathBuf>,
    ) -> BTreeMap<String, String> {
        finish(self, recorded, approvals, fin, done)
    }
    fn current(&self) -> Vec<PathBuf> {
        super::also::current_files(&self.root, &self.files)
    }
    const TABLE: crate::sets_doc::HashTable = crate::sets_doc::HashTable::ComplexMaterial;
    fn planned(&self, written: &dyn Fn(&Path) -> bool) -> Vec<super::json_finish::PlannedFolder> {
        // `finish` writes a file whose `_m` is on disk after the run (and its phase): decided by the run when this run
        // may write the `_m`, even when it is there now (ruling 3c-56); else decided now by its presence.
        let files = self
            .files
            .iter()
            .map(|(rel, text)| (self.root.join(rel), text))
            .filter_map(|(path, text)| {
                let dds = json_dds(&path);
                if written(&dds) {
                    Some((path, None))
                } else {
                    dds.is_file().then(|| (path, Some(text.clone())))
                }
            })
            .collect();
        vec![(self.root.clone(), files)]
    }
}

use engine::analyse::CS_COMPLEX_GATE_CODE;
use engine::codes::Code;
use engine::config::AlphaPolicy;

/// The smallest-mip alpha of `key`'s latest export, from its `VAL-M-COMPLEX-MARGIN` data, rounded (an averaged
/// non-square smallest mip can be fractional). `None` before an export, or when the engine raised no margin warning
/// (alpha below `engine::validate::COMPLEX_M_WARN_ALPHA`, 247) (D17).
pub fn smallest_alpha(m: &AppModel, key: &str) -> Option<u8> {
    let jk = &m.item(key)?.job_key;
    let a = m
        .export
        .rows
        .iter()
        .find(|r| r.job_key.eq_ignore_ascii_case(jk))?
        .warnings
        .iter()
        .find(|w| w.code == Code::ValMComplexMargin)?
        .data
        .get("smallest_alpha")?
        .as_f64()?;
    Some(a.round().clamp(0.0, 255.0) as u8)
}

/// Written without alpha (an `envmask`, or an explicit `alpha.policy = remove`): PGPatcher reads it as an env mask.
fn env_written(m: &AppModel, key: &str) -> bool {
    m.item(key)
        .and_then(|i| i.job.as_ref())
        .is_some_and(|j| j.profile.alpha.policy == AlphaPolicy::Remove)
}

/// The card's amber lines (design §5), in order: wrong-typed keys, then per member its env-mask or alpha case and
/// its refusal. `ts` includes this set's targets after checking project-wide clashes (C5).
pub fn card_warnings(m: &AppModel, v: &SetView, ts: &[CmTarget]) -> Vec<String> {
    let mut out: Vec<String> = m
        .cm_block(&v.id)
        .map(|b| {
            b.bad
                .iter()
                .map(|k| format!("{k}: wrong type in sdc-project.toml; not exported"))
                .collect()
        })
        .unwrap_or_default();
    for t in ts.iter().filter(|t| same_id(&t.set, &v.id)) {
        let n = &t.name;
        if env_written(m, &t.key) {
            out.push(format!(
                "{n} is written as an env mask without alpha, so PGPatcher ignores the JSON. Set its type to \
                 complex material."
            ));
        } else {
            match smallest_alpha(m, &t.key) {
                Some(a @ CS_COMPLEX_GATE_CODE..=254) => out.push(format!(
                    "{n}: smallest-mip alpha {a}. PGPatcher treats it as complex material and applies {n}.json, but \
                     Community Shaders renders it as a plain env mask (alpha ≥ 251)."
                )),
                Some(255) => out.push(format!(
                    "PGPatcher likely reads {n} as an env mask; the JSON will not be applied."
                )),
                _ => {}
            }
        }
        if let Err(why) = &t.rel {
            out.push(format!("{n}: complex material JSON not written: {why}"));
        }
    }
    out
}

#[cfg(test)]
mod refused_target_tests {
    use super::*;

    #[test]
    fn an_invalid_complex_material_omits_the_set_and_keeps_the_path() {
        let target = CmTarget {
            set: "iron".into(),
            key: "iron_m.png".into(),
            name: "iron_m".into(),
            rel: Ok("iron_m.json".into()),
        };
        let mut p = PendingCm::default();
        // The current serializer filters wrong types. Exercise the schema guard at its input.
        add_files(
            &mut p,
            "iron",
            vec![&target],
            r#"{"glossiness":"high"}"#,
            |_| None,
            true,
        );
        assert!(p.files.is_empty());
        assert_eq!(p.refused, ["iron_m.json"]);
        assert_eq!(p.omissions.len(), 1);
        let o = &p.omissions[0];
        assert_eq!(
            (o.kind, o.set.as_str(), o.failure),
            (FileKind::ComplexMaterial, "iron", true)
        );
        assert!(o.why.contains("glossiness"), "{o:?}");
    }

    /// A recorded JSON the preparation refuses is told why, and is not reported as one no set writes any more.
    #[test]
    fn a_target_the_preparation_refuses_is_no_leftover() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("m")).unwrap();
        std::fs::write(d.path().join("m/a_m.dds"), b"dds").unwrap();
        let target = |set: &str, rel: &str| CmTarget {
            set: set.into(),
            key: set.into(),
            name: "a_m".into(),
            rel: Ok(rel.into()),
        };
        let mut t = vec![target("iron", "m/a_m.json"), target("bolt", "m/A_m.json")];
        refuse_clashes(&mut t, |_| true);
        let mut p = PendingCm {
            root: d.path().into(),
            ..Default::default()
        };
        let json = d.path().join("m/a_m.json");
        add_files(
            &mut p,
            "iron",
            vec![&t[0]],
            "{}",
            |_| Some(json.clone()),
            true,
        );
        assert!(p.files.is_empty(), "{:?}", p.files);
        assert_eq!(p.refused, ["m/a_m.json"]);
        assert!(
            p.notes[0].contains("written by two complex _m"),
            "{:?}",
            p.notes
        );
        assert_eq!(
            p.omissions,
            [Omission::failure(
                FileKind::ComplexMaterial,
                "iron",
                "a_m: a_m.json is written by two complex _m (names ignore case)"
            )]
        );
        let run = |p: &PendingCm, shas: &BTreeMap<String, String>| {
            let mut fin = crate::model::export::Finishing::default();
            let record = finish(p, shas, &Default::default(), &mut fin, &mut vec![]);
            (record, fin.notes.join("\n"))
        };
        let earlier = PendingCm {
            files: vec![("m/a_m.json".into(), "{}".into())],
            ..p.clone()
        };
        let shas = run(&earlier, &BTreeMap::new()).0;
        let left = |p: &PendingCm| run(p, &shas).1;
        p.notes.clear();
        assert_eq!(left(&p), "");
        p.refused.clear();
        assert!(left(&p).contains("a_m.json"), "control");
    }
}
