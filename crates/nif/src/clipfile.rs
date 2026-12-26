//! The clips of a NIF as text and back (Note KV): seconds, NIF units, and rotations in the form the file has. A number
//! comes back bit for bit. [`crate::edit::clips`] brings changes into a file.
use crate::ctrl::{read_manager, Sequence};
use crate::header::Header;
use crate::keys::{read_transform, read_transform_interp, KeyGroup, KeyType, Rotation as Turn};
use crate::keys::{Key as FileKey, TransformInterp, TransformKeys};
use crate::model::NifModel;
use std::collections::HashMap;
use std::sync::Arc;

pub const FORMAT: &str = "tessalith-clips-1";

/// Compared by its bits, as all numbers here.
#[derive(Debug, Clone, Copy, Default)]
pub struct Num(pub f32);
/// Radians; the text has degrees.
#[derive(Debug, Clone, Copy, Default)]
pub struct Deg(pub f32);

impl PartialEq for Num {
    fn eq(&self, o: &Num) -> bool {
        self.0.to_bits() == o.0.to_bits()
    }
}
impl PartialEq for Deg {
    fn eq(&self, o: &Deg) -> bool {
        self.0.to_bits() == o.0.to_bits()
    }
}

/// 0 loop, 1 reverse, 2 clamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cycle(pub u32);
/// A [`KeyType`], or whatever the file has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind(pub u32);

impl Cycle {
    pub const WORDS: [(&'static str, u32); 3] = [("loop", 0), ("reverse", 1), ("clamp", 2)];
}
impl Kind {
    pub const WORDS: [(&'static str, u32); 4] = [
        ("linear", KeyType::Linear as u32),
        ("quadratic", KeyType::Quadratic as u32),
        ("tbc", KeyType::Tbc as u32),
        ("constant", KeyType::Const as u32),
    ];
}

#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
#[derive(Debug, Clone, PartialEq)]
pub struct ClipFile {
    pub format: String,
    pub clips: Vec<Clip>,
}

/// The n-th of a name is the n-th of that name in the file. What is `None` stays as the file has it.
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Clip {
    pub name: String,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub start: Option<Num>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub stop: Option<Num>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub cycle: Option<Cycle>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub text_keys: Option<Vec<(Num, Option<String>)>>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub tracks: Vec<Track>,
    /// How many tracks for materials, visibility and emitters it has. They stay, and this says nothing on the way back.
    #[cfg_attr(feature = "serde", serde(default))]
    pub other_tracks: usize,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "no"))]
    pub remove: bool,
}

/// What a clip does with one node. A channel is `None` when the text doesn't name it, and `Some(None)` when the clip
/// leaves it alone.
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub node: String,
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "none",
            deserialize_with = "wire::there"
        )
    )]
    pub rotation: Option<Option<Rotation>>,
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "none",
            deserialize_with = "wire::there"
        )
    )]
    pub translation: Option<Option<Channel<[Num; 3]>>>,
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "none",
            deserialize_with = "wire::there"
        )
    )]
    pub scale: Option<Option<Channel<Num>>>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "no"))]
    pub remove: bool,
}

/// A held value, or keys.
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
#[derive(Debug, Clone, PartialEq)]
pub struct Channel<V> {
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub hold: Option<V>,
    #[cfg_attr(
        feature = "serde",
        serde(rename = "type", default, skip_serializing_if = "none")
    )]
    pub kind: Option<Kind>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub keys: Option<Vec<Key<V>>>,
}

/// Three axes with times of their own, or quaternions `w x y z`. An axis that is `Some(None)` has no keys and is 0.
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rotation {
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "none",
            deserialize_with = "wire::there"
        )
    )]
    pub x: Option<Option<Channel<Deg>>>,
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "none",
            deserialize_with = "wire::there"
        )
    )]
    pub y: Option<Option<Channel<Deg>>>,
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "none",
            deserialize_with = "wire::there"
        )
    )]
    pub z: Option<Option<Channel<Deg>>>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub hold: Option<[Num; 4]>,
    #[cfg_attr(
        feature = "serde",
        serde(rename = "type", default, skip_serializing_if = "none")
    )]
    pub kind: Option<Kind>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub keys: Option<Vec<Key<[Num; 4]>>>,
}

