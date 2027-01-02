//! Community Shaders Advanced Skin material files (design 2026-11-05): one `<diffuse>.csskin.json` beside the diffuse
//! of each cs Advanced skin set, written after a clean export with the other JSON kinds' guard. No egui types.
use super::history::{normalized_records, orphans};
use super::json_finish::Due;
use super::sets::{views, Missing, SlotFill, SlotKind};
use super::skin::skin_value_problem;
use super::xpmf_json::data_rel;
use super::AppModel;
use engine::config::{Subtype, Target};
use engine::outcome::{FileKind, FileOutcome, FileState, Omission};
use engine::policy::ResolvedJob;
use serde_json::{json, Map, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// CS `Editor/Files.cpp` `Fingerprint`: FNV-1a 64 over the file's bytes.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// One material file's content. Texture values are game paths (`textures/...dds`, lower case, `/`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkinMaterial {
    pub parameters: Map<String, Json>,
    pub controls: Option<String>,
    pub wet: Option<String>,
    pub detail: Option<String>,
    /// (size, FNV-1a 64) of the diffuse DDS.
    pub authored_for: Option<(u64, u64)>,
}

impl SkinMaterial {
    fn texture_mut(&mut self, slot: &str) -> &mut Option<String> {
        match slot {
            "controls" => &mut self.controls,
            "wet" => &mut self.wet,
            _ => &mut self.detail,
        }
    }
}

/// The JSON members in the order the file lists them (serde_json's `Map` sorts its keys).
#[derive(serde::Serialize)]
struct Doc {
    format: &'static str,
    version: u32,
    #[serde(skip_serializing_if = "Map::is_empty")]
    parameters: Map<String, Json>,
    #[serde(skip_serializing_if = "Map::is_empty")]
    textures: Map<String, Json>,
    #[serde(rename = "authoredFor", skip_serializing_if = "Option::is_none")]
    authored_for: Option<Authored>,
}

#[derive(serde::Serialize)]
struct Authored {
    size: u64,
    hash: String,
}

/// The file's text: 2-space pretty JSON and a final newline; empty `parameters`/`textures` left out, numbers as floats.
pub fn material_text(m: &SkinMaterial) -> String {
    let textures = [
        ("controls", &m.controls),
        ("wet", &m.wet),
        ("detail", &m.detail),
    ]
    .into_iter()
    .filter_map(|(k, v)| Some((k.to_string(), json!(v.as_ref()?))))
    .collect();
    let doc = Doc {
        format: "CommunityShaders.SkinMaterial",
        version: 1,
        parameters: m
            .parameters
            .iter()
            .map(|(k, v)| (k.clone(), super::cs_pbr::floats(v)))
            .collect(),
        textures,
        authored_for: m.authored_for.map(|(size, h)| Authored {
            size,
            hash: format!("{h:016x}"),
        }),
    };
    let mut s = serde_json::to_string_pretty(&doc).expect("JSON values serialise");
    s.push('\n');
    s
}

/// Why an Advanced skin set writes no `.csskin.json`, or (`HostMissing`) leaves a texture out of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkinSkip {
    NoDiffuse,
    /// Decided 8: the host set's material file is the one CS reads for that diffuse.
    BorrowedDiffuse {
        host: String,
    },
    /// The diffuse is borrowed from a set that is not an Advanced skin set: no file for that diffuse.
    HostNotSkin {
        host: String,
    },
    /// A borrowed `controls`/`wet`/`detail` whose host plans no output for it: left out of `textures`.
    HostMissing {
        slot: &'static str,
        host: String,
    },
}

/// The JSON's texture slots and the set slots that fill them.
pub(super) const SLOTS: [(&str, SlotKind); 3] = [
    ("controls", SlotKind::Rmaos),
    ("wet", SlotKind::SkinWet),
    ("detail", SlotKind::SkinDetail),
];

