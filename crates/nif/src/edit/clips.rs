//! Brings the clips of a [`ClipFile`] into a NIF (Note KV): changes keys, and makes and removes tracks, clips and what
//! they need. What equals the file's own export is neither looked at nor written.
use super::structural::set_bsx_animated;
use crate::blocks::{all_links, drop_blocks, reached, Changed, Note, Refused};
use crate::clipfile::{
    group, held, read, Channel, Clip, ClipFile, Deg, Key, Kind, Num, Place, Rotation, Same, Track,
    FORMAT,
};
use crate::clips::{
    encode_manager, encode_mttc, encode_palette, encode_sequence, encode_text_keys, read_mttc,
    read_palette, read_sequence_out, read_text_keys, CtrlBlockOut, SequenceOut, MANAGER_FLAGS,
    MTTC_FLAGS,
};
use crate::collision;
use crate::ctrl::{read_ctrl, read_manager, Manager, TimeCtrl};
use crate::edit::validate::{Level, Target, Warning};
use crate::geom::av::read_av_head;
use crate::geom::skin_partition::block_cursor;
use crate::graph::read_graph;
use crate::header::Header;
use crate::keys::{
    encode_transform, encode_transform_interp, read_transform, read_transform_interp, KeyGroup,
    KeyType, Rotation as Turn, TransformInterp, TransformKeys,
};
use crate::model::{read_model, NifModel};
use crate::net::read_net;
use crate::schema::{is_a, Links};
use crate::text::{label, lossy, win1252};
use crate::write::NifDoc;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const TRANSFORM: &[u8] = b"NiTransformController";
const TARGETS: &[u8] = b"NiMultiTargetTransformController";

/// A clip leaves everything alone that has this.
const ALONE: TransformInterp = TransformInterp {
    translation: [f32::MIN; 3],
    rotation: [f32::MIN; 4],
    scale: f32::MIN,
    data: -1,
};
const NO_KEYS: TransformKeys = TransformKeys {
    rotation: Turn::None,
    translation: KeyGroup {
        key_type: None,
        keys: vec![],
    },
    scale: KeyGroup {
        key_type: None,
        keys: vec![],
    },
};

fn no<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err(Refused::Clip(why.into()))
}

struct Work<'a> {
    h: &'a Header,
    b: &'a [u8],
    m: &'a NifModel,
    all: &'a [Links],
    doc: NifDoc<'a>,
    /// How many places name a block.
    users: Vec<usize>,
    /// Every node and shape by its name.
    named: BTreeMap<Vec<u8>, Vec<u32>>,
    /// Those that got a track, by the manager, with the clips that move them now.
    joined: BTreeMap<u32, BTreeSet<u32>>,
    /// Those that lost one.
    parted: BTreeSet<u32>,
    notes: Vec<String>,
}

/// What the managers list in the end.
type Lists = BTreeMap<u32, Vec<i32>>;

/// `b`, an SE file, with what `file` says changed.
pub fn apply(b: &[u8], file: &ClipFile) -> Result<Changed, Refused> {
    if file.format != FORMAT {
        let is = label(&file.format);
        return no(format!(
            "the text has the format {is}, and this reads {FORMAT}"
        ));
    }
    let h = Header::parse(b)?;
    if h.bsver != 100 {
        return Err(Refused::Le);
    }
    let all = all_links(&h, b, false)?;
    let m = read_model(b)?;
    let own = read(&h, b, &m).map_err(Refused::Clip)?;
    let mut users = vec![0; all.len()];
    for to in all.iter().flat_map(|l| &l.refs).map(|r| r.to) {
        if let Some(n) = usize::try_from(to).ok().and_then(|i| users.get_mut(i)) {
            *n += 1;
        }
    }
    let mut named: BTreeMap<Vec<u8>, Vec<u32>> = BTreeMap::new();
    for i in (0..all.len()).filter(|i| is_a(h.kind(*i), "NiAVObject")) {
        let name = read_net(&h, b, i).ok().and_then(|n| h.string(n.name));
        let name = name.unwrap_or_default().to_ascii_lowercase();
        named.entry(name).or_default().push(i as u32);
    }
    let mut w = Work {
        doc: NifDoc::open(b)?,
        h: &h,
        b,
        m: &m,
        all: &all,
        users,
        named,
        joined: BTreeMap::new(),
        parted: BTreeSet::new(),
        notes: vec![],
    };

    let mut lists = Lists::new();
    for &i in m.managers.keys() {
        let mut list = read_manager(&h, b, i as usize)?.sequences;
        list.retain(|s| *s != -1);
        lists.insert(i, list);
    }
    let was = lists.clone();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut new: Vec<(&Clip, SequenceOut)> = vec![];
    for clip in &file.clips {
        let nth = seen.entry(&clip.name).or_default();
        let found = own.iter().filter(|c| c.0.name == clip.name).nth(*nth);
        *nth += 1;
        let name = label(&clip.name);
        match (found, clip.remove) {
            (Some((_, at)), true) => {
                let list = lists.entry(at.manager).or_default();
                list.retain(|s| *s != at.sequence as i32);
                w.gone(clip, at)?;
            }
            (None, true) => return no(format!("there is no clip {name} to remove")),
            (Some((old, at)), false) => w.clip(clip, old, at)?,
            (None, false) => new.push((clip, w.first(clip)?)),
        }
    }

    // A name is taken by what is left, and by the new ones before it.
    let left = |s: u32| lists.values().flatten().any(|x| *x == s as i32);
    let mut taken: BTreeSet<String> = own
        .iter()
        .filter(|c| left(c.1.sequence))
        .map(|c| c.0.name.to_ascii_lowercase())
        .collect();
    let mut manager = None;
    for (clip, sequence) in new {
        if !taken.insert(clip.name.to_ascii_lowercase()) {
            return no(format!(
                "another clip is called {} already",
                label(&clip.name)
            ));
        }
        let at = match manager {
            Some(at) => at,
            None => *manager.insert(w.manager(&mut lists)?),
        };
        let s = w.make(clip, sequence, at)?;
        lists.entry(at).or_default().push(s as i32);
    }
    w.finish(&was, lists, manager)
}

