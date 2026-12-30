//! Every block layout of Skyrim LE and SE, field by field (Note KC). `table.rs` is generated from nif.xml by
//! `tools/nif-schema.py`; `walk.rs` reads a block with it.
#[rustfmt::skip]
mod table;
mod set;
mod walk;

pub(crate) use set::changed;
pub use set::{leaves, material, plain, set, text, NoPath, SetError};
pub use walk::{links, read, Link, Links, List, Node, Raw, Value};
pub(crate) use walk::{walk_body, File};

/// A step of an expression in postfix order.
#[derive(Clone, Copy)]
enum Tok {
    Num(i64),
    /// The number the type was given (`arg`).
    Arg,
    /// A field read before, or a member of one.
    Name(&'static [&'static str]),
    Mul,
    Div,
    And,
    Not,
    Gt,
    Eq,
    Ne,
    Shr,
    BitAnd,
    BitOr,
}

#[derive(Clone, Copy)]
enum Ty {
    Prim(Prim),
    Struct(u16),
    Enum(u16),
    Flags(u16),
    Bitfield(u16),
    /// The type the struct was given (`#T#`).
    Template,
}

#[derive(Clone, Copy, PartialEq)]
enum Prim {
    U8,
    I8,
    Char,
    U16,
    I16,
    U32,
    I32,
    U64,
    F32,
    F16,
    Bool,
    Norm8,
    /// A block this one owns.
    Ref,
    /// A block this one only names.
    Ptr,
    /// An index into the string table.
    Str,
}

/// What a field gives to its type.
#[derive(Clone, Copy)]
enum Of {
    None,
    Same,
    Ty(Ty),
    /// The block type a ref wants.
    Obj(&'static str),
}

struct Field {
    name: &'static str,
    ty: Ty,
    of: Of,
    /// In Skyrim LE, in SE.
    le: bool,
    se: bool,
    /// An expression names it.
    used: bool,
    /// Only in blocks of this type, not in blocks of that type; both take the types below them in.
    only: Option<&'static str>,
    except: Option<&'static str>,
    cond: &'static [Tok],
    len: &'static [Tok],
    width: &'static [Tok],
    arg: &'static [Tok],
}

struct Object {
    name: &'static str,
    parent: Option<u16>,
    fields: &'static [Field],
}

struct Struct {
    name: &'static str,
    fields: &'static [Field],
}

struct Enum {
    name: &'static str,
    store: Prim,
    options: &'static [(i64, &'static str)],
}

struct Flags {
    name: &'static str,
    store: Prim,
    bits: &'static [(u8, &'static str)],
}

struct Bitfield {
    name: &'static str,
    store: Prim,
    /// Name, position, mask, type.
    members: &'static [(&'static str, u8, u64, Ty)],
}

fn object(kind: &[u8]) -> Option<usize> {
    let found = table::OBJECTS.binary_search_by(|o| o.name.as_bytes().cmp(kind));
    found.ok()
}

/// The type and all types above it, the nearest first.
fn chain(kind: &[u8]) -> impl Iterator<Item = &'static Object> {
    let first = object(kind).map(|i| &table::OBJECTS[i]);
    std::iter::successors(first, |o| Some(&table::OBJECTS[o.parent? as usize]))
}

/// Whether block type `kind` is `base` or below it. False for a type Skyrim doesn't have.
pub fn is_a(kind: &[u8], base: &str) -> bool {
    chain(kind).any(|o| o.name == base)
}

/// The type above `kind`; None for the top one and for a type Skyrim doesn't have.
pub fn parent(kind: &[u8]) -> Option<&'static str> {
    chain(kind).nth(1).map(|o| o.name)
}