#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
#[derive(Debug, Clone, PartialEq)]
pub struct Key<V> {
    pub t: Num,
    pub v: V,
    /// The tangents of a quadratic key: coming in, going out.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub forward: Option<V>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub backward: Option<V>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "none"))]
    pub tbc: Option<[Num; 3]>,
}

#[cfg(feature = "serde")]
fn none<T>(v: &Option<T>) -> bool {
    v.is_none()
}
#[cfg(feature = "serde")]
fn no(v: &bool) -> bool {
    !v
}

#[cfg(feature = "serde")]
mod wire {
    use super::{Cycle, Deg, Kind, Num};
    use serde::de::{Error, Unexpected, Visitor};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::fmt;

    /// `null` is `Some(None)`; a field that isn't there gets the default.
    pub fn there<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
        d: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        Option::deserialize(d).map(Some)
    }

    /// A number, or the bits of one that no text has.
    enum Read {
        Number(f64),
        Bits(f32),
    }

    struct Reader;
    impl Visitor<'_> for Reader {
        type Value = Read;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a number")
        }
        fn visit_f64<E: Error>(self, v: f64) -> Result<Read, E> {
            Ok(Read::Number(v))
        }
        fn visit_i64<E: Error>(self, v: i64) -> Result<Read, E> {
            Ok(Read::Number(v as f64))
        }
        fn visit_u64<E: Error>(self, v: u64) -> Result<Read, E> {
            Ok(Read::Number(v as f64))
        }
        fn visit_str<E: Error>(self, v: &str) -> Result<Read, E> {
            let bits = v.strip_prefix("0x").filter(|h| h.len() == 8);
            let bits = bits.and_then(|h| u32::from_str_radix(h, 16).ok());
            let bits = bits.map(f32::from_bits).filter(|v| !v.is_finite());
            bits.map(Read::Bits)
                .ok_or_else(|| E::invalid_value(Unexpected::Str(v), &self))
        }
    }

    fn write<S: Serializer>(s: S, bits: f32, v: Result<f32, f64>) -> Result<S::Ok, S::Error> {
        match v {
            _ if !bits.is_finite() => s.serialize_str(&format!("0x{:08x}", bits.to_bits())),
            Ok(v) => s.serialize_f32(v),
            Err(v) => s.serialize_f64(v),
        }
    }

    /// A number too large for the file is an error, not infinity.
    fn fits<E: Error>(v: f64) -> Result<f32, E> {
        let out = v as f32;
        match out.is_finite() {
            true => Ok(out),
            false => Err(E::invalid_value(
                Unexpected::Float(v),
                &"a number a NIF can hold",
            )),
        }
    }

    impl Serialize for Num {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            write(s, self.0, Ok(self.0))
        }
    }
    impl<'de> Deserialize<'de> for Num {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Num, D::Error> {
            match d.deserialize_any(Reader)? {
                Read::Number(v) => fits(v).map(Num),
                Read::Bits(v) => Ok(Num(v)),
            }
        }
    }
    impl Serialize for Deg {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            write(s, self.0, Err(f64::from(self.0).to_degrees()))
        }
    }
    impl<'de> Deserialize<'de> for Deg {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Deg, D::Error> {
            match d.deserialize_any(Reader)? {
                Read::Number(v) => fits(v.to_radians()).map(Deg),
                Read::Bits(v) => Ok(Deg(v)),
            }
        }
    }

    type Words = &'static [(&'static str, u32)];

    struct Word(Words);
    impl Visitor<'_> for Word {
        type Value = u32;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            let all: Vec<&str> = self.0.iter().map(|w| w.0).collect();
            write!(f, "one of {}", all.join(", "))
        }
        fn visit_str<E: Error>(self, v: &str) -> Result<u32, E> {
            let found = self.0.iter().find(|w| w.0 == v).map(|w| w.1);
            found.ok_or_else(|| E::invalid_value(Unexpected::Str(v), &self))
        }
        fn visit_u64<E: Error>(self, v: u64) -> Result<u32, E> {
            u32::try_from(v).map_err(|_| E::invalid_value(Unexpected::Unsigned(v), &self))
        }
    }

    fn word<S: Serializer>(s: S, words: Words, v: u32) -> Result<S::Ok, S::Error> {
        match words.iter().find(|w| w.1 == v) {
            Some(w) => s.serialize_str(w.0),
            None => s.serialize_u32(v),
        }
    }

    impl Serialize for Cycle {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            word(s, &Cycle::WORDS, self.0)
        }
    }
    impl<'de> Deserialize<'de> for Cycle {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Cycle, D::Error> {
            d.deserialize_any(Word(&Cycle::WORDS)).map(Cycle)
        }
    }
    impl Serialize for Kind {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            word(s, &Kind::WORDS, self.0)
        }
    }
    impl<'de> Deserialize<'de> for Kind {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Kind, D::Error> {
            d.deserialize_any(Word(&Kind::WORDS)).map(Kind)
        }
    }
}

