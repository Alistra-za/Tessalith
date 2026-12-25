//! What stops an `sdc export`, each with what to change in which file (Note PX). It asks what the window asks before its
//! Export, and what the window only finds out by the files an export leaves out.
use super::super::items::{alpha_asked, Decision, ItemStatus};
use super::super::pbr_export::{
    broken_links, export_asks, export_blocks, ExportIssue, ON_SKIN_CARD,
};
use super::super::review::{REVIEW_NOTHING, REVIEW_PLANNING};
use super::super::sets::views;
use super::super::target_mod::{overlaps, resolve_review_directory};
use super::super::{also, cs_pbr, cs_pbr_export, xpmf_json, AppModel};
use super::inventory::{Inspected, ObservedFile};
use crate::crash_log::{discover, Recovery};
use engine::codes::Code;
use engine::command_wire::{Issue, ScanState};
use engine::inventory::{file_on_the_way, OutputState, PlannedOutput};
use engine::outcome::FileKind;
use engine::publish::path_key;
use engine::sets::{same_id, set_id};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    /// The export can't start with these files or this destination (exit 2). Then no block and no question is listed.
    pub usage: Option<String>,
    pub blocks: Vec<Issue>,
    /// What `--accept-questions` answers.
    pub questions: Vec<Issue>,
    /// Crash backups that hold edits the window would offer.
    pub recovery: Vec<PathBuf>,
    pub recovery_unread: Vec<PathBuf>,
    pub nif_drafts: Vec<PathBuf>,
    pub scan: ScanState,
}

/// Of a settled model with Review open; `seen` is what `inspect` said of it.
pub fn check(m: &AppModel, seen: &Inspected) -> Checked {
    let usage = usage(m);
    let (blocks, questions) = match usage {
        Some(_) => (vec![], vec![]),
        // The model still holds the plan before it.
        None if m.plan_failed => (vec![plan_failure(m)], vec![]),
        None => (blocks(m, seen), questions(m)),
    };
    let (recovery, recovery_unread) = recoveries(m);
    let mut nif_drafts = vec![];
    if let Some(root) = &m.root {
        drafts(&root.join("_sdc/nif-edits"), &mut nif_drafts);
    }
    nif_drafts.sort();
    Checked {
        usage,
        blocks,
        questions,
        recovery,
        recovery_unread,
        nif_drafts,
        scan: scan(m),
    }
}

/// Where an export's folder is named.
const WHERE: &str =
    "-o, or export_folder (with Also export also_location) in [project] of sdc-project.toml";

/// Reads the two documents and how the folders resolve, never an output: `inspect` asks it before it looks at one.
pub(super) fn usage(m: &AppModel) -> Option<String> {
    let Some(root) = m.root.as_deref() else {
        return Some("no project folder is open".into());
    };
    let unusable = [
        ("sdc.toml", m.project.as_ref().and_then(|p| p.error())),
        (
            "sdc-project.toml",
            m.sets_doc.as_ref().and_then(|d| d.error()),
        ),
    ];
    let unusable = unusable.into_iter().filter_map(|(file, why)| {
        Some(format!(
            "The export stops: {file} can't be used. Correct the file: {}",
            why?
        ))
    });
    let stops = m.project_cleaned.stops.iter();
    let stops = stops.map(|s| {
        // The text of a setting that is only skipped, and this one is not.
        let text = s.text().replacen(": skipped ", ": ", 1);
        format!("The export stops: {text}. Correct it or remove it")
    });
    let skipped = m.skipped_settings();
    let open = skipped.iter().filter_map(|s| s.ask());
    let open = open.map(|ask| format!("The export stops: {ask}"));
    let all: Vec<String> = unusable.chain(stops).chain(open).collect();
    if !all.is_empty() {
        return Some(all.join("\n"));
    }
    folders(m, root)
        .err()
        .map(|why| format!("The export stops: {why}"))
}

