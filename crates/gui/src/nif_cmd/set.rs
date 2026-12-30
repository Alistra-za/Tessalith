//! `set`: scripted edits of many NIFs into another folder. No input is ever written, and a file is changed whole or
//! not at all.
use super::blocks::{in_range, twice};
use super::export::import;
use super::files::{collect, one as one_file, Input};
use super::out::{kept, no_clash, real_output, usage, write};
use super::rows::{BlockRow, Done, Finding, Row, SetRequest, SetState, Usage, WriteTo};
use super::sources::Sources;
use super::{guarded, means, nodes, read, Tally};
use crate::pgp::alpha::{DEFAULT_FLAGS, DEFAULT_THRESH};
use engine::api::CancelToken;
use nif::edit::assign::{self, Assignment, Lacks, Step, What};
use nif::edit::validate::{validate, Level};
use nif::edit::vertex::{self, VertexError};
use nif::edit::{anchor_shape, apply, Op, Outcome, Owner};
use nif::header::Header;
use nif::model::{read_model, NifModel, ShapeModel};
use nif::net::read_net;
use nif::rename::{rename, NameNote};
use nif::schema::{self, SetError};
use nif::text::lossy;
use nif::write::NifDoc;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// One [`Row::Set`] per file. Everything that can be refused for the whole command is refused before the first write.
pub fn set(
    req: &SetRequest,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    if req.assignments.is_empty() && req.npz.is_none() {
        return usage("nothing to set: give at least one name=value".into());
    }
    let what = match req.block {
        _ if req.npz.is_some() => Change::Npz(npz(req)?),
        Some(block) => Change::Block(block, paths(req)?),
        None => Change::Named(named(req)?),
    };
    let out = real_output(&req.out, &req.inputs)?;
    let sources = Sources::new(&req.lookup)?;
    let alone = req.block.is_some() || req.npz.is_some();
    let (files, failed) = match req.inputs.as_slice() {
        [file] if alone => (vec![one_file(file, &sources)?], vec![]),
        _ => collect(&req.inputs, req.recursive, &sources)?,
    };
    let mut names = req.shapes.iter().chain(&req.nodes);
    if let Some(n) = names.find(|n| n.starts_with('#') && files.len() > 1) {
        return usage(format!("{n} is for one file; name one .nif file"));
    }
    no_clash(&req.out, &out, &files, &files, &sources)?;
    let to = WriteTo {
        out: req.out.clone(),
        dry_run: req.dry_run,
        overwrite: req.overwrite,
        allow_errors: req.allow_errors,
    };
    if let Some(block) = req.block {
        // A file that doesn't read is a row like any other.
        let h = files[0].read().ok();
        if let Some(h) = h.and_then(|b| Header::parse(&b).ok()) {
            in_range(&files[0].path, &h, block)?;
        }
    }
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
        let r = guarded(|| one(req, &to, &what, &out, &file)).unwrap_or_else(|why| {
            let path = file.path.display().to_string();
            Row::Failed { path, why }
        });
        tally.0.files += 1;
        tally.count(&r);
        row(r);
    }
    Ok(tally.done())
}

/// What a request asks of a file.
enum Change {
    Named(Vec<Assignment>),
    /// Path and value.
    Block(u32, Vec<(String, String)>),
    /// The bytes of an npz.
    Npz(Vec<u8>),
}

fn npz(req: &SetRequest) -> Result<Vec<u8>, Usage> {
    let others = !req.assignments.is_empty() || !req.shapes.is_empty() || !req.nodes.is_empty();
    if others || req.block.is_some() {
        return usage("an npz names its shapes and values itself; give nothing else to set".into());
    }
    if req.inputs.len() != 1 {
        return usage("an npz is for one file; name one .nif file".into());
    }
    let file = req.npz.as_deref().unwrap_or(Path::new(""));
    std::fs::read(file).or_else(|e| usage(format!("{}: {e}", file.display())))
}

