//! `set`: scripted edits of many NIFs into another folder. No input is ever written, and a file is changed whole or
//! not at all.
use super::files::{collect, linked_below, record_of, resolved, Input};
use super::rows::{BlockRow, Done, Finding, Row, SetState, Usage};
use super::{guarded, read, Tally};
use crate::ui::header::display_path;
use engine::api::CancelToken;
use engine::publish::{link_at, observe, path_key, publish, Claim, Observation, Outcome};
use nif::edit::assign::{self, Assignment, Lacks, What};
use nif::edit::validate::{validate, Level};
use nif::edit::{apply, Outcome as OpOutcome, Owner};
use nif::header::Header;
use nif::model::{read_model, NifModel};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct SetRequest {
    pub inputs: Vec<PathBuf>,
    pub recursive: bool,
    pub out: PathBuf,
    /// Exact names; empty for every shape.
    pub shapes: Vec<String>,
    /// `name=value`, run in this order.
    pub assignments: Vec<String>,
    pub dry_run: bool,
    /// Replace files that are at the output already.
    pub overwrite: bool,
    /// Write a file although the change adds an error.
    pub allow_errors: bool,
}

fn usage<T>(text: String) -> Result<T, Usage> {
    Err(Usage {
        text,
        ..Usage::default()
    })
}

/// One [`Row::Set`] per file. Everything that can be refused for the whole command is refused before the first write.
pub fn set(
    req: &SetRequest,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    if req.assignments.is_empty() {
        return usage("nothing to set: give at least one name=value".into());
    }
    let parsed = req.assignments.iter().map(|a| assign::parse(a));
    let assignments = parsed.collect::<Result<Vec<_>, _>>().map_err(|e| Usage {
        text: e.text,
        word: e.word,
        known: e.known,
    })?;
    let out = real_output(req)?;
    let (files, failed) = collect(&req.inputs, req.recursive)?;
    no_clash(req, &out, &files)?;
    let mut tally = Tally::default();
    for r in failed {
        tally.count(&r);
        row(r);
    }
    for file in files {
        if cancel.is_cancelled() {
            tally.0.cancelled = true;
            break;
        }
        let r = guarded(|| one(req, &assignments, &out, &file)).unwrap_or_else(|why| {
            let path = file.path.display().to_string();
            Row::Failed { path, why }
        });
        tally.0.files += 1;
        tally.count(&r);
        row(r);
    }
    Ok(tally.done())
}

/// `-o` with its links resolved. Refused: a file, an input folder, and a folder below one, which the next run would
/// take for input.
fn real_output(req: &SetRequest) -> Result<PathBuf, Usage> {
    let shown = req.out.display();
    if req.out.as_os_str().is_empty() {
        return usage("name the output folder".into());
    }
    let out = resolved(&req.out).map_err(|e| Usage {
        text: format!("{shown}: {e}"),
        ..Usage::default()
    })?;
    if std::fs::metadata(&out).is_ok_and(|m| !m.is_dir()) {
        return usage(format!("{shown}: the output is a file, not a folder"));
    }
    let key = path_key(&out);
    for input in req.inputs.iter().filter(|i| i.is_dir()) {
        // An input that can't be resolved can't be read either: `collect` names it.
        let Ok(real) = std::fs::canonicalize(input) else {
            continue;
        };
        let input_key = path_key(&real);
        let below = format!("{}/", input_key.trim_end_matches('/'));
        if key == input_key || key.starts_with(&below) {
            return usage(format!(
                "{shown}: the output is in the input folder {}; choose a folder outside it",
                input.display()
            ));
        }
    }
    Ok(out)
}

