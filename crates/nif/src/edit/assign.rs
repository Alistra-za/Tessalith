//! Names and values for scripted edits: `name=value` in, a [`Step`] out (Notes KB, KD). The names [`object_fields`]
//! prints are the names [`parse`] takes.
use super::validate::{type_flag_errors, type_slsf2_fix, validate_ops, LSCC, LSCF, TESTREF};
use super::vertex::{Channel, Eye};
use super::{anchor_role, euler, keys_of_in, Anchor, Op, Owner, Role};
use crate::fields::{locate, Field, Value};
use crate::header::Header;
use crate::keys::{Key, KeyData, KeyGroup};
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
    /// The keys of the controller that drives a value; none takes it out.
    Animate {
        of: Animated,
        keys: Option<KeyData>,
    },
}

/// A value a controller can drive, by the name after `animate.`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Animated {
    pub name: &'static str,
    class: &'static str,
    var: Option<u32>,
}

impl Animated {
    pub fn owner(self) -> Owner {
        match self.class {
            TESTREF => Owner::Alpha,
            _ => Owner::Shader,
        }
    }
}

const fn animated(name: &'static str, class: &'static str, var: Option<u32>) -> Animated {
    Animated { name, class, var }
}

/// What the editor offers (its float and colour variables, and the alpha test's threshold).
const ANIMATE: [Animated; 13] = [
    animated("refraction_strength", LSCF, Some(0)),
    animated("env_map_scale", LSCF, Some(8)),
    animated("glossiness", LSCF, Some(9)),
    animated("specular_strength", LSCF, Some(10)),
    animated("emissive_multiple", LSCF, Some(11)),
    animated("shader_alpha", LSCF, Some(12)),
    animated("uv_offset.u", LSCF, Some(20)),
    animated("uv_scale.u", LSCF, Some(21)),
    animated("uv_offset.v", LSCF, Some(22)),
    animated("uv_scale.v", LSCF, Some(23)),
    animated("specular_color", LSCC, Some(0)),
    animated("emissive_color", LSCC, Some(1)),
    animated("alpha.threshold", TESTREF, None),
];
const ANIMATE_PREFIX: &str = "animate.";
/// Active, loops, and takes its time from the game's clock: what the editor gives a new controller.
const CTRL_FLAGS: u16 = 0x48;
const CTRL_ACTIVE: u32 = 0x08;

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
    /// A clip drives the value, and it has the keys.
    Managed(String),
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
    if let Some(of) = ANIMATE
        .iter()
        .find(|a| is(&format!("{ANIMATE_PREFIX}{}", a.name)))
    {
        let name = format!("{ANIMATE_PREFIX}{}", of.name);
        let keys = match value.eq_ignore_ascii_case("none") {
            true => None,
            false => Some(keys(*of, value).map_err(|e| refused(format!("{name}={value}: {e}")))?),
        };
        return done(&name, What::Animate { of: *of, keys });
    }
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
        // Every value that animates has a plain name too: beside it, none would be the one closest name.
        known: names()
            .into_iter()
            .filter(|n| n.starts_with(ANIMATE_PREFIX) == name.starts_with(ANIMATE_PREFIX))
            .collect(),
    })
}

/// `seconds:number,…` as linear keys, a colour's number as `r/g/b`; refused as the editor refuses them.
fn keys(of: Animated, value: &str) -> Result<KeyData, String> {
    let colour = of.class == LSCC;
    let form = match colour {
        true => "it takes seconds:r/g/b,… or none",
        false => "it takes seconds:number,… or none",
    };
    let number = |s: &str| s.trim().parse::<f32>().map_err(|_| form.to_string());
    fn linear<T>(time: f32, value: T) -> Key<T> {
        Key {
            time,
            value,
            forward: None,
            backward: None,
            tbc: None,
        }
    }
    let (mut floats, mut colours) = (vec![], vec![]);
    for key in value.split(',') {
        let (time, v) = key.split_once(':').ok_or(form)?;
        let time = number(time)?;
        match colour {
            false => floats.push(linear(time, number(v)?)),
            true => {
                let v = v.split('/').map(number).collect::<Result<Vec<_>, _>>()?;
                let v: [f32; 3] = v.try_into().map_err(|_| form)?;
                colours.push(linear(time, v));
            }
        }
    }
    let keys = match colour {
        false => KeyData::Float(KeyGroup {
            key_type: Some(1),
            keys: floats,
        }),
        true => KeyData::Pos(KeyGroup {
            key_type: Some(1),
            keys: colours,
        }),
    };
    // Only the anchor's block goes into the answer, and nobody reads it.
    let at = Anchor {
        block: 0,
        kind: String::new(),
        shape: None,
        role: Role::Shader,
    };
    let add = Op::AddController {
        at,
        class: of.class.into(),
        var: of.var,
        keys: keys.clone(),
        flags: CTRL_FLAGS,
        freq: 1.0,
        start: 0.0,
        stop: 0.0,
    };
    match validate_ops(&[add]).into_iter().next() {
        Some(w) => Err(w.text),
        None => Ok(keys),
    }
}