/// The channels of `given` that differ from the file's.
fn changed(given: &Track, own: Option<&Track>) -> Track {
    let mut t = given.clone();
    let Some(own) = own else { return t };
    if t.translation == own.translation {
        t.translation = None;
    }
    if t.scale == own.scale {
        t.scale = None;
    }
    if t.rotation == own.rotation {
        t.rotation = None;
    }
    if let (Some(Some(r)), Some(Some(o))) = (&mut t.rotation, &own.rotation) {
        let empty = *r == Rotation::default();
        for (r, o) in [(&mut r.x, &o.x), (&mut r.y, &o.y), (&mut r.z, &o.z)] {
            if r == o {
                *r = None;
            }
        }
        if !empty && *r == Rotation::default() {
            t.rotation = None;
        }
    }
    t
}

/// What a channel gets.
enum To<T> {
    Hold(T),
    Keys(KeyGroup<T>),
}

/// Checks a channel of the text. `what` starts every message.
fn channel<T, V: Same<T>>(
    what: &str,
    c: &Channel<V>,
    (start, stop): (f32, f32),
) -> Result<To<T>, Refused> {
    let four = |v: &V| v.parts().len() == 4;
    let good = |v: &V| -> Result<(), Refused> {
        let p = v.parts();
        if !held(&p) {
            return no(format!("{what}: a value is no number that a node can have"));
        }
        if four(v) && p.iter().map(|v| v * v).sum::<f32>() < 1e-12 {
            return no(format!("{what}: a quaternion of four zeros turns nothing"));
        }
        Ok(())
    };
    let (kind, keys) = match (&c.hold, c.kind, &c.keys) {
        (Some(v), None, None) => {
            good(v)?;
            return Ok(To::Hold(v.back()));
        }
        (None, Some(kind), Some(keys)) if !keys.is_empty() => (kind, keys),
        (Some(_), ..) => return no(format!("{what}: it holds a value or has keys, not both")),
        (None, _, Some(k)) if k.is_empty() => {
            return no(format!(
                "{what}: it has no keys; null leaves the channel alone"
            ))
        }
        (None, None, None) => {
            return no(format!(
                "{what}: it says nothing; null leaves the channel alone"
            ))
        }
        (None, None, _) => return no(format!("{what}: say the type of its keys")),
        _ => return no(format!("{what}: it has a type and no keys")),
    };
    let known = Kind::WORDS.iter().any(|w| w.1 == kind.0);
    if !known {
        return no(format!("{what}: keys of type {} can't be written", kind.0));
    }
    let (quadratic, tbc) = (KeyType::Quadratic as u32, KeyType::Tbc as u32);
    let mut last: Option<f32> = None;
    for Key {
        t,
        v,
        forward,
        backward,
        tbc: three,
    } in keys
    {
        let t = t.0;
        let at = |why: &str| no(format!("{what}, the key at {t}: {why}"));
        good(v)?;
        if !(t >= start && t <= stop) {
            return at(&format!("the clip goes from {start} to {stop}"));
        }
        if last.is_some_and(|l| l >= t) {
            return at("the times of keys must rise");
        }
        last = Some(t);
        // Those of quaternions are worked out by the game.
        let wants = kind.0 == quadratic && !four(v);
        match (wants, forward, backward) {
            (true, Some(f), Some(b)) if held(&f.parts()) && held(&b.parts()) => {}
            (true, ..) => return at("a quadratic key needs its tangents, forward and backward"),
            (false, None, None) => {}
            _ => return at("only quadratic keys have forward and backward, and no quaternion"),
        }
        match (kind.0 == tbc, three) {
            (true, Some(v)) if held(&v.map(|v| v.0)) => {}
            (true, _) => return at("a tbc key needs its three numbers, tbc"),
            (false, None) => {}
            _ => return at("only tbc keys have tbc"),
        }
    }
    Ok(To::Keys(group(kind, keys)))
}

/// Of length 1, untouched when it has that.
fn unit(q: &mut [f32; 4]) {
    let long = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if (long - 1.0).abs() > 1e-6 {
        *q = q.map(|v| v / long);
    }
}

/// The angles about x, y and z of a rotation row by row: x first, then y, then z.
fn angles(m: [f32; 9]) -> [f32; 3] {
    let m = m.map(f64::from);
    let flat = m[7].hypot(m[8]);
    let y = (-m[6]).atan2(flat);
    // Near 90 degrees about y the numbers behind z are noise; x is what this z leaves, so the three still agree.
    let z = if flat < 1e-6 { 0.0 } else { m[3].atan2(m[0]) };
    let x = (z.sin() * m[2] - z.cos() * m[5]).atan2(z.cos() * m[4] - z.sin() * m[1]);
    [x, y, z].map(|v| (v + 0.0) as f32)
}

