//! Names and values for scripted edits: `name=value` in, a [`Step`] out (Notes KB, KD). The names [`object_fields`]
//! prints are the names [`parse`] takes.
use super::validate::{type_flag_errors, type_slsf2_fix};
use super::vertex::{Channel, Eye};
use super::{anchor_role, euler, Op, Owner, Role};
use crate::fields::{locate, Field, Value};
use crate::header::Header;
use crate::material::{SHADER_TYPES, SLSF1_NAMES, SLSF2_NAMES};
use crate::model::NifModel;
use crate::props::{decode_effect, LightingTrailer};
use crate::schema::{self, is_a};
use crate::text::lossy;

#[derive(Debug, Clone, PartialEq)]
pub struct Assignment {
    pub name: String,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Fields(Owner, Vec<(Field, Value)>),
    Flag {
        field: Field,
        bit: u32,
        on: bool,
    },
    ShaderType(u32),
    /// A value only some shader types have, by its name in [`LightingTrailer::names_of_type`].
    Trailer {
        name: &'static str,
        value: f32,
    },
    /// `slot` is 0-based, as in [`Op::SetTexturePath`].
    Slot {
        slot: u32,
        path: String,
    },
    /// A value only an effect shader has, by its path in the block.
    Effect {
        path: &'static str,
        value: String,
    },
    /// A value every shape and node has.
    Object {
        path: &'static str,
        value: String,
    },
    /// Three angles in degrees.
    Rotation(String),
    /// Not for [`step`]: a new name also changes what names the block.
    Name(String),
    /// Not for [`step`]: [`super::vertex::set`] rewrites the block.
    Vertex(Channel),
}

/// Why a `name=value` was refused. `word` is what to look for in `known` when the name may be misspelt; both are
/// empty when the name was right.
#[derive(Debug, Clone, PartialEq)]
pub struct BadAssignment {
    pub text: String,
    pub word: String,
    pub known: Vec<String>,
}

/// What a shape lacks for an assignment.
#[derive(Debug, Clone, PartialEq)]
pub enum Lacks {
    Shader,
    Alpha,
    Field(String),
}

const SHADER_TYPE: &str = "shader_type";
const FLAG: &str = "flag.";
/// nif.xml calls SLSF2 bit 23 unused; it is the TruePBR marker.
const TRUE_PBR: (usize, &str) = (23, "TruePBR");
const SLOTS: u32 = 9;
/// The editor refuses a change to type 20 and up.
const TYPES: usize = 20;

/// What a value of [`OWN`] is.
#[derive(Clone, Copy)]
enum Takes {
    Numbers(usize),
    Byte,
    Text,
}

/// (name, path in the block, on an effect shader or on a shape or node, what it takes)
const OWN: [(&str, &str, bool, Takes); 13] = [
    ("source_texture", "Source Texture", true, Takes::Text),
    ("greyscale_texture", "Greyscale Texture", true, Takes::Text),
    (
        "lighting_influence",
        "Lighting Influence",
        true,
        Takes::Byte,
    ),
    ("env_map_min_lod", "Env Map Min LOD", true, Takes::Byte),
    (
        "falloff_start_angle",
        "Falloff Start Angle",
        true,
        Takes::Numbers(1),
    ),
    (
        "falloff_stop_angle",
        "Falloff Stop Angle",
        true,
        Takes::Numbers(1),
    ),
    (
        "falloff_start_opacity",
        "Falloff Start Opacity",
        true,
        Takes::Numbers(1),
    ),
    (
        "falloff_stop_opacity",
        "Falloff Stop Opacity",
        true,
        Takes::Numbers(1),
    ),
    ("base_color", "Base Color", true, Takes::Numbers(4)),
    (
        "base_color_scale",
        "Base Color Scale",
        true,
        Takes::Numbers(1),
    ),
    (
        "soft_falloff_depth",
        "Soft Falloff Depth",
        true,
        Takes::Numbers(1),
    ),
    ("translation", "Translation", false, Takes::Numbers(3)),
    ("scale", "Scale", false, Takes::Numbers(1)),
];
const ROTATION: &str = "rotation";
const NAME: &str = "name";
const VERTEX: [&str; 3] = ["vertex_color", "vertex_alpha", "eye_data"];
const EFFECT: &str = "BSEffectShaderProperty";

