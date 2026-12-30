//! The rows of the commands that only read.
use super::rows::*;
use crate::model::meshes::nif_edit::op_label;
use nif::check::Found;
use nif::diff::{Change, NifDiff};
use nif::edit::assign::{object_fields, parse};
use nif::edit::validate::{ctrl_title, Level, Target, Warning};
use nif::edit::{apply, Op, Outcome};
use nif::extra::{Extra, ExtraValue, BSX_NAMES};
use nif::geom::skin_counts;
use nif::graph::{is_node, read_graph};
use nif::header::Header;
use nif::model::{read_model, NifModel, ShapeModel};
use nif::net::read_net;
use nif::shape_head::{decode_head, ShapeKind};
use nif::stored::stored;
use nif::text::lossy;

pub(super) fn info(path: String, b: &[u8]) -> Result<InfoRow, String> {
    let h = Header::parse(b).map_err(|e| e.to_string())?;
    h.check_file_length(b).map_err(|e| e.to_string())?;
    let m = read_model(b).map_err(|e| e.to_string())?;
    let mut problems = unread(b, &m);
    let shapes = m
        .shapes
        .iter()
        .map(|s| shape(&h, b, &m, s, &mut problems))
        .collect();
    let extra = m.root_net.as_ref().map(|n| m.extras_of(n));
    let graph = read_graph(&h, b);
    let collision = (0..h.sizes.len() as u32)
        .filter(|&i| collision_of(&h, b, i).is_some())
        .collect();
    Ok(InfoRow {
        path,
        le: h.bsver == 83,
        root: m.root_kind.clone(),
        blocks: h.sizes.len(),
        shapes,
        nodes: super::nodes(&h)
            .map(|i| NodeInfo {
                parent: graph.parent.get(&i).copied(),
                ..node(&h, b, &m, i)
            })
            .collect(),
        collision,
        extra: extra
            .into_iter()
            .flatten()
            .map(|e| extra_info(&h, b, e))
            .collect(),
        clips: m
            .sequences
            .iter()
            .map(|s| s.name.as_deref().unwrap_or_default().to_string())
            .collect(),
        problems,
    })
}

fn shape(
    h: &Header,
    b: &[u8],
    m: &NifModel,
    s: &ShapeModel,
    problems: &mut Vec<String>,
) -> ShapeInfo {
    let head = decode_head(h, b, s.block as usize, s.kind)
        .map_err(|e| problems.push(e.to_string()))
        .ok();
    // A skinned SE shape counts 0 in its own block: the game draws the skin partition's, as `export` reads them.
    let (vertices, triangles) = match &head {
        Some(x) if x.skinned && (x.num_vertices == Some(0) || x.num_triangles == Some(0)) => {
            skin_counts(h, b, s.block as usize)
                .map_err(|e| problems.push(e.to_string()))
                .ok()
                .map(|(v, t)| (v as u32, t as u32))
                .unzip()
        }
        // An old shape counts in its data block.
        Some(x) if x.num_vertices.is_none() => stored(h, b, s.block, s.kind)
            .map_err(|e| problems.push(format!("block {}: {e}", s.block)))
            .ok()
            .flatten()
            .map(|g| (g.positions.len() as u32, g.triangles.len() as u32))
            .unzip(),
        Some(x) => (x.num_vertices, x.num_triangles),
        None => (None, None),
    };
    let lit = s.shader.and_then(|x| m.lighting.get(&x));
    let alpha = s.alpha.and_then(|a| m.alphas.get(&a));
    let slsf2 = lit.map_or(0, |l| l.lighting.slsf2);
    let ctrls = lit
        .iter()
        .flat_map(|l| &l.prop.ctrls)
        .chain(alpha.iter().flat_map(|a| &a.prop.ctrls));
    ShapeInfo {
        block: s.block,
        index3d: m.index3d.get(&s.block).copied(),
        name: s.name.as_deref().map(str::to_string),
        kind: format!("{:?}", s.kind),
        skinned: head.as_ref().is_some_and(|x| x.skinned),
        vertices,
        triangles,
        shader: s.shader.map(|x| lossy(h.kind(x as usize))),
        fields: named(h, b, m, s.block),
        extra: m
            .extras_of(&s.net)
            .into_iter()
            .map(|e| extra_info(h, b, e))
            .collect(),
        controllers: ctrls
            .filter_map(|c| m.ctrls.get(c))
            .map(|c| ctrl_title(c, slsf2))
            .collect(),
    }
}