/// One set's file as planned.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlanRow {
    id: String,
    pub(super) key: String,
    json: PathBuf,
    diffuse: PathBuf,
    material: SkinMaterial,
    /// (slot, output path) of each texture named in `material`, for the on-disk check at finish.
    pub(super) outputs: Vec<(&'static str, PathBuf)>,
    /// Textures left out for want of a game path.
    notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Plan {
    pub(super) rows: Vec<PlanRow>,
    /// (set id, set key, why).
    skips: Vec<(String, String, SkinSkip)>,
}

/// A member of only an Advanced skin set (the diffuse decides `SetView::skin`, so a set without one needs this).
fn skin_only(st: Subtype) -> bool {
    matches!(
        st,
        Subtype::SkinRfaos | Subtype::SkinWet | Subtype::SkinDetail
    )
}

/// The export already mirrors the game folders (HQ1). A record can move the output to
/// another depth, so only its final location tells us which folders precede textures.
pub(super) fn rebased_game_path(out_root: &Path, job: &ResolvedJob) -> Result<String, String> {
    let rel = job
        .output
        .strip_prefix(out_root)
        .map_err(|_| format!("{} is outside the export folder", job.output.display()))?;
    Ok(super::txst_map::game_key(&rel.to_string_lossy()))
}

/// `rebased_game_path`, or `Err` unless it is `textures/...dds` in ASCII: CS ignores a whole file for one bad path.
fn output_game_path(out_root: &Path, job: &ResolvedJob) -> Result<String, String> {
    let g = rebased_game_path(out_root, job)?;
    let shape = g.starts_with("textures/")
        && g.ends_with(".dds")
        && g.is_ascii()
        && g.split('/').all(|c| !c.is_empty() && c != "." && c != "..");
    if shape {
        Ok(g)
    } else {
        Err(format!("{g} is not a textures/...dds game path"))
    }
}

fn build_plan(m: &AppModel) -> Plan {
    let mut p = Plan::default();
    if m.target != Target::Cs {
        return p;
    }
    let vs = views(m);
    let out_root = m.output_root();
    for v in vs.iter().filter(|v| !v.is_group()) {
        let job = |k: &str| m.item(k).and_then(|i| i.job.as_ref());
        let has_skin_member = v.members.iter().any(|k| {
            job(k).is_some_and(|j| j.offer.extra.is_none() && skin_only(j.profile.subtype))
        });
        if v.shared || (!v.skin && !has_skin_member) {
            continue;
        }
        let mut skip = |s| p.skips.push((v.id.clone(), v.key.clone(), s));
        let diffuse = match v.slots.get(&SlotKind::Diffuse) {
            Some(SlotFill::Own { item }) if v.skin => item,
            // An own diffuse that is not `skin_albedo`: not an Advanced skin set (P4).
            Some(SlotFill::Own { .. }) => continue,
            Some(SlotFill::Borrowed { from, .. }) if v.skin => {
                skip(SkinSkip::BorrowedDiffuse { host: from.clone() });
                continue;
            }
            Some(SlotFill::Borrowed { from, .. }) => {
                skip(SkinSkip::HostNotSkin { host: from.clone() });
                continue;
            }
            Some(SlotFill::Empty) | None => {
                skip(SkinSkip::NoDiffuse);
                continue;
            }
        };
        // An undecided diffuse plans nothing yet.
        let Some(dj) = job(diffuse) else {
            continue;
        };
        let mut row = PlanRow {
            id: v.id.clone(),
            key: v.key.clone(),
            json: dj.output.with_extension("csskin.json"),
            diffuse: dj.output.clone(),
            material: SkinMaterial {
                parameters: m.skin_values(&v.id).into_iter().collect(),
                ..Default::default()
            },
            outputs: vec![],
            notes: vec![],
        };
        for (slot, kind) in SLOTS {
            let fill = v.slots.get(&kind);
            let Some(item) = fill.and_then(SlotFill::item) else {
                continue;
            };
            // A slot's item always has a job (`slot_of`); a grey `_wet` has none, so it fills no slot.
            let Some(j) = job(item) else {
                continue;
            };
            match output_game_path(&out_root, j) {
                Ok(g) => {
                    *row.material.texture_mut(slot) = Some(g);
                    row.outputs.push((slot, j.output.clone()));
                }
                Err(why) => row.notes.push(format!(
                    "{}: {slot} left out of the CS skin JSON: {why}",
                    v.id
                )),
            }
        }
        // R4: a borrow whose host has nothing in that slot (its grey `_wet` is not exported) or is gone.
        for miss in &v.missing {
            if let Missing::Borrow { slot: n, from, .. } = miss {
                if let Some(&(slot, _)) = SLOTS.iter().find(|(_, k)| k.slot_number() == Some(*n)) {
                    skip(SkinSkip::HostMissing {
                        slot,
                        host: from.clone(),
                    });
                }
            }
        }
        p.rows.push(row);
    }
    p
}

pub(super) fn plan(m: &AppModel) -> Arc<Plan> {
    super::cached(
        m,
        |c| c.cs_skin.clone(),
        |c, v| c.cs_skin = Some(v),
        || Arc::new(build_plan(m)),
    )
}

/// (set id, set key, the JSON's path, its material without `authored_for`).
pub type PlannedFile = (String, String, PathBuf, SkinMaterial);
/// (set id, set key, why).
pub type SkippedSet = (String, String, SkinSkip);

/// The `.csskin.json` files the next export writes, one per cs Advanced skin set with its own diffuse: (set id, set
/// key, the JSON's path, its material without `authored_for`), and the sets that write none or leave a texture out:
/// (set id, set key, why). Cached with the set views.
pub fn skin_json_plan(m: &AppModel) -> (Vec<PlannedFile>, Vec<SkippedSet>) {
    let p = plan(m);
    let rows = p
        .rows
        .iter()
        .map(|r| {
            (
                r.id.clone(),
                r.key.clone(),
                r.json.clone(),
                r.material.clone(),
            )
        })
        .collect();
    (rows, p.skips.clone())
}

/// A value the card's range or type refuses (a hand-edited `sdc-project.toml`): CS would ignore the whole file.
fn refused_value(k: &str, v: &Json) -> Option<String> {
    skin_value_problem(k, v).map(|why| format!("{k} = {v} {OUTSIDE_CS} ({why})"))
}

/// What tells this refusal apart from the other CS skin ones (`command::refusals`).
pub(super) const OUTSIDE_CS: &str = "is outside what CS accepts";

/// The sets with a planned file that are outside the run.
pub(super) fn left_out(m: &AppModel) -> Vec<String> {
    let p = plan(m);
    let rows = p.rows.iter().filter(|r| !m.in_run_id(&r.id));
    rows.map(|r| r.id.clone()).collect()
}

/// One file an export writes once it has ended.
#[derive(Debug, Clone, PartialEq)]
pub struct CsSkinFile {
    /// Known to an export only (`prepare_for`).
    pub set: Option<String>,
    /// The JSON's path under the root, `/`-separated (the hash record's key).
    pub rel: String,
    /// The diffuse DDS `authoredFor` hashes.
    pub diffuse: PathBuf,
    pub material: SkinMaterial,
    /// (slot, output path) of each texture in `material`: one not on disk at the end is left out.
    pub outputs: Vec<(&'static str, PathBuf)>,
}

/// What an export about to start writes once it has ended (computed when it starts, like the CS PBR files).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PendingCsSkin {
    pub root: PathBuf,
    pub files: Vec<CsSkinFile>,
    pub notes: Vec<String>,
    /// Paths (as in `files`) refused this run: not orphans.
    pub refused: Vec<String>,
    /// The sets a refusal leaves without a file.
    pub omissions: Vec<Omission>,
    /// Note HF9: a run that leaves sets out (a scope or an excluded group) reports no orphans.
    pub scoped: bool,
}

/// One file per planned set (P4). `None` when no set plans one and nothing is recorded; with a record it is `Some`, so
/// the stale files are reported (P3).
pub(super) fn prepare(m: &AppModel) -> Option<PendingCsSkin> {
    prepare_for(m, false)
}

/// `prepare` for an export (`for_export`), which gets the outcome data too (Note PX): each file's `set`, and `omissions`.
/// Review asks each second and reads neither, so it gets none.
pub(super) fn prepare_for(m: &AppModel, for_export: bool) -> Option<PendingCsSkin> {
    let doc = m.sets_doc.as_ref()?;
    let plan = plan(m);
    let mut p = PendingCsSkin {
        root: m.output_root(),
        scoped: !m.reports_orphans(),
        ..Default::default()
    };
    if plan.rows.is_empty() {
        return (!doc.cs_skin_shas().is_empty()).then_some(p);
    }
    let mut seen = BTreeSet::new();
    // Note HF9: only the sets in the run write their files.
    for r in plan.rows.iter().filter(|r| m.in_run_id(&r.id)) {
        p.notes.extend(r.notes.iter().cloned());
        let refuse = |why: String| Omission::failure(FileKind::CsSkin, &r.id, why);
        let Some(rel) = data_rel(&p.root, &r.json) else {
            let why = format!(
                "{} is outside the export folder {}",
                r.json.display(),
                p.root.display()
            );
            p.notes
                .push(format!("{}: CS skin JSON not written: {why}", r.id));
            if for_export {
                p.omissions.push(refuse(why));
            }
            continue;
        };
        if let Some(why) = r
            .material
            .parameters
            .iter()
            .find_map(|(k, v)| refused_value(k, v))
        {
            p.notes
                .push(format!("{}: CS skin JSON not written: {why}", r.id));
            if for_export {
                p.omissions.push(refuse(why));
            }
            p.refused.push(rel);
            continue;
        }
        // Windows names ignore case; the borrowed-diffuse rule should make this impossible.
        if !seen.insert(rel.to_lowercase()) {
            let why = format!("{rel} is also another set's CS skin JSON");
            p.notes.push(format!("{}: {why}; written once", r.id));
            if for_export {
                p.omissions.push(refuse(why));
            }
            continue;
        }
        p.files.push(CsSkinFile {
            set: for_export.then(|| r.id.clone()),
            rel,
            diffuse: r.diffuse.clone(),
            material: r.material.clone(),
            outputs: r.outputs.clone(),
        });
    }
    Some(p)
}

/// The file's text as it is now: `authoredFor` from the diffuse on disk, textures not on disk left out (returned).
/// `Err` while the diffuse cannot be read.
fn text_now(f: &CsSkinFile) -> std::io::Result<(String, Vec<&'static str>)> {
    let bytes = std::fs::read(&f.diffuse)?;
    let mut mat = f.material.clone();
    let mut dropped = vec![];
    for (slot, out) in &f.outputs {
        if !out.is_file() {
            *mat.texture_mut(slot) = None;
            dropped.push(*slot);
        }
    }
    mat.authored_for = Some((bytes.len() as u64, fnv1a64(&bytes)));
    Ok((material_text(&mat), dropped))
}

/// What the export makes of `f`, and the slots without a texture on disk, which its text leaves out.
fn due(f: &CsSkinFile) -> (Due, Vec<&'static str>) {
    let name = || f.diffuse.file_name().unwrap_or_default().to_string_lossy();
    match text_now(f) {
        Ok((text, dropped)) => (Due::Text(text), dropped),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            (Due::Not(format!("{} was not exported", name())), vec![])
        }
        Err(e) => {
            let why = format!("{} could not be read ({e})", name());
            (Due::Unread(why), vec![])
        }
    }
}

