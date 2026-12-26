//! Key data blocks (NiFloatData, NiPosData, NiBoolData, NiTransformData): KeyGroup decode and byte-exact encode
//! (nif.xml 1991-2012), and the interpolator of a node.
use crate::ctrl::{body, exact, geo};
use crate::cursor::Cursor;
use crate::{header::Header, NifError};

/// Named KeyType values. `KeyGroup::key_type` stays a raw u32 so any stored value round-trips (F9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum KeyType {
    Linear = 1,
    Quadratic = 2,
    Tbc = 3,
    Xyz = 4,
    Const = 5,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Key<T> {
    pub time: f32,
    pub value: T,
    /// Some only for QUADRATIC (2).
    pub forward: Option<T>,
    pub backward: Option<T>,
    /// [t, b, c], Some only for TBC (3).
    pub tbc: Option<[f32; 3]>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Rotation {
    None,
    /// `w x y z`.
    Quat(KeyGroup<[f32; 4]>),
    /// Radians about x, y and z, each with times of its own.
    Xyz([KeyGroup<f32>; 3]),
}

/// NiTransformData: how a node turns, moves and grows.
#[derive(Debug, Clone, PartialEq)]
pub struct TransformKeys {
    pub rotation: Rotation,
    pub translation: KeyGroup<[f32; 3]>,
    pub scale: KeyGroup<f32>,
}

/// NiTransformInterpolator. A channel without keys holds the value here; [`f32::MIN`] leaves it alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformInterp {
    pub translation: [f32; 3],
    /// `w x y z`.
    pub rotation: [f32; 4],
    pub scale: f32,
    /// The NiTransformData, or -1.
    pub data: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeyGroup<T> {
    /// None exactly when there are 0 keys (no Interpolation field in the file).
    pub key_type: Option<u32>,
    pub keys: Vec<Key<T>>,
}

impl<T> Default for KeyGroup<T> {
    fn default() -> Self {
        KeyGroup {
            key_type: None,
            keys: vec![],
        }
    }
}

#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(into = "wire::KeyDataWire", from = "wire::KeyDataWire")
)]
#[derive(Debug, Clone, PartialEq)]
pub enum KeyData {
    Float(KeyGroup<f32>),
    Pos(KeyGroup<[f32; 3]>),
    Bool(KeyGroup<u8>),
}

/// An f32 field of an op in edit documents as its u32 bit pattern, like the key floats (F19, B-P41).
#[cfg(feature = "serde")]
pub(crate) mod f32_bits {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &f32, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u32(v.to_bits())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
        u32::deserialize(d).map(f32::from_bits)
    }
}

#[cfg(feature = "serde")]
mod wire {
    //! KeyData in edit documents: every f32 as its u32 bit pattern (F19).
    use super::{Key, KeyData, KeyGroup};
    use serde::{Deserialize, Serialize};

    trait Bits {
        type B;
        fn bits(&self) -> Self::B;
        fn unbits(b: Self::B) -> Self;
    }
    impl Bits for f32 {
        type B = u32;
        fn bits(&self) -> u32 {
            self.to_bits()
        }
        fn unbits(b: u32) -> f32 {
            f32::from_bits(b)
        }
    }
    impl Bits for [f32; 3] {
        type B = [u32; 3];
        fn bits(&self) -> [u32; 3] {
            self.map(f32::to_bits)
        }
        fn unbits(b: [u32; 3]) -> [f32; 3] {
            b.map(f32::from_bits)
        }
    }
    impl Bits for u8 {
        type B = u8;
        fn bits(&self) -> u8 {
            *self
        }
        fn unbits(b: u8) -> u8 {
            b
        }
    }

    #[derive(Serialize, Deserialize)]
    pub(super) struct KeyWire<B> {
        time: u32,
        value: B,
        forward: Option<B>,
        backward: Option<B>,
        tbc: Option<[u32; 3]>,
    }

    #[derive(Serialize, Deserialize)]
    pub(super) struct GroupWire<B> {
        key_type: Option<u32>,
        keys: Vec<KeyWire<B>>,
    }

    #[derive(Serialize, Deserialize)]
    pub(super) enum KeyDataWire {
        Float(GroupWire<u32>),
        Pos(GroupWire<[u32; 3]>),
        Bool(GroupWire<u8>),
    }

    fn out<T: Bits>(g: KeyGroup<T>) -> GroupWire<T::B> {
        let keys = g.keys.iter().map(|k| KeyWire {
            time: k.time.to_bits(),
            value: k.value.bits(),
            forward: k.forward.as_ref().map(T::bits),
            backward: k.backward.as_ref().map(T::bits),
            tbc: k.tbc.map(|t| t.bits()),
        });
        GroupWire {
            key_type: g.key_type,
            keys: keys.collect(),
        }
    }

