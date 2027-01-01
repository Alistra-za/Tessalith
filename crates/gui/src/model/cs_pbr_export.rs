//! The Community Shaders runtime JSON (design §5): `PBRTextureSets\<EDID>.json` and `PBRMaterialObjects\<EDID>.json`,
//! one file per EDID per block, written after a clean export. No egui types.
use super::cs_pbr::{field, floats, Kind, GLINT_FIELDS};
use serde::Serialize;
use serde_json::{json, Map, Value as Json};

/// The material-object `specularLevel` written when the block has none: the material reset value. CS's own default
/// (1.0) is 25× that (research §2), so the key is always written (plan ruling R9).
pub const MATO_SPECULAR: f64 = 0.04;

/// `<folder>/<EDID>.json`, the path under the export root (and the hash record's key).
pub fn rel_path(kind: Kind, edid: &str) -> String {
    format!("{}/{edid}.json", kind.folder())
}

/// One file's text: the block's known fields with every number a float (CS drops int colour arrays), 4-space
/// indent, keys sorted as CS's own saver (nlohmann::json) writes them, `\n` line ends, no final newline (ruling R3).
/// serde_json's map is sorted (no `preserve_order` in Cargo.lock); the golden tests pin it.
pub fn to_text(kind: Kind, values: &Map<String, Json>) -> String {
    let mut obj = Map::new();
    for (k, v) in values {
        if field(kind, k).is_none() {
            continue;
        }
        let v = match v.as_object() {
            Some(g) => Json::Object(
                g.iter()
                    .filter(|(gk, _)| {
                        *gk == "enabled" || GLINT_FIELDS.iter().any(|f| f.name == gk.as_str())
                    })
                    .map(|(gk, gv)| (gk.clone(), gv.clone()))
                    .collect(),
            ),
            None => v.clone(),
        };
        obj.insert(k.clone(), floats(&v));
    }
    if kind == Kind::Mato {
        obj.entry("specularLevel").or_insert(json!(MATO_SPECULAR));
    }
    let mut out = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(
        &mut out,
        serde_json::ser::PrettyFormatter::with_indent(b"    "),
    );
    Json::Object(obj)
        .serialize(&mut ser)
        .expect("JSON values serialise");
    String::from_utf8(out).expect("serde_json writes UTF-8")
}

use super::cs_pbr::{valid_value, CsBlock, StaticsStatus};
use super::history::{normalized_records, orphans};
use super::pbr_export::{exports_json, file_name_problem, for_json_entry};
use super::AppModel;
use crate::sets_doc::SetEntry;
use engine::config::Target;
use engine::outcome::{FileKind, Omission};
use engine::sets::fold_id;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Why an EDID cannot be a file name (design §5): empty, a character Windows refuses, a trailing dot or space,
/// a device name.
pub fn edid_problem(edid: &str) -> Option<String> {
    file_name_problem("EDID", edid)
}

fn blocks(e: &SetEntry) -> impl Iterator<Item = (Kind, &CsBlock)> {
    [
        (Kind::Txst, e.cs_txst.as_ref()),
        (Kind::Mato, e.cs_mato.as_ref()),
    ]
    .into_iter()
    .filter_map(|(k, b)| Some((k, b?)))
}

/// Saved bindings on a group are dormant, even for clash checks in the editor.
pub(crate) fn active(m: &AppModel) -> impl Fn(&&SetEntry) -> bool + Clone {
    let groups = m
        .target_rules
        .as_ref()
        .filter(|r| !r.groups.is_empty())
        .map(|_| {
            super::sets::views(m)
                .iter()
                .filter(|v| v.is_group())
                .map(|v| fold_id(&v.id))
                .collect::<BTreeSet<_>>()
        })
        .map(std::sync::Arc::new);
    move |e| {
        !groups
            .as_ref()
            .is_some_and(|ids| ids.contains(&fold_id(&e.id)))
    }
}

/// The sets that bind each EDID, by its kind and its name in lower case.
pub(super) fn binders<'a>(
    entries: impl Iterator<Item = &'a SetEntry>,
) -> BTreeMap<(Kind, String), Vec<&'a str>> {
    let mut owners: BTreeMap<(Kind, String), Vec<&str>> = BTreeMap::new();
    for e in entries {
        for (kind, b) in blocks(e) {
            for edid in &b.edids {
                let o = owners.entry((kind, edid.to_lowercase())).or_default();
                if !o.contains(&e.id.as_str()) {
                    o.push(&e.id);
                }
            }
        }
    }
    owners
}