/// One named field: its components in value order.
struct Plain {
    name: &'static str,
    owner: Owner,
    fields: &'static [Field],
}

const fn shader(name: &'static str, fields: &'static [Field]) -> Plain {
    Plain {
        name,
        owner: Owner::Shader,
        fields,
    }
}

const fn alpha(name: &'static str, fields: &'static [Field]) -> Plain {
    Plain {
        name,
        owner: Owner::Alpha,
        fields,
    }
}

const PLAIN: [Plain; 14] = [
    shader("uv_offset", &[Field::UvOffset(0), Field::UvOffset(1)]),
    shader("uv_scale", &[Field::UvScale(0), Field::UvScale(1)]),
    shader(
        "emissive_color",
        &[
            Field::EmissiveColor(0),
            Field::EmissiveColor(1),
            Field::EmissiveColor(2),
        ],
    ),
    shader("emissive_multiple", &[Field::EmissiveMultiple]),
    shader("texture_wrap", &[Field::ClampMode]),
    shader("shader_alpha", &[Field::Alpha]),
    shader("refraction_strength", &[Field::Refraction]),
    shader("glossiness", &[Field::Glossiness]),
    shader(
        "specular_color",
        &[
            Field::SpecularColor(0),
            Field::SpecularColor(1),
            Field::SpecularColor(2),
        ],
    ),
    shader("specular_strength", &[Field::SpecularStrength]),
    shader("lighting_effect_1", &[Field::LightingEffect1]),
    shader("lighting_effect_2", &[Field::LightingEffect2]),
    alpha("alpha.flags", &[Field::AlphaFlags]),
    alpha("alpha.threshold", &[Field::AlphaThreshold]),
];

fn slug(name: &str) -> String {
    name.to_ascii_lowercase().replace(' ', "_")
}

/// Every value only some shader types have, in type order.
fn trailers() -> impl Iterator<Item = &'static str> {
    (0..SHADER_TYPES.len() as u32).flat_map(|t| LightingTrailer::names_of_type(t).iter().copied())
}

/// (field, bit, name) of every shader flag.
fn flags() -> impl Iterator<Item = (Field, u32, &'static str)> {
    let two = SLSF2_NAMES.iter().enumerate().map(|(i, n)| {
        let name = if i == TRUE_PBR.0 { TRUE_PBR.1 } else { n };
        (Field::Slsf2, i as u32, name)
    });
    let one = SLSF1_NAMES.iter().enumerate();
    one.map(|(i, n)| (Field::Slsf1, i as u32, *n)).chain(two)
}