impl PendingCsSkin {
    /// What the next export makes of each file (Note PX). `None`: it follows a texture that `changes`, so that run decides.
    /// All of it is `None` when `stopped` says so, which is asked before each file.
    pub(super) fn dues(
        &self,
        changes: &dyn Fn(&Path) -> bool,
        stopped: &dyn Fn() -> bool,
    ) -> Option<Vec<(PathBuf, Option<Due>)>> {
        let of = |f: &CsSkinFile| {
            if stopped() {
                return None;
            }
            let outputs = f.outputs.iter().map(|(_, o)| o);
            let by_run = std::iter::once(&f.diffuse)
                .chain(outputs)
                .any(|p| changes(p));
            Some((self.root.join(&f.rel), (!by_run).then(|| due(f).0)))
        };
        self.files.iter().map(of).collect()
    }
}

/// After a clean export: write each file whose diffuse is on disk, unless it was edited outside Tessalith, then report
/// the recorded files this run did not write (never deleted). Returns the new record. Each file adds its outcome
/// to `fin`, one kept its row too; `approvals` are the export's (Note LY). `done` gets each file the publish step wrote or adopted (FS-C61).
pub(super) fn finish(
    p: &PendingCsSkin,
    shas: &BTreeMap<String, String>,
    approvals: &super::json_finish::Approvals,
    fin: &mut super::export::Finishing,
    done: &mut Vec<PathBuf>,
) -> BTreeMap<String, String> {
    use super::json_finish::{approved_for, guarded_write};
    fin.notes.extend(p.notes.iter().cloned());
    let mut out = normalized_records(shas);
    let mut written = 0;
    for f in &p.files {
        let path = p.root.join(&f.rel);
        let mut failed = |why: String, note: String| {
            fin.notes.push(format!("{}: {note}", path.display()));
            let set = f.set.as_deref();
            fin.files.push(
                FileOutcome::new(FileKind::CsSkin, set, &path, FileState::Failed).because(why),
            );
        };
        let (due, dropped) = due(f);
        let text = match due {
            Due::Text(text) => text,
            Due::Not(why) => {
                let note = format!("{why}; CS skin JSON not written");
                failed(why, note);
                continue;
            }
            Due::Unread(why) => {
                let note = format!("CS skin JSON not written: {why}");
                failed(why, note);
                continue;
            }
            Due::Nothing => continue,
        };
        for slot in dropped {
            fin.notes.push(format!(
                "{}: the {slot} texture is not in the export folder; left out",
                path.display()
            ));
        }
        let approved = approved_for(approvals, &path);
        let kind = super::review::JsonKind::CsSkin;
        let set = f.set.as_deref();
        let file = guarded_write(&path, &text, kind, set, approved, &mut out, fin);
        written += usize::from(fin.add(file, done));
    }
    if written > 0 {
        fin.notes.push(format!(
            "CS skin JSON written: {written} file{} under {}",
            if written == 1 { "" } else { "s" },
            p.root.display()
        ));
    }
    let this_run = p.files.iter().map(|f| &f.rel).chain(&p.refused);
    for path in orphans(&out, &p.root, this_run)
        .into_iter()
        .filter(|_| !p.scoped)
    {
        fin.notes.push(format!(
            "{}: no Advanced skin set writes this CS skin JSON any more; the file was left in place",
            path.display()
        ));
    }
    out
}

