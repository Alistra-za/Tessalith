//! Reads any block with the layout table.
use super::table::{BITFIELDS, ENUMS, FLAGS, STRUCTS};
use super::Prim::{self, *};
use super::{chain, Field, Object, Of, Tok, Ty};
use crate::header::Header;
use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub name: &'static str,
    pub ty: &'static str,
    /// Offset in the block, and size.
    pub at: usize,
    pub len: usize,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Uint(u64),
    Float(f32),
    /// `owns` is false for a pointer back.
    Ref {
        to: i32,
        owns: bool,
        wants: &'static str,
    },
    /// An index into the string table.
    Str(i32),
    /// An array of characters, never cut.
    Bytes(Vec<u8>),
    /// An enum or flags: the names of what is set.
    Named {
        raw: u64,
        names: Vec<&'static str>,
    },
    Bitfield {
        raw: u64,
        members: Vec<(&'static str, Value)>,
    },
    Struct(Vec<Node>),
    /// `len` elements, of which `items` are the first.
    Array {
        len: usize,
        items: Vec<Node>,
    },
}

/// A place in a block that names another block.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub at: usize,
    pub to: i32,
    pub owns: bool,
    pub wants: &'static str,
    /// The block's own field it is in, and where in that field.
    pub field: &'static str,
    pub path: String,
}

/// `Children`, `Effects` or `Extra Data List`: where its count is and where it ends.
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    pub field: &'static str,
    pub count_at: usize,
    pub end: usize,
    pub len: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Links {
    pub refs: Vec<Link>,
    /// Offsets of string table indices.
    pub strings: Vec<usize>,
    pub lists: Vec<List>,
}

/// Why a block isn't trusted to be read right.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Raw {
    #[error("no layout is known for this block type")]
    UnknownType,
    #[error("its layout takes {read} bytes, the file says {declared}")]
    Size { read: usize, declared: usize },
    #[error("{path} is {value}, which is past the end of the file's list")]
    Range { path: String, value: i32 },
    #[error("{path}: {why}")]
    Bad { path: String, why: &'static str },
}

/// The fields of `block`, with the first `max_items` elements of each array.
pub fn read(h: &Header, b: &[u8], block: usize, max_items: usize) -> Result<Vec<Node>, Raw> {
    walk(h, b, block, Some(max_items)).map(|(nodes, _)| nodes)
}

/// Where `block` names other blocks and strings.
pub fn links(h: &Header, b: &[u8], block: usize) -> Result<Links, Raw> {
    walk(h, b, block, None).map(|(_, links)| links)
}

/// Structs in structs; `BoundingVolume` can contain itself without end. Low enough that a dumped block stays below the
/// 128 levels serde_json reads.
const MAX_DEPTH: usize = 24;

fn walk(
    h: &Header,
    b: &[u8],
    block: usize,
    tree: Option<usize>,
) -> Result<(Vec<Node>, Links), Raw> {
    let size = h.sizes.get(block).ok_or(Raw::UnknownType)?;
    let body = h.offsets[block]..h.offsets[block].saturating_add(*size as usize);
    let from = File {
        se: h.bsver == 100,
        blocks: h.sizes.len(),
        strings: h.strings.len(),
    };
    let d = b.get(body).ok_or(Raw::Bad {
        path: String::new(),
        why: "the block runs past the file",
    });
    walk_body(h.kind(block), &from, d, tree)
}

/// What a block's layout and its refs depend on beside its own bytes.
pub(crate) struct File {
    pub(crate) se: bool,
    pub(crate) blocks: usize,
    pub(crate) strings: usize,
}

pub(crate) fn walk_body(
    kind: &[u8],
    from: &File,
    d: Result<&[u8], Raw>,
    tree: Option<usize>,
) -> Result<(Vec<Node>, Links), Raw> {
    let up: Vec<&'static Object> = chain(kind).collect();
    if up.is_empty() {
        return Err(Raw::UnknownType);
    }
    let d = d?;
    let declared = d.len();
    let mut w = Walk {
        d,
        at: 0,
        se: from.se,
        up: &up,
        blocks: from.blocks,
        strings: from.strings,
        max: tree.unwrap_or(0),
        tree: tree.is_some(),
        path: vec![],
        links: Links::default(),
    };
    let mut scope = Scope::default();
    let mut nodes = vec![];
    for o in up.iter().rev() {
        w.fields(o.fields, Given::NONE, &mut scope, &mut nodes)?;
    }
    if w.at != declared {
        return Err(Raw::Size {
            read: w.at,
            declared,
        });
    }
    Ok((nodes, w.links))
}

