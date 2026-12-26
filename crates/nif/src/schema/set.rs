//! Changes one value of a block by its path (Note KD).
use super::table::{BITFIELDS, ENUMS, FLAGS, STRUCTS};
use super::walk::{size, type_name, walk_body, File};
use super::Prim::{self, *};
use super::{chain, Field, Node, Raw, Tok, Ty, Value};
use crate::text::{lossy, win1252};
use crate::write::{NifDoc, WriteError};
use std::ops::Range;

/// The names there are where `at` was looked for.
#[derive(Debug, Clone, PartialEq)]
pub struct NoPath {
    pub at: String,
    pub known: Vec<String>,
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum SetError {
    #[error("there is no block {0}")]
    NoBlock(u32),
    #[error("the block can't be read: {0}")]
    Raw(#[from] Raw),
    #[error("the block has no {}", .0.at)]
    Path(NoPath),
    /// What the field takes.
    #[error("it takes {0}")]
    Value(String),
    #[error("it links to another block")]
    Link,
    #[error("the block's layout depends on it")]
    Layout,
    #[error("it holds more than one value")]
    Many,
    #[error(transparent)]
    Write(#[from] WriteError),
}

/// Numbers a struct or an array may have to be set at once: a rotation has nine.
const MANY: usize = 9;
const TEXT: &str = "SizedString";
const PRIMS: [Prim; 11] = [U8, I8, U16, I16, U32, I32, U64, F32, F16, Bool, Norm8];

/// A single value in words. None for a link, for a string that names none, and for what holds more than one value.
pub fn plain(strings: &[Vec<u8>], v: &Value) -> Option<String> {
    Some(match v {
        Value::Int(v) => v.to_string(),
        Value::Uint(v) => v.to_string(),
        Value::Float(v) => v.to_string(),
        Value::Str(i) => lossy(strings.get(usize::try_from(*i).ok()?)?),
        Value::Named { raw, names } => match names.is_empty() {
            true => raw.to_string(),
            false => format!("{raw} ({})", names.join(", ")),
        },
        Value::Bitfield { raw, .. } => raw.to_string(),
        Value::Bytes(b) => lossy(b),
        Value::Ref { .. } | Value::Struct(_) | Value::Array { .. } => return None,
    })
}

/// The number of a Havok material: by its name, with or without `SKY_HAV_MAT_` and in any case, or by itself.
pub fn material(text: &str) -> Option<u32> {
    const FRONT: &str = "SKY_HAV_MAT_";
    let of = ENUMS.iter().find(|e| e.name == "SkyrimHavokMaterial")?;
    let bare = |n: &str| n.to_ascii_uppercase().trim_start_matches(FRONT).to_string();
    let hit = of
        .options
        .iter()
        .find(|o| o.1.starts_with(FRONT) && bare(o.1) == bare(text));
    hit.map(|o| o.0 as u32).or_else(|| text.parse().ok())
}

/// What [`set`] takes for the same bytes: [`plain`], a text, or up to 9 numbers as `1,2,3`.
pub fn text(strings: &[Vec<u8>], n: &Node) -> Option<String> {
    if n.ty == TEXT {
        let Value::Struct(v) = &n.value else {
            return None;
        };
        return plain(strings, &v.last()?.value);
    }
    if !matches!(n.value, Value::Struct(_) | Value::Array { .. }) {
        return plain(strings, &n.value);
    }
    let numbers = numbers(n)?;
    let all: Option<Vec<String>> = numbers.iter().map(|n| plain(strings, &n.value)).collect();
    Some(all?.join(","))
}

/// `(path, value)` of every single value, as [`set`] takes them; a link by its block number.
pub fn leaves(strings: &[Vec<u8>], v: &[Node]) -> Vec<(String, String)> {
    fn add(strings: &[Vec<u8>], v: &[Node], up: &str, out: &mut Vec<(String, String)>) {
        for (i, n) in v.iter().enumerate() {
            let path = match (n.name, up) {
                ("", _) => format!("{up}[{i}]"),
                (name, "") => name.to_string(),
                (name, up) => format!("{up}.{name}"),
            };
            match &n.value {
                Value::Struct(v) if n.ty != TEXT => add(strings, v, &path, out),
                Value::Array { items, .. } => add(strings, items, &path, out),
                Value::Bitfield { members, .. } => out.extend(members.iter().map(|(name, v)| {
                    let value = plain(strings, v).unwrap_or_default();
                    (format!("{path}.{name}"), value)
                })),
                Value::Ref { to, .. } => out.push((path, to.to_string())),
                _ => out.push((path, text(strings, n).unwrap_or_default())),
            }
        }
    }
    let mut out = vec![];
    add(strings, v, "", &mut out);
    out
}

/// `(path, old, new)` of the values that differ between two readings of a block, `most` + 1 of them at most. None when
/// they don't have the same fields.
pub(crate) fn changed(
    old: (&[Vec<u8>], &[Node]),
    new: (&[Vec<u8>], &[Node]),
    most: usize,
) -> Option<Vec<(String, String, String)>> {
    let mut out = vec![];
    // Few paths are ever needed, so they are put together on the way back.
    fn go(
        old: (&[Vec<u8>], &[Node]),
        new: (&[Vec<u8>], &[Node]),
        most: usize,
        out: &mut Vec<(String, String, String)>,
    ) -> Option<()> {
        if old.1.len() != new.1.len() {
            return None;
        }
        for (i, (a, b)) in old.1.iter().zip(new.1).enumerate() {
            if out.len() > most {
                return Some(());
            }
            if (a.name, a.ty) != (b.name, b.ty) {
                return None;
            }
            let first = out.len();
            match (&a.value, &b.value) {
                (Value::Struct(x), Value::Struct(y)) if a.ty != TEXT => {
                    go((old.0, x), (new.0, y), most, out)?;
                }
                (Value::Array { len: n, items: x }, Value::Array { len: m, items: y }) => {
                    if n != m {
                        return None;
                    }
                    go((old.0, x), (new.0, y), most, out)?;
                }
                // Equal numbers of the string table may be other texts.
                (x, y) if x == y && !matches!(x, Value::Str(_) | Value::Float(_)) => {}
                // 0 and -0 are equal, but not the same.
                (Value::Float(x), Value::Float(y)) if x.to_bits() == y.to_bits() => {}
                _ => {
                    let one = std::slice::from_ref;
                    let was = leaves(old.0, one(a));
                    let now = leaves(new.0, one(b));
                    let differ = was.into_iter().zip(now).filter(|(x, y)| x.1 != y.1);
                    out.extend(differ.map(|(x, y)| {
                        // Without the block's own part, which comes below.
                        let own = if a.name.is_empty() { "[0]" } else { a.name };
                        let rest = x.0.strip_prefix(own).unwrap_or(&x.0).to_string();
                        (rest, x.1, y.1)
                    }));
                }
            }
            let own = match a.name {
                "" => format!("[{i}]"),
                n => n.to_string(),
            };
            for x in &mut out[first..] {
                let dot = if x.0.is_empty() || x.0.starts_with(['[', '.']) {
                    ""
                } else {
                    "."
                };
                x.0 = format!("{own}{dot}{}", x.0);
            }
        }
        Some(())
    }
    go(old, new, most, &mut out)?;
    Some(out)
}

/// The numbers of a struct or array, when it has nothing else, not too many, and no count among them.
fn numbers(n: &Node) -> Option<Vec<&Node>> {
    let v = match &n.value {
        Value::Int(_) | Value::Uint(_) | Value::Float(_) => return Some(vec![n]),
        Value::Struct(v) => {
            let own = STRUCTS.iter().find(|x| x.name == n.ty)?.fields;
            if v.iter().any(|f| in_expression(&[own], f.name, None)) {
                return None;
            }
            v
        }
        Value::Array { len, items } if *len == items.len() => items,
        _ => return None,
    };
    let mut out = vec![];
    for n in v {
        out.extend(numbers(n)?);
        if out.len() > MANY {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Sets the value `path` names, as [`Node`]s are named: `Rigid Body Info.Mass`, `Textures[2]`, `Flags.Alpha Blend`.
/// Case, spaces and `_` don't matter. Whether anything changed; `doc` is as it was after an error.
pub fn set(doc: &mut NifDoc, block: u32, path: &str, value: &str) -> Result<bool, SetError> {
    if block >= doc.len() {
        return Err(SetError::NoBlock(block));
    }
    let steps: Vec<Step> = path.split('.').map(step).collect();
    let far = steps.iter().flat_map(|s| &s.index).max();
    let max = far.map_or(MANY, |i| i.saturating_add(1).max(MANY));
    let file = |doc: &NifDoc, strings: usize| File {
        se: doc.header().bsver == 100,
        blocks: doc.len() as usize,
        strings,
    };
    let kind = doc.kind(block).to_vec();
    let known = doc.strings().len();
    let old = walk_body(&kind, &file(doc, known), Ok(doc.block(block)), Some(max))?.0;
    let t = find(&kind, &old, path, &steps)?;
    let now = match &t.part {
        Some(p) => plain(doc.strings(), &p.value),
        None => text(doc.strings(), t.node),
    };
    // Before anything is parsed: a NaN and a string that is in the table twice keep their bytes.
    if now.as_deref() == Some(value) {
        return Ok(false);
    }
    if matches!(t.node.value, Value::Ref { .. }) {
        return Err(SetError::Link);
    }
    if t.decides {
        return Err(SetError::Layout);
    }

    let mut new_text = None;
    let at = t.node.at..t.node.at + t.node.len;
    let mut body = doc.block(block).to_vec();
    if t.node.ty == TEXT {
        let v = win1252(value).map_err(|_| SetError::Value(ANSI.into()))?;
        let len = (v.len() as u32).to_le_bytes();
        body.splice(at.clone(), [&len[..], &v].concat());
    } else if let Value::Str(_) = t.node.value {
        let v = win1252(value).map_err(|_| SetError::Value(ANSI.into()))?;
        let i = doc.strings().iter().position(|s| *s == v).unwrap_or(known);
        body[at.clone()].copy_from_slice(&(i as i32).to_le_bytes());
        new_text = Some(v);
    } else if let Some(p) = &t.part {
        let v = encode(p.ty, value).map_err(SetError::Value)?;
        let most = p.mask >> p.pos;
        if v > most {
            let want = format!("a whole number from 0 to {most}");
            return Err(SetError::Value(want));
        }
        let mut raw = [0; 8];
        raw[..at.len()].copy_from_slice(&body[at.clone()]);
        let raw = u64::from_le_bytes(raw) & !p.mask | v << p.pos;
        body[at.clone()].copy_from_slice(&raw.to_le_bytes()[..at.len()]);
    } else {
        let many = matches!(t.node.value, Value::Struct(_) | Value::Array { .. });
        let nodes = match many {
            true => numbers(t.node).ok_or(SetError::Many)?,
            false => vec![t.node],
        };
        let parts: Vec<&str> = match many {
            true => value.split(',').collect(),
            false => vec![value],
        };
        if parts.len() != nodes.len() {
            let want = format!("{} numbers with commas between them", nodes.len());
            return Err(SetError::Value(want));
        }
        for (n, s) in nodes.into_iter().zip(parts) {
            let ty = named_type(n.ty).ok_or(SetError::Many)?;
            let v = encode(ty, s).map_err(SetError::Value)?;
            body[n.at..n.at + n.len].copy_from_slice(&v.to_le_bytes()[..n.len]);
        }
    }
    if body == doc.block(block) {
        return Ok(false);
    }

    // Read again, it must have the same fields at the same places. A count nobody thought of shows here.
    let grown = body.len() as isize - doc.block(block).len() as isize;
    let strings = known + usize::from(new_text.is_some());
    let new = walk_body(&kind, &file(doc, strings), Ok(&body), Some(max));
    let same = new.is_ok_and(|(new, _)| same_places(&old, &new, t.node, &at, grown));
    if !same {
        return Err(SetError::Layout);
    }
    if let Some(v) = new_text {
        doc.string(&v)?;
    }
    doc.set_block(block, body);
    Ok(true)
}

const ANSI: &str = "a text with Windows-1252 characters only";

fn same_places(a: &[Node], b: &[Node], target: &Node, at: &Range<usize>, grown: isize) -> bool {
    let one = |(a, b): (&Node, &Node)| {
        let moved = if a.at >= at.end { grown } else { 0 };
        if (a.name, a.ty) != (b.name, b.ty) || a.at as isize + moved != b.at as isize {
            return false;
        }
        std::ptr::eq(a, target)
            || match (&a.value, &b.value) {
                (Value::Struct(a), Value::Struct(b)) => same_places(a, b, target, at, grown),
                (Value::Array { len: n, items: a }, Value::Array { len: m, items: b }) => {
                    n == m && same_places(a, b, target, at, grown)
                }
                (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
            }
    };
    a.len() == b.len() && a.iter().zip(b).all(one)
}

/// A part of a path: a name with the elements behind it.
struct Step<'a> {
    name: &'a str,
    index: Vec<usize>,
}

fn step(s: &str) -> Step<'_> {
    let (mut name, mut index) = (s.trim(), vec![]);
    while let Some((n, i)) = name.strip_suffix(']').and_then(|n| n.rsplit_once('[')) {
        let Ok(i) = i.parse() else {
            break;
        };
        index.insert(0, i);
        name = n;
    }
    Step { name, index }
}

/// A name without case, spaces and `_`.
fn bare(s: &str) -> String {
    s.replace([' ', '_'], "").to_ascii_lowercase()
}

/// Some bits of a number.
struct Part {
    value: Value,
    ty: Ty,
    pos: u8,
    mask: u64,
}

struct Target<'a> {
    node: &'a Node,
    part: Option<Part>,
    /// The layout of the block depends on it.
    decides: bool,
}

fn find<'a>(
    kind: &[u8],
    fields: &'a [Node],
    path: &str,
    steps: &[Step],
) -> Result<Target<'a>, SetError> {
    let no = |known: Vec<&str>| {
        SetError::Path(NoPath {
            at: path.trim().to_string(),
            known: known.into_iter().map(str::to_string).collect(),
        })
    };
    let mut scope: Vec<&'static [Field]> = chain(kind).map(|o| o.fields).collect();
    let mut fields = fields;
    let mut decides = false;
    for (k, s) in steps.iter().enumerate() {
        let want = bare(s.name);
        let hit = fields.iter().find(|n| bare(n.name) == want);
        let mut node = hit.ok_or_else(|| no(fields.iter().map(|n| n.name).collect()))?;
        let next = steps.get(k + 1);
        decides |= in_expression(&scope, node.name, next.map(|s| s.name));
        for i in &s.index {
            let Value::Array { items, .. } = &node.value else {
                return Err(no(vec![]));
            };
            node = items.get(*i).ok_or_else(|| no(vec![]))?;
        }
        // A particle system has one that nothing in the table reads.
        decides |= node.ty == "BSVertexDesc";
        let Some(next) = next else {
            return Ok(Target {
                node,
                part: None,
                decides,
            });
        };
        let last = k + 2 == steps.len() && next.index.is_empty();
        match &node.value {
            Value::Struct(_) if node.ty == TEXT && last && bare(next.name) == "value" => {
                return Ok(Target {
                    node,
                    part: None,
                    decides,
                })
            }
            Value::Struct(v) => {
                let own = STRUCTS.iter().find(|x| x.name == node.ty);
                scope = own.map(|x| x.fields).into_iter().collect();
                fields = v;
            }
            Value::Bitfield { members, .. } => {
                let known = || members.iter().map(|m| m.0).collect();
                let want = bare(next.name);
                let own = BITFIELDS.iter().find(|x| x.name == node.ty);
                let member = own.and_then(|x| x.members.iter().find(|m| bare(m.0) == want));
                let value = members.iter().find(|m| bare(m.0) == want);
                let (Some(m), Some(v), true) = (member, value, last) else {
                    return Err(no(known()));
                };
                let part = Part {
                    value: v.1.clone(),
                    ty: m.3,
                    pos: m.1,
                    mask: m.2,
                };
                return Ok(Target {
                    node,
                    part: Some(part),
                    decides,
                });
            }
            _ => return Err(no(vec![])),
        }
    }
    Err(no(vec![]))
}

/// Whether a field of `scope` is there, or as long as it is, because of `name` (and its part `next`).
fn in_expression(scope: &[&'static [Field]], name: &str, next: Option<&str>) -> bool {
    let names = |t: &Tok| match t {
        Tok::Name([first, rest @ ..]) => {
            let part = |r: &&str| next.is_none_or(|n| bare(n) == bare(r));
            // The whole number decides when any of its bits does.
            *first == name && rest.first().is_none_or(part)
        }
        _ => false,
    };
    let fields = scope.iter().copied().flatten();
    let mut tokens = fields
        .flat_map(|f| [f.cond, f.len, f.width, f.arg])
        .flatten();
    tokens.any(names)
}

fn named_type(name: &str) -> Option<Ty> {
    let at = |i: Option<usize>| i.map(|i| i as u16);
    let e = at(ENUMS.iter().position(|x| x.name == name)).map(Ty::Enum);
    let f = || at(FLAGS.iter().position(|x| x.name == name)).map(Ty::Flags);
    let b = || at(BITFIELDS.iter().position(|x| x.name == name)).map(Ty::Bitfield);
    let mut prims = PRIMS.into_iter().map(Ty::Prim);
    let p = || prims.find(|t| type_name(*t) == name);
    e.or_else(f).or_else(b).or_else(p)
}

/// The bits of `s` as a `ty`, or what it takes.
fn encode(ty: Ty, s: &str) -> Result<u64, String> {
    let s = s.trim();
    let store = match ty {
        Ty::Prim(p) => p,
        Ty::Enum(i) => {
            let e = &ENUMS[i as usize];
            if let Some(o) = e.options.iter().find(|o| bare(o.1) == bare(s)) {
                return Ok(o.0 as u64 & most(e.store));
            }
            e.store
        }
        Ty::Flags(i) => FLAGS[i as usize].store,
        Ty::Bitfield(i) => BITFIELDS[i as usize].store,
        Ty::Struct(_) | Ty::Template => return Err("no value".into()),
    };
    let finite = s.parse::<f32>().ok().filter(|v| v.is_finite());
    match store {
        F32 => {
            return finite
                .map(|v| u64::from(v.to_bits()))
                .ok_or("a number".into())
        }
        F16 => {
            let half = finite.map(half::f16::from_f32).filter(|v| v.is_finite());
            let want = "a number from -65504 to 65504";
            return half.map(|v| u64::from(v.to_bits())).ok_or(want.into());
        }
        Bool => match s.to_ascii_lowercase().as_str() {
            "1" | "on" | "true" => return Ok(1),
            "0" | "off" | "false" => return Ok(0),
            _ => return Err("on or off".into()),
        },
        _ => {}
    }
    // `33 (ZBuffer_Write, Vertex_Colors)`, as it is printed.
    let s = match s.split_once(" (") {
        Some((n, names)) if names.ends_with(')') => n,
        _ => s,
    };
    let n = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => i128::from_str_radix(hex, 16),
        None => s.parse(),
    };
    let most = i128::from(most(store));
    let range = match store {
        I8 | I16 | I32 => -(most / 2) - 1..=most / 2,
        _ => 0..=most,
    };
    match n.ok().filter(|n| range.contains(n)) {
        Some(n) => Ok((n & most) as u64),
        None => {
            let name = matches!(ty, Ty::Enum(_)).then_some(" or a name");
            Err(format!(
                "a whole number from {} to {}{}",
                range.start(),
                range.end(),
                name.unwrap_or_default()
            ))
        }
    }
}

fn most(p: Prim) -> u64 {
    u64::MAX >> (64 - 8 * size(p))
}