fn named(req: &SetRequest) -> Result<Vec<Assignment>, Usage> {
    let parsed = req.assignments.iter().map(|a| assign::parse(a));
    let v = parsed.collect::<Result<Vec<_>, _>>().map_err(|e| Usage {
        text: e.text,
        word: e.word,
        known: e.known,
    })?;
    let renames = v.iter().any(|a| matches!(a.what, What::Name(_)));
    if renames && req.shapes.is_empty() && req.nodes.is_empty() {
        return usage("a new name needs the shape or node that gets it".into());
    }
    Ok(v)
}

fn paths(req: &SetRequest) -> Result<Vec<(String, String)>, Usage> {
    if !req.shapes.is_empty() || !req.nodes.is_empty() {
        return usage("give a block, or shapes and nodes, not both".into());
    }
    if req.inputs.len() != 1 {
        return usage("a block number is for one file; name one .nif file".into());
    }
    let split = |a: &String| match a.split_once('=') {
        Some((path, value)) => Ok((path.trim().to_string(), value.to_string())),
        None => usage(format!("{a}: not of the form path=value")),
    };
    req.assignments.iter().map(split).collect()
}

fn one(
    req: &SetRequest,
    to: &WriteTo,
    what: &Change,
    out: &Path,
    file: &Input,
) -> Result<Row, String> {
    let dest = out.join(&file.rel);
    // Looked at before the edit, so that a file that appears or changes meanwhile is kept.
    let kept = kept(out, &dest, to.overwrite)?;
    let b = file.read()?;
    let source = read_model(&b).map_err(|e| e.to_string())?;
    let mut edited = match what {
        Change::Named(assignments) => edit(&b, &source, req, assignments)?,
        Change::Block(block, values) => edit_block(&b, *block, values)?,
        Change::Npz(npz) => {
            let (bytes, notes) = import(&b, &source, npz)?;
            Edited {
                bytes,
                notes,
                ..Edited::default()
            }
        }
    };
    // No edit renumbers a block, so its number says which one it is, whatever the names are.
    let d = (edited.bytes != b).then(|| nif::diff::diff_numbered(&b, &edited.bytes));
    let d = d.transpose().map_err(|e| e.to_string())?;
    if d.as_ref().is_some_and(|d| d.unchecked) {
        edited.notes.push(nif::diff::UNCHECKED.into());
    }
    let row = |state, changes, findings| Row::Set {
        path: file.path.display().to_string(),
        out: req.out.join(&file.rel).display().to_string(),
        state,
        changes,
        skipped: edited.skipped.clone(),
        notes: edited.notes.clone(),
        findings,
    };
    let Some(d) = d else {
        return Ok(row(SetState::Unchanged, vec![], vec![]));
    };
    let changes: Vec<BlockRow> = read::block_rows(d.blocks);
    if let Some(why) = lost(&b, &edited.bytes)? {
        return Ok(row(SetState::Refused(why), changes, vec![]));
    }
    let findings = new_errors(&source, &b, &edited.bytes)?;
    let state = write(to, &dest, kept, &edited.bytes, !findings.is_empty())?;
    Ok(row(state, changes, findings))
}

#[derive(Default)]
struct Edited {
    bytes: Vec<u8>,
    skipped: Vec<String>,
    notes: Vec<String>,
}

/// The name of a shape or node for a message.
fn label(h: &Header, b: &[u8], block: u32) -> String {
    let name = read_net(h, b, block as usize)
        .ok()
        .and_then(|n| h.string(n.name));
    match name.map(lossy).filter(|n| !n.is_empty()) {
        Some(n) => n,
        None => format!("block {block}"),
    }
}

/// `values` of one block, by their paths.
fn edit_block(b: &[u8], block: u32, values: &[(String, String)]) -> Result<Edited, String> {
    let mut doc = NifDoc::open(b).map_err(|e| e.to_string())?;
    for (path, value) in values {
        schema::set(&mut doc, block, path, value).map_err(|e| match &e {
            SetError::Path(p) if !p.known.is_empty() => {
                format!("{path}: {e}; it has {}", p.known.join(", "))
            }
            _ => format!("{path}: {e}"),
        })?;
    }
    Ok(Edited {
        bytes: doc.bytes(),
        ..Edited::default()
    })
}