fn named(h: &Header, b: &[u8], m: &NifModel, object: u32) -> Vec<Named> {
    let fields = object_fields(h, b, m, object).into_iter();
    fields.map(|(name, value)| Named { name, value }).collect()
}

fn node(h: &Header, b: &[u8], m: &NifModel, block: u32) -> NodeInfo {
    let name = read_net(h, b, block as usize).ok();
    let name = name.and_then(|n| h.string(n.name)).map(lossy);
    NodeInfo {
        block,
        name: name.filter(|n| !n.is_empty()),
        kind: lossy(h.kind(block as usize)),
        parent: None,
        collision: collision_of(h, b, block),
        fields: named(h, b, m, block),
    }
}

/// The type of the Havok collision of a node or shape.
fn collision_of(h: &Header, b: &[u8], block: u32) -> Option<String> {
    let kind = h.kind(block as usize);
    if !is_node(kind) && ShapeKind::from_name(kind).is_none() {
        return None;
    }
    let links = nif::schema::links(h, b, block as usize).ok()?;
    let at = links.refs.iter().find(|r| r.field == "Collision Object")?;
    let to = usize::try_from(at.to).ok().filter(|&t| t < h.sizes.len())?;
    Some(lossy(h.kind(to))).filter(|k| k.starts_with("bhk"))
}

/// The project file that a BSBehaviorGraphExtraData names.
pub(super) fn behaviour(h: &Header, b: &[u8], e: &Extra) -> Option<String> {
    if &*e.kind != "BSBehaviorGraphExtraData" || e.size < 8 {
        return None;
    }
    let at = h.offsets()[e.block as usize] + 4;
    let path = i32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?);
    h.string(path).map(lossy)
}

fn extra_info(h: &Header, b: &[u8], e: &Extra) -> ExtraInfo {
    ExtraInfo {
        block: e.block,
        kind: e.kind.to_string(),
        name: lossy(e.name.as_deref().unwrap_or_default()),
        value: match &e.value {
            Some(v) => Some(extra_text(v)),
            None => behaviour(h, b, e),
        },
    }
}

fn extra_text(v: &ExtraValue) -> String {
    match v {
        ExtraValue::Bsx(v) => {
            let on = (0..32).filter(|i| v & (1u32 << i) != 0);
            let names: Vec<String> = on
                .map(|i| match BSX_NAMES.get(i) {
                    Some(n) => n.to_string(),
                    None => format!("bit {i}"),
                })
                .collect();
            match names.is_empty() {
                true => v.to_string(),
                false => format!("{v} ({})", names.join(", ")),
            }
        }
        ExtraValue::Str(s) => s.to_string(),
        ExtraValue::Int(v) => v.to_string(),
        ExtraValue::Bool(0) => "false".into(),
        ExtraValue::Bool(1) => "true".into(),
        ExtraValue::Bool(v) => v.to_string(),
        ExtraValue::Float(v) => f32::from_bits(*v).to_string(),
        ExtraValue::Inv {
            rot: [x, y, z],
            zoom,
        } => {
            let zoom = f32::from_bits(*zoom);
            format!("rotation {x}, {y}, {z}, zoom {zoom}")
        }
    }
}

/// What the model and the scan can't read; the scan also knows a shader or alpha ref to a block of another type.
fn unread(b: &[u8], m: &NifModel) -> Vec<String> {
    let mut v = m.problems.clone();
    if let Ok(s) = nif::scan::scan(b) {
        v.extend(s.problems.into_iter().filter(|p| !m.problems.contains(p)));
    }
    v
}

/// What `nif::check` found in the geometry and the tree, as rows.
pub(super) fn found_rows(b: &[u8], m: &NifModel, found: Vec<Found>) -> Vec<Finding> {
    let (warnings, fixes): (Vec<_>, Vec<_>) = found.into_iter().map(|f| (f.warning, f.fix)).unzip();
    let mut rows = warning_rows(b, m, &warnings);
    for (row, fix) in rows.iter_mut().zip(fixes) {
        row.fix = fix;
    }
    rows
}

/// The parts of the file that don't read, each an error, then the editor's own warnings.
pub(super) fn findings(b: &[u8], m: &NifModel, warnings: &[Warning]) -> Vec<Finding> {
    let unread = unread(b, m).into_iter().map(|text| Finding {
        error: true,
        block: None,
        shape: None,
        text,
        fix: None,
    });
    unread.chain(warning_rows(b, m, warnings)).collect()
}