/// Refuses two files for one output, and an output that is an input. Names that differ in case only are one name.
fn no_clash(req: &SetRequest, out: &Path, files: &[Input]) -> Result<(), Usage> {
    // An input that is a link counts at its own place too.
    let own = |f: &Input| {
        let full = std::path::absolute(&f.path).ok()?;
        Some(resolved(full.parent()?).ok()?.join(full.file_name()?))
    };
    let real = |f: &Input| std::fs::canonicalize(&f.path).ok();
    let places = files.iter().flat_map(|f| [own(f), real(f)]).flatten();
    let inputs: HashSet<String> = places.map(|p| path_key(&p)).collect();
    let mut taken: HashMap<String, &Input> = HashMap::new();
    for f in files {
        let key = path_key(&out.join(&f.rel));
        let to = req.out.join(&f.rel);
        if inputs.contains(&key) {
            return usage(format!(
                "{}: the output is an input file; choose another output folder",
                to.display()
            ));
        }
        if let Some(first) = taken.insert(key, f) {
            return usage(format!(
                "{} and {} would both be written to {}",
                first.path.display(),
                f.path.display(),
                to.display()
            ));
        }
    }
    Ok(())
}

fn one(
    req: &SetRequest,
    assignments: &[Assignment],
    out: &Path,
    file: &Input,
) -> Result<Row, String> {
    let dest = out.join(&file.rel);
    // Looked at before the edit, so that a file that appears or changes meanwhile is kept.
    let kept = kept(out, &dest, req.overwrite)?;
    let b = std::fs::read(&file.path).map_err(|e| e.to_string())?;
    let source = read_model(&b).map_err(|e| e.to_string())?;
    let edited = edit(&b, &source, &req.shapes, assignments)?;
    let row = |state, changes, findings| Row::Set {
        path: file.path.display().to_string(),
        out: req.out.join(&file.rel).display().to_string(),
        state,
        changes,
        skipped: edited.skipped.clone(),
        findings,
    };
    if edited.bytes == b {
        return Ok(row(SetState::Unchanged, vec![], vec![]));
    }
    let d = nif::diff::diff(&b, &edited.bytes).map_err(|e| e.to_string())?;
    let changes: Vec<BlockRow> = read::block_rows(d.blocks);
    let findings = new_errors(&source, &edited.bytes)?;
    if !findings.is_empty() && !req.allow_errors {
        let state = SetState::Refused("the change adds an error the file didn't have".into());
        return Ok(row(state, changes, findings));
    }
    let first = match kept {
        Looked::Kept(why) => return Ok(row(SetState::Kept(why), changes, findings)),
        Looked::Free(first) => first,
    };
    if req.dry_run {
        return Ok(row(SetState::WouldWrite, changes, findings));
    }
    let claim = Claim {
        any: req.overwrite,
        no_clobber: !req.overwrite,
        ..Claim::default()
    };
    let state = match publish(&dest, &edited.bytes, &claim, Some(first)) {
        Ok(Outcome::Done { .. }) => SetState::Written,
        Ok(Outcome::NotWritten(n)) => SetState::Kept(n.reason.to_string()),
        Err(e) => return Err(e.to_string()),
    };
    Ok(row(state, changes, findings))
}

enum Looked {
    Kept(String),
    Free(Observation),
}

/// A resolved path has Windows' `\\?\` prefix, which nobody typed.
fn shown(p: &Path) -> String {
    display_path(&p.display().to_string()).into_owned()
}

/// What is at the output, and whether it stays.
fn kept(out: &Path, dest: &Path, overwrite: bool) -> Result<Looked, String> {
    if let Some(link) = linked_below(out, dest) {
        let why = format!("{} is a link; nothing is written through it", shown(&link));
        return Ok(Looked::Kept(why));
    }
    if let Some(record) = record_of(dest) {
        let why = format!(
            "Tessalith exported this NIF from an edit ({}); change it in the GUI",
            shown(&record)
        );
        return Ok(Looked::Kept(why));
    }
    if link_at(dest).is_ok_and(|l| l) {
        return Ok(Looked::Kept(
            "a link is there, which is never replaced".into(),
        ));
    }
    if dest.is_dir() {
        return Err(format!("{} is a folder", shown(dest)));
    }
    Ok(match observe(dest) {
        Observation::Absent => Looked::Free(Observation::Absent),
        Observation::Unreadable(e) => Looked::Kept(format!("what is there can't be read ({e})")),
        seen if overwrite => Looked::Free(seen),
        _ => Looked::Kept("a file is there already; --overwrite replaces it".into()),
    })
}