/// A value of the file as one of the text, and back.
pub(crate) trait Same<T> {
    fn of(v: &T) -> Self;
    fn back(&self) -> T;
    fn parts(&self) -> Vec<f32>;
}
impl Same<f32> for Num {
    fn of(v: &f32) -> Num {
        Num(*v)
    }
    fn back(&self) -> f32 {
        self.0
    }
    fn parts(&self) -> Vec<f32> {
        vec![self.0]
    }
}
impl Same<f32> for Deg {
    fn of(v: &f32) -> Deg {
        Deg(*v)
    }
    fn back(&self) -> f32 {
        self.0
    }
    fn parts(&self) -> Vec<f32> {
        vec![self.0]
    }
}
impl<const N: usize> Same<[f32; N]> for [Num; N] {
    fn of(v: &[f32; N]) -> [Num; N] {
        v.map(Num)
    }
    fn back(&self) -> [f32; N] {
        self.map(|v| v.0)
    }
    fn parts(&self) -> Vec<f32> {
        self.back().to_vec()
    }
}

fn keys<T, V: Same<T>>(g: &KeyGroup<T>) -> Vec<Key<V>> {
    let one = |k: &FileKey<T>| Key {
        t: Num(k.time),
        v: V::of(&k.value),
        forward: k.forward.as_ref().map(V::of),
        backward: k.backward.as_ref().map(V::of),
        tbc: k.tbc.map(|t| t.map(Num)),
    };
    g.keys.iter().map(one).collect()
}

/// The way back of [`keys`].
pub(crate) fn group<T, V: Same<T>>(kind: Kind, keys: &[Key<V>]) -> KeyGroup<T> {
    let one = |k: &Key<V>| FileKey {
        time: k.t.0,
        value: k.v.back(),
        forward: k.forward.as_ref().map(V::back),
        backward: k.backward.as_ref().map(V::back),
        tbc: k.tbc.map(|t| t.map(|v| v.0)),
    };
    KeyGroup {
        key_type: Some(kind.0),
        keys: keys.iter().map(one).collect(),
    }
}

/// -FLT_MAX marks a channel that the clip leaves alone; mods have other numbers no place can have.
pub(crate) fn held(v: &[f32]) -> bool {
    v.iter().all(|v| v.abs() < 1e15)
}

/// None: the clip leaves the channel alone.
fn channel<T, V: Same<T>>(g: Option<&KeyGroup<T>>, own: &T, held: bool) -> Option<Channel<V>> {
    match g.filter(|g| !g.keys.is_empty()) {
        Some(g) => Some(Channel {
            hold: None,
            kind: g.key_type.map(Kind),
            keys: Some(keys(g)),
        }),
        None => held.then(|| Channel {
            hold: Some(V::of(own)),
            kind: None,
            keys: None,
        }),
    }
}

/// What an interpolator and its keys do, by the channels.
pub(crate) fn track(node: String, own: &TransformInterp, keyed: Option<&TransformKeys>) -> Track {
    let rotation = match keyed.map(|k| &k.rotation) {
        Some(Turn::Quat(g)) => Some(Rotation {
            kind: g.key_type.map(Kind),
            keys: Some(keys(g)),
            ..Rotation::default()
        }),
        Some(Turn::Xyz(axes)) => {
            let [x, y, z] = axes.each_ref().map(|g| Some(channel(Some(g), &0.0, false)));
            Some(Rotation {
                x,
                y,
                z,
                ..Rotation::default()
            })
        }
        None | Some(Turn::None) => held(&own.rotation).then(|| Rotation {
            hold: Some(Same::of(&own.rotation)),
            ..Rotation::default()
        }),
    };
    let (at, size) = (&own.translation, &own.scale);
    Track {
        node,
        rotation: Some(rotation),
        translation: Some(channel(keyed.map(|k| &k.translation), at, held(at))),
        scale: Some(channel(keyed.map(|k| &k.scale), size, held(&[*size]))),
        remove: false,
    }
}