/// Per (set id, kind, EDID as typed): why that file is not written (design §5, ruling R5). Two sets binding one
/// EDID of one kind both refuse it; EDIDs compare case-insensitively because Windows file names do.
pub fn refusals(entries: &[SetEntry]) -> BTreeMap<(String, Kind, String), String> {
    check_bindings(entries.iter())
}

pub(crate) fn check_bindings<'a>(
    entries: impl Iterator<Item = &'a SetEntry> + Clone,
) -> BTreeMap<(String, Kind, String), String> {
    let owners = binders(entries.clone());
    let mut out = BTreeMap::new();
    for e in entries {
        for (kind, b) in blocks(e) {
            for edid in &b.edids {
                let o = &owners[&(kind, edid.to_lowercase())];
                let why = edid_problem(edid).or_else(|| {
                    (o.len() > 1)
                        .then(|| format!("{} {edid} is bound by {}", kind.label(), o.join(" and ")))
                });
                if let Some(w) = why {
                    out.insert((e.id.clone(), kind, edid.clone()), w);
                }
            }
        }
    }
    out
}

/// Whether a block value can be written as is: the type CS reads, and a glint object with a key CS reads (an empty
/// one would be written as `{}`). `to_text` does no shape check, so nothing else may reach it.
pub(crate) fn writable(kind: Kind, k: &str, v: &Json) -> bool {
    field(kind, k).is_some_and(|f| valid_value(f.kind, v))
        && v.as_object().is_none_or(|g| {
            g.keys()
                .any(|gk| gk == "enabled" || GLINT_FIELDS.iter().any(|f| f.name == gk.as_str()))
        })
}

/// What an export about to start writes once it has ended (computed when it starts, like the PGPatcher JSON).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PendingCs {
    pub root: PathBuf,
    /// (path under the root, `/`-separated; text).
    pub files: Vec<(String, String)>,
    /// The set of each of `files`, by its path there.
    pub sets: BTreeMap<String, String>,
    /// The sets a refusal leaves without a file, and those the statics rule or its missing scan leaves without a
    /// PGPatcher entry.
    pub omissions: Vec<Omission>,
    /// Refused files and left-out keys, for the export report.
    pub notes: Vec<String>,
    /// #49: paths of refused files (already noted): not orphans, and their record stays.
    pub refused: Vec<String>,
    /// Note HF9: a run that leaves sets out (a scope or an excluded group) reports no orphans.
    pub scoped: bool,
}

/// Design §5: one file per EDID per block (CS only). `Some` on CS even without blocks: the orphan report needs it.
pub fn prepare(m: &AppModel) -> Option<PendingCs> {
    prepare_for(m, false)
}