/// Design 6: the export's folders as they resolve on the disk. `Err`: why it may not write there.
fn folders(m: &AppModel, root: &Path) -> Result<(), String> {
    let export = m.export_folder_ref().ok_or(
        "no export folder is chosen. Pass -o <folder>, or set export_folder in [project] of sdc-project.toml",
    )?;
    let also = m.also_runs();
    let out = m.export_mode.as_ref().and_then(|mode| mode.out.as_deref());
    let location = m.sets_doc.as_ref().and_then(|d| d.also_location());
    let named = match out {
        Some(out) => vec![("-o", out)],
        None => {
            let location = location.as_deref().filter(|_| also);
            let location = location.map(|l| ("also_location in [project] of sdc-project.toml", l));
            let export = ("export_folder in [project] of sdc-project.toml", export);
            [export].into_iter().chain(location).collect()
        }
    };
    for (key, folder) in named {
        if let Some(why) = no_folder(folder) {
            return Err(format!(
                "{key} is \"{}\", {why}. Give the whole path of a folder",
                folder.display()
            ));
        }
    }
    if also {
        m.also_gate_with(None).map_err(|why| match why.as_str() {
            also::NEEDS_CS => {
                format!("{why}. In sdc.toml, set target = \"cs\" or remove also from [export]")
            }
            _ => format!("{why}. Correct [export] in sdc.toml, or the folder: {WHERE}"),
        })?;
    }

    let own = root.join("_sdc");
    let resolve = |p: &Path| {
        resolve_review_directory(p).ok_or_else(|| {
            format!(
                "{} can't be resolved: a link on the way leads nowhere, or a folder can't be read. Repair it, or choose \
                 another folder: {WHERE}",
                p.display()
            )
        })
    };
    let folder = |p: &Path| {
        let Some(file) = file_on_the_way(p) else {
            return resolve(p);
        };
        // The project's own stays where it is, whatever folder is chosen.
        let other = match p == own {
            true => String::new(),
            false => format!(", or choose another folder: {WHERE}"),
        };
        Err(format!(
            "{} is not a folder, and {} must be one. Move or rename it{other}",
            file.display(),
            p.display()
        ))
    };
    let written = match also {
        true => m.also_outputs(),
        false => vec![export.to_path_buf()],
    };
    let project = resolve(root)?;
    let mut roots = vec![];
    for chosen in written {
        // The request's own root: below `chosen` for a project opened inside `textures`.
        let planned = m.planned_root(&chosen).unwrap_or_else(|| chosen.clone());
        // Without the `\` it ends with when nothing is below `chosen`.
        let planned: PathBuf = planned.components().collect();
        for p in [&chosen, &planned] {
            let problem = engine::also::export_folder_problem(root, p)
                .or(engine::also::export_folder_problem(&project, &folder(p)?));
            if let Some(why) = problem {
                return Err(format!("{}: {why} It is set by {WHERE}", p.display()));
            }
        }
        // The JSON files go below `chosen` itself.
        roots.extend([chosen, planned.join("_sdc"), planned]);
    }
    roots.push(own.clone());
    let target = m.sets_doc.as_ref().and_then(|d| d.target_mod());
    let real_target = target.as_deref().map(resolve).transpose()?;
    for p in &roots {
        let real = folder(p)?;
        if real_target.as_ref().is_some_and(|t| overlaps(t, &real)) {
            return Err(format!(
                "{} is the target mod, lies in it or holds it (target_mod in [project] of sdc-project.toml). Correct \
                 target_mod, or choose another folder: {WHERE}",
                p.display()
            ));
        }
    }
    Ok(())
}

fn no_folder(p: &Path) -> Option<&'static str> {
    if p.to_string_lossy().trim().is_empty() {
        Some("which names no folder")
    } else if !p.is_absolute() {
        Some("which is not a whole path")
    } else if std::path::absolute(p).is_ok_and(|p| p.parent().is_none()) {
        Some("which is a whole drive")
    } else {
        None
    }
}

fn general(text: impl Into<String>, fix: impl Into<String>) -> Issue {
    Issue {
        sets: vec![],
        text: text.into(),
        fix: fix.into(),
    }
}

fn of_model(i: &ExportIssue) -> Issue {
    let sets = [Some(&i.set_id), i.other.as_ref()].into_iter().flatten();
    let text = i.text.strip_suffix(ON_SKIN_CARD).unwrap_or(&i.text);
    Issue {
        sets: sets.filter(|s| !s.is_empty()).cloned().collect(),
        text: text.to_string(),
        fix: format!("In sdc-project.toml, {}", i.toml),
    }
}

fn plan_failure(m: &AppModel) -> Issue {
    let said = Some(m.status_line.as_str()).filter(|s| s.starts_with("Planning failed"));
    general(
        said.unwrap_or("Planning failed"),
        "Correct the file or the setting of sdc.toml it names",
    )
}