    fn back<T: Bits>(g: GroupWire<T::B>) -> KeyGroup<T> {
        let keys = g.keys.into_iter().map(|k| Key {
            time: f32::from_bits(k.time),
            value: T::unbits(k.value),
            forward: k.forward.map(T::unbits),
            backward: k.backward.map(T::unbits),
            tbc: k.tbc.map(<[f32; 3]>::unbits),
        });
        KeyGroup {
            key_type: g.key_type,
            keys: keys.collect(),
        }
    }

    impl From<KeyData> for KeyDataWire {
        fn from(d: KeyData) -> Self {
            match d {
                KeyData::Float(g) => KeyDataWire::Float(out(g)),
                KeyData::Pos(g) => KeyDataWire::Pos(out(g)),
                KeyData::Bool(g) => KeyDataWire::Bool(out(g)),
            }
        }
    }

    impl From<KeyDataWire> for KeyData {
        fn from(d: KeyDataWire) -> Self {
            match d {
                KeyDataWire::Float(g) => KeyData::Float(back(g)),
                KeyDataWire::Pos(g) => KeyData::Pos(back(g)),
                KeyDataWire::Bool(g) => KeyData::Bool(back(g)),
            }
        }
    }
}

/// A key value type: its size, and exact (bit-preserving) read and write.
trait Val: Copy + Default {
    const SIZE: usize;
    /// Whether QUADRATIC keys have tangents.
    const TANGENTS: bool = true;
    fn read(c: &mut Cursor) -> Result<Self, NifError>;
    fn write(&self, out: &mut Vec<u8>);
}

impl Val for f32 {
    const SIZE: usize = 4;
    fn read(c: &mut Cursor) -> Result<Self, NifError> {
        c.f32()
    }
    fn write(&self, out: &mut Vec<u8>) {
        out.extend(self.to_le_bytes());
    }
}

impl Val for [f32; 3] {
    const SIZE: usize = 12;
    fn read(c: &mut Cursor) -> Result<Self, NifError> {
        c.f32s()
    }
    fn write(&self, out: &mut Vec<u8>) {
        self.iter().for_each(|v| v.write(out));
    }
}

/// A quaternion, `w x y z`.
impl Val for [f32; 4] {
    const SIZE: usize = 16;
    const TANGENTS: bool = false;
    fn read(c: &mut Cursor) -> Result<Self, NifError> {
        c.f32s()
    }
    fn write(&self, out: &mut Vec<u8>) {
        self.iter().for_each(|v| v.write(out));
    }
}

impl Val for u8 {
    const SIZE: usize = 1;
    fn read(c: &mut Cursor) -> Result<Self, NifError> {
        c.u8()
    }
    fn write(&self, out: &mut Vec<u8>) {
        out.push(*self);
    }
}

const QUAD: u32 = KeyType::Quadratic as u32;
const TBC: u32 = KeyType::Tbc as u32;
const XYZ: u32 = KeyType::Xyz as u32;

fn past(block: usize) -> NifError {
    geo(block, "key count runs past the block")
}

fn group<T: Val>(h: &Header, block: usize, d: &[u8]) -> Result<KeyGroup<T>, NifError> {
    let mut c = Cursor::new(d, 0);
    let g = group_at(block, &mut c)?;
    exact(h, block, c.pos(), d.len())?;
    Ok(g)
}

fn group_at<T: Val>(block: usize, c: &mut Cursor) -> Result<KeyGroup<T>, NifError> {
    let n = c.u32().map_err(|_| past(block))? as usize;
    if n == 0 {
        return Ok(KeyGroup::default());
    }
    let t = c.u32().map_err(|_| past(block))?;
    keys_at(block, c, n, t)
}

fn keys_at<T: Val>(
    block: usize,
    c: &mut Cursor,
    n: usize,
    t: u32,
) -> Result<KeyGroup<T>, NifError> {
    let quad = t == QUAD && T::TANGENTS;
    let size = 4
        + T::SIZE
        + match t {
            _ if quad => 2 * T::SIZE,
            TBC => 12,
            _ => 0,
        };
    if n > c.remaining() / size {
        return Err(past(block));
    }
    let mut keys = Vec::with_capacity(n);
    for _ in 0..n {
        let time = c.f32()?;
        let value = T::read(c)?;
        let (forward, backward) = match quad {
            true => (Some(T::read(c)?), Some(T::read(c)?)),
            false => (None, None),
        };
        let tbc = if t == TBC { Some(c.f32s()?) } else { None };
        keys.push(Key {
            time,
            value,
            forward,
            backward,
            tbc,
        });
    }
    Ok(KeyGroup {
        key_type: Some(t),
        keys,
    })
}