/// `name=value`, by the names of [`names`] in any case.
pub fn parse(text: &str) -> Result<Assignment, BadAssignment> {
    let refused = |text: String| BadAssignment {
        text,
        word: String::new(),
        known: vec![],
    };
    let Some((name, value)) = text.split_once('=') else {
        return Err(refused(format!("{text}: not of the form name=value")));
    };
    let name = name.trim();
    let bad = |want: &str| refused(format!("{name}={value}: {name} takes {want}"));
    let is = |known: &str| name.eq_ignore_ascii_case(known);
    let done = |name: &str, what| {
        Ok(Assignment {
            name: name.to_string(),
            what,
        })
    };
    if let Some(slot) = (0..SLOTS).find(|i| is(&slot_name(*i))) {
        let path = value.to_string();
        return done(&slot_name(slot), What::Slot { slot, path });
    }
    if is(NAME) {
        return match value {
            "" => Err(bad("a name")),
            v => done(NAME, What::Name(v.to_string())),
        };
    }
    let own = OWN.iter().find(|o| is(o.0));
    if let Some((name, path, true, Takes::Text)) = own {
        let value = value.to_string();
        return done(name, What::Effect { path, value });
    }
    let value = value.trim();
    let numbers = |n: usize| {
        let good = value
            .split(',')
            .filter(|s| float(s.trim()).is_some())
            .count();
        good == n && value.split(',').count() == n
    };
    let bytes = || -> Option<Vec<u8>> {
        let each = value.split(',').map(|s| s.trim().parse::<u8>().ok());
        each.collect()
    };
    if let Some(i) = VERTEX.iter().position(|n| is(n)) {
        let channel = match i {
            0 => match bytes().as_deref() {
                Some([r, g, b]) => Channel::Color([*r, *g, *b]),
                _ => return Err(bad("three whole numbers from 0 to 255, r,g,b")),
            },
            1 => match bytes().as_deref() {
                Some([a]) => Channel::Alpha(*a),
                _ => return Err(bad("a whole number from 0 to 255")),
            },
            _ => Channel::Eye(match value.eq_ignore_ascii_case("sides") {
                true => Eye::Sides,
                false => Eye::All(float(value).ok_or_else(|| bad("sides or a number"))?),
            }),
        };
        return done(VERTEX[i], What::Vertex(channel));
    }
    if is(ROTATION) {
        return match numbers(3) {
            true => done(ROTATION, What::Rotation(value.to_string())),
            false => Err(bad("three angles in degrees, x,y,z")),
        };
    }
    if let Some((name, path, effect, takes)) = own {
        let (good, want) = match takes {
            Takes::Numbers(1) => (numbers(1), "a number"),
            Takes::Numbers(4) => (numbers(4), "four numbers, r,g,b,a"),
            Takes::Numbers(n) => (numbers(*n), "three numbers, x,y,z"),
            Takes::Byte => (value.parse::<u8>().is_ok(), "a whole number from 0 to 255"),
            Takes::Text => (true, ""),
        };
        if !good {
            return Err(bad(want));
        }
        let value = value.to_string();
        let what = match effect {
            true => What::Effect { path, value },
            false => What::Object { path, value },
        };
        return done(name, what);
    }
    if is(SHADER_TYPE) {
        let same = |a: &str| {
            let plain = |s: &str| s.replace([' ', '_'], "").to_ascii_lowercase();
            plain(a) == plain(value)
        };
        let t = match value.parse::<usize>() {
            Ok(n) => (n < TYPES).then_some(n),
            Err(_) => SHADER_TYPES[..TYPES].iter().position(|n| same(n)),
        };
        return match t {
            Some(t) => done(SHADER_TYPE, What::ShaderType(t as u32)),
            None => {
                let mut e = bad("a number from 0 to 19 or a shader type's name");
                if !value.is_empty() && !value.starts_with(|c: char| c.is_ascii_digit()) {
                    e.word = value.to_string();
                    e.known = SHADER_TYPES[..TYPES]
                        .iter()
                        .map(|n| n.to_string())
                        .collect();
                }
                Err(e)
            }
        };
    }
    if let Some((field, bit, flag)) = flags().find(|(_, _, n)| is(&format!("{FLAG}{n}"))) {
        let on = match value.to_ascii_lowercase().as_str() {
            "on" => true,
            "off" => false,
            _ => return Err(bad("on or off")),
        };
        return done(&format!("{FLAG}{flag}"), What::Flag { field, bit, on });
    }
    if let Some(p) = PLAIN.iter().find(|p| is(p.name)) {
        let parts: Vec<&str> = value.split(',').map(str::trim).collect();
        if parts.len() != p.fields.len() {
            return Err(bad(match p.fields.len() {
                1 => "one value",
                2 => "two numbers, u,v",
                _ => "three numbers, r,g,b",
            }));
        }
        let mut out = vec![];
        for (f, s) in p.fields.iter().zip(parts) {
            out.push((*f, number(*f, s).map_err(bad)?));
        }
        return done(p.name, What::Fields(p.owner, out));
    }
    if let Some(trailer) = trailers().find(|n| is(&slug(n))) {
        let value = float(value).ok_or_else(|| bad("a number"))?;
        let what = What::Trailer {
            name: trailer,
            value,
        };
        return done(&slug(trailer), what);
    }
    Err(BadAssignment {
        text: format!("{name}: no such field"),
        word: name.to_string(),
        known: names(),
    })
}