/// `prepare` for an export (`for_export`), which gets the outcome data too (Note PX): `sets` and `omissions`. Review asks
/// each second and reads neither, so it gets none.
pub(super) fn prepare_for(m: &AppModel, for_export: bool) -> Option<PendingCs> {
    if m.target != Target::Cs {
        return None;
    }
    let entries = m.sets_doc.as_ref()?.entries();
    // Saved record blocks survive mode changes. A group cannot publish them even without a PGPatcher entry.
    let active = active(m);
    let writes = |e: &&SetEntry| m.in_run_id(&e.id) && active(e);
    let refused = check_bindings(entries.iter().filter(active.clone()));
    let mut p = PendingCs {
        root: m.output_root(),
        scoped: !m.reports_orphans(),
        ..Default::default()
    };
    let mut done = BTreeSet::new();
    // Note NA7: each set's PGPatcher entry as the writer writes it, which a texture-set file mirrors. A set whose
    // entry is written mirrors it, and so does one on statics Auto whose scan cannot be read (owner, 2026-11-29); the
    // box off and statics Never mirror nothing.
    // A repeated id can have the block on a later document entry than the one the view reads.
    let txst: BTreeSet<_> = entries
        .iter()
        .filter(|e| e.cs_txst.is_some() && writes(e))
        .map(|e| fold_id(&e.id))
        .collect();
    let mut written = BTreeMap::new();
    if !txst.is_empty() {
        for_json_entry(
            m,
            |m, v| txst.contains(&fold_id(&v.id)) && m.mirrors_entry(v),
            |v, e| {
                written
                    .entry(fold_id(&v.id))
                    .or_insert_with(|| crate::pgp::writer::entry_node(&e.input).to_value());
            },
        );
    }
    // Note HF9: only the sets in the run write their files; the others' stay as they are.
    for e in entries.iter().filter(writes) {
        for (kind, b) in blocks(e) {
            let mut values = b.values.clone();
            values.retain(|k, v| writable(kind, k, v));
            let left_out: Vec<String> = b
                .bad
                .iter()
                .chain(b.values.keys().filter(|k| !values.contains_key(*k)))
                .cloned()
                .collect();
            if kind == Kind::Txst {
                if let Some(entry) = written.get(&fold_id(&e.id)) {
                    mirror(&mut values, entry, &left_out);
                }
            }
            for k in &left_out {
                p.notes.push(format!(
                    "{}: {}.{k} has the wrong type and was left out",
                    e.id,
                    kind.key()
                ));
            }
            for edid in &b.edids {
                match refused.get(&(e.id.clone(), kind, edid.clone())) {
                    Some(why) => {
                        p.refused.push(rel_path(kind, edid));
                        if for_export {
                            let what = format!("{} {edid}: {why}", kind.label());
                            p.omissions
                                .push(Omission::failure(FileKind::CsPbr, &e.id, what));
                        }
                        let n = format!("{} {edid} not written: {why}", kind.label());
                        if !p.notes.contains(&n) {
                            p.notes.push(n);
                        }
                    }
                    None => {
                        if done.insert((kind, edid.to_lowercase())) {
                            let rel = rel_path(kind, edid);
                            if for_export {
                                p.sets.insert(rel.clone(), e.id.clone());
                            }
                            p.files.push((rel, to_text(kind, &values)));
                        }
                    }
                }
            }
        }
    }
    // Final review M4: say once why texture-set sets got no PGPatcher entry while the scan cannot be read.
    let mut no_scan: Vec<String> = vec![];
    for v in super::sets::views(m).iter().filter(|v| exports_json(m, v)) {
        let (why, failure) = match m.statics_status(v) {
            // Note BM6: a PBR Landscape set keeps its entry without a scan, so it is not left out.
            Some(StaticsStatus::NoScan(e)) if !crate::model::sets::is_pbr_landscape(v) => {
                let why = for_export.then(|| format!("the scan database cannot be read ({e})"));
                no_scan.push(e);
                (why, for_export && m.view_in_run(v))
            }
            Some(StaticsStatus::Never) => (for_export.then(|| "statics = never".into()), false),
            _ => continue,
        };
        p.omissions.extend(why.map(|why| Omission {
            kind: FileKind::PgPatcher,
            set: v.id.clone(),
            why,
            failure,
        }));
    }
    if let Some(e) = no_scan.first() {
        p.notes.push(format!(
            "PGPatcher JSON: {} texture-set set{} left out, the scan database cannot be read ({e}). Rescan, then export again.",
            no_scan.len(),
            if no_scan.len() == 1 { "" } else { "s" },
        ));
    }
    Some(p)
}

/// Note NA7 (owner): "the texture set should always mirror values unless deliberately unlinked". A mapped key the
/// block leaves out (design §5.1: the block is the source of the keys it maps) takes the value the set's PGPatcher
/// entry writes for it, so the two files agree: the subsurface and coat defaults of a live feature (NA5) and the glint
/// values (AG123) where CS's own defaults differ, glint's `enabled` included. A key the block holds is written as the
/// block holds it; one it holds with the wrong type (`rejected`, reported as left out) stays out, never replaced. A
/// value CS would not read is not written. A set that mirrors nothing (the PGPatcher box off, statics Never) writes its
/// block as it is.
fn mirror(values: &mut Map<String, Json>, entry: &Json, rejected: &[String]) {
    for (cs, pgp) in super::cs_pbr::PGP_MAP {
        let (top, inner) = match cs.split_once('.') {
            Some((o, k)) => (o, Some(k)),
            None => (cs, None),
        };
        if rejected.iter().any(|r| r == top) {
            continue;
        }
        let got = match pgp.split_once('.') {
            // The writer never writes `glint_on`: it writes the `glint` object, and only while glint is on.
            None if pgp == "glint_on" => entry.get("glint").map(|_| json!(true)),
            Some((o, k)) => entry.get(o).and_then(|g| g.get(k)).cloned(),
            None => entry.get(pgp).cloned(),
        };
        let Some(v) = got else { continue };
        match inner {
            Some(k) if (k == "enabled" && v.is_boolean()) || (k != "enabled" && v.is_number()) => {
                if let Some(g) = values
                    .entry(top.to_string())
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                {
                    g.entry(k.to_string()).or_insert(v);
                }
            }
            Some(_) => {}
            None if writable(Kind::Txst, top, &v) => {
                values.entry(top.to_string()).or_insert(v);
            }
            None => {}
        }
    }
}