fn blocks(m: &AppModel, seen: &Inspected) -> Vec<Issue> {
    let mut out: Vec<Issue> = export_blocks(m).iter().map(of_model).collect();
    let views = views(m);
    let in_run = views.iter().filter(|v| m.view_in_run(v));
    out.extend(in_run.flat_map(broken_links).map(|i| of_model(&i)));
    if m.inputs_unsettled() {
        out.push(general(
            "The sets changed while planning: two outputs may share one path",
            "In sdc-project.toml, give the sets paths of their own: rename, match1 to match8 and [sets.txst] of their \
             [[sets]] tables",
        ));
    }
    out.extend(failed_looks(seen));
    out.extend(blocked_files(seen));
    out.extend(records(m, seen));
    out.extend(slot_clashes(m, seen));
    out.extend(shared_paths(m, seen));
    out.extend(cs_pbr_clashes(m));
    out.extend(xpmf_clashes(m));
    out.extend(seen.refused.iter().cloned());
    if out.is_empty() {
        if let Err(why) = m.review_gate() {
            let fix = match why.as_str() {
                REVIEW_NOTHING => "Put the source textures in the project folder",
                REVIEW_PLANNING => "Run sdc export again",
                _ => "Correct the setting of sdc.toml or sdc-project.toml it names",
            };
            out.push(general(why, fix));
        }
    }
    out
}

/// An output that can't be looked at. One error is often that of every file in a folder (its manifest's), so each is said
/// once.
fn failed_looks(seen: &Inspected) -> Vec<Issue> {
    let mut by_error: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    if let Some(f) = &seen.failed {
        by_error.insert(&f.message, vec![]);
    }
    for o in &seen.outputs {
        if let OutputState::Failed(why) = &o.state {
            by_error.entry(why).or_default().push(o);
        }
    }
    let one = |(why, files): (&str, Vec<&PlannedOutput>)| {
        let text = match &files[..] {
            [] => why.to_string(),
            [one] => format!("{}: {why}", one.output.display()),
            [one, more @ ..] => {
                format!("{} (and {} more): {why}", one.output.display(), more.len())
            }
        };
        let sets: BTreeSet<&String> = files.iter().map(|o| &o.set).collect();
        Issue {
            sets: sets.into_iter().filter(|s| !s.is_empty()).cloned().collect(),
            text,
            fix: format!(
                "Make the file it names readable and writable, or remove it, or choose another folder: {WHERE}"
            ),
        }
    };
    by_error.into_iter().map(one).collect()
}

/// The JSON files and copies whose write fails for what stands in their place, by that.
fn blocked_files(seen: &Inspected) -> Vec<Issue> {
    let mut by_place: BTreeMap<&Path, Vec<_>> = BTreeMap::new();
    for f in &seen.json {
        if let Some(at) = &f.in_the_way {
            by_place.entry(at).or_default().push(f);
        }
    }
    let one = |(at, files): (&Path, Vec<&ObservedFile>)| {
        let sets: BTreeSet<&String> = files.iter().filter_map(|f| f.set.as_ref()).collect();
        let file = files[0].path.display();
        let at_text = at.display();
        Issue {
            sets: sets.into_iter().cloned().collect(),
            text: match at == files[0].path {
                true => format!("{file} is a folder, and the export writes a file there"),
                false => {
                    format!("{at_text} is not a folder, and the export writes {file} below it")
                }
            },
            fix: format!("Move or rename {at_text}, or choose another folder: {WHERE}"),
        }
    };
    by_place.into_iter().map(one).collect()
}

/// `_sdc/generated.json` can't take the hashes of the JSON files, so the next export would keep them as someone else's.
fn records(m: &AppModel, seen: &Inspected) -> Option<Issue> {
    let doc = m.sets_doc.as_ref();
    let doc = doc.filter(|d| d.sidecar_refused() && !seen.json.is_empty())?;
    let at = doc.sidecar_path();
    let at = at.display();
    Some(general(
        format!("{at} can't take the records of the JSON files: it is a link, can't be read or holds no JSON object"),
        format!("Repair, move or remove {at}"),
    ))
}

/// One that wants a path: its set, what it is made from, and why it is not written there.
struct Writer<'a> {
    set: &'a str,
    from: String,
    /// An output of the engine; the finishers write the others.
    output: bool,
    not_written: Option<&'a str>,
}