/// Each key's time and numbers.
fn points(k: &KeyData) -> Vec<(f32, Vec<f32>)> {
    match k {
        KeyData::Float(g) => g.keys.iter().map(|k| (k.time, vec![k.value])).collect(),
        KeyData::Pos(g) => g.keys.iter().map(|k| (k.time, k.value.to_vec())).collect(),
        KeyData::Bool(_) => vec![],
    }
}

/// Times and values alone: what a line says, whatever tangents the curve has.
fn same_points(a: &KeyData, b: &KeyData) -> bool {
    let bits = |k| -> Vec<(u32, Vec<u32>)> {
        let all = points(k).into_iter();
        all.map(|(t, v)| (t.to_bits(), v.iter().map(|v| v.to_bits()).collect()))
            .collect()
    };
    bits(a) == bits(b)
}

/// The controllers on the property that drive what `of` names, in chain order.
fn drivers(m: &NifModel, property: u32, of: Animated) -> Vec<u32> {
    let prop = match of.owner() {
        Owner::Shader => m.lighting.get(&property).map(|l| &l.prop),
        Owner::Alpha => m.alphas.get(&property).map(|a| &a.prop),
    };
    let chain = prop.map(|p| p.ctrls.as_slice()).unwrap_or_default();
    let drives = |c: &&u32| {
        let c = m.ctrls.get(*c);
        c.is_some_and(|c| &*c.class == of.class && c.var == of.var)
    };
    chain.iter().filter(drives).copied().collect()
}

fn active(m: &NifModel, ctrl: u32) -> bool {
    let c = m.ctrls.get(&ctrl);
    c.is_some_and(|c| u32::from(c.flags) & CTRL_ACTIVE != 0)
}

/// What the controller that gets the keys keeps, and why the line isn't what plays.
pub fn animation_notes(
    h: &Header,
    b: &[u8],
    m: &NifModel,
    shape: u32,
    a: &Assignment,
) -> Vec<String> {
    let What::Animate {
        of,
        keys: Some(keys),
    } = &a.what
    else {
        return vec![];
    };
    let role = match of.owner() {
        Owner::Shader => Role::Shader,
        Owner::Alpha => Role::Alpha,
    };
    let property = anchor_role(m, Some(shape), role);
    let last = property.and_then(|p| drivers(m, p.block, *of).last().copied());
    let Some(c) = last
        .filter(|&c| !m.managed(c))
        .and_then(|c| m.ctrls.get(&c))
    else {
        return vec![];
    };
    let mut v = vec![];
    if c.frequency != 1.0 {
        v.push(format!(
            "the controller keeps its frequency of {}, so the seconds of the keys aren't the game's",
            c.frequency
        ));
    }
    match (c.flags >> 1) & 3 {
        0 => {}
        1 => v.push("the controller keeps its cycle, which runs there and back".into()),
        _ => v.push("the controller keeps its cycle, which plays once".into()),
    }
    let times = points(keys);
    let same = keys_of_in(h, b, m, c.block, None).is_ok_and(|now| same_points(&now, keys));
    let cut =
        times.first().is_some_and(|k| k.0 < c.start) || times.last().is_some_and(|k| k.0 > c.stop);
    if !active(m, c.block) {
        v.push("the controller was switched off and is on now".into());
    } else if same && cut {
        v.push(format!(
            "keys are cut off: the controller runs from {} to {} seconds",
            c.start, c.stop
        ));
    }
    v
}

/// The `animate.` lines of a shape: of each value the controller that plays, the last one, when its keys can be given
/// back. A clip's controller and one that is switched off are left out: what they have doesn't play.
fn animations(h: &Header, b: &[u8], m: &NifModel, shape: u32) -> Vec<(String, String)> {
    let line = |of: &Animated| {
        let role = match of.owner() {
            Owner::Shader => Role::Shader,
            Owner::Alpha => Role::Alpha,
        };
        let property = anchor_role(m, Some(shape), role)?.block;
        let ctrl = *drivers(m, property, *of).last()?;
        // A line says that the value plays.
        let plays = !m.managed(ctrl) && active(m, ctrl);
        let keys = keys_of_in(h, b, m, ctrl, None).ok().filter(|_| plays)?;
        let value: Vec<String> = points(&keys)
            .iter()
            .map(|(t, v)| {
                let v: Vec<String> = v.iter().map(f32::to_string).collect();
                format!("{t}:{}", v.join("/"))
            })
            .collect();
        let name = format!("{ANIMATE_PREFIX}{}", of.name);
        let value = value.join(",");
        parse(&format!("{name}={value}")).ok()?;
        Some((name, value))
    };
    ANIMATE.iter().filter_map(line).collect()
}