fn slot_name(slot: u32) -> String {
    format!("slot{}", slot + 1)
}

fn float(s: &str) -> Option<f32> {
    s.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// `s` as the type field `f` has in the file, or what it takes instead.
fn number(f: Field, s: &str) -> Result<Value, &'static str> {
    let whole = || match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => s.parse::<u32>().ok(),
    };
    match f {
        Field::ClampMode => whole()
            .filter(|v| *v <= 3)
            .map(Value::U32)
            .ok_or("a whole number from 0 to 3"),
        Field::AlphaFlags => whole()
            .and_then(|v| u16::try_from(v).ok())
            .map(Value::U16)
            .ok_or("a whole number from 0 to 65535"),
        Field::AlphaThreshold => whole()
            .and_then(|v| u8::try_from(v).ok())
            .map(Value::U8)
            .ok_or("a whole number from 0 to 255"),
        _ => float(s).map(|v| Value::F32(v.to_bits())).ok_or("numbers"),
    }
}

/// Every name [`parse`] takes.
pub fn names() -> Vec<String> {
    let mut v: Vec<String> = (0..SLOTS).map(slot_name).collect();
    v.push(SHADER_TYPE.into());
    v.extend(PLAIN.iter().map(|p| p.name.to_string()));
    v.extend(trailers().map(slug));
    v.extend(OWN.iter().map(|o| o.0.to_string()));
    v.extend([ROTATION, NAME].map(String::from));
    v.extend(VERTEX.map(String::from));
    v.extend(flags().map(|(_, _, n)| format!("{FLAG}{n}")));
    v
}

fn shown(v: Value) -> String {
    match v {
        Value::U8(v) => v.to_string(),
        Value::U16(v) => v.to_string(),
        Value::U32(v) => v.to_string(),
        Value::F32(v) => f32::from_bits(v).to_string(),
    }
}

/// The fields of a shader, texture set, alpha, shape or node block, by the names [`parse`] takes; flags only when on. A
/// value [`parse`] refuses (not finite, a slot past 9) is shown as it is, and a rotation that is none isn't shown.
/// Empty for any other block, and without the fields a cut-off block lacks.
pub fn block_fields(h: &Header, b: &[u8], m: &NifModel, block: u32) -> Vec<(String, String)> {
    let mut v = vec![];
    if let Some(set) = m.texsets.get(&block) {
        v.extend(
            (0..)
                .zip(&set.raw.slots)
                .map(|(i, s)| (slot_name(i), lossy(s))),
        );
    }
    let read = |f: Field| locate(h, b, block as usize, f).ok().map(|r| r.1);
    let plain = |owner: Owner, v: &mut Vec<(String, String)>| {
        for p in PLAIN.iter().filter(|p| p.owner == owner) {
            let parts: Option<Vec<String>> = p.fields.iter().map(|f| read(*f).map(shown)).collect();
            v.extend(parts.map(|s| (p.name.to_string(), s.join(","))));
        }
    };
    if let Some(l) = m.lighting.get(&block) {
        let t = l.lighting.shader_type;
        let name = SHADER_TYPES.get(t as usize);
        v.push((
            SHADER_TYPE.into(),
            name.map_or_else(|| t.to_string(), |n| n.to_string()),
        ));
        plain(Owner::Shader, &mut v);
        for (i, n) in (0..).zip(LightingTrailer::names_of_type(t)) {
            v.extend(read(Field::Trailer(i)).map(|x| (slug(n), shown(x))));
        }
        let word = |f| {
            if f == Field::Slsf1 {
                l.lighting.slsf1
            } else {
                l.lighting.slsf2
            }
        };
        let on = flags().filter(|(f, bit, _)| word(*f) & (1 << bit) != 0);
        v.extend(on.map(|(_, _, n)| (format!("{FLAG}{n}"), "on".to_string())));
    }
    if m.alphas.contains_key(&block) {
        plain(Owner::Alpha, &mut v);
    }
    v.extend(table_fields(h, b, block));
    v
}