impl Writer<'_> {
    fn text(&self) -> String {
        let of = match self.set {
            "" => String::new(),
            set => format!(" of {set}"),
        };
        let not = self.not_written.map(|why| format!(", not written: {why}"));
        format!("{}{of}{}", self.from, not.unwrap_or_default())
    }
}

/// `file` as the keys of `sdc.toml` name it.
fn file_key(m: &AppModel, file: &Path) -> String {
    let root = m.root.as_deref().unwrap_or(Path::new(""));
    let file = file.strip_prefix(root).unwrap_or(file);
    file.to_string_lossy().replace('\\', "/")
}

/// The files that lost the one detail slot of their set to each other (Note GW1), by the set. The engine says that as it
/// says a lost path, though each file has a path of its own.
fn lost_slots(seen: &Inspected) -> BTreeMap<&str, BTreeSet<&Path>> {
    let lost = |o: &&PlannedOutput| matches!(o.state, OutputState::Duplicate(_));
    let lost: Vec<_> = seen.outputs.iter().filter(lost).collect();
    let names = |a: &PlannedOutput, b: &PlannedOutput| match &a.state {
        OutputState::Duplicate(owners) => owners
            .iter()
            .any(|w| w.set == b.set && w.source == b.source),
        _ => false,
    };
    let mut out: BTreeMap<&str, BTreeSet<&Path>> = BTreeMap::new();
    for (n, a) in lost.iter().enumerate() {
        for b in &lost[n + 1..] {
            let apart = path_key(&a.output) != path_key(&b.output);
            if a.phase == b.phase && a.set == b.set && apart && names(a, b) && names(b, a) {
                let files = [a.source.as_path(), b.source.as_path()];
                out.entry(&a.set).or_default().extend(files);
            }
        }
    }
    out
}

fn slot_clashes(m: &AppModel, seen: &Inspected) -> Vec<Issue> {
    let clash = |(set, files): (&str, BTreeSet<&Path>)| {
        let files: Vec<String> = files.into_iter().map(|f| file_key(m, f)).collect();
        Issue {
            sets: vec![set.to_string()],
            text: format!(
                "{set} has one slot for a detail map and {} for it, so none is written: {}",
                files.len(),
                files.join(", ")
            ),
            fix: format!(
                "In [project] of sdc-project.toml, name all of them but one in no_set, for example no_set = {:?}",
                &files[1..]
            ),
        }
    };
    lost_slots(seen).into_iter().map(clash).collect()
}

/// Two files for one path, in any folder of the export.
fn shared_paths(m: &AppModel, seen: &Inspected) -> Vec<Issue> {
    let slots = lost_slots(seen);
    let output = |set, file: &Path, not_written| Writer {
        set,
        from: file_key(m, file),
        output: true,
        not_written,
    };
    let rows = seen.outputs.iter();
    let rows = rows.filter(|o| !matches!(o.state, OutputState::NotMade { .. }));
    let outputs = rows
        .clone()
        .map(|o| (o.output.as_path(), output(o.set.as_str(), &o.source, None)));
    let json = seen.json.iter().map(|f| {
        let writer = Writer {
            set: f.set.as_deref().unwrap_or_default(),
            from: match f.kind {
                FileKind::Copy => "a borrowed copy".to_string(),
                kind => format!("a JSON file ({kind:?})"),
            },
            output: false,
            not_written: None,
        };
        (f.path.as_path(), writer)
    });
    let mut at: BTreeMap<String, (&Path, Vec<Writer>)> = BTreeMap::new();
    for (path, writer) in outputs.chain(json) {
        let (_, all) = at.entry(path_key(path)).or_insert((path, vec![]));
        all.push(writer);
    }
    // After the rows, so an owner with a row of its own is there already.
    for o in rows {
        let OutputState::Duplicate(owners) = &o.state else {
            continue;
        };
        // `slot_clashes` says those.
        let of_slot = |set: &str, file: &Path| slots.get(set).is_some_and(|s| s.contains(file));
        if of_slot(&o.set, &o.source) && owners.iter().all(|w| of_slot(&w.set, &w.source)) {
            at.remove(&path_key(&o.output));
            continue;
        }
        let all = &mut at.get_mut(&path_key(&o.output)).expect("its own row").1;
        let here = owners.iter();
        for owner in here.filter(|w| !of_slot(&w.set, &w.source)) {
            let w = output(&owner.set, &owner.source, owner.not_written.as_deref());
            if !all.iter().any(|x| x.set == w.set && x.from == w.from) {
                all.push(w);
            }
        }
    }
    let clash = |(path, all): (&Path, Vec<Writer>)| {
        let fix = match all.last().filter(|_| all.iter().all(|w| w.output)) {
            Some(w) => {
                let (stem, ext) = w.from.rsplit_once('.').unwrap_or((&w.from, "png"));
                format!(
                    "In sdc.toml, give one of the files another name, for example [inputs.{:?}] with as = {:?}",
                    w.from,
                    format!("{stem}_2.{ext}")
                )
            }
            None => "In sdc-project.toml, take the slot out of [sets.borrow] of a set that borrows it, or name the set's \
                     own file in its remove"
                .to_string(),
        };
        let texts: Vec<String> = all.iter().map(Writer::text).collect();
        let sets: BTreeSet<&str> = all.iter().map(|w| w.set).collect();
        Issue {
            sets: sets
                .into_iter()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            text: format!("{} is one path for {}", path.display(), texts.join(" and ")),
            fix,
        }
    };
    let shared = at.into_values().filter(|(_, all)| all.len() > 1);
    shared.map(clash).collect()
}