/// The shapes and nodes the request names; every shape when it names none.
fn chosen(b: &[u8], source: &NifModel, req: &SetRequest) -> Result<Vec<u32>, String> {
    let h = Header::parse(b).map_err(|e| e.to_string())?;
    // None for a block without a name, which an empty name must not find.
    type Object = (u32, Option<String>);
    let shapes: Vec<Object> = source
        .shapes
        .iter()
        .map(|s| (s.block, s.name.as_deref().map(str::to_string)))
        .collect();
    let nodes: Vec<Object> = nodes(&h)
        .map(|i| {
            let name = read_net(&h, b, i as usize)
                .ok()
                .and_then(|n| h.string(n.name));
            (i, name.map(lossy))
        })
        .collect();
    if req.shapes.is_empty() && req.nodes.is_empty() {
        return match shapes.is_empty() {
            true => Err("the file has no shapes".into()),
            false => Ok(shapes.into_iter().map(|s| s.0).collect()),
        };
    }
    let mut out = vec![];
    for (kind, names, all) in [("shape", &req.shapes, shapes), ("node", &req.nodes, nodes)] {
        let has = |x: &Object, n: &String| means(n, x.1.as_deref(), x.0);
        if let Some(n) = names.iter().find(|n| !all.iter().any(|x| has(x, n))) {
            return Err(format!("no {kind} is named {n}"));
        }
        let named = all.iter().filter(|x| names.iter().any(|n| has(x, n)));
        out.extend(named.map(|x| x.0));
    }
    Ok(out)
}