/// The part of [`block_fields`] that the layout table reads: effect shaders, shapes and nodes.
fn table_fields(h: &Header, b: &[u8], block: u32) -> Vec<(String, String)> {
    let kind = match (block as usize) < h.sizes.len() {
        true => h.kind(block as usize),
        false => return vec![],
    };
    let effect = kind == EFFECT.as_bytes();
    if !effect && !is_a(kind, "NiAVObject") {
        return vec![];
    }
    let Ok(nodes) = schema::read(h, b, block as usize, 9) else {
        return vec![];
    };
    let at = |path: &str| nodes.iter().find(|n| n.name == path);
    let text = |path: &str| at(path).and_then(|n| schema::text(&h.strings, n));
    let raw = |path: &str| match at(path).map(|n| &n.value) {
        Some(schema::Value::Named { raw, .. }) => *raw,
        _ => 0,
    };
    let mut v = vec![];
    let mut push = |name: &str, x: Option<String>| v.extend(x.map(|x| (name.to_string(), x)));
    if effect {
        push("uv_offset", text("UV Offset"));
        push("uv_scale", text("UV Scale"));
        push("texture_wrap", Some(raw(WRAP).to_string()));
    } else {
        push(NAME, text("Name"));
    }
    for (name, path, on_effect, _) in OWN {
        if on_effect == effect {
            push(name, text(path));
        }
        if name == "translation" && !effect {
            push(ROTATION, rotation(&nodes).map(|a| joined(&a)));
        }
    }
    if effect {
        for (field, bit, n) in flags() {
            if raw(flag_path(field)) >> bit & 1 == 1 {
                push(&format!("{FLAG}{n}"), Some("on".into()));
            }
        }
    }
    v
}

const WRAP: &str = "Texture Clamp Mode";

fn flag_path(field: Field) -> &'static str {
    match field {
        Field::Slsf1 => "Shader Flags 1",
        _ => "Shader Flags 2",
    }
}

fn joined(v: &[f32]) -> String {
    let v: Vec<String> = v.iter().map(f32::to_string).collect();
    v.join(",")
}

/// The angles of a shape's or node's rotation.
fn rotation(nodes: &[schema::Node]) -> Option<[f32; 3]> {
    let n = nodes.iter().find(|n| n.name == "Rotation")?;
    let schema::Value::Struct(v) = &n.value else {
        return None;
    };
    let mut m = [0.0; 9];
    for (m, n) in m.iter_mut().zip(v) {
        let schema::Value::Float(f) = n.value else {
            return None;
        };
        *m = f;
    }
    euler::angles(m)
}

/// The fields of a shape's shader, texture set and alpha and its transform, in that order; of a node its transform.
/// Without the name, which the caller has.
pub fn object_fields(h: &Header, b: &[u8], m: &NifModel, object: u32) -> Vec<(String, String)> {
    let s = m.shape(object);
    // A broken file can have a ref to a block of another type.
    let lighting = s
        .and_then(|s| s.shader)
        .filter(|b| m.lighting.contains_key(b));
    let set = lighting
        .and_then(|l| m.lighting[&l].texture_set)
        .filter(|b| m.texsets.contains_key(b));
    let alpha = s.and_then(|s| s.alpha).filter(|b| m.alphas.contains_key(b));
    let shader = lighting.or_else(|| effect_of(h, m, object));
    let blocks = [shader, set, alpha, Some(object)].into_iter().flatten();
    let mut v: Vec<_> = blocks.flat_map(|x| block_fields(h, b, m, x)).collect();
    v.retain(|f| f.0 != NAME);
    v
}