/// " (b and c are excluded)" for those of `sets` outside the run.
fn excluded(m: &AppModel, sets: &[&str]) -> String {
    let out: Vec<&str> = sets.iter().copied().filter(|s| !m.in_run_id(s)).collect();
    match out.len() {
        0 => String::new(),
        1 => format!(" ({} is excluded from the export)", out[0]),
        _ => format!(" ({} are excluded from the export)", out.join(" and ")),
    }
}

/// The Community Shaders files `cs_pbr_export` refuses to a set in the run.
fn cs_pbr_clashes(m: &AppModel) -> Vec<Issue> {
    let doc = m
        .sets_doc
        .as_ref()
        .filter(|_| m.target == engine::config::Target::Cs);
    let entries = doc.map(|d| d.entries()).unwrap_or_default();
    let binders = cs_pbr_export::binders(&entries);
    let mut said = BTreeSet::new();
    let mut out = vec![];
    for ((set, kind, edid), why) in cs_pbr_export::refusals(&entries) {
        let one: (cs_pbr::Kind, String) = (kind, edid.to_lowercase());
        if !m.in_run_id(&set) || !said.insert(one.clone()) {
            continue;
        }
        let sets = &binders[&one];
        out.push(Issue {
            sets: sets.iter().map(|s| s.to_string()).collect(),
            text: format!("{why}, so its file is not written{}", excluded(m, sets)),
            fix: format!(
                "In sdc-project.toml, correct edids in [sets.{}] of {}: each editor ID in one set only, and usable as a \
                 file name",
                kind.key(),
                sets.join(" or ")
            ),
        });
    }
    out
}

/// The XPMF profiles refused to a set in the run because another set's has the same file name.
fn xpmf_clashes(m: &AppModel) -> Vec<Issue> {
    let entries = m.sets_doc.as_ref().map(|d| d.entries()).unwrap_or_default();
    let mut said = BTreeSet::new();
    let mut out = vec![];
    for (n, e) in entries.iter().enumerate() {
        // The first entry with an id decides, as in `xpmf_json::prepare_for`.
        let first = !entries[..n].iter().any(|o| same_id(&o.id, &e.id));
        if e.xpmf.is_none() || !first || !m.in_run_id(&e.id) {
            continue;
        }
        let Ok(name) = xpmf_json::file_name(&e.id) else {
            continue;
        };
        let others = xpmf_json::name_clashes(&views(m), &entries, e, &name);
        // A set that gets no profile for a reason of its own is an omission, not a clash.
        if others.is_empty() || xpmf_json::profile(m, e).is_err() || !said.insert(name.clone()) {
            continue;
        }
        let sets: Vec<&str> = std::iter::once(e.id.as_str()).chain(others).collect();
        out.push(Issue {
            sets: sets.iter().map(|s| s.to_string()).collect(),
            text: format!(
                "The XPMF profile {name} is that of {}, so it is not written{}",
                sets.join(" and "),
                excluded(m, &sets)
            ),
            fix: format!(
                "In sdc-project.toml, remove [sets.xpmf] from all of {} but one; the file is named after the set",
                sets.join(", ")
            ),
        });
    }
    out
}