/// `assignments` on the shapes and nodes the request means, each on the bytes the last one made. An `Err` leaves the
/// whole file as it was.
fn edit(
    b: &[u8],
    source: &NifModel,
    req: &SetRequest,
    assignments: &[Assignment],
) -> Result<Edited, String> {
    let objects = chosen(b, source, req)?;
    let chosen_set: HashSet<u32> = objects.iter().copied().collect();
    let by_name = !req.shapes.is_empty() || !req.nodes.is_empty();
    let mut bytes = b.to_vec();
    let (mut skipped, mut notes) = (vec![], vec![]);
    let mut noted = HashSet::new();
    let mut note = |n: String| {
        if noted.insert(n.clone()) {
            notes.push(n);
        }
    };
    for a in assignments {
        if let What::Name(new) = &a.what {
            // All at once: one of two blocks with the same name can't be renamed alone.
            let r = rename(&bytes, &objects, new).map_err(|e| format!("{}: {e}", a.name))?;
            bytes = r.bytes;
            r.notes.iter().for_each(|n| note(name_note(n)));
            continue;
        }
        let shared = |name: &str, other: String| {
            format!(
                "{name}: {other} uses the same block, so {} would change there too",
                a.name
            )
        };
        let is_chosen = |u: &u32| chosen_set.contains(u);
        let mut lacking = vec![];
        if let What::Vertex(what) = &a.what {
            // Asked first: shapes with the same vertices get the channel together.
            let had = |o: &u32| vertex::has(&bytes, *o, what);
            let had: HashSet<u32> = objects.iter().copied().filter(had).collect();
            for &object in &objects {
                let h = Header::parse(&bytes).map_err(|e| e.to_string())?;
                let name = label(&h, &bytes, object);
                match vertex::set(&bytes, object, what, &|s| is_chosen(&s)) {
                    Ok(new) => {
                        if !had.contains(&object) {
                            note(format!("{name}: had no {} channel and has one now", a.name));
                        }
                        bytes = new;
                    }
                    Err(VertexError::Lacks(why)) => lacking.push(format!("{name}: {why}")),
                    Err(VertexError::Refused(why)) => return Err(format!("{name}: {why}")),
                    Err(VertexError::Shared(other)) => {
                        return Err(shared(&name, label(&h, &bytes, other)))
                    }
                }
            }
            if lacking.len() == objects.len() || (by_name && !lacking.is_empty()) {
                return Err(lacking.swap_remove(0));
            }
            skipped.extend(lacking);
            continue;
        }
        // Only for shapes named: a folder would get transparency on every mesh.
        if matches!(a.what, What::Fields(Owner::Alpha, _)) && !req.shapes.is_empty() {
            for &object in &objects {
                if let Some(new) = with_alpha(&bytes, object)? {
                    let h = Header::parse(&new).map_err(|e| e.to_string())?;
                    note(format!(
                        "{}: had no alpha property and has one now, with flags {DEFAULT_FLAGS} and threshold {DEFAULT_THRESH} where none is given",
                        label(&h, &new, object)
                    ));
                    bytes = new;
                }
            }
        }
        // The shapes the editor's operations are for: these can add blocks, so each needs a fresh look at the file.
        let mut by_ops = vec![];
        let h = Header::parse(&bytes).map_err(|e| e.to_string())?;
        let m = read_model(&bytes).map_err(|e| e.to_string())?;
        let mut doc = NifDoc::open(&bytes).map_err(|e| e.to_string())?;
        let mut any = false;
        // Shader, and a shape that nobody chose and that uses it.
        let not_chosen = m.shapes.iter().filter(|s| !is_chosen(&s.block));
        let others: HashMap<u32, u32> = not_chosen
            .filter_map(|s| Some((s.shader?, s.block)))
            .collect();
        for &object in &objects {
            let name = label(&h, &bytes, object);
            let (block, values) = match assign::step(&h, &bytes, &m, object, a) {
                Ok(Step::Ops(_)) => {
                    by_ops.push(object);
                    continue;
                }
                Ok(Step::Values(block, values)) => (block, values),
                Err(l) => {
                    lacking.push(format!("{name}: {}", lacks_text(&l)));
                    continue;
                }
            };
            let mut changes = false;
            for (path, value) in values {
                let set = schema::set(&mut doc, block, path, &value);
                changes |= set.map_err(|e| format!("{name}: {}: {e}", a.name))?;
            }
            if !changes {
                continue;
            }
            any = true;
            if let Some(other) = others.get(&block).filter(|_| block != object) {
                return Err(shared(&name, label(&h, &bytes, *other)));
            }
            let moves = matches!(a.what, What::Object { .. } | What::Rotation(_));
            if moves && skinned(&h, &bytes, object) {
                note(format!(
                    "{name}: a skinned shape is placed by its bones, so its own place, rotation and scale do nothing"
                ));
            }
        }
        let new = any.then(|| doc.bytes());
        bytes = new.unwrap_or(bytes);
        for object in by_ops {
            let h = Header::parse(&bytes).map_err(|e| e.to_string())?;
            let m = read_model(&bytes).map_err(|e| e.to_string())?;
            let name = label(&h, &bytes, object);
            let Ok(Step::Ops(ops)) = assign::step(&h, &bytes, &m, object, a) else {
                return Err(format!("{name}: {} can't be set", a.name));
            };
            for kept in assign::animation_notes(&h, &bytes, &m, object, a) {
                note(format!("{name}: {}: {kept}", a.name));
            }
            if ops.is_empty() {
                continue;
            }
            // Before the editor's own refusal, which doesn't name the other shape.
            if let Some(other) = users(&m, object, a).into_iter().find(|u| !is_chosen(u)) {
                return Err(shared(&name, label(&h, &bytes, other)));
            }
            let r = apply(&bytes, &ops).map_err(|e| e.to_string())?;
            for o in &r.outcomes {
                if let Outcome::Conflict(why) | Outcome::Refused(why) = o {
                    return Err(format!("{name}: {}: {why}", a.name));
                }
            }
            bytes = r.bytes;
        }
        if lacking.len() == objects.len() || (by_name && !lacking.is_empty()) {
            return Err(lacking.swap_remove(0));
        }
        skipped.extend(lacking);
    }
    Ok(Edited {
        bytes,
        skipped,
        notes,
    })
}

