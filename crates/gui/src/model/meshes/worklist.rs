//! The open NIF edit's entries in the one worklist (Note GD1): every warning and blocker of the edit, one row each,
//! with the tab and field where its fix lives. The app hands them to the Problems list; no egui types.
use super::nif_edit::{NifEdit, NO_CLEANUP, RERUN_PGPATCHER};
use nif::edit::validate::{new_errors, Level, Target, Warning};
use nif::edit::{Anchor, Op, Outcome, Role};
use nif::fields::Field;
use nif::model::ShapeModel;
use std::collections::{HashMap, HashSet};

/// How a NIF row weighs: `Blocks` stops that NIF's export, `Info` is a note that never blocks; Problems
/// still lists it as an Info row with its tab's fix button (Note FC3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NifLevel {
    Blocks,
    Warning,
    Info,
}

/// The edit panel's four tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NifTab {
    Shader,
    Alpha,
    Controllers,
    Extra,
}

impl NifTab {
    /// The tab's place in the panel's strip.
    pub fn index(self) -> usize {
        self as usize
    }
}

/// One worklist row of a NIF edit. `path` is the NIF's data-relative path; `field` is None where the fix is not one
/// field (a texture slot, a whole controller, an extra data block).
#[derive(Debug, Clone, PartialEq)]
pub struct NifProblem {
    pub level: NifLevel,
    pub path: String,
    pub text: String,
    pub tab: NifTab,
    pub field: Option<Field>,
    /// The shape the row is about, as told in front of `text`; None on a one-shape mesh. A mark goes by `text` alone,
    /// so one set before rows named their shape still holds.
    pub shape: Option<String>,
    /// What a click selects the shape of.
    pub target: Option<Target>,
    /// More than one shape has this warning, so one mark covers them all.
    pub several: bool,
}

fn field_tab(f: Field) -> NifTab {
    match f {
        Field::AlphaFlags | Field::AlphaThreshold => NifTab::Alpha,
        Field::CtrlFlags
        | Field::Frequency
        | Field::Phase
        | Field::StartTime
        | Field::StopTime
        | Field::Variable
        | Field::InterpValue(_) => NifTab::Controllers,
        _ => NifTab::Shader,
    }
}

pub(super) fn target_tab(t: &Target) -> (NifTab, Option<Field>) {
    match t {
        Target::Field { field, .. } => (field_tab(*field), Some(*field)),
        Target::Slot { .. } => (NifTab::Shader, None),
        Target::Extra { .. } => (NifTab::Extra, None),
        // controllers, managers and the clip ops' root
        Target::Block { .. } => (NifTab::Controllers, None),
    }
}

fn op_tab(op: &Op) -> (NifTab, Option<Field>) {
    match op {
        Op::SetField { field, .. } | Op::SetBits { field, .. } => (field_tab(*field), Some(*field)),
        Op::SetTexturePath { .. } => (NifTab::Shader, None),
        Op::SplitAlpha { .. } | Op::AddAlpha { .. } | Op::RemoveAlpha { .. } => {
            (NifTab::Alpha, None)
        }
        Op::AddExtra { .. } | Op::EditExtra { .. } | Op::RemoveExtra { .. } => {
            (NifTab::Extra, None)
        }
        _ => (NifTab::Controllers, None),
    }
}

/// `s` as the shape cards tell it, its name, with the number they show in front where another shape has that name too.
fn named(e: &NifEdit, s: &ShapeModel) -> String {
    let name = s.name.as_deref().unwrap_or("(unnamed)");
    match twin(e, s) {
        true => format!("{} {name}", number(e, s)),
        false => name.into(),
    }
}

fn twin(e: &NifEdit, s: &ShapeModel) -> bool {
    (e.model.shapes.iter()).any(|o| o.block != s.block && o.name == s.name)
}

fn number(e: &NifEdit, s: &ShapeModel) -> String {
    match e.model.index3d.get(&s.block) {
        Some(i) => format!("#{i}"),
        None => format!("block {}", s.block),
    }
}

/// The shape of a warning's row; a block that several shapes use names the first and counts the rest.
fn shape_of(e: &NifEdit, t: &Target) -> Option<String> {
    if e.model.shapes.len() < 2 {
        return None;
    }
    let mut on = e.model.shapes.iter().filter(|s| e.shows(s, t));
    let first = named(e, on.next()?);
    Some(match on.count() {
        0 => first,
        n => format!("{first} and {n} more"),
    })
}

/// What an op's row is about. An anchor the source no longer resolves holds the old file's block number: then the one
/// shape of its name, or none.
fn op_target(e: &NifEdit, at: &Anchor) -> Option<Target> {
    let Ok((block, _)) = nif::edit::resolve(&e.model, at) else {
        let name = at.shape.as_deref()?;
        let shapes = e.model.shapes.iter();
        let mut of_name = shapes.filter(|s| s.name.as_deref() == Some(name));
        let block = of_name.next()?.block;
        return of_name.next().is_none().then_some(Target::Block { block });
    };
    let t = match at.role {
        Role::Extra { .. } => Target::Extra { block },
        _ => Target::Block { block },
    };
    // an unnamed shape's anchor that lands on named shapes only is on something else by now
    let mut on = e.model.shapes.iter().filter(|s| e.shows(s, &t)).peekable();
    let moved = at.shape.is_none() && on.peek().is_some() && on.all(|s| s.name.is_some());
    (!moved).then_some(t)
}