/// The operations that give `shape` the controller `of` names with these keys, or take it out.
fn animate(
    h: &Header,
    b: &[u8],
    m: &NifModel,
    shape: u32,
    of: Animated,
    keys: Option<&KeyData>,
) -> Result<Vec<Op>, Lacks> {
    let (role, lacks) = match of.owner() {
        Owner::Shader => (Role::Shader, Lacks::Shader),
        Owner::Alpha => (Role::Alpha, Lacks::Alpha),
    };
    let property = anchor_role(m, Some(shape), role).ok_or(lacks)?;
    let have = drivers(m, property.block, of);
    let ctrl = |nth: usize| {
        let role = Role::Ctrl {
            owner: of.owner(),
            class: of.class.into(),
            var: of.var,
            nth: nth as u32,
        };
        anchor_role(m, Some(shape), role)
            .ok_or(Lacks::Field(format!("{ANIMATE_PREFIX}{}", of.name)))
    };
    let Some(keys) = keys else {
        // From the last one, so that the places of the others stay.
        let all = (0..have.len()).rev();
        return all
            .map(|n| Ok(Op::RemoveController { at: ctrl(n)? }))
            .collect();
    };
    let times = points(keys);
    let (start, stop) = (
        times.first().map_or(0.0, |k| k.0),
        times.last().map_or(0.0, |k| k.0),
    );
    let Some(&last) = have.last() else {
        return Ok(vec![Op::AddController {
            at: property,
            class: of.class.into(),
            var: of.var,
            keys: keys.clone(),
            flags: CTRL_FLAGS,
            freq: 1.0,
            start,
            stop,
        }]);
    };
    // Keys that can't be read leave an empty base, and the editor says why it can't edit them.
    let empty = |k: &KeyData| match k {
        KeyData::Pos(_) => KeyData::Pos(KeyGroup {
            key_type: None,
            keys: vec![],
        }),
        _ => KeyData::Float(KeyGroup {
            key_type: None,
            keys: vec![],
        }),
    };
    let base = keys_of_in(h, b, m, last, None).unwrap_or_else(|_| empty(keys));
    let same = same_points(&base, keys);
    // One that is off gets its times and is switched on, also when it has the keys.
    if same && active(m, last) {
        return Ok(vec![]);
    }
    if m.managed(last) {
        return Err(Lacks::Managed(format!("{ANIMATE_PREFIX}{}", of.name)));
    }
    let at = ctrl(have.len() - 1)?;
    let mut ops = vec![];
    // Keys that are there keep their tangents.
    if !same {
        ops.push(Op::SetKeys {
            at: at.clone(),
            clip: None,
            clip_name: None,
            keys: keys.clone(),
            base,
        });
    }
    // The controller's own times cut the keys off.
    for (field, time) in [(Field::StartTime, start), (Field::StopTime, stop)] {
        let value = Value::F32(time.to_bits());
        let (_, base) = locate(h, b, last as usize, field)
            .map_err(|_| Lacks::Field(format!("{ANIMATE_PREFIX}{}", of.name)))?;
        if base != value {
            ops.push(Op::SetField {
                at: at.clone(),
                field,
                value,
                base,
            });
        }
    }
    let flags = m.ctrls.get(&last).map_or(0, |c| u32::from(c.flags));
    if flags & CTRL_ACTIVE == 0 {
        ops.push(Op::SetBits {
            at,
            field: Field::CtrlFlags,
            mask: CTRL_ACTIVE,
            value: CTRL_ACTIVE,
            base: flags,
        });
    }
    Ok(ops)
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
    v.extend(
        ANIMATE
            .iter()
            .map(|a| format!("{ANIMATE_PREFIX}{}", a.name)),
    );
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
    v.extend(animations(h, b, m, object));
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
        What::Animate { of, .. } => match of.owner() {
            Owner::Alpha => ops(h, b, m, object, a).map(Step::Ops),
            // The editor animates lighting shaders only.
            Owner::Shader => Err(Lacks::Field("lighting shader".into())),
        },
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
    if let What::Animate { of, keys } = &a.what {
        return animate(h, b, m, shape, *of, keys.as_ref());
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
        | What::Animate { .. }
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