pub(super) fn warning_rows(b: &[u8], m: &NifModel, warnings: &[Warning]) -> Vec<Finding> {
    let rows = warnings.iter().map(|w| {
        let block = match w.target {
            Target::Field { block, .. } | Target::Extra { block } | Target::Block { block } => {
                block
            }
            Target::Slot { set, .. } => set,
        };
        Finding {
            error: w.level == Level::Error,
            block: Some(block),
            shape: owner(m, block),
            text: w.text.clone(),
            fix: w.fix.as_ref().map(|op| fix_text(b, m, op)),
        }
    });
    rows.collect()
}

/// The first shape that uses `block`.
fn owner(m: &NifModel, block: u32) -> Option<String> {
    let of_ctrl = |ctrls: &[u32]| {
        ctrls.iter().any(|c| {
            let interp = m.ctrls.get(c).and_then(|c| c.interp);
            *c == block || interp == i32::try_from(block).ok()
        })
    };
    let uses = |s: &&ShapeModel| {
        let lit = s.shader.and_then(|x| m.lighting.get(&x));
        let alpha = s.alpha.and_then(|a| m.alphas.get(&a));
        s.block == block
            || s.shader == Some(block)
            || s.alpha == Some(block)
            || lit.is_some_and(|l| l.texture_set == Some(block) || of_ctrl(&l.prop.ctrls))
            || alpha.is_some_and(|a| of_ctrl(&a.prop.ctrls))
            || m.extras_of(&s.net).iter().any(|e| e.block == block)
    };
    m.shapes
        .iter()
        .find(uses)?
        .name
        .as_deref()
        .map(str::to_string)
}

/// What `op` changes, as `set` takes it (`a=1; b=off`), or in words for what `set` has no name for.
fn fix_text(b: &[u8], m: &NifModel, op: &Op) -> String {
    if let Op::EditExtra { at, value, .. } = op {
        return format!("set {} to {}", at.kind, extra_text(value));
    }
    if let Op::AddExtra { kind, value, .. } = op {
        return format!("add {kind} {}", extra_text(value));
    }
    let named = apply(b, std::slice::from_ref(op)).ok().and_then(|r| {
        let done = matches!(
            r.outcomes.as_slice(),
            [Outcome::Applied | Outcome::ReAnchored { .. }]
        );
        let d = nif::diff::diff_numbered(b, &r.bytes)
            .ok()
            .filter(|_| done)?;
        let mut parts = vec![];
        for c in d.blocks {
            let Change::Fields(f) = c.change else {
                return None;
            };
            // A flag that is off isn't listed.
            let now = |v: Option<String>| v.unwrap_or_else(|| "off".into());
            parts.extend(f.into_iter().map(|(n, _, v)| format!("{n}={}", now(v))));
        }
        let taken = !parts.is_empty() && parts.iter().all(|p| parse(p).is_ok());
        taken.then(|| parts.join("; "))
    });
    named.unwrap_or_else(|| op_label(op, m))
}

pub(super) fn block_rows(blocks: Vec<nif::diff::BlockChange>) -> Vec<BlockRow> {
    let rows = blocks.into_iter().map(|c| BlockRow {
        block: c.block,
        kind: c.kind,
        change: match c.change {
            Change::Added => BlockChange::Added,
            Change::Removed => BlockChange::Removed,
            Change::Kind { was } => BlockChange::Kind { was },
            Change::Bytes { was, now } => BlockChange::Bytes { was, now },
            Change::Geometry {
                vertices,
                triangles,
                arrays,
            } => BlockChange::Geometry {
                vertices,
                triangles,
                arrays: arrays
                    .into_iter()
                    .map(|a| ArrayRow {
                        name: a.name.into(),
                        values: a.values,
                        largest: a.largest,
                    })
                    .collect(),
            },
            Change::Fields(f) => BlockChange::Fields(
                f.into_iter()
                    .map(|(name, was, now)| FieldRow { name, was, now })
                    .collect(),
            ),
        },
    });
    rows.collect()
}

pub(super) fn diff(old: String, new: String, d: NifDiff) -> Row {
    Row::Diff {
        old,
        new,
        blocks: block_rows(d.blocks),
        strings_added: d.strings_added,
        strings_removed: d.strings_removed,
        notes: d
            .unchecked
            .then(|| nif::diff::UNCHECKED.to_string())
            .into_iter()
            .collect(),
    }
}