struct Edited {
    bytes: Vec<u8>,
    skipped: Vec<String>,
}

fn shape_label(m: &NifModel, shape: u32) -> String {
    match m.shape(shape).and_then(|s| s.name.as_deref()) {
        Some(n) => n.to_string(),
        None => format!("shape {shape}"),
    }
}

/// `assignments` on the shapes `names` (every shape when empty), each on the bytes the last one made. An `Err` leaves
/// the whole file as it was.
fn edit(
    b: &[u8],
    source: &NifModel,
    names: &[String],
    assignments: &[Assignment],
) -> Result<Edited, String> {
    let has = |n: &String| source.shapes.iter().any(|s| s.name.as_deref() == Some(n));
    if let Some(n) = names.iter().find(|n| !has(n)) {
        return Err(format!("no shape is named {n}"));
    }
    let wanted = |n: Option<&str>| names.is_empty() || names.iter().any(|w| n == Some(w));
    let shapes: Vec<u32> = source
        .shapes
        .iter()
        .filter(|s| wanted(s.name.as_deref()))
        .map(|s| s.block)
        .collect();
    if shapes.is_empty() {
        return Err("the file has no shapes".into());
    }
    let mut bytes = b.to_vec();
    let mut skipped = vec![];
    for a in assignments {
        let mut lacking = vec![];
        for &shape in &shapes {
            let h = Header::parse(&bytes).map_err(|e| e.to_string())?;
            let m = read_model(&bytes).map_err(|e| e.to_string())?;
            let label = shape_label(&m, shape);
            let ops = match assign::ops(&h, &bytes, &m, shape, a) {
                Ok(ops) => ops,
                Err(l) => {
                    lacking.push(format!("{label}: {}", lacks_text(&l)));
                    continue;
                }
            };
            if ops.is_empty() {
                continue;
            }
            if let Some(other) = other_user(&m, shape, &shapes, a) {
                let other = shape_label(&m, other);
                return Err(format!(
                    "{label}: {other} uses the same block, so {} would change there too",
                    a.name
                ));
            }
            let r = apply(&bytes, &ops).map_err(|e| e.to_string())?;
            for o in &r.outcomes {
                if let OpOutcome::Conflict(why) | OpOutcome::Refused(why) = o {
                    return Err(format!("{label}: {}: {why}", a.name));
                }
            }
            bytes = r.bytes;
        }
        if lacking.len() == shapes.len() || (!names.is_empty() && !lacking.is_empty()) {
            return Err(lacking.swap_remove(0));
        }
        skipped.extend(lacking);
    }
    Ok(Edited { bytes, skipped })
}

fn lacks_text(l: &Lacks) -> String {
    match l {
        Lacks::Shader => "has no lighting shader".into(),
        Lacks::Alpha => "has no alpha property".into(),
        Lacks::Field(n) => format!("has no {n}"),
    }
}

/// A shape outside `chosen` that uses the block `a` changes.
fn other_user(m: &NifModel, shape: u32, chosen: &[u32], a: &Assignment) -> Option<u32> {
    let s = m.shape(shape)?;
    let users = match a.what {
        What::Fields(Owner::Alpha, _) => &m.alphas.get(&s.alpha?)?.prop.users,
        _ => &m.lighting.get(&s.shader?)?.prop.users,
    };
    users.iter().copied().find(|u| !chosen.contains(u))
}

/// The errors of `edited` that `source` doesn't have at the same place. Not `validate::new_errors`, which also blocks
/// on some errors the source has: here a shape nobody asked to change must not stop the others.
fn new_errors(source: &NifModel, edited: &[u8]) -> Result<Vec<Finding>, String> {
    let m = read_model(edited).map_err(|e| e.to_string())?;
    let old = validate(source, None);
    let mut new = validate(&m, None);
    new.retain(|w| {
        w.level == Level::Error
            && !old
                .iter()
                .any(|o| o.level == w.level && o.target == w.target && o.text == w.text)
    });
    Ok(read::warning_rows(edited, &m, &new))
}