/// What an expression can use of a field that was read.
#[derive(Clone)]
enum Got {
    Num(i64),
    Bits(u16, u64),
    List(Vec<i64>),
    Struct(Scope),
}

/// The fields read so far that an expression names, the last one last.
#[derive(Clone, Default)]
struct Scope(Vec<(&'static str, Got)>);

impl Scope {
    fn get(&self, name: &str) -> Option<&Got> {
        self.0.iter().rev().find(|(n, _)| *n == name).map(|x| &x.1)
    }

    /// 0 for a field that wasn't read.
    fn number(&self, path: &[&str]) -> i64 {
        let Some((first, rest)) = path.split_first() else {
            return 0;
        };
        match (self.get(first), rest) {
            (Some(Got::Num(v)), []) => *v,
            (Some(Got::Bits(_, raw)), []) => *raw as i64,
            (Some(Got::Bits(i, raw)), [member]) => {
                let m = BITFIELDS[*i as usize].members.iter();
                let mut m = m.filter(|m| m.0 == *member);
                m.next().map_or(0, |m| ((raw & m.2) >> m.1) as i64)
            }
            (Some(Got::Struct(s)), rest) => s.number(rest),
            _ => 0,
        }
    }
}

/// What a struct got from the field it is in: a type or block type for `#T#`, a number for `#ARG#`.
#[derive(Clone, Copy)]
struct Given {
    ty: Option<Ty>,
    wants: &'static str,
    arg: i64,
}

impl Given {
    const NONE: Given = Given {
        ty: None,
        wants: "",
        arg: 0,
    };
}

struct Walk<'a> {
    d: &'a [u8],
    at: usize,
    se: bool,
    up: &'a [&'static Object],
    blocks: usize,
    strings: usize,
    /// Whether nodes are built, and of how many elements of an array.
    tree: bool,
    max: usize,
    path: Vec<(&'static str, Option<usize>)>,
    links: Links,
}

pub(super) fn size(p: Prim) -> usize {
    match p {
        U8 | I8 | Char | Bool | Norm8 => 1,
        U16 | I16 | F16 => 2,
        U32 | I32 | F32 | Ref | Ptr | Str => 4,
        U64 => 8,
    }
}

pub(super) fn type_name(ty: Ty) -> &'static str {
    match ty {
        Ty::Struct(i) => STRUCTS[i as usize].name,
        Ty::Enum(i) => ENUMS[i as usize].name,
        Ty::Flags(i) => FLAGS[i as usize].name,
        Ty::Bitfield(i) => BITFIELDS[i as usize].name,
        Ty::Template => "",
        Ty::Prim(p) => match p {
            U8 => "byte",
            I8 => "sbyte",
            Char => "char",
            U16 => "ushort",
            I16 => "short",
            U32 => "uint",
            I32 => "int",
            U64 => "uint64",
            F32 => "float",
            F16 => "hfloat",
            Bool => "bool",
            Norm8 => "normbyte",
            Ref => "Ref",
            Ptr => "Ptr",
            Str => "string",
        },
    }
}

/// The value of a number read as `ty`, with the names of an enum, flags or bit field.
fn named(ty: Ty, raw: u64) -> Value {
    match ty {
        Ty::Enum(i) => {
            let o = ENUMS[i as usize].options.iter();
            let names = o.filter(|o| o.0 as u64 == raw).map(|o| o.1).take(1);
            Value::Named {
                raw,
                names: names.collect(),
            }
        }
        Ty::Flags(i) => {
            let o = FLAGS[i as usize].bits.iter();
            let names = o.filter(|o| raw >> o.0 & 1 == 1).map(|o| o.1);
            Value::Named {
                raw,
                names: names.collect(),
            }
        }
        Ty::Bitfield(i) => {
            let m = BITFIELDS[i as usize].members.iter();
            let members = m.map(|m| (m.0, named(m.3, (raw & m.2) >> m.1)));
            Value::Bitfield {
                raw,
                members: members.collect(),
            }
        }
        _ => Value::Uint(raw),
    }
}