/// The shape of an op's row, whose label already names it (`op_label`): only what the label leaves open.
fn op_shape(e: &NifEdit, at: &Anchor, t: &Target) -> Option<String> {
    let Some(name) = at.shape.as_deref() else {
        return shape_of(e, t);
    };
    let mut shapes = e.model.shapes.iter();
    let s = shapes.find(|s| s.name.as_deref() == Some(name) && e.shows(s, t))?;
    twin(e, s).then(|| number(e, s))
}

/// Marks the rows whose text more than one shape has (`NifProblem::several`).
fn count_shapes(e: &NifEdit, rows: &mut [NifProblem]) {
    // by text, once: a scan of the rows for each row grows with the cube of the shapes
    let mut on: HashMap<&str, HashSet<u32>> = HashMap::new();
    for r in rows.iter() {
        if let Some(t) = &r.target {
            let shows = e.model.shapes.iter().filter(|s| e.shows(s, t));
            on.entry(&r.text)
                .or_default()
                .extend(shows.map(|s| s.block));
        }
    }
    let covers = |r: &NifProblem| on.get(r.text.as_str()).is_some_and(|s| s.len() > 1);
    let several: Vec<bool> = rows.iter().map(covers).collect();
    for (r, several) in rows.iter_mut().zip(several) {
        r.several = several;
    }
}

/// The rows of `e`, in the order `export_block` checks them: what blocks first, then the warnings. Not the idle or
/// no-folder reasons (the edit's own state, said elsewhere). Each warning once per target, at its highest level
/// (Note GD15: the same text on two targets, two texture sets say, is two rows).
pub(super) fn problems(e: &NifEdit) -> Vec<NifProblem> {
    let mut out: Vec<NifProblem> = vec![];
    // shortcut: two warnings of one text within one shape (two controllers' frequencies, two slots) read the same and share a row id, and a click focuses the first field that matches; name the controller or slot if users can't tell them apart.
    let mut seen: Vec<(String, NifTab, Option<Field>, Option<Target>)> = vec![];
    // Each edit is a row of its own: two that read the same are numbered, not merged.
    let mut told = HashMap::new();
    for (i, (d, o)) in e.doc.ops.iter().zip(&e.outcomes).enumerate() {
        if let Outcome::Conflict(why) | Outcome::Refused(why) = o {
            let at = d.op.anchor();
            let target = op_target(e, at);
            let shape = target.as_ref().and_then(|t| op_shape(e, at, t));
            let (tab, field) = op_tab(&d.op);
            let bare = format!("{}: {why}", e.op_label_at(i));
            let n = told.entry((bare.clone(), shape.clone())).or_insert(0);
            *n += 1;
            let text = match *n {
                1 => bare,
                n => format!("{bare} ({n})"),
            };
            out.push(NifProblem {
                level: NifLevel::Blocks,
                path: e.data_path.clone(),
                text,
                tab,
                field,
                shape,
                target,
                several: false,
            });
        }
    }
    let mut push = |level,
                    text: String,
                    (tab, field): (NifTab, Option<Field>),
                    target: Option<Target>,
                    shape: Option<String>| {
        let key = (text, tab, field, target);
        if !seen.contains(&key) {
            let (text, target) = (key.0.clone(), key.3.clone());
            seen.push(key);
            out.push(NifProblem {
                level,
                path: e.data_path.clone(),
                text,
                tab,
                field,
                shape,
                target,
                several: false,
            });
        }
    };
    let blocking = new_errors(&e.source_warnings, &e.warnings);
    let mut warn = |w: &Warning, blocks: bool| {
        let level = if blocks {
            NifLevel::Blocks
        } else {
            NifLevel::Warning
        };
        push(
            level,
            w.text.clone(),
            target_tab(&w.target),
            Some(w.target.clone()),
            shape_of(e, &w.target),
        );
    };
    for w in &blocking {
        warn(w, true);
    }
    for w in &e.op_warnings {
        warn(w, w.level == Level::Error);
    }
    for w in e.warnings.iter().chain(&e.pg_warnings) {
        warn(w, false);
    }
    // Note GD2: after a write PGPatcher's output is stale (was the footer's note); the cleanup's skip in plain words
    if matches!(&e.export_note, Some((t, false)) if t == RERUN_PGPATCHER) {
        push(
            NifLevel::Warning,
            RERUN_PGPATCHER.into(),
            (NifTab::Shader, None),
            None,
            None,
        );
    }
    if e.cleanup_skip.is_some() {
        push(
            NifLevel::Info,
            NO_CLEANUP.into(),
            (NifTab::Controllers, None),
            None,
            None,
        );
    }
    // Note GD33: a failed folder change, an apply error or bytes that do not read back (no row above says them); first,
    // as `export_block` checks them first. Another blocking row does not hide it (GD30).
    if let Some(why) = e.uncovered_block() {
        out.insert(
            0,
            NifProblem {
                level: NifLevel::Blocks,
                path: e.data_path.clone(),
                text: why,
                tab: NifTab::Shader,
                field: None,
                shape: None,
                target: None,
                several: false,
            },
        );
    }
    count_shapes(e, &mut out);
    out
}
