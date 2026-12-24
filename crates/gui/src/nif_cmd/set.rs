//! `set`: scripted edits of many NIFs into another folder. No input is ever written, and a file is changed whole or
//! not at all.
use super::files::{collect, Input};
use super::out::{kept, no_clash, real_output, usage, write, WriteTo};
use super::rows::{BlockRow, Done, Finding, Row, SetState, Usage};
use super::{guarded, read, Tally};
use engine::api::CancelToken;
use nif::edit::assign::{self, Assignment, Lacks, What};
use nif::edit::validate::{validate, Level};
use nif::edit::{apply, Outcome, Owner};
use nif::header::Header;
use nif::model::{read_model, NifModel};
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
    let out = real_output(&req.out, &req.inputs)?;
    let (files, failed) = collect(&req.inputs, req.recursive)?;
    no_clash(&req.out, &out, &files, &files)?;
    let to = WriteTo {
        out: req.out.clone(),
        dry_run: req.dry_run,
        overwrite: req.overwrite,
        allow_errors: req.allow_errors,
    };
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
        let r = guarded(|| one(req, &to, &assignments, &out, &file)).unwrap_or_else(|why| {
            let path = file.path.display().to_string();
            Row::Failed { path, why }
        });
        tally.0.files += 1;
        tally.count(&r);
        row(r);
    }
    Ok(tally.done())
}

fn one(
    req: &SetRequest,
    to: &WriteTo,
    assignments: &[Assignment],
    out: &Path,
    file: &Input,
) -> Result<Row, String> {
    let dest = out.join(&file.rel);
    // Looked at before the edit, so that a file that appears or changes meanwhile is kept.
    let kept = kept(out, &dest, to.overwrite)?;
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
    let state = write(to, &dest, kept, &edited.bytes, !findings.is_empty())?;
    Ok(row(state, changes, findings))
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
                if let Outcome::Conflict(why) | Outcome::Refused(why) = o {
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