/// After a clean export (design §5, ruling R4): write each file unless it was edited outside sdc, then report the
/// files sdc wrote before that no block binds any more (never deleted). `shas` = the record (path → hash of what
/// sdc last wrote there); returns the new record. Each file adds its outcome to `fin`, one kept its row too;
/// `approvals` are the export's (Note LY). `done` gets each file the publish step wrote or adopted (FS-C61).
pub fn finish(
    p: &PendingCs,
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
        let approved = approved_for(approvals, &path);
        let kind = super::review::JsonKind::CsPbr;
        let set = p.sets.get(rel).map(String::as_str);
        let file = guarded_write(&path, text, kind, set, approved, &mut out, fin);
        written += usize::from(fin.add(file, done));
    }
    if written > 0 {
        fin.notes.push(format!(
            "CS PBR JSON written: {} under {}",
            super::code_text::counted(written, "file", "files"),
            p.root.display()
        ));
    }
    let this_run = p.files.iter().map(|(r, _)| r).chain(&p.refused);
    for path in orphans(&out, &p.root, this_run)
        .into_iter()
        .filter(|_| !p.scoped)
    {
        fin.notes.push(format!(
            "{}: no set binds this EDID any more; the file was left in place",
            path.display()
        ));
    }
    out
}

impl AppModel {
    /// The export ended: after a clean export write the CS files of `p` (taken from `pending_cs` by the caller) and
    /// record their hashes (saved, like the PGPatcher JSON's); otherwise only a note.
    pub fn finish_cs_pbr(&mut self, p: Option<PendingCs>) {
        self.finish_guarded(p);
    }
}

impl super::json_finish::Guarded for PendingCs {
    const NAME: &'static str = "CS PBR JSON";
    const KIND: super::review::JsonKind = super::review::JsonKind::CsPbr;
    // Note FW1: cancel-only, as the PGPatcher JSON.
    const GATE: Option<engine::also::Phase> = None;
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
    const TABLE: crate::sets_doc::HashTable = crate::sets_doc::HashTable::CsPbr;
    fn planned(
        &self,
        _: &dyn Fn(&std::path::Path) -> bool,
    ) -> Vec<super::json_finish::PlannedFolder> {
        let files = self
            .files
            .iter()
            .map(|(rel, text)| (self.root.join(rel), Some(text.clone())))
            .collect();
        vec![(self.root.clone(), files)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Note NA7: a key the block holds stays the block's even where the entry differs; a rejected key stays out; glint's
    /// `enabled` follows the entry's `glint` object; a value CS would not read is not written.
    #[test]
    fn mirror_fills_only_what_the_block_leaves_out() {
        let entry = json!({
            "specular_level": 0.04,
            "subsurface_opacity": 1.0,
            "subsurface_color": [1.0, 1.0],
            "coat_strength": 1.0,
            "glint": {"log_microfacet_density": 10.0, "screen_space_scale": "big"},
        });
        let mut values = Map::new();
        values.insert("specularLevel".into(), json!(0.06));
        mirror(&mut values, &entry, &["coatStrength".to_string()]);
        assert_eq!(
            values["specularLevel"],
            json!(0.06),
            "the block's own value"
        );
        assert_eq!(values["subsurfaceOpacity"], json!(1.0));
        assert_eq!(
            values.get("subsurfaceColor"),
            None,
            "two channels: CS would not read it"
        );
        assert_eq!(values.get("coatStrength"), None, "rejected: stays out");
        assert_eq!(
            values["glintParameters"],
            json!({"enabled": true, "logMicrofacetDensity": 10.0})
        );

        // A glint key the block holds stays the block's.
        let mut values = Map::new();
        values.insert(
            "glintParameters".into(),
            json!({"enabled": false, "logMicrofacetDensity": 20.0}),
        );
        mirror(&mut values, &entry, &[]);
        assert_eq!(
            values["glintParameters"],
            json!({"enabled": false, "logMicrofacetDensity": 20.0})
        );
    }
}