fn questions(m: &AppModel) -> Vec<Issue> {
    let waits =
        |i: &&super::super::TextureItem| i.status == ItemStatus::NeedsDecision && m.item_in_run(i);
    let mut out: Vec<Issue> = m
        .items
        .iter()
        .filter(waits)
        .map(|i| undecided(m, i))
        .collect();
    out.extend(export_asks(m).iter().map(|ask| {
        let mut i = of_model(ask);
        i.fix += "; or pass --accept-questions, which keeps the entry as it is";
        i
    }));
    out
}

/// The question of one texture, with the `[files]` settings that answer it.
fn undecided(m: &AppModel, i: &super::super::TextureItem) -> Issue {
    let said = |c: Code| {
        let own = i.warnings.iter().find(|w| w.code == c);
        let text = own.map_or(c.sentence(), |w| w.message.as_str());
        format!("{}: {text}", c.as_str())
    };
    let (mut texts, mut write, mut allow) = (vec![], vec![], vec![]);
    for d in &i.decisions {
        match d {
            Decision::Subtype { suggested } => {
                let (proposed, id) = match suggested {
                    Some(st) => (format!(" (suggested: {})", st.id()), st.id()),
                    None => (String::new(), "<type>"),
                };
                texts.push(format!("its type is not known{proposed}"));
                write.push(format!("subtype = \"{id}\""));
            }
            Decision::AlphaMeaning => {
                let policy = serde_json::json!(alpha_asked(i));
                texts.push(format!(
                    "what its alpha means is not known (proposed: {policy})"
                ));
                write.push(format!("alpha.policy = {policy}"));
            }
            Decision::NotACubeSource => {
                let sources = engine::cube::plan::CUBE_SOURCES;
                texts.push(format!("a cubemap needs {sources}, and this is none"));
                write.push("subtype = \"<type>\"".into());
            }
            Decision::Acknowledge(c) => {
                texts.push(said(*c));
                allow.push(format!("\"{}\"", c.as_str()));
            }
            Decision::Change(c) => {
                texts.push(said(*c));
                write.push(match c {
                    Code::CfgUnavailable => "subtype = \"<type>\"".into(),
                    _ => "format = \"<format>\"".to_string(),
                });
            }
        }
    }
    if !allow.is_empty() {
        write.push(format!("allow = [{}]", allow.join(", ")));
    }
    let set = i.set_key.as_ref().map(|key| set_id(&m.sets_root(), key));
    Issue {
        sets: set.into_iter().collect(),
        text: format!("{}: {}", i.key, texts.join("; ")),
        fix: format!(
            "In sdc.toml, in [files.{:?}], write {} (sdc presets schema config lists the words); or pass \
             --accept-questions, which leaves the texture out",
            i.key,
            write.join(" and ")
        ),
    }
}

/// The crash backups of both documents that hold something new, and what may be one and can't be read.
fn recoveries(m: &AppModel) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut waiting, mut unread) = (vec![], vec![]);
    for file in ["sdc.toml", "sdc-project.toml"] {
        let Some(doc) = m.root.as_ref().map(|r| r.join(file)) else {
            continue;
        };
        // The window drops one with nothing new and looks for the next.
        let mut empty = vec![];
        loop {
            let seen = discover(&doc, None, &empty);
            let Some(found) = seen.found else {
                unread.extend(seen.unread);
                break;
            };
            if found.kind(&doc, None) == Recovery::Empty {
                empty.push(found.chosen);
                continue;
            }
            unread.extend(seen.unread);
            waiting.extend(found.candidates.into_iter().map(|(path, _)| path));
            break;
        }
    }
    (waiting, unread)
}

/// The NIF edits not exported yet (`edit_doc::draft_path`).
fn drafts(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    for e in entries {
        let draft = e
            .file_name()
            .to_string_lossy()
            .ends_with(".sdc-nifedit.toml");
        // A link is no folder here, so none is followed.
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            drafts(&e.path(), out);
        } else if draft {
            out.push(e.path());
        }
    }
}

fn scan(m: &AppModel) -> ScanState {
    use modscan::{store::Store, ScanError};
    let Some(db) = m.scan_db.as_deref().filter(|db| db.is_file()) else {
        return ScanState::None;
    };
    match Store::open_read_only(db) {
        Ok(_) => {}
        Err(ScanError::SchemaVersion { .. }) => return ScanState::OtherVersion,
        Err(_) => return ScanState::None,
    }
    let modified = std::fs::metadata(db).and_then(|md| md.modified());
    modified.map_or(ScanState::None, |at| ScanState::From {
        modified: engine::events::rfc3339(at),
    })
}