impl super::json_finish::Guarded for PendingCsSkin {
    const NAME: &'static str = "CS skin JSON";
    const KIND: super::review::JsonKind = super::review::JsonKind::CsSkin;
    const GATE: Option<engine::also::Phase> = None;
    fn targets(&self) -> Vec<(Option<String>, PathBuf)> {
        let files = self.files.iter();
        files
            .map(|f| (f.set.clone(), self.root.join(&f.rel)))
            .collect()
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
        let files: Vec<(String, String)> = self
            .files
            .iter()
            .filter_map(|f| Some((f.rel.clone(), text_now(f).ok()?.0)))
            .collect();
        super::also::current_files(&self.root, &files)
    }
    const TABLE: crate::sets_doc::HashTable = crate::sets_doc::HashTable::CsSkin;
    fn planned(&self, written: &dyn Fn(&Path) -> bool) -> Vec<super::json_finish::PlannedFolder> {
        let files = self
            .files
            .iter()
            .filter_map(|f| {
                let path = self.root.join(&f.rel);
                // Ruling 3c-50: the text hashes the diffuse's bytes and leaves out a texture not on disk (`text_now`), so
                // with a DDS of the file this run may write, the run decides it.
                let pending = std::iter::once(&f.diffuse)
                    .chain(f.outputs.iter().map(|(_, o)| o))
                    .any(|p| written(p));
                if pending {
                    return Some((path, None));
                }
                // `finish` skips a file whose diffuse cannot be read.
                text_now(f).ok().map(|(text, _)| (path, Some(text)))
            })
            .collect();
        vec![(self.root.clone(), files)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn skin_with_refusals(root: &Path) -> AppModel {
        let mut m = AppModel::placeholder(Default::default());
        m.root = Some(root.to_path_buf());
        m.sets_doc = Some(crate::sets_doc::SetsDoc::open(root));
        // A normal plan cannot put a diffuse outside the export folder, and a bad skin value blocks the button.
        let row = |id: &str, folder: &Path| PlanRow {
            id: id.into(),
            key: id.into(),
            json: folder.join(format!("{id}.csskin.json")),
            diffuse: folder.join(format!("{id}.dds")),
            material: SkinMaterial::default(),
            outputs: vec![],
            notes: vec![],
        };
        let out = m.output_root();
        let mut bad = row("bad", &out);
        bad.material
            .parameters
            .insert("Reflectance".into(), serde_json::json!(0.5));
        let rows = vec![row("good", &out), bad, row("away", root)];
        super::super::cached(
            &m,
            |_| None,
            |c, v| c.cs_skin = Some(v),
            || {
                Arc::new(Plan {
                    rows,
                    skips: vec![],
                })
            },
        );
        m
    }

    #[test]
    fn skin_value_and_path_refusals_are_export_omissions() {
        let d = tempfile::tempdir().unwrap();
        let m = skin_with_refusals(d.path());
        let run = prepare_for(&m, true).unwrap();
        assert_eq!(run.files.len(), 1, "{run:?}");
        assert_eq!(run.files[0].set.as_deref(), Some("good"));
        assert_eq!(run.omissions.len(), 2, "{run:?}");
        for (set, why) in [
            ("bad", "Reflectance"),
            ("away", "outside the export folder"),
        ] {
            assert!(
                run.omissions.iter().any(|o| o.kind == FileKind::CsSkin
                    && o.failure
                    && o.set == set
                    && o.why.contains(why)),
                "{run:?}"
            );
        }
    }

    #[test]
    fn skin_preview_collects_no_outcome_data() {
        let d = tempfile::tempdir().unwrap();
        let m = skin_with_refusals(d.path());
        let preview = prepare(&m).unwrap();
        assert_eq!(
            (preview.files.len(), preview.refused.len()),
            (1, 1),
            "{preview:?}"
        );
        assert!(
            preview.files[0].set.is_none() && preview.omissions.is_empty(),
            "{preview:?}"
        );
    }

    fn pending(
        root: &Path,
        diffuse: PathBuf,
        outputs: Vec<(&'static str, PathBuf)>,
    ) -> PendingCsSkin {
        PendingCsSkin {
            root: root.into(),
            files: vec![CsSkinFile {
                set: Some("h".into()),
                rel: "textures/h.csskin.json".into(),
                diffuse,
                material: SkinMaterial {
                    controls: Some("textures/h_rfaos.dds".into()),
                    ..Default::default()
                },
                outputs,
            }],
            ..Default::default()
        }
    }

    /// The finish-time drop: a texture the export did not leave on disk is left out, with a note; the file is written.
    #[test]
    fn a_texture_missing_at_the_end_is_left_out_with_a_note() {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("textures");
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("h.dds"), b"DDS x").unwrap();
        let p = pending(
            d.path(),
            t.join("h.dds"),
            vec![("controls", t.join("h_rfaos.dds"))],
        );
        let mut fin = super::super::export::Finishing::default();
        let shas = finish(
            &p,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &mut fin,
            &mut vec![],
        );
        let notes = fin.notes;
        let text = std::fs::read_to_string(t.join("h.csskin.json")).unwrap();
        assert!(!text.contains("textures/h_rfaos.dds"), "{text}");
        assert!(text.contains("authoredFor"), "{text}");
        assert!(
            notes
                .iter()
                .any(|n| n.contains("the controls texture is not in the export folder")),
            "{notes:?}"
        );
        assert_eq!(shas.len(), 1);
    }

    /// Fix round 1 #2: a missing diffuse and an unreadable one (here a folder) say which, with the error.
    #[test]
    fn a_missing_diffuse_and_an_unreadable_one_get_their_own_notes() {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("textures");
        std::fs::create_dir_all(t.join("h.dds")).unwrap();
        for (diffuse, want, not) in [
            (t.join("gone.dds"), "was not exported", "could not be read"),
            (t.join("h.dds"), "could not be read", "was not exported"),
        ] {
            let mut fin = super::super::export::Finishing::default();
            finish(
                &pending(d.path(), diffuse, vec![]),
                &BTreeMap::new(),
                &BTreeMap::new(),
                &mut fin,
                &mut vec![],
            );
            let all = fin.notes.join("\n");
            assert!(all.contains(want) && !all.contains(not), "{all}");
            assert!(!t.join("h.csskin.json").exists());
        }
    }
}