impl Walk<'_> {
    fn bad<T>(&self, why: &'static str) -> Result<T, Raw> {
        let path = self.path();
        Err(Raw::Bad { path, why })
    }

    fn path(&self) -> String {
        let mut s = String::new();
        for (name, i) in &self.path {
            if !s.is_empty() {
                s.push('.');
            }
            s.push_str(name);
            if let Some(i) = i {
                let _ = write!(s, "[{i}]");
            }
        }
        s
    }

    fn left(&self) -> usize {
        self.d.len() - self.at
    }

    fn take(&mut self, n: usize) -> Result<&[u8], Raw> {
        if n > self.left() {
            return self.bad("it runs past the end of the block");
        }
        self.at += n;
        Ok(&self.d[self.at - n..self.at])
    }

    fn uint(&mut self, p: Prim) -> Result<u64, Raw> {
        let mut v = [0; 8];
        let d = self.take(size(p))?;
        v[..d.len()].copy_from_slice(d);
        Ok(u64::from_le_bytes(v))
    }

    fn eval(&self, e: &[Tok], scope: &Scope, arg: i64) -> Result<i64, Raw> {
        let mut s = [0i64; 16];
        let mut n = 0;
        for t in e {
            let v = match *t {
                Tok::Num(v) => Some(v),
                Tok::Arg => Some(arg),
                Tok::Name(p) => Some(scope.number(p)),
                Tok::Not if n > 0 => {
                    n -= 1;
                    Some(i64::from(s[n] == 0))
                }
                _ if n < 2 => None,
                _ => {
                    n -= 2;
                    let (a, b) = (s[n], s[n + 1]);
                    let shift = u32::try_from(b).ok().filter(|b| *b < 64);
                    match t {
                        Tok::Mul => a.checked_mul(b),
                        Tok::Div => a.checked_div(b),
                        Tok::And => Some(i64::from(a != 0 && b != 0)),
                        Tok::Gt => Some(i64::from(a > b)),
                        Tok::Eq => Some(i64::from(a == b)),
                        Tok::Ne => Some(i64::from(a != b)),
                        // Of the bits, as nif.xml means it.
                        Tok::Shr => shift.map(|b| ((a as u64) >> b) as i64),
                        Tok::BitAnd => Some(a & b),
                        Tok::BitOr => Some(a | b),
                        Tok::Num(_) | Tok::Arg | Tok::Name(_) | Tok::Not => None,
                    }
                }
            };
            match (v, s.get_mut(n)) {
                (Some(v), Some(top)) => *top = v,
                _ => return self.bad("a count or condition has no value"),
            }
            n += 1;
        }
        Ok(s[0])
    }

    fn has(&self, f: &Field) -> bool {
        let under = |t: &str| self.up.iter().any(|o| o.name == t);
        (if self.se { f.se } else { f.le })
            && f.only.is_none_or(under)
            && !f.except.is_some_and(under)
    }

    fn fields(
        &mut self,
        fields: &'static [Field],
        given: Given,
        scope: &mut Scope,
        out: &mut Vec<Node>,
    ) -> Result<(), Raw> {
        if self.path.len() > MAX_DEPTH {
            return self.bad("structs are nested too deep");
        }
        for f in fields {
            if !self.has(f) {
                continue;
            }
            self.path.push((f.name, None));
            if f.cond.is_empty() || self.eval(f.cond, scope, given.arg)? != 0 {
                self.field(f, given, scope, out)?;
            }
            self.path.pop();
        }
        Ok(())
    }

    fn field(
        &mut self,
        f: &'static Field,
        given: Given,
        scope: &mut Scope,
        out: &mut Vec<Node>,
    ) -> Result<(), Raw> {
        let resolved = |t: Ty| match t {
            Ty::Template => given.ty,
            t => Some(t),
        };
        let Some(ty) = resolved(f.ty) else {
            return self.bad("its type is not known");
        };
        let inner = Given {
            ty: match f.of {
                Of::Ty(t) => resolved(t),
                Of::Same => given.ty,
                Of::None | Of::Obj(_) => None,
            },
            wants: match f.of {
                Of::Obj(t) => t,
                Of::Same => given.wants,
                Of::None | Of::Ty(_) => "",
            },
            arg: match f.arg.is_empty() {
                true => 0,
                false => self.eval(f.arg, scope, given.arg)?,
            },
        };
        let start = self.at;
        let (value, got) = match f.len.is_empty() {
            true => self.value(ty, inner, f.used)?,
            false => {
                let n = self.count(f, given, scope)?;
                self.array(f, ty, inner, n)?
            }
        };
        if f.used {
            scope.0.push((f.name, got));
        }
        if self.tree {
            out.push(Node {
                name: f.name,
                ty: type_name(ty),
                at: start,
                len: self.at - start,
                value,
            });
        }
        Ok(())
    }

    /// How many elements an array has, rows and all: never more than bytes are left.
    fn count(&self, f: &Field, given: Given, scope: &Scope) -> Result<usize, Raw> {
        let n = self.eval(f.len, scope, given.arg)?;
        let total = match f.width {
            [] => Some(n),
            [Tok::Name([name])] if matches!(scope.get(name), Some(Got::List(_))) => {
                let Some(Got::List(rows)) = scope.get(name) else {
                    return self.bad("no row lengths");
                };
                let n = usize::try_from(n).ok();
                n.and_then(|n| rows.get(..n))
                    .and_then(|r| r.iter().try_fold(0i64, |a, b| a.checked_add(*b)))
            }
            w => n.checked_mul(self.eval(w, scope, given.arg)?),
        };
        match total.and_then(|t| usize::try_from(t).ok()) {
            Some(t) if t <= self.left() => Ok(t),
            _ => self.bad("the count does not fit the block"),
        }
    }

    fn array(
        &mut self,
        f: &'static Field,
        ty: Ty,
        inner: Given,
        n: usize,
    ) -> Result<(Value, Got), Raw> {
        let start = self.at;
        if matches!(ty, Ty::Prim(Char)) {
            let d = self.take(n)?.to_vec();
            return Ok((Value::Bytes(d), Got::Num(0)));
        }
        let max = if self.tree { self.max } else { 0 };
        let mut items = vec![];
        let mut all = vec![];
        let fixed = self.fixed(ty, 0);
        let by_arg = matches!(ty, Ty::Struct(i) if self.by_arg(i));
        let tree = self.tree;
        for i in 0..n {
            self.tree = tree && i < max;
            // Elements of one size that nobody asks for: all the rest at once.
            let one = fixed.or((by_arg && i > 0).then(|| (self.at - start) / i));
            if let (Some(one), false, false) = (one, self.tree, f.used) {
                let Some(rest) = one.checked_mul(n - i) else {
                    return self.bad("the count does not fit the block");
                };
                self.take(rest)?;
                break;
            }
            if let Some(last) = self.path.last_mut() {
                last.1 = Some(i);
            }
            let at = self.at;
            let (value, got) = self.value(ty, inner, f.used)?;
            if self.at == at {
                return self.bad("an element of no size");
            }
            if self.tree {
                items.push(Node {
                    name: "",
                    ty: type_name(ty),
                    at,
                    len: self.at - at,
                    value,
                });
            }
            if let (true, Got::Num(v)) = (f.used, got) {
                all.push(v);
            }
        }
        self.tree = tree;
        if let Some(last) = self.path.last_mut() {
            last.1 = None;
        }
        if n > 0 && self.at == start {
            return self.bad("an element of no size");
        }
        if self.path.len() == 1 && matches!(f.name, "Children" | "Effects" | "Extra Data List") {
            self.links.lists.push(List {
                field: f.name,
                count_at: start.saturating_sub(4),
                end: self.at,
                len: n as u32,
            });
        }
        Ok((Value::Array { len: n, items }, Got::List(all)))
    }

    fn value(&mut self, ty: Ty, given: Given, used: bool) -> Result<(Value, Got), Raw> {
        let p = match ty {
            Ty::Prim(p) => p,
            Ty::Enum(i) => ENUMS[i as usize].store,
            Ty::Flags(i) => FLAGS[i as usize].store,
            Ty::Bitfield(i) => BITFIELDS[i as usize].store,
            Ty::Template => return self.bad("its type is not known"),
            Ty::Struct(i) => {
                let mut scope = Scope::default();
                let mut v = vec![];
                self.fields(STRUCTS[i as usize].fields, given, &mut scope, &mut v)?;
                let got = if used { scope } else { Scope::default() };
                return Ok((Value::Struct(v), Got::Struct(got)));
            }
        };
        let at = self.at;
        let raw = self.uint(p)?;
        if !matches!(ty, Ty::Prim(_)) {
            let got = match ty {
                Ty::Bitfield(i) => Got::Bits(i, raw),
                _ => Got::Num(raw as i64),
            };
            let v = match self.tree {
                true => named(ty, raw),
                false => Value::Uint(raw),
            };
            return Ok((v, got));
        }
        let int = match p {
            I8 => i64::from(raw as i8),
            I16 => i64::from(raw as i16),
            I32 | Ref | Ptr | Str => i64::from(raw as i32),
            _ => raw as i64,
        };
        let value = match p {
            I8 | I16 | I32 => Value::Int(int),
            F32 => Value::Float(f32::from_bits(raw as u32)),
            F16 => Value::Float(half::f16::from_bits(raw as u16).to_f32()),
            Ref | Ptr | Str => {
                let to = raw as i32;
                let end = if p == Str { self.strings } else { self.blocks };
                if to != -1 && usize::try_from(to).map_or(true, |i| i >= end) {
                    let path = self.path();
                    return Err(Raw::Range { path, value: to });
                }
                if p == Str {
                    self.links.strings.push(at);
                    Value::Str(to)
                } else {
                    let (owns, wants) = (p == Ref, given.wants);
                    let path = self.path();
                    let field = self.path.first().map_or("", |p| p.0);
                    self.links.refs.push(Link {
                        at,
                        to,
                        owns,
                        wants,
                        field,
                        path,
                    });
                    Value::Ref { to, owns, wants }
                }
            }
            _ => Value::Uint(raw),
        };
        Ok((value, Got::Num(int)))
    }

    /// The size of a type that is always the same and names no block or string.
    fn fixed(&self, ty: Ty, depth: usize) -> Option<usize> {
        match ty {
            Ty::Prim(Ref | Ptr | Str) | Ty::Template => None,
            Ty::Prim(p) => Some(size(p)),
            Ty::Enum(i) => Some(size(ENUMS[i as usize].store)),
            Ty::Flags(i) => Some(size(FLAGS[i as usize].store)),
            Ty::Bitfield(i) => Some(size(BITFIELDS[i as usize].store)),
            Ty::Struct(_) if depth > 8 => None,
            Ty::Struct(i) => {
                let mut sum = 0;
                for f in STRUCTS[i as usize].fields.iter().filter(|f| self.has(f)) {
                    let n = match (f.cond, f.len, f.width) {
                        ([], [], []) => 1,
                        ([], [Tok::Num(n)], []) => usize::try_from(*n).ok()?,
                        _ => return None,
                    };
                    sum += self.fixed(f.ty, depth + 1)? * n;
                }
                Some(sum)
            }
        }
    }

    /// A struct whose size depends on its `arg` alone (a vertex): all elements of an array of it are as long.
    fn by_arg(&self, i: u16) -> bool {
        STRUCTS[i as usize]
            .fields
            .iter()
            .filter(|f| self.has(f))
            .all(|f| {
                !f.cond.iter().any(|t| matches!(t, Tok::Name(_)))
                    && matches!(f.len, [] | [Tok::Num(_)])
                    && f.width.is_empty()
                    && self.fixed(f.ty, 1).is_some()
            })
    }
}