impl Work<'_> {
    fn append(&mut self, kind: &[u8], body: Vec<u8>) -> Result<u32, Refused> {
        Ok(self.doc.append(kind, body)?)
    }

    fn string(&mut self, s: &str) -> Result<i32, Refused> {
        let s = win1252(s).map_err(Refused::Clip)?;
        Ok(self.doc.string(&s)?)
    }

    fn sole(&self, block: i32) -> bool {
        let n = usize::try_from(block).ok();
        n.is_some_and(|i| self.users.get(i) == Some(&1))
    }

    fn left(&mut self, block: i32) {
        let n = usize::try_from(block).ok();
        if let Some(n) = n.and_then(|i| self.users.get_mut(i)) {
            *n = n.saturating_sub(1);
        }
    }

    /// Puts `body` where only `block` was named, or beside it.
    fn put(&mut self, block: i32, kind: &[u8], body: Vec<u8>) -> Result<i32, Refused> {
        if self.sole(block) && self.doc.kind(block as u32) == kind {
            self.doc.set_block(block as u32, body);
            return Ok(block);
        }
        self.left(block);
        Ok(self.append(kind, body)? as i32)
    }

    fn all_named(&self, name: &str) -> Result<&[u32], Refused> {
        let raw = win1252(name).map_err(Refused::Clip)?;
        let found = self.named.get(&raw.to_ascii_lowercase());
        Ok(found.map_or(&[], |v| &v[..]))
    }

    /// The node a new track moves.
    fn node(&self, name: &str) -> Result<u32, Refused> {
        let shown = label(name);
        let raw = win1252(name).map_err(Refused::Clip)?;
        let own = |i: u32| {
            let n = read_net(self.h, self.b, i as usize).ok();
            n.and_then(|n| self.h.string(n.name)).unwrap_or_default()
        };
        match self.all_named(name)? {
            _ if raw.is_empty() => no("a track needs the name of a node"),
            [i] if own(*i) != raw => {
                no(format!("there is no node {shown}; there is {}", lossy(own(*i))))
            }
            [i] if !is_a(self.h.kind(*i as usize), "NiNode") => no(format!(
                "{shown} is a shape, and clips of the game's meshes move nodes only; make a node that holds it (`node --holds {shown}`) and name that"
            )),
            [i] => Ok(*i),
            [] => {
                let nodes = self.named.iter().filter(|(n, i)| {
                    !n.is_empty() && is_a(self.h.kind(i[0] as usize), "NiNode")
                });
                let has: Vec<String> = nodes.take(10).map(|(_, i)| lossy(own(i[0]))).collect();
                no(format!("there is no node {shown}; there are {}", has.join(", ")))
            }
            more => no(format!(
                "{} blocks have the name {shown}, in any case, and a clip finds a node by its name; rename the others",
                more.len()
            )),
        }
    }

    /// `old` with what `t` changes, and the node's own angles for axes that nobody gives.
    fn moved(
        &self,
        what: &str,
        t: &Track,
        old: (TransformInterp, TransformKeys),
        range: (f32, f32),
    ) -> Result<(TransformInterp, TransformKeys), Refused> {
        let (mut own, mut keys) = old;
        if let Some(c) = &t.translation {
            (own.translation, keys.translation) = (ALONE.translation, KeyGroup::default());
            if let Some(c) = c {
                match channel(&format!("{what}, translation"), c, range)? {
                    To::Hold(v) => own.translation = v,
                    To::Keys(g) => keys.translation = g,
                }
            }
        }
        if let Some(c) = &t.scale {
            (own.scale, keys.scale) = (ALONE.scale, KeyGroup::default());
            if let Some(c) = c {
                match channel(&format!("{what}, scale"), c, range)? {
                    To::Hold(v) => own.scale = v,
                    To::Keys(g) => keys.scale = g,
                }
            }
        }
        let Some(r) = &t.rotation else {
            return Ok((own, keys));
        };
        own.rotation = ALONE.rotation;
        let before = std::mem::replace(&mut keys.rotation, Turn::None);
        let Some(r) = r else { return Ok((own, keys)) };
        let what = format!("{what}, rotation");
        let Rotation {
            x,
            y,
            z,
            hold,
            kind,
            keys: quats,
        } = r;
        let axes = [x, y, z];
        if axes.iter().all(|a| a.is_none()) {
            let c: Channel<[Num; 4]> = Channel {
                hold: *hold,
                kind: *kind,
                keys: quats.clone(),
            };
            match channel(&what, &c, range)? {
                To::Hold(mut q) => {
                    unit(&mut q);
                    own.rotation = q;
                }
                To::Keys(mut g) => {
                    g.keys.iter_mut().for_each(|k| unit(&mut k.value));
                    keys.rotation = Turn::Quat(g);
                }
            }
            return Ok((own, keys));
        }
        let mut out = match before {
            Turn::Xyz(axes) => axes,
            _ if axes.iter().all(|a| a.is_some()) => Default::default(),
            _ => {
                let angles = self.rest(&t.node)?;
                angles.map(|v| {
                    let key = |t| Key::<Num> {
                        t: Num(t),
                        v: Num(v),
                        forward: None,
                        backward: None,
                        tbc: None,
                    };
                    group(Kind(KeyType::Linear as u32), &[key(range.0), key(range.1)])
                })
            }
        };
        for ((given, out), axis) in axes.into_iter().zip(&mut out).zip(["x", "y", "z"]) {
            let Some(c) = given else { continue };
            let Some(c) = c else {
                *out = KeyGroup::default();
                continue;
            };
            match channel(&format!("{what} {axis}"), c, range)? {
                To::Keys(g) => *out = g,
                To::Hold(_) => {
                    return no(format!(
                        "{what} {axis}: an axis can't hold a value; give it two keys with it"
                    ))
                }
            }
        }
        keys.rotation = Turn::Xyz(out);
        Ok((own, keys))
    }

    /// How the node of this name is turned in the file.
    fn rest(&self, name: &str) -> Result<[f32; 3], Refused> {
        let i = match self.all_named(name)? {
            [i] => i,
            [] => return no(format!("there is no node {}", label(name))),
            more => {
                return no(format!(
                    "{} blocks have the name {}, so it isn't clear whose angles the axes that aren't given keep; give all three",
                    more.len(),
                    label(name)
                ))
            }
        };
        let mut c = block_cursor(self.h, self.b, *i as usize)?;
        Ok(angles(read_av_head(&mut c)?.rotation))
    }

    /// The tracks of `clip` in `s`. `old` is what the file has.
    fn tracks(
        &mut self,
        clip: &Clip,
        s: &mut SequenceOut,
        old: Option<(&Clip, &Place)>,
        manager: Option<u32>,
    ) -> Result<Vec<u32>, Refused> {
        let range = (s.start, s.stop);
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut gone = vec![];
        let mut moves = vec![];
        let had = !s.blocks.is_empty();
        for t in &clip.tracks {
            let what = format!("{}: {}", label(&clip.name), label(&t.node));
            let nth = seen.entry(&t.node).or_default();
            let has = old.and_then(|(c, p)| {
                let all = c.tracks.iter().zip(&p.tracks);
                all.filter(|(o, _)| o.node == t.node).nth(*nth)
            });
            *nth += 1;
            let twice = *nth > 1;
            if let (Some(Some(r)), false) = (&t.rotation, t.remove) {
                let axes = r.x.is_some() || r.y.is_some() || r.z.is_some();
                if axes && (r.hold.is_some() || r.kind.is_some() || r.keys.is_some()) {
                    return no(format!(
                        "{what}, rotation: it has axes or quaternions, not both"
                    ));
                }
            }
            match (has, t.remove) {
                (Some((_, spot)), true) => {
                    gone.push(spot.record);
                    if let Ok([i]) = self.all_named(&t.node) {
                        let i = *i;
                        self.parted.insert(i);
                    }
                }
                (None, true) => return no(format!("{what}: there is no such track to remove")),
                (Some((own, spot)), false) => {
                    let t = changed(t, Some(own));
                    if (&t.rotation, &t.translation, &t.scale) == (&None, &None, &None) {
                        continue;
                    }
                    let (i, data) = self.stored(spot.interp)?;
                    let (now, keys) = self.moved(&what, &t, (i, data), range)?;
                    let record = &mut s.blocks[spot.record];
                    record.interp = self.keys(spot.interp as i32, now, &keys)?;
                }
                (None, false) if twice => {
                    return no(format!("{what}: a clip moves a node with one track"))
                }
                (None, false) => {
                    let node = self.node(&t.node)?;
                    let stays = |o: &&Track| {
                        let gone = |g: &Track| g.remove && g.node == o.node;
                        o.node.eq_ignore_ascii_case(&t.node) && !clip.tracks.iter().any(gone)
                    };
                    if let Some(o) = old.and_then(|(c, _)| c.tracks.iter().find(stays)) {
                        return no(format!(
                            "{what}: the clip moves it already, under the name {}; use that",
                            label(&o.node)
                        ));
                    }
                    let other = old.and_then(|(_, p)| {
                        let mut all = s.blocks.iter().enumerate();
                        let same = |r: &CtrlBlockOut| {
                            let name = self.h.string(r.node).map(|n| lossy(n));
                            name.is_some_and(|n| n.eq_ignore_ascii_case(&t.node))
                        };
                        let moves = |i: usize| p.tracks.iter().any(|t| t.record == i);
                        all.find(|(i, r)| {
                            same(r) && !moves(*i) && self.h.string(r.ctrl_type) == Some(TRANSFORM)
                        })
                    });
                    if other.is_some() {
                        return no(format!(
                            "{what}: it has a track of a kind that can't be changed here (a path, or a look at something)"
                        ));
                    }
                    let (now, keys) = self.moved(&what, t, (ALONE, NO_KEYS), range)?;
                    if (now, &keys) == (ALONE, &NO_KEYS) {
                        return no(format!("{what}: a new track needs a channel that moves"));
                    }
                    let interp = self.keys(-1, now, &keys)?;
                    let (name, kind) = (self.string(&t.node)?, self.doc.string(TRANSFORM)?);
                    s.blocks.push(CtrlBlockOut {
                        interp,
                        // The target list, once it is known.
                        controller: i32::MIN,
                        priority: 0,
                        node: name,
                        property: -1,
                        ctrl_type: kind,
                        ctrl_id: -1,
                        interp_id: -1,
                    });
                    moves.push(node);
                }
            }
        }
        gone.sort_unstable();
        for i in gone.into_iter().rev() {
            s.blocks.remove(i);
        }
        if s.blocks.is_empty() && (had || old.is_none()) {
            let name = label(&clip.name);
            return no(match old {
                Some(_) => format!("{name} would have no tracks left; remove the clip"),
                None => format!("{name}: a clip needs a track"),
            });
        }
        if let Some(i) = manager {
            self.joined.entry(i).or_default().extend(&moves);
        }
        Ok(moves)
    }

    fn stored(&self, interp: u32) -> Result<(TransformInterp, TransformKeys), Refused> {
        let own = read_transform_interp(self.h, self.b, interp as usize)?;
        let data = usize::try_from(own.data).ok();
        let keys = data
            .map(|i| read_transform(self.h, self.b, i))
            .transpose()?;
        Ok((own, keys.unwrap_or(NO_KEYS)))
    }

    /// Writes an interpolator with its keys, and gives its number. `old` may be used by others too.
    fn keys(
        &mut self,
        old: i32,
        mut now: TransformInterp,
        keys: &TransformKeys,
    ) -> Result<i32, Refused> {
        let kind = b"NiTransformInterpolator";
        // With the interpolator the keys of others stay too.
        let data = if self.sole(old) || old < 0 {
            now.data
        } else {
            -1
        };
        now.data = match keys == &NO_KEYS {
            true => -1,
            false => self.put(data, b"NiTransformData", encode_transform(keys))?,
        };
        self.put(old, kind, encode_transform_interp(&now))
    }

    fn range(&self, name: &str, start: f32, stop: f32) -> Result<(), Refused> {
        match held(&[start, stop]) && stop > start {
            true => Ok(()),
            false => no(format!("{}: it must stop after it starts", label(name))),
        }
    }

    /// `given`, or what is there, with `start` and `end` where the clip starts and stops.
    fn texts(
        &mut self,
        clip: &Clip,
        s: &mut SequenceOut,
        was: Option<(f32, f32)>,
    ) -> Result<(), Refused> {
        let name = label(&clip.name);
        let old = usize::try_from(s.text_keys).ok().filter(|_| was.is_some());
        let old = old.and_then(|i| read_text_keys(self.h, self.b, i).ok());
        let (title, old) = old.unwrap_or((-1, vec![]));
        let mut keys: Vec<(f32, i32)> = vec![];
        match (&clip.text_keys, was) {
            (Some(given), _) => {
                // Those that would be refused, and that the file has.
                let (from, to) = was.unwrap_or_default();
                let mut last = f32::MIN;
                let mut odd = BTreeSet::new();
                for (t, i) in &old {
                    let text = self.h.string(*i).map(lossy);
                    if text.is_none() || !(*t >= from && *t <= to) || *t < last {
                        odd.insert((t.to_bits(), text));
                    }
                    last = *t;
                }
                let mut last = f32::MIN;
                for (t, text) in given {
                    let t = t.0;
                    if odd.contains(&(t.to_bits(), text.clone())) {
                        let text = text.as_ref().map(|s| self.string(s)).transpose()?;
                        keys.push((t, text.unwrap_or(-1)));
                        last = t;
                        continue;
                    }
                    let Some(text) = text else {
                        return no(format!("{name}: the text key at {t} has no text"));
                    };
                    if !(t >= s.start && t <= s.stop) || t < last {
                        return no(format!(
                            "{name}: the text key {} at {t} is outside of the clip ({} to {}), or before the one above it",
                            label(text), s.start, s.stop
                        ));
                    }
                    last = t;
                    keys.push((t, self.string(text)?));
                }
            }
            (None, was) => {
                let (start, stop) = was.unwrap_or((s.start, s.stop));
                for (t, i) in old {
                    let word = |w: &[u8]| {
                        let s = self.h.string(i);
                        s.is_some_and(|s| s.eq_ignore_ascii_case(w))
                    };
                    let t = match () {
                        _ if t == start && word(b"start") => s.start,
                        _ if t == stop && word(b"end") => s.stop,
                        _ => t,
                    };
                    keys.push((t, i));
                }
                keys.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
        }
        let has = |doc: &NifDoc, w: &[u8]| {
            let of = |k: &(f32, i32)| usize::try_from(k.1).ok();
            let mut all = keys
                .iter()
                .filter_map(of)
                .filter_map(|i| doc.strings().get(i));
            all.any(|s| s.eq_ignore_ascii_case(w))
        };
        let (no_start, no_end) = (!has(&self.doc, b"start"), !has(&self.doc, b"end"));
        if no_start {
            keys.insert(0, (s.start, self.doc.string(b"start")?));
        }
        if no_end {
            keys.push((s.stop, self.doc.string(b"end")?));
        }
        if was.is_some_and(|w| w != (s.start, s.stop)) {
            let out = keys.iter().filter(|k| !(k.0 >= s.start && k.0 <= s.stop));
            let text = |i: i32| {
                let raw = usize::try_from(i)
                    .ok()
                    .and_then(|i| self.doc.strings().get(i));
                raw.map_or("(no text)".into(), |r| label(&lossy(r)).into_owned())
            };
            let out: Vec<String> = out
                .take(5)
                .map(|(t, i)| format!("{} at {t}", text(*i)))
                .collect();
            if !out.is_empty() {
                self.notes.push(format!(
                    "{name} has text keys outside of {} to {}: {}",
                    s.start,
                    s.stop,
                    out.join(", ")
                ));
            }
        }
        let body = encode_text_keys(title, &keys)?;
        s.text_keys = self.put(s.text_keys, b"NiTextKeyExtraData", body)?;
        Ok(())
    }

    /// Changes a clip that is there.
    fn clip(&mut self, given: &Clip, old: &Clip, at: &Place) -> Result<(), Refused> {
        let mut c = given.clone();
        for (new, old) in [(&mut c.start, old.start), (&mut c.stop, old.stop)] {
            if *new == old {
                *new = None;
            }
        }
        if c.cycle == old.cycle {
            c.cycle = None;
        }
        if c.text_keys == old.text_keys {
            c.text_keys = None;
        }
        let mut s = read_sequence_out(self.h, self.b, at.sequence as usize)?;
        let before = s.clone();
        let times = (s.start, s.stop);
        s.start = c.start.map_or(s.start, |v| v.0);
        s.stop = c.stop.map_or(s.stop, |v| v.0);
        if let Some(cycle) = c.cycle {
            s.cycle = cycle.0;
            known(&c)?;
        }
        let timed = c.start.is_some() || c.stop.is_some();
        if timed {
            self.range(&c.name, s.start, s.stop)?;
        }
        if timed || c.text_keys.is_some() {
            self.texts(&c, &mut s, Some(times))?;
        }
        self.tracks(&c, &mut s, Some((old, at)), Some(at.manager))?;
        if timed && old.other_tracks > 0 {
            self.notes.push(format!(
                "{} has {} tracks for materials, visibility or emitters; their keys keep their times",
                label(&c.name),
                old.other_tracks
            ));
        }
        if timed {
            self.outside(&c, old, &s);
        }
        if s != before {
            self.doc.set_block(at.sequence, encode_sequence(&s)?);
        }
        Ok(())
    }

    /// Tells of the keys that a new range leaves outside.
    fn outside(&mut self, given: &Clip, old: &Clip, s: &SequenceOut) {
        let out = |t: &Num| !(t.0 >= s.start && t.0 <= s.stop);
        fn times<V>(c: &Option<Channel<V>>) -> impl Iterator<Item = &Num> {
            let keys = c.iter().flat_map(|c| c.keys.iter().flatten());
            keys.map(|k| &k.t)
        }
        type Axis = fn(&Rotation) -> &Option<Option<Channel<Deg>>>;
        let axes: [Axis; 3] = [|r| &r.x, |r| &r.y, |r| &r.z];
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for t in &old.tracks {
            let nth = seen.entry(&t.node).or_default();
            let mut new = given.tracks.iter().filter(|n| n.node == t.node);
            // What it changes was checked against the range.
            let new = match new.nth(*nth) {
                Some(n) if n.remove => None,
                Some(n) => Some(changed(n, Some(t))),
                None => Some(Track::default()),
            };
            *nth += 1;
            let Some(new) = new else { continue };
            let stays = |axis: Axis| match &new.rotation {
                None => true,
                Some(None) => false,
                Some(Some(r)) => axis(r).is_none() && axes.iter().any(|a| a(r).is_some()),
            };
            let turn = t.rotation.iter().flatten();
            let mut quats = turn.clone().flat_map(|r| r.keys.iter().flatten());
            let any = (new.rotation.is_none() && quats.any(|k| out(&k.t)))
                || axes.into_iter().filter(|a| stays(*a)).any(|a| {
                    let mut all = turn.clone().filter_map(|r| a(r).as_ref());
                    all.any(|c| times(c).any(out))
                })
                || (new.translation.is_none() && t.translation.iter().flat_map(times).any(out))
                || (new.scale.is_none() && t.scale.iter().flat_map(times).any(out));
            if any {
                self.notes.push(format!(
                    "{}: {} has keys outside of {} to {}",
                    label(&given.name),
                    label(&t.node),
                    s.start,
                    s.stop
                ));
            }
        }
    }

    /// Looks at a new clip before anything of it is made.
    fn first(&mut self, c: &Clip) -> Result<SequenceOut, Refused> {
        let name = label(&c.name);
        if c.name.is_empty() {
            return no("a clip needs a name");
        }
        let Some(stop) = c.stop else {
            return no(format!(
                "there is no clip {name}, and a new one needs its stop, in seconds"
            ));
        };
        let start = c.start.map_or(0.0, |v| v.0);
        self.range(&c.name, start, stop.0)?;
        known(c)?;
        if c.other_tracks > 0 {
            self.notes.push(format!(
                "{name} is new and has no tracks for materials, visibility or emitters; the text counts {}, and can't hold them",
                c.other_tracks
            ));
        }
        Ok(SequenceOut {
            name: -1,
            blocks: vec![],
            array_grow_by: 1,
            weight: 1.0,
            text_keys: -1,
            cycle: c.cycle.map_or(2, |c| c.0),
            freq: 1.0,
            start,
            stop: stop.0,
            manager: -1,
            accum_root: -1,
            notes: vec![],
        })
    }

    /// The manager on the root, where the game looks for it; a new one is empty and gets its body at the end.
    fn manager(&mut self, lists: &mut Lists) -> Result<u32, Refused> {
        let Some(net) = self.m.root_net.as_ref() else {
            return no("the root of the file is no node");
        };
        if self.h.string(net.name).is_none_or(|n| n.is_empty()) {
            return no("the root needs a name, which a clip goes by; rename it first");
        }
        let (mut at, mut seen) = (net.controller, BTreeSet::new());
        while at != -1 && seen.insert(at) {
            if lists.contains_key(&(at as u32)) {
                return Ok(at as u32);
            }
            at = read_ctrl(self.h, self.b, usize::try_from(at).unwrap_or(usize::MAX))?.next;
        }
        if let Some(i) = lists.keys().next() {
            return no(format!(
                "the clip manager of this file, block {i}, isn't on the root, where the game looks for it"
            ));
        }
        let i = self.append(b"NiControllerManager", vec![])?;
        lists.insert(i, vec![]);
        Ok(i)
    }

    fn make(&mut self, c: &Clip, mut s: SequenceOut, manager: u32) -> Result<u32, Refused> {
        self.tracks(c, &mut s, None, Some(manager))?;
        self.texts(c, &mut s, None)?;
        s.name = self.string(&c.name)?;
        s.manager = manager as i32;
        s.accum_root = self.m.root_net.as_ref().map_or(-1, |n| n.name);
        self.append(b"NiControllerSequence", encode_sequence(&s)?)
    }

    /// Tells what goes with a clip.
    fn gone(&mut self, c: &Clip, at: &Place) -> Result<(), Refused> {
        let name = label(&c.name).into_owned();
        let s = read_sequence_out(self.h, self.b, at.sequence as usize)?;
        let others = s.blocks.len() - at.tracks.len();
        if others > 0 {
            self.notes.push(format!(
                "{name} had {others} tracks for materials, visibility or emitters; what only it moved stands still now"
            ));
        }
        let kinds = 0..self.h.sizes.len();
        if kinds
            .into_iter()
            .any(|i| self.h.kind(i) == b"BSBehaviorGraphExtraData")
        {
            self.notes.push(format!(
                "the mesh has a behaviour file, which may play {name} by its name"
            ));
        }
        Ok(())
    }

    /// Puts the nodes that got a track into the target list and the palette of their manager, and gives the target
    /// list. Vanilla's have as many places as the file has nodes and shapes.
    fn join(&mut self, man: &mut Manager, nodes: &BTreeSet<u32>) -> Result<i32, Refused> {
        let mut objects: Vec<u32> = self.named.values().flatten().copied().collect();
        objects.sort_unstable();
        let next = u32::try_from(man.ctrl.next).ok();
        let list = next.filter(|n| self.doc.kind(*n) == TARGETS);
        let (base, mut targets) = match list {
            Some(n) => read_mttc(self.h, self.b, n as usize)?,
            None => {
                let base = TimeCtrl {
                    flags: MTTC_FLAGS,
                    ..man.ctrl.clone()
                };
                (base, vec![-1; objects.len()])
            }
        };
        for n in nodes.iter().map(|n| *n as i32) {
            if !targets.contains(&n) {
                match targets.iter_mut().find(|t| **t == -1) {
                    Some(t) => *t = n,
                    None => targets.push(n),
                }
            }
        }
        let body = encode_mttc(&base, &targets)?;
        let at = match list {
            Some(n) => {
                self.doc.set_block(n, body);
                n
            }
            None => self.append(TARGETS, body)?,
        };
        man.ctrl.next = at as i32;

        let root = self.m.root;
        let of = |i: u32| {
            let n = read_net(self.h, self.b, i as usize).ok();
            n.and_then(|n| self.h.string(n.name))
                .unwrap_or_default()
                .to_vec()
        };
        if let Ok(p) = u32::try_from(man.palette) {
            let (scene, mut all) = read_palette(self.h, self.b, p as usize)?;
            for n in nodes {
                // The game goes by the name.
                let (name, mut there) = (of(*n), false);
                for o in all.iter_mut().filter(|o| o.0.eq_ignore_ascii_case(&name)) {
                    (o.1, there) = (*n as i32, true);
                }
                if !there {
                    all.push((name, *n as i32));
                }
            }
            self.doc.set_block(p, encode_palette(scene, &all)?);
        } else {
            let all = objects
                .into_iter()
                .filter(|i| Some(*i) != root || nodes.contains(i));
            let all = all.map(|i| (of(i), i as i32));
            let all: Vec<_> = all.filter(|o| !o.0.is_empty()).collect();
            let body = encode_palette(root.map_or(-1, |r| r as i32), &all)?;
            man.palette = self.append(b"NiDefaultAVObjectPalette", body)? as i32;
        }
        Ok(at as i32)
    }

    /// Writes the managers and what hangs on them, and takes out what nothing uses any more.
    fn finish(mut self, was: &Lists, lists: Lists, new: Option<u32>) -> Result<Changed, Refused> {
        let joined = std::mem::take(&mut self.joined);
        for (&i, list) in &lists {
            let fresh = !was.contains_key(&i);
            let mut man = match fresh {
                false => read_manager(self.h, self.b, i as usize)?,
                true => Manager {
                    ctrl: TimeCtrl {
                        block: i,
                        class: "".into(),
                        next: self.m.root_net.as_ref().map_or(-1, |n| n.controller),
                        flags: MANAGER_FLAGS,
                        frequency: 1.0,
                        phase: 0.0,
                        // The range of all of vanilla's; the clips have their own.
                        start: f32::MAX,
                        stop: f32::MIN,
                        target: self.m.root.map_or(-1, |r| r as i32),
                        interp: None,
                        var: None,
                        known: false,
                    },
                    cumulative: 0,
                    sequences: vec![],
                    palette: -1,
                },
            };
            if list.is_empty() && !was.get(&i).is_none_or(|w| w.is_empty()) {
                if lists.len() > 1 {
                    return no(format!(
                        "with its last clip the manager in block {i} has to go, and the file has another one; that can't be done here"
                    ));
                }
                self.unlink(i, &man)?;
                continue;
            }
            man.sequences.clone_from(list);
            if let Some(nodes) = joined.get(&i).filter(|n| !n.is_empty()) {
                let targets = self.join(&mut man, nodes)?;
                self.name_targets(list, targets)?;
            }
            if fresh || was.get(&i) != Some(list) || joined.get(&i).is_some_and(|n| !n.is_empty()) {
                self.doc.set_block(i, encode_manager(&man)?);
            }
        }
        let nodes: BTreeSet<u32> = joined.into_values().flatten().collect();
        for &n in &nodes {
            let at = read_net(self.h, self.b, n as usize)?.end - self.h.offsets()[n as usize];
            let flags = self.doc.block(n).get(at..at + 4).unwrap_or(&[0; 4]);
            let flags = u32::from_le_bytes([flags[0], flags[1], flags[2], flags[3]]);
            // kSelectiveUpdateTransformsOverride: 5,080 of the game's 5,082 moved nodes have it.
            self.doc.patch(n, at, &(flags | 0x80).to_le_bytes())?;
        }
        if new.is_some() || !nodes.is_empty() {
            set_bsx_animated(&mut self.doc, self.m).map_err(Refused::Clip)?;
        }
        if let (Some(i), Some(root), Some(net)) = (new, self.m.root, self.m.root_net.as_ref()) {
            if !was.contains_key(&i) {
                let s = net.start - self.h.offsets()[root as usize];
                let n = self.doc.block(root).get(s + 4..s + 8);
                let n = n.map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize);
                self.doc.patch(root, s + 8 + 4 * n, &i.to_le_bytes())?;
            }
        }
        self.tell(&nodes, &lists)?;
        self.sweep()
    }

    /// The new tracks of the clips in `list` go by the target list.
    fn name_targets(&mut self, list: &[i32], targets: i32) -> Result<(), Refused> {
        for s in list.iter().map(|s| *s as u32) {
            // Name, count and "grow by", then 29 bytes to a track; the controller is its second number.
            let d = self.doc.block(s);
            let n = d
                .get(4..8)
                .map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
            let at = |i: usize| 12 + 29 * i + 4;
            let open = |i: &usize| d.get(at(*i)..at(*i) + 4) == Some(&i32::MIN.to_le_bytes()[..]);
            let open: Vec<usize> = (0..n as usize).filter(open).collect();
            for i in open {
                self.doc.patch(s, at(i), &targets.to_le_bytes())?;
            }
        }
        Ok(())
    }

    /// Takes a manager without clips off the root, with its target list: the game crashes on an empty one.
    fn unlink(&mut self, manager: u32, man: &Manager) -> Result<(), Refused> {
        let lone = || {
            no(format!(
                "with its last clip the manager in block {manager} has to go, and it isn't on the root"
            ))
        };
        let (Some(root), Some(net)) = (self.m.root, self.m.root_net.as_ref()) else {
            return lone();
        };
        let mut after = man.ctrl.next;
        if let Some(n) = usize::try_from(after).ok().filter(|n| *n < self.all.len()) {
            if self.h.kind(n) == TARGETS {
                after = read_ctrl(self.h, self.b, n)?.next;
            }
        }
        if net.controller == manager as i32 {
            let at = net.controller_at() - self.h.offsets()[root as usize];
            return Ok(self.doc.patch(root, at, &after.to_le_bytes())?);
        }
        let (mut at, mut seen) = (net.controller, BTreeSet::new());
        while let Some(i) = u32::try_from(at).ok().filter(|_| seen.insert(at)) {
            at = read_ctrl(self.h, self.b, i as usize)?.next;
            if at == manager as i32 {
                return Ok(self.doc.patch(i, 0, &after.to_le_bytes())?);
            }
        }
        lone()
    }

    /// What an author has to know of nodes that move now.
    fn tell(&mut self, nodes: &BTreeSet<u32>, lists: &Lists) -> Result<(), Refused> {
        let parted = std::mem::take(&mut self.parted);
        if nodes.is_empty() && parted.is_empty() {
            return Ok(());
        }
        let bytes = self.doc.bytes();
        let h = Header::parse(&bytes)?;
        let g = read_graph(&h, &bytes);
        let bodies = collision::read(&h, &bytes);
        for &n in nodes.union(&parted) {
            let raw = read_net(&h, &bytes, n as usize)?.name;
            let name = h.string(raw).unwrap_or_default();
            let (mut with, mut without) = (vec![], vec![]);
            for s in lists.values().flatten() {
                let s = read_sequence_out(&h, &bytes, usize::try_from(*s).unwrap_or(usize::MAX))?;
                let clip = lossy(h.string(s.name).unwrap_or_default());
                let clip = label(&clip).into_owned();
                let moves = s.blocks.iter().any(|r| {
                    let of = h
                        .string(r.node)
                        .is_some_and(|n| n.eq_ignore_ascii_case(name));
                    of && h.string(r.ctrl_type) == Some(TRANSFORM)
                });
                if moves { &mut with } else { &mut without }.push(clip);
            }
            let name = lossy(name);
            let name = label(&name);
            if !with.is_empty() && !without.is_empty() {
                with.truncate(5);
                without.truncate(5);
                self.notes.push(format!(
                    "{name} moves in {}, and not in {}: after one of those it stays where it was put",
                    with.join(", "),
                    without.join(", ")
                ));
            }
            if !nodes.contains(&n) {
                continue;
            }
            let up = |i: u32| std::iter::successors(Some(i), |at| g.parent.get(at).copied());
            let below = |b: &&collision::Body| up(b.node).take(300).any(|at| at == n);
            for body in bodies.iter().filter(below) {
                if body.kind == collision::Kind::Fixed {
                    let of = read_net(&h, &bytes, body.node as usize)?.name;
                    let of = lossy(h.string(of).unwrap_or_default());
                    self.notes.push(format!(
                        "the collision of {of} stands still while {name} moves; `collision --node {of} --use animated` makes it follow"
                    ));
                }
            }
        }
        Ok(())
    }

    /// Without the blocks that were used before and aren't any more.
    fn sweep(self) -> Result<Changed, Refused> {
        let notes = self.notes.into_iter().map(Note::Told).collect();
        let bytes = self.doc.bytes();
        let (h, old) = (Header::parse(&bytes)?, self.all.len());
        let added = |shift: &dyn Fn(u32) -> u32| {
            let all = (old..h.sizes.len()).map(|i| (shift(i as u32), lossy(h.kind(i))));
            all.collect::<Vec<_>>()
        };
        let now = all_links(&h, &bytes, false)?;
        let roots = h.roots(&bytes)?;
        let from = || roots.iter().filter_map(|r| usize::try_from(*r).ok());
        let before = reached(self.all, from(), |r| r.to);
        // What nothing reached before stays, with what it uses.
        let orphans = (0..old).filter(|i| !before[*i]);
        let keep = reached(&now, from().chain(orphans), |r| r.to);
        if keep.iter().all(|k| *k) {
            return Ok(Changed {
                added: added(&|i| i),
                removed: vec![],
                notes,
                bytes,
            });
        }
        for (i, l) in now.iter().enumerate().filter(|(i, _)| keep[*i]) {
            let gone = |to: i32| usize::try_from(to).is_ok_and(|t| t < keep.len() && !keep[t]);
            if let Some(r) = l.refs.iter().find(|r| gone(r.to)) {
                return Err(Refused::StillUsed {
                    block: r.to as u32,
                    by: i as u32,
                    by_kind: lossy(h.kind(i)),
                    field: r.path.clone(),
                });
            }
        }
        let refs: Vec<Vec<usize>> = now
            .iter()
            .map(|l| l.refs.iter().map(|r| r.at).collect())
            .collect();
        let gone = |i: u32| keep[..i as usize].iter().filter(|k| !**k).count() as u32;
        let removed = (0..old).filter(|i| !keep[*i]);
        Ok(Changed {
            added: added(&|i| i - gone(i)),
            removed: removed.map(|i| (i as u32, lossy(self.h.kind(i)))).collect(),
            notes,
            bytes: drop_blocks(&bytes, &h, &keep, &refs, &roots),
        })
    }
}