/// `b` with the editor's new alpha property on `object`; None when it is no shape or has one.
fn with_alpha(b: &[u8], object: u32) -> Result<Option<Vec<u8>>, String> {
    let m = read_model(b).map_err(|e| e.to_string())?;
    if !m.shape(object).is_some_and(|s| s.alpha.is_none()) {
        return Ok(None);
    }
    let add = Op::AddAlpha {
        at: anchor_shape(&m, object),
        flags: DEFAULT_FLAGS,
        threshold: DEFAULT_THRESH,
    };
    let r = apply(b, &[add]).map_err(|e| e.to_string())?;
    match r.outcomes.first() {
        Some(Outcome::Conflict(why) | Outcome::Refused(why)) => Err(why.clone()),
        _ => Ok(Some(r.bytes)),
    }
}

fn skinned(h: &Header, b: &[u8], shape: u32) -> bool {
    let links = schema::links(h, b, shape as usize);
    let skin = |l: &schema::Link| matches!(l.field, "Skin" | "Skin Instance") && l.to >= 0;
    links.is_ok_and(|l| l.refs.iter().any(skin))
}

fn lacks_text(l: &Lacks) -> String {
    match l {
        Lacks::Shader => "has no lighting or effect shader".into(),
        Lacks::Alpha => "has no alpha property".into(),
        Lacks::Field(n) => format!("has no {n}"),
        Lacks::Managed(n) => {
            format!("a clip drives {n} and has its keys; the window's NIF editor changes them")
        }
    }
}

fn name_note(n: &NameNote) -> String {
    match n {
        NameNote::Twice(name) => twice(name),
        NameNote::Bone { name, skin } => format!(
            "{name}: the skin in block {skin} uses it; the game looks for a bone of that name in the skeleton"
        ),
        NameNote::Outside(text) => format!("{text}: may use the old name, and is not looked at"),
    }
}

/// The shapes that use the block of a lighting shader or alpha that `a` changes.
fn users(m: &NifModel, shape: u32, a: &Assignment) -> Vec<u32> {
    let alpha = match a.what {
        What::Fields(owner, _) => owner == Owner::Alpha,
        What::Animate { of, .. } => of.owner() == Owner::Alpha,
        _ => false,
    };
    let of = |s: &ShapeModel| match alpha {
        true => Some(m.alphas.get(&s.alpha?)?.prop.users.clone()),
        false => Some(m.lighting.get(&s.shader?)?.prop.users.clone()),
    };
    m.shape(shape).and_then(of).unwrap_or_default()
}

/// A block that could be read before and can't be now. There is none unless this code has a bug.
fn lost(old: &[u8], new: &[u8]) -> Result<Option<String>, String> {
    let head = |b: &[u8]| Header::parse(b).map_err(|e| e.to_string());
    let (ho, hn) = (head(old)?, head(new)?);
    for i in 0..hn.sizes.len() {
        let readable = i >= ho.sizes.len() || schema::links(&ho, old, i).is_ok();
        if let (true, Err(e)) = (readable, schema::links(&hn, new, i)) {
            return Ok(Some(format!(
                "block {i} of the changed file can't be read: {e}"
            )));
        }
    }
    Ok(None)
}

/// The errors of `edited` that `source` doesn't have at the same place. Not `validate::new_errors`, which also blocks
/// on some errors the source has: here a shape nobody asked to change must not stop the others.
fn new_errors(source: &NifModel, b: &[u8], edited: &[u8]) -> Result<Vec<Finding>, String> {
    let m = read_model(edited).map_err(|e| e.to_string())?;
    let said = |m: &NifModel, b: &[u8]| {
        let mut all = validate(m, None);
        all.extend(nif::check::check(b).into_iter().map(|f| f.warning));
        all
    };
    let old = said(source, b);
    let mut new = said(&m, edited);
    let had = nif::check::had(&old);
    new.retain(|w| w.level == Level::Error && !had(w));
    Ok(read::warning_rows(edited, &m, &new))
}