/// Of the letters in one export, a key counting as eight: many tracks can name one large block, or share one long name.
const MOST: usize = 10_000_000;

/// The blocks behind an exported track.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Spot {
    /// Of the clip's tracks of all kinds.
    pub record: usize,
    pub interp: u32,
}

/// The manager and the sequence of a clip.
pub(crate) struct Place {
    pub manager: u32,
    pub sequence: u32,
    pub tracks: Vec<Spot>,
}

/// The clips of every manager in the order of its list. The error is for a file of no sound mind.
pub fn export(h: &Header, b: &[u8], m: &NifModel) -> Result<ClipFile, String> {
    let clips = read(h, b, m)?.into_iter().map(|c| c.0).collect();
    Ok(ClipFile {
        format: FORMAT.into(),
        clips,
    })
}

pub(crate) fn read(h: &Header, b: &[u8], m: &NifModel) -> Result<Vec<(Clip, Place)>, String> {
    let mut room = MOST;
    let mut data = HashMap::<i32, Option<Arc<TransformKeys>>>::new();
    let by: HashMap<i32, &Sequence> = m.sequences.iter().map(|q| (q.block as i32, q)).collect();
    let mut out = vec![];
    for &manager in m.managers.keys() {
        let list = read_manager(h, b, manager as usize).map_err(|e| e.to_string())?;
        for s in list.sequences {
            if s == -1 {
                continue;
            }
            let Some(q) = by.get(&s) else {
                return Err(format!("the clip in block {s} can't be read"));
            };
            let mut place = Place {
                manager,
                sequence: q.block,
                tracks: vec![],
            };
            let mut clip = plain(q, &mut room)?;
            for (record, cb) in q.blocks.iter().enumerate() {
                let node = cb
                    .node
                    .as_deref()
                    .filter(|_| cb.ctrl_type.as_deref() == Some(b"NiTransformController"));
                let own = usize::try_from(cb.interp).ok();
                let own = own.and_then(|i| read_transform_interp(h, b, i).ok());
                let (Some(node), Some(own)) = (node, own) else {
                    continue;
                };
                let keyed = data.entry(own.data).or_insert_with(|| {
                    let block = usize::try_from(own.data).ok()?;
                    read_transform(h, b, block).ok().map(Arc::new)
                });
                if own.data != -1 && keyed.is_none() {
                    return Err(format!("the keys in block {} can't be read", own.data));
                }
                let keyed = keyed.as_deref();
                take(&mut room, 32 + node.len() + keyed.map_or(0, size))?;
                clip.tracks
                    .push(track(crate::text::lossy(node), &own, keyed));
                let interp = cb.interp as u32;
                place.tracks.push(Spot { record, interp });
            }
            clip.other_tracks = q.blocks.len() - clip.tracks.len();
            out.push((clip, place));
        }
    }
    Ok(out)
}

fn take(room: &mut usize, n: usize) -> Result<(), String> {
    *room = room
        .checked_sub(n)
        .ok_or("its clips have too many keys, or name the same ones too often")?;
    Ok(())
}

fn size(k: &TransformKeys) -> usize {
    let turns = match &k.rotation {
        Turn::None => 0,
        Turn::Quat(g) => g.keys.len(),
        Turn::Xyz(g) => g.iter().map(|g| g.keys.len()).sum(),
    };
    8 * (turns + k.translation.keys.len() + k.scale.keys.len())
}

/// Without its tracks.
fn plain(q: &Sequence, room: &mut usize) -> Result<Clip, String> {
    let mut texts = vec![];
    take(room, 64 + q.name.as_ref().map_or(0, |n| n.len()))?;
    for (t, v) in &q.text_keys {
        take(room, 8 + v.as_ref().map_or(0, |v| v.len()))?;
        texts.push((Num(*t), v.as_deref().map(crate::text::lossy)));
    }
    Ok(Clip {
        name: q.name.as_deref().unwrap_or_default().into(),
        start: Some(Num(q.start)),
        stop: Some(Num(q.stop)),
        cycle: Some(Cycle(q.cycle)),
        text_keys: Some(texts),
        ..Clip::default()
    })
}