fn known(c: &Clip) -> Result<(), Refused> {
    match c.cycle.is_none_or(|c| c.0 <= 2) {
        true => Ok(()),
        false => no(format!(
            "{}: the cycle is one of loop, reverse, clamp",
            label(&c.name)
        )),
    }
}

/// What is wrong with the clips of a file, for `check` alone (Note KV7).
pub fn check(h: &Header, b: &[u8], m: &NifModel) -> Vec<Warning> {
    let mut out = vec![];
    let mut push = |block: u32, text: String| {
        out.push(Warning {
            level: Level::Warn,
            target: Target::Block { block },
            text,
            fix: None,
        })
    };
    let mut names: HashMap<Vec<u8>, Vec<i32>> = HashMap::new();
    for i in (0..h.sizes.len()).filter(|i| is_a(h.kind(*i), "NiAVObject")) {
        let name = read_net(h, b, i).ok().and_then(|n| h.string(n.name));
        let name = name.unwrap_or_default().to_ascii_lowercase();
        names.entry(name).or_default().push(i as i32);
    }
    for &manager in m.managers.keys() {
        let Ok(man) = read_manager(h, b, manager as usize) else {
            continue;
        };
        let next = usize::try_from(man.ctrl.next).ok();
        let next = next.filter(|n| *n < h.sizes.len() && h.kind(*n) == TARGETS);
        let targets = next.and_then(|n| read_mttc(h, b, n).ok());
        let targets: BTreeSet<i32> = targets
            .map(|t| t.1.into_iter().collect())
            .unwrap_or_default();
        let palette = usize::try_from(man.palette).ok();
        let palette = palette.and_then(|p| read_palette(h, b, p).ok());
        let palette: Option<BTreeSet<Vec<u8>>> =
            palette.map(|p| p.1.into_iter().map(|o| o.0.to_ascii_lowercase()).collect());
        let mut told: BTreeSet<&[u8]> = BTreeSet::new();
        // Tracks share their names, and a long one takes long to compare.
        let mut seen = BTreeSet::new();
        let of = |s: &&crate::ctrl::Sequence| man.sequences.contains(&(s.block as i32));
        for s in m.sequences.iter().filter(of) {
            let clip = label(s.name.as_deref().unwrap_or_default());
            for word in ["start", "end"] {
                let is = |t: &[u8]| t.eq_ignore_ascii_case(word.as_bytes());
                if !s.text_keys.iter().any(|t| t.1.as_deref().is_some_and(is)) {
                    push(
                        s.block,
                        format!("The clip {clip} has no text key \"{word}\""),
                    );
                }
            }
            for cb in &s.blocks {
                let moves = cb.ctrl_type.as_deref() == Some(TRANSFORM);
                let Some(raw) = cb.node.as_deref().filter(|_| moves) else {
                    continue;
                };
                if !seen.insert(raw.as_ptr()) || !told.insert(raw) {
                    continue;
                }
                let (key, name) = (raw.to_ascii_lowercase(), lossy(raw));
                let name = label(&name);
                let Some(node) = names.get(&key) else {
                    push(
                        s.block,
                        format!("The clip {clip} moves {name}, which isn't in the file"),
                    );
                    continue;
                };
                if !node.iter().any(|n| targets.contains(n)) {
                    push(
                        manager,
                        format!("{name} moves in {clip} and isn't in the target list of the clips"),
                    );
                }
                if palette.as_ref().is_none_or(|p| !p.contains(&key)) {
                    push(
                        manager,
                        format!(
                            "{name} moves in {clip} and isn't in the name palette of the clips"
                        ),
                    );
                }
            }
        }
        let flags = m.root_net.as_ref().and_then(|n| {
            m.extras_of(n).into_iter().find_map(|e| match e.value {
                Some(crate::extra::ExtraValue::Bsx(v)) => Some(v),
                _ => None,
            })
        });
        if !told.is_empty() && flags.is_none_or(|v| v & 1 == 0) {
            push(
                manager,
                "The mesh has clips and its BSXFlags lack Animated".into(),
            );
        }
    }
    out
}