/// The effect shader of a shape.
fn effect_of(h: &Header, m: &NifModel, shape: u32) -> Option<u32> {
    let shader = m.shape(shape)?.shader?;
    let i = shader as usize;
    (i < h.sizes.len() && h.kind(i) == EFFECT.as_bytes()).then_some(shader)
}

/// What gives a shape or node a value.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The editor's operations.
    Ops(Vec<Op>),
    /// Values of one block for [`schema::set`], by their paths.
    Values(u32, Vec<(&'static str, String)>),
}

/// How `object`, a shape or node, gets the value; nothing in it when it has it already.
pub fn step(
    h: &Header,
    b: &[u8],
    m: &NifModel,
    object: u32,
    a: &Assignment,
) -> Result<Step, Lacks> {
    let lacks = || Lacks::Field(a.name.clone());
    let is_object =
        (object as usize) < h.sizes.len() && is_a(h.kind(object as usize), "NiAVObject");
    let one = |block, path, value: &String| Ok(Step::Values(block, vec![(path, value.clone())]));
    match &a.what {
        What::Object { path, value } if is_object => return one(object, path, value),
        What::Rotation(value) if is_object => {
            // The nine numbers stay when the angles are the ones that are shown. A block that can't be read fails later.
            let nodes = schema::read(h, b, object as usize, 9).unwrap_or_default();
            if rotation(&nodes).is_some_and(|a| joined(&a) == *value) {
                return Ok(Step::Values(object, vec![]));
            }
            let mut angles = value.split(',').map(|s| float(s.trim()));
            let angles = [(); 3].map(|()| angles.next().flatten().unwrap_or(0.0));
            return one(object, "Rotation", &joined(&euler::matrix(angles)));
        }
        What::Object { .. } | What::Rotation(_) | What::Name(_) | What::Vertex(_) => {
            return Err(lacks())
        }
        _ => {}
    }
    let Some(shape) = m.shape(object) else {
        return Err(lacks());
    };
    let Some(effect) = effect_of(h, m, object) else {
        return match (&a.what, shape.shader) {
            (What::Effect { .. }, Some(_)) => Err(lacks()),
            (What::Effect { .. }, None) => Err(Lacks::Shader),
            _ => ops(h, b, m, object, a).map(Step::Ops),
        };
    };
    match &a.what {
        What::Effect { path, value } => one(effect, path, value),
        What::Fields(Owner::Alpha, _) => ops(h, b, m, object, a).map(Step::Ops),
        What::Fields(Owner::Shader, fields) => {
            let on_effect = |f: &Field| {
                Some(match f {
                    Field::UvOffset(0) => "UV Offset.u",
                    Field::UvOffset(_) => "UV Offset.v",
                    Field::UvScale(0) => "UV Scale.u",
                    Field::UvScale(_) => "UV Scale.v",
                    Field::ClampMode => WRAP,
                    _ => return None,
                })
            };
            let values = fields.iter().map(|(f, v)| Some((on_effect(f)?, shown(*v))));
            let values: Option<Vec<_>> = values.collect();
            values.map(|v| Step::Values(effect, v)).ok_or_else(lacks)
        }
        What::Flag { field, bit, on } => {
            let e = decode_effect(h, b, effect as usize).map_err(|_| lacks())?;
            let word = match field {
                Field::Slsf1 => e.slsf1,
                _ => e.slsf2,
            };
            let new = word & !(1 << bit) | u32::from(*on) << bit;
            one(effect, flag_path(*field), &new.to_string())
        }
        _ => Err(lacks()),
    }
}

/// The operations that give `shape` a value of its lighting shader or alpha; none when it has it already.
pub fn ops(
    h: &Header,
    b: &[u8],
    m: &NifModel,
    shape: u32,
    a: &Assignment,
) -> Result<Vec<Op>, Lacks> {
    let anchor = |r: Role| anchor_role(m, Some(shape), r);
    let lacks = || Lacks::Field(a.name.clone());
    // One field; nothing when it holds the value.
    let field = |r: Role, f: Field, value: Value| -> Result<Option<Op>, Lacks> {
        let at = anchor(r.clone()).ok_or(match r {
            Role::Alpha => Lacks::Alpha,
            _ => Lacks::Shader,
        })?;
        let (_, base) = locate(h, b, at.block as usize, f).map_err(|_| lacks())?;
        Ok((base != value).then_some(Op::SetField {
            at,
            field: f,
            value,
            base,
        }))
    };
    if let What::Fields(owner, fields) = &a.what {
        let role = match owner {
            Owner::Shader => Role::Shader,
            Owner::Alpha => Role::Alpha,
        };
        let mut v = vec![];
        for (f, value) in fields {
            v.extend(field(role.clone(), *f, *value)?);
        }
        return Ok(v);
    }
    if let What::Effect { .. }
    | What::Object { .. }
    | What::Rotation(_)
    | What::Name(_)
    | What::Vertex(_) = a.what
    {
        return Err(lacks());
    }
    let at = anchor(Role::Shader).ok_or(Lacks::Shader)?;
    let l = &m.lighting[&at.block];
    let bits = |field: Field, mask: u32, value: u32| Op::SetBits {
        at: at.clone(),
        field,
        mask,
        value,
        base: match field {
            Field::Slsf1 => l.lighting.slsf1,
            _ => l.lighting.slsf2,
        },
    };
    Ok(match &a.what {
        What::Fields(..)
        | What::Effect { .. }
        | What::Object { .. }
        | What::Rotation(_)
        | What::Name(_)
        | What::Vertex(_) => unreachable!("handled above"),
        What::Flag { field, bit, on } => {
            let mask = 1 << bit;
            let word = match field {
                Field::Slsf1 => l.lighting.slsf1,
                _ => l.lighting.slsf2,
            };
            match (word & mask != 0) == *on {
                true => vec![],
                false => vec![bits(*field, mask, if *on { mask } else { 0 })],
            }
        }
        What::Trailer { name, value } => {
            let own = LightingTrailer::names_of_type(l.lighting.shader_type);
            let n = own.iter().position(|n| n == name).ok_or_else(lacks)?;
            let value = Value::F32(value.to_bits());
            field(Role::Shader, Field::Trailer(n as u8), value)?
                .into_iter()
                .collect()
        }
        What::ShaderType(t) => {
            let set = field(Role::Shader, Field::ShaderType, Value::U32(*t))?;
            let Some(set) = set else {
                return Ok(vec![]);
            };
            // Notes CS and DJ: the flags the new type needs change with it, as in the editor.
            let one = type_flag_errors(*t, l.lighting.slsf1);
            let (mask, value) = one.iter().fold((0, 0), |x, f| (x.0 | f.0, x.1 | f.1));
            let mut v = vec![set];
            v.extend((mask != 0).then(|| bits(Field::Slsf1, mask, value)));
            v.extend(
                type_slsf2_fix(*t, l.lighting.slsf2).map(|(m, x, _)| bits(Field::Slsf2, m, x)),
            );
            v
        }
        What::Slot { slot, path } => {
            let set = l.texture_set.and_then(|t| m.texsets.get(&t));
            let now = set.and_then(|t| t.raw.slots.get(*slot as usize));
            let base = lossy(now.ok_or_else(lacks)?);
            match base == *path {
                true => vec![],
                false => vec![Op::SetTexturePath {
                    at: anchor(Role::Shape).ok_or(Lacks::Shader)?,
                    slot: *slot,
                    path: path.clone(),
                    base,
                }],
            }
        }
    })
}