/// NiFloatData, NiPosData or NiBoolData; any other class is an Err (F8). Consumes exactly the block size.
pub fn read_data(h: &Header, b: &[u8], block: usize) -> Result<KeyData, NifError> {
    let d = body(h, b, block)?;
    match h.kind(block) {
        b"NiFloatData" => group(h, block, d).map(KeyData::Float),
        b"NiPosData" => group(h, block, d).map(KeyData::Pos),
        b"NiBoolData" => group(h, block, d).map(KeyData::Bool),
        _ => Err(geo(block, "not a key data block")),
    }
}

fn encode_group<T: Val>(g: &KeyGroup<T>, out: &mut Vec<u8>) {
    out.extend((g.keys.len() as u32).to_le_bytes());
    if g.keys.is_empty() {
        return;
    }
    let t = g.key_type.unwrap_or(KeyType::Linear as u32);
    out.extend(t.to_le_bytes());
    encode_keys(g, t, out);
}

fn encode_keys<T: Val>(g: &KeyGroup<T>, t: u32, out: &mut Vec<u8>) {
    for k in &g.keys {
        k.time.write(out);
        k.value.write(out);
        if t == QUAD && T::TANGENTS {
            k.forward.unwrap_or_default().write(out);
            k.backward.unwrap_or_default().write(out);
        }
        if t == TBC {
            k.tbc.unwrap_or_default().write(out);
        }
    }
}

/// The block body. Count = keys.len(); Interpolation is written only when count > 0, as
/// `key_type.unwrap_or(KeyType::Linear as u32)`; per key the fields the type calls for. A missing `forward`,
/// `backward` or `tbc` on a type that needs it is written as zeros (callers never build that).
pub fn encode_data(d: &KeyData) -> Vec<u8> {
    let mut out = vec![];
    match d {
        KeyData::Float(g) => encode_group(g, &mut out),
        KeyData::Pos(g) => encode_group(g, &mut out),
        KeyData::Bool(g) => encode_group(g, &mut out),
    }
    out
}

/// A NiTransformData.
pub fn read_transform(h: &Header, b: &[u8], block: usize) -> Result<TransformKeys, NifError> {
    let d = body(h, b, block)?;
    if h.kind(block) != b"NiTransformData" {
        return Err(geo(block, "not a transform data block"));
    }
    let mut c = Cursor::new(d, 0);
    let n = c.u32().map_err(|_| past(block))? as usize;
    let rotation = if n == 0 {
        Rotation::None
    } else {
        match c.u32().map_err(|_| past(block))? {
            // The count says nothing here; it is 1.
            XYZ => {
                let mut axis = || group_at(block, &mut c);
                Rotation::Xyz([axis()?, axis()?, axis()?])
            }
            t => Rotation::Quat(keys_at(block, &mut c, n, t)?),
        }
    };
    let k = TransformKeys {
        rotation,
        translation: group_at(block, &mut c)?,
        scale: group_at(block, &mut c)?,
    };
    exact(h, block, c.pos(), d.len())?;
    Ok(k)
}

/// The block body of [`read_transform`].
pub fn encode_transform(k: &TransformKeys) -> Vec<u8> {
    let mut out = vec![];
    match &k.rotation {
        Rotation::None => out.extend(0u32.to_le_bytes()),
        Rotation::Quat(g) => encode_group(g, &mut out),
        Rotation::Xyz(axes) => {
            out.extend(1u32.to_le_bytes());
            out.extend(XYZ.to_le_bytes());
            axes.iter().for_each(|g| encode_group(g, &mut out));
        }
    }
    encode_group(&k.translation, &mut out);
    encode_group(&k.scale, &mut out);
    out
}

/// A NiTransformInterpolator.
pub fn read_transform_interp(
    h: &Header,
    b: &[u8],
    block: usize,
) -> Result<TransformInterp, NifError> {
    let d = body(h, b, block)?;
    if h.kind(block) != b"NiTransformInterpolator" {
        return Err(geo(block, "not a transform interpolator"));
    }
    exact(h, block, 36, d.len())?;
    let mut c = Cursor::new(d, 0);
    Ok(TransformInterp {
        translation: c.f32s()?,
        rotation: c.f32s()?,
        scale: c.f32()?,
        data: c.i32()?,
    })
}

/// The block body of [`read_transform_interp`].
pub fn encode_transform_interp(i: &TransformInterp) -> Vec<u8> {
    let mut out = vec![];
    i.translation.write(&mut out);
    i.rotation.write(&mut out);
    i.scale.write(&mut out);
    out.extend(i.data.to_le_bytes());
    out
}
