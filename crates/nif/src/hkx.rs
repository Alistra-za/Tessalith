//! Havok's animation files (Note KZ): a skeleton, a clip as each of its tracks has it at a time, and the names that lead
//! from a project to its skeleton (Note OW). Reads the packfiles of
//! Skyrim SE alone: version 8, `hk_2010.2.0`, 64 bit. Where members are is known from the class's signature; the files don't
//! tell. Pure.
use crate::cursor::Cursor;
use crate::graph::Mat3x4;
use crate::motion::matrix;
use crate::NifError;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum HkxError {
    #[error("not a Havok file")]
    NotHkx,
    #[error("an .hkx written as XML; convert it with hkxc")]
    Xml,
    #[error("a 32 bit .hkx, for Skyrim LE; convert it with hkxc")]
    Bits32,
    #[error("an .hkx of another Havok than Skyrim's: {0}")]
    Version(String),
    #[error("no {0} in the file")]
    Nothing(&'static str),
    #[error("an additive clip, which only means something on top of another")]
    Additive,
    #[error("a clip of two actors, on a skeleton that holds both and that no file has")]
    Paired,
    #[error("{tracks} tracks, and a table for {bones} bones")]
    Tracks { tracks: usize, bones: usize },
    #[error("damaged: {why} (at {at:#x} of its data)")]
    Bad { at: usize, why: &'static str },
}

/// The place of a bone in its parent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Local {
    pub translation: [f32; 3],
    /// `x y z w`
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

impl Local {
    /// None when it is no place: a number that is none, or a turn without a length.
    pub fn matrix(&self) -> Option<Mat3x4> {
        let [x, y, z, w] = self.rotation;
        let r = matrix([w, x, y, z])?;
        let s = self.scale;
        let row = |i: usize| {
            [
                r[3 * i] * s[0],
                r[3 * i + 1] * s[1],
                r[3 * i + 2] * s[2],
                self.translation[i],
            ]
        };
        let m = [0, 1, 2].map(row);
        m.as_flattened().iter().all(|v| v.is_finite()).then_some(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    pub name: String,
    /// Always before it.
    pub parent: Option<usize>,
    pub rest: Local,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Skeleton {
    pub name: String,
    pub bones: Vec<Bone>,
}

const MOST_BONES: usize = 4_096;
const MOST_FRAMES: usize = 65_536;
const MOST_BLOCKS: usize = 4_096;

const SKELETON: (&str, u32) = ("hkaSkeleton", 0x366e_8220);
const BINDING: (&str, u32) = ("hkaAnimationBinding", 0x66ea_c971);
const SPLINE: (&str, u32) = ("hkaSplineCompressedAnimation", 0x792e_e0bb);
const INTERLEAVED: (&str, u32) = ("hkaInterleavedUncompressedAnimation", 0x930a_f031);
const WAY: (&str, u32) = ("hkaDefaultAnimatedReferenceFrame", 0x6d85_e445);
const PROJECT: (&str, u32) = ("hkbProjectStringData", 0x076a_d60a);
const CHARACTER: (&str, u32) = ("hkbCharacterStringData", 0x655b_42bc);

/// The objects of a packfile. All places count from the start of its data.
struct Pack<'a> {
    data: &'a [u8],
    /// Pointers inside of an object, and those to another one.
    local: HashMap<u32, u32>,
    global: HashMap<u32, u32>,
    /// Where each is, its class and the class's signature.
    objects: Vec<(usize, &'a [u8], u32)>,
}

fn until_zero(b: &[u8]) -> &[u8] {
    b.split(|c| *c == 0).next().unwrap_or_default()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(until_zero(b)).into_owned()
}

/// Rows of `N` numbers up to one that starts with -1.
fn table<const N: usize>(b: &[u8]) -> impl Iterator<Item = [u32; N]> + '_ {
    let rows = b.chunks_exact(4 * N).map(|r| {
        let n = r.as_chunks().0;
        std::array::from_fn(|i| u32::from_le_bytes(n[i]))
    });
    rows.take_while(|r: &[u32; N]| r[0] != u32::MAX)
}

impl<'a> Pack<'a> {
    fn open(b: &'a [u8]) -> Result<Pack<'a>, HkxError> {
        const MAGIC: [u8; 8] = [0x57, 0xE0, 0xE0, 0x57, 0x10, 0xC0, 0xC0, 0x10];
        if !b.starts_with(&MAGIC) {
            let start = b
                .strip_prefix(b"\xEF\xBB\xBF")
                .unwrap_or(b)
                .trim_ascii_start();
            return Err(match start.starts_with(b"<") {
                true => HkxError::Xml,
                false => HkxError::NotHkx,
            });
        }
        let end = |_: NifError| HkxError::Bad {
            at: 0,
            why: "it ends in its head",
        };
        let mut c = Cursor::new(b, 12);
        let version = c.u32().map_err(end)?;
        let layout = c.take(4).map_err(end)?;
        let sections = c.u32().map_err(end)?;
        let name = text(b.get(0x28..0x38).unwrap_or_default());
        if version != 8 || !name.starts_with("hk_2010.2.0") {
            return Err(HkxError::Version(format!("{name}, version {version}")));
        }
        if layout[0] == 4 {
            return Err(HkxError::Bits32);
        }
        if layout != [8, 1, 0, 1] {
            return Err(HkxError::Version(format!("{name}, layout {layout:?}")));
        }
        let mut names: &[u8] = &[];
        let mut found = None;
        for i in 0..sections.min(16) {
            let at = 0x40 + 0x30 * i as usize;
            let head = b.get(at..at + 0x30);
            let head = head.ok_or(HkxError::Bad {
                at: 0,
                why: "it ends in its head",
            })?;
            // Its start, and ends of the parts behind it, counted from there.
            let n: [u32; 7] = std::array::from_fn(|k| {
                let four = &head[20 + 4 * k..][..4];
                u32::from_le_bytes([four[0], four[1], four[2], four[3]])
            });
            let part = |from: u32, to: u32| {
                let start = n[0] as usize;
                b.get(start.checked_add(from as usize)?..start.checked_add(to as usize)?)
            };
            let bad = HkxError::Bad {
                at: 0,
                why: "a section past the end",
            };
            match until_zero(&head[..19]) {
                b"__classnames__" => names = part(0, n[1]).ok_or(bad)?,
                b"__data__" => {
                    let all = [(0, n[1]), (n[1], n[2]), (n[2], n[3]), (n[3], n[4])];
                    let [data, local, global, virt] = all.map(|(a, z)| part(a, z));
                    let (Some(data), Some(local)) = (data, local) else {
                        return Err(bad);
                    };
                    let (Some(global), Some(virt)) = (global, virt) else {
                        return Err(bad);
                    };
                    found = Some((i, data, local, global, virt));
                }
                _ => {}
            }
        }
        let Some((own, data, local, global, virt)) = found else {
            return Err(HkxError::Nothing("data"));
        };
        // A name has its signature and a 9 before it.
        let class = |at: u32| {
            let at = at as usize;
            let head = names.get(at.checked_sub(5)?..at)?;
            let sign = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
            // Many objects can have one name, which need not end.
            let long = names.get(at..)?;
            Some((until_zero(&long[..long.len().min(64)]), sign))
        };
        let objects = table::<3>(virt).filter_map(|[at, _, name]| {
            let (name, sign) = class(name)?;
            Some((at as usize, name, sign))
        });
        Ok(Pack {
            data,
            local: table::<2>(local).map(|[from, to]| (from, to)).collect(),
            global: table::<3>(global)
                .filter(|r| r[1] == own)
                .map(|[from, _, to]| (from, to))
                .collect(),
            objects: objects.collect(),
        })
    }

    /// Where the objects of a class are, in their order.
    fn all(&self, (name, sign): (&str, u32)) -> Result<Vec<usize>, HkxError> {
        let of = self.objects.iter().filter(|o| o.1 == name.as_bytes());
        let of = of.map(|(at, _, s)| match *s == sign {
            true => Ok(*at),
            false => Err(HkxError::Version(format!("{name} {s:#x}"))),
        });
        of.collect()
    }

    fn bytes(&self, at: usize, n: usize) -> Result<&'a [u8], HkxError> {
        let end = at.checked_add(n);
        end.and_then(|end| self.data.get(at..end))
            .ok_or(HkxError::Bad {
                at,
                why: "something past the end",
            })
    }
    fn u32(&self, at: usize) -> Result<u32, HkxError> {
        let b = self.bytes(at, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&self, at: usize) -> Result<f32, HkxError> {
        self.u32(at).map(f32::from_bits)
    }
    /// A count that is at most `most`.
    fn count(&self, at: usize, most: usize) -> Result<usize, HkxError> {
        let n = self.u32(at)? as usize;
        match n <= most {
            true => Ok(n),
            false => Err(HkxError::Bad {
                at,
                why: "a count that no file has",
            }),
        }
    }
    /// Empty without a pointer.
    fn string(&self, at: usize) -> String {
        let to = self.local.get(&(at as u32));
        let from = to.and_then(|to| self.data.get(*to as usize..));
        // Many bones can share one text, which the file makes as long as it likes.
        text(from.map_or(&[], |b| &b[..b.len().min(256)]))
    }
    /// The elements of an array, each of `size` bytes, and where they start.
    fn array(&self, at: usize, size: usize) -> Result<(usize, &'a [u8]), HkxError> {
        let n = self.u32(at + 8)? as usize;
        if n == 0 {
            return Ok((0, &[]));
        }
        let Some(to) = self.local.get(&(at as u32)) else {
            return Err(HkxError::Bad {
                at,
                why: "an array without its elements",
            });
        };
        let long = n.saturating_mul(size);
        Ok((*to as usize, self.bytes(*to as usize, long)?))
    }
    fn i16s(&self, at: usize) -> Result<Vec<i16>, HkxError> {
        let b = self.array(at, 2)?.1.as_chunks().0;
        Ok(b.iter().map(|x| i16::from_le_bytes(*x)).collect())
    }
    fn u32s(&self, at: usize) -> Result<Vec<u32>, HkxError> {
        let b = self.array(at, 4)?.1.as_chunks().0;
        Ok(b.iter().map(|x| u32::from_le_bytes(*x)).collect())
    }
    /// Places of 48 bytes: three times four numbers.
    fn locals(&self, at: usize) -> Result<Vec<Local>, HkxError> {
        let of = |b: &[u8; 48]| {
            let n = b.as_chunks::<4>().0;
            let f = |i: usize| f32::from_le_bytes(n[i]);
            Local {
                translation: [f(0), f(1), f(2)],
                rotation: [f(4), f(5), f(6), f(7)],
                scale: [f(8), f(9), f(10)],
            }
        };
        Ok(self.array(at, 48)?.1.as_chunks().0.iter().map(of).collect())
    }
}

/// The first skeleton of the file: the animations' own. A second one is that of the ragdoll.
pub fn skeleton(b: &[u8]) -> Result<Skeleton, HkxError> {
    let p = Pack::open(b)?;
    let at = *p
        .all(SKELETON)?
        .first()
        .ok_or(HkxError::Nothing("skeleton"))?;
    let parents = p.i16s(at + 24)?;
    let (names, bones) = p.array(at + 40, 16)?;
    let rest = p.locals(at + 56)?;
    let n = bones.len() / 16;
    if n > MOST_BONES || parents.len() != n || rest.len() != n {
        return Err(HkxError::Bad {
            at,
            why: "bones, parents and places that don't fit",
        });
    }
    let bone = |(i, (rest, parent)): (usize, (Local, i16))| {
        let parent = usize::try_from(parent).ok();
        if parent.is_some_and(|p| p >= i) {
            return Err(HkxError::Bad {
                at,
                why: "a bone that stands before its parent",
            });
        }
        Ok(Bone {
            name: p.string(names + 16 * i),
            parent,
            rest,
        })
    };
    let bones = rest.into_iter().zip(parents).enumerate().map(bone);
    Ok(Skeleton {
        name: p.string(at + 16),
        bones: bones.collect::<Result<_, _>>()?,
    })
}

/// The first character file that a project file names, as it names it: from the project's folder.
pub fn character(b: &[u8]) -> Result<String, HkxError> {
    let p = Pack::open(b)?;
    let at = p.all(PROJECT)?.first().copied();
    let at = at.ok_or(HkxError::Nothing("project"))?;
    // `characterFilenames`: an array of pointers to texts.
    let (to, names) = p.array(at + 48, 8)?;
    let first = (!names.is_empty()).then(|| p.string(to));
    let first = first.filter(|name| !name.is_empty());
    first.ok_or(HkxError::Nothing("character"))
}

/// The skeleton that a character file names for its animations, from the project's folder.
pub fn rig(b: &[u8]) -> Result<String, HkxError> {
    let p = Pack::open(b)?;
    let at = p.all(CHARACTER)?.first().copied();
    let at = at.ok_or(HkxError::Nothing("character"))?;
    // `rigName`
    let name = p.string(at + 168);
    match name.is_empty() {
        true => Err(HkxError::Nothing("skeleton name")),
        false => Ok(name),
    }
}

/// A value that is fixed, or a curve over the frames of its block.
#[derive(Debug, Clone, PartialEq)]
enum Curve<const N: usize> {
    Fixed([f32; N]),
    Spline {
        degree: usize,
        /// Frames; one more than points and degree together.
        knots: Vec<u8>,
        points: Vec<[f32; N]>,
    },
}

impl<const N: usize> Curve<N> {
    fn at(&self, t: f32) -> [f32; N] {
        let (degree, knots, points) = match self {
            Curve::Fixed(v) => return *v,
            Curve::Spline {
                degree,
                knots,
                points,
            } => (*degree, knots, points),
        };
        let knot = |i: usize| f32::from(knots[i]);
        // The last part that has begun; the end belongs to the last one.
        let part = (degree..points.len()).rfind(|i| knot(*i) <= t);
        let part = part.unwrap_or(degree);
        // The shares of the points from `part - degree` to `part`, by the rule of de Boor and Cox.
        let mut share = [0.0; MOST_DEGREE + 1];
        share[0] = 1.0;
        for i in 1..=degree {
            for j in (0..i).rev() {
                let wide = knot(part + i - j) - knot(part - j);
                let a = if wide == 0.0 {
                    0.0
                } else {
                    (t - knot(part - j)) / wide
                };
                let x = share[j] * a;
                share[j + 1] += share[j] - x;
                share[j] = x;
            }
        }
        std::array::from_fn(|k| (0..=degree).map(|i| points[part - i][k] * share[i]).sum())
    }
}

/// The game's are 1 and 3.
const MOST_DEGREE: usize = 3;

#[derive(Debug, Clone, PartialEq)]
struct Track {
    translation: Curve<3>,
    rotation: Curve<4>,
    scale: Curve<3>,
}

#[derive(Debug, Clone, PartialEq)]
enum Frames {
    /// Blocks of frames, of which each starts with the last frame of the one before.
    Splines {
        long: usize,
        blocks: Vec<Vec<Track>>,
    },
    /// Each track of a frame, frame by frame.
    Plain(Vec<Local>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// Seconds.
    pub duration: f32,
    pub frames: usize,
    pub tracks: usize,
    /// The name of the skeleton it was made for; empty when it has none.
    pub skeleton: String,
    /// It moves over the ground, which is held apart from the bones and left out of [`Clip::locals`].
    pub ground: bool,
    /// The bone of each track; empty when they are the skeleton's in order.
    bones: Vec<usize>,
    of: Frames,
}

/// The first animation of the file.
pub fn clip(b: &[u8]) -> Result<Clip, HkxError> {
    let p = Pack::open(b)?;
    let (splines, plain) = (p.all(SPLINE)?, p.all(INTERLEAVED)?);
    let bindings = p.all(BINDING)?;
    let to = |at: &usize| {
        let to = (*at as u32).checked_add(24);
        to.and_then(|at| p.global.get(&at)).map(|to| *to as usize)
    };
    let known = |at: &usize| splines.contains(at) || plain.contains(at);
    let binding = bindings.iter().find(|b| to(b).is_some_and(|at| known(&at)));
    let at = binding.and_then(to);
    let at = at.or(splines.first().or(plain.first()).copied());
    let at = at.ok_or(HkxError::Nothing("clip"))?;
    let duration = p.f32(at + 20)?;
    let tracks = p.count(at + 24, MOST_BONES)?;
    if !(0.0..=1e6).contains(&duration) {
        return Err(HkxError::Bad {
            at,
            why: "a length that is none",
        });
    }
    let (mut bones, mut skeleton) = (vec![], String::new());
    if let Some(b) = binding {
        if p.bytes(b + 64, 1)?[0] != 0 {
            return Err(HkxError::Additive);
        }
        skeleton = p.string(b + 16);
        if skeleton == "PairedRoot" {
            return Err(HkxError::Paired);
        }
        let table = p.i16s(b + 32)?;
        let known = table.iter().filter_map(|i| usize::try_from(*i).ok());
        bones = known.collect();
        if !table.is_empty() && bones.len() != tracks {
            return Err(HkxError::Tracks {
                tracks,
                bones: table.len(),
            });
        }
    }
    let (frames, of) = match plain.contains(&at) {
        true => {
            let all = p.locals(at + 56)?;
            let frames = all.len().checked_div(tracks).unwrap_or(1);
            if frames == 0 || frames > MOST_FRAMES || frames * tracks != all.len() {
                return Err(HkxError::Bad {
                    at,
                    why: "frames that don't fit the tracks",
                });
            }
            (frames, Frames::Plain(all))
        }
        false => spline_frames(&p, at, tracks)?,
    };
    Ok(Clip {
        duration,
        frames,
        tracks,
        skeleton,
        ground: moves(&p, at),
        bones,
        of,
    })
}

/// Whether a clip goes over the ground. Most clips of mods that hold a way stand still in it. One that can't be read may
/// move.
fn moves(p: &Pack, clip: usize) -> bool {
    let Some(to) = p.global.get(&(clip as u32 + 32)) else {
        return false;
    };
    let read = || {
        let at = p
            .all(WAY)
            .ok()?
            .into_iter()
            .find(|at| at == &(*to as usize))?;
        // x, y, z and the turn of each moment.
        let all = p.array(at + 56, 16).ok()?.1.as_chunks::<4>().0;
        let all: Vec<f32> = all.iter().map(|b| f32::from_le_bytes(*b)).collect();
        let near =
            |(i, v): (usize, &f32)| (v - all[i % 4]).abs() <= if i % 4 == 3 { 0.001 } else { 0.1 };
        Some(!all.iter().enumerate().all(near))
    };
    read().unwrap_or(true)
}

fn spline_frames(p: &Pack, at: usize, tracks: usize) -> Result<(usize, Frames), HkxError> {
    let bad = |why| HkxError::Bad { at, why };
    let floats = p.count(at + 28, MOST_BONES)?;
    let frames = p.count(at + 56, MOST_FRAMES)?;
    let n = p.count(at + 60, MOST_BLOCKS)?;
    let long = p.count(at + 64, 256)?;
    let starts = p.u32s(at + 88)?;
    let data = p.array(at + 152, 1)?.1;
    // Each block but the first repeats a frame.
    let steps = long.checked_sub(1).filter(|s| *s > 0);
    let steps = steps.ok_or_else(|| bad("blocks without frames"))?;
    // A few of mods have one more, which nothing plays.
    let needed = frames.saturating_sub(1).div_ceil(steps).max(1);
    if frames == 0 || starts.len() != n || n < needed {
        return Err(bad("blocks that don't fit the frames"));
    }
    let mut blocks = vec![];
    let mut end = 0;
    for start in starts.into_iter().take(needed) {
        // So that no byte is read twice, and the file's size limits what is made of it.
        if (start as usize) < end {
            return Err(bad("blocks that lie in each other"));
        }
        let (tracks, stop) = block(data, start as usize, tracks, floats)?;
        blocks.push(tracks);
        end = stop;
    }
    Ok((
        frames,
        Frames::Splines {
            long: steps,
            blocks,
        },
    ))
}

/// Reads a block. Its parts lie at multiples of their size, counted from its start.
struct Bits<'a> {
    c: Cursor<'a>,
    start: usize,
}

impl<'a> Bits<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], HkxError> {
        let at = self.c.pos();
        self.c.take(n).map_err(|_| HkxError::Bad {
            at,
            why: "a track past the end",
        })
    }
    fn to(&mut self, size: usize) -> Result<(), HkxError> {
        let past = (self.c.pos() - self.start) % size;
        self.take(if past == 0 { 0 } else { size - past })
            .map(|_| ())
    }
    fn f32(&mut self) -> Result<f32, HkxError> {
        let b = self.take(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// How many points a curve has, its degree and its knots.
    fn curve(&mut self) -> Result<(usize, usize, Vec<u8>), HkxError> {
        let at = self.c.pos();
        let head = self.take(3)?;
        let n = usize::from(u16::from_le_bytes([head[0], head[1]])) + 1;
        let degree = usize::from(head[2]);
        if !(1..=MOST_DEGREE).contains(&degree) || n <= degree {
            return Err(HkxError::Bad {
                at,
                why: "a curve that no file has",
            });
        }
        Ok((n, degree, self.take(n + degree + 1)?.to_vec()))
    }

    /// A translation or a scale. The low half of `kinds` has the axes that are fixed, the high half those that move; the
    /// others are `none`.
    fn three(&mut self, kinds: u8, wide: bool, none: f32) -> Result<Curve<3>, HkxError> {
        let moves = |a: usize| kinds >> (4 + a) & 1 == 1;
        let any = (0..3).any(moves);
        let curve = if any { Some(self.curve()?) } else { None };
        self.to(4)?;
        // The lowest value and the whole range of those that move.
        let (mut low, mut range) = ([none; 3], [0.0; 3]);
        for a in 0..3 {
            if moves(a) {
                low[a] = self.f32()?;
                range[a] = self.f32()? - low[a];
            } else if kinds >> a & 1 == 1 {
                low[a] = self.f32()?;
            }
        }
        let Some((n, degree, knots)) = curve else {
            return Ok(Curve::Fixed(low));
        };
        let mut points = vec![];
        for _ in 0..n {
            let mut v = low;
            for a in (0..3).filter(|a| moves(*a)) {
                let part = match wide {
                    true => {
                        let b = self.take(2)?;
                        f32::from(u16::from_le_bytes([b[0], b[1]])) / 65535.0
                    }
                    false => f32::from(self.take(1)?[0]) / 255.0,
                };
                v[a] += range[a] * part;
            }
            points.push(v);
        }
        self.to(4)?;
        Ok(Curve::Spline {
            degree,
            knots,
            points,
        })
    }

    fn turn(&mut self, kinds: u8, form: u8) -> Result<Curve<4>, HkxError> {
        let at = self.c.pos();
        let (size, align) = match form {
            1 => (5, 1),
            2 => (6, 2),
            5 => (16, 4),
            _ if kinds == 0 => (0, 1),
            _ => {
                return Err(HkxError::Bad {
                    at,
                    why: "a kind of rotation that no file has",
                })
            }
        };
        let out = if kinds & 0xF0 != 0 {
            let (n, degree, knots) = self.curve()?;
            self.to(align)?;
            let points = (0..n).map(|_| self.take(size).map(quaternion));
            let points = points.collect::<Result<_, _>>()?;
            Curve::Spline {
                degree,
                knots,
                points,
            }
        } else if kinds != 0 {
            self.to(align)?;
            Curve::Fixed(quaternion(self.take(size)?))
        } else {
            Curve::Fixed([0.0, 0.0, 0.0, 1.0])
        };
        self.to(4)?;
        Ok(out)
    }
}

/// Of 5, 6 or 16 bytes. The short ones leave out the largest number, whose place and sign they have.
fn quaternion(b: &[u8]) -> [f32; 4] {
    let (three, place, minus) = match *b {
        [a, c, d, e, f] => {
            let all = u64::from_le_bytes([a, c, d, e, f, 0, 0, 0]);
            // 2047, not the 2049 of other readers: with it the turns are those of Havok's own code.
            let v = [0, 12, 24].map(|s| (all >> s & 0xFFF) as f32 - 2047.0);
            let v = v.map(|v| v * 0.000_345_436);
            (v, (all >> 36 & 3) as usize, all >> 38 & 1 == 1)
        }
        [a, c, d, e, f, g] => {
            let n = [[a, c], [d, e], [f, g]].map(u16::from_le_bytes);
            let v = n.map(|n| (f32::from(n & 0x7FFF) - 16383.0) * 0.000_043_161);
            let place = usize::from(n[1] >> 15) << 1 | usize::from(n[0] >> 15);
            (v, place, n[2] >> 15 == 1)
        }
        _ => {
            let n = b.as_chunks::<4>().0;
            return std::array::from_fn(|i| n.get(i).map_or(0.0, |v| f32::from_le_bytes(*v)));
        }
    };
    let rest = 1.0 - three.iter().map(|v| v * v).sum::<f32>();
    let large = rest.max(0.0).sqrt() * if minus { -1.0 } else { 1.0 };
    let mut small = three.into_iter();
    std::array::from_fn(|i| match i == place {
        true => large,
        false => small.next().unwrap_or(0.0),
    })
}

/// The tracks of the block at `start`, and where they end.
fn block(
    data: &[u8],
    start: usize,
    tracks: usize,
    floats: usize,
) -> Result<(Vec<Track>, usize), HkxError> {
    let mut b = Bits {
        c: Cursor::new(data, start),
        start,
    };
    let kinds = b.take(4 * tracks)?.as_chunks::<4>().0;
    b.take(floats)?;
    b.to(4)?;
    let mut out = Vec::with_capacity(tracks);
    for [form, translation, rotation, scale] in kinds {
        out.push(Track {
            translation: b.three(*translation, form & 3 != 0, 0.0)?,
            rotation: b.turn(*rotation, form >> 2 & 15)?,
            scale: b.three(*scale, form >> 6 != 0, 1.0)?,
        });
    }
    Ok((out, b.c.pos()))
}

impl Clip {
    /// Which bone of the skeleton a track moves.
    pub fn bone_of(&self, track: usize) -> usize {
        self.bones.get(track).copied().unwrap_or(track)
    }

    /// Each track's place at `t` seconds; before the start and behind the end it stands still. A place can hold numbers
    /// that are none: see [`Local::matrix`].
    pub fn locals(&self, t: f32) -> Vec<Local> {
        let last = (self.frames - 1) as f32;
        let part = if self.duration > 0.0 {
            t / self.duration
        } else {
            0.0
        };
        let frame = if part > 0.0 {
            part.min(1.0) * last
        } else {
            0.0
        };
        match &self.of {
            Frames::Splines { long, blocks } => {
                let i = (frame as usize / long).min(blocks.len() - 1);
                let t = frame - (i * long) as f32;
                let of = |k: &Track| Local {
                    translation: k.translation.at(t),
                    rotation: k.rotation.at(t),
                    scale: k.scale.at(t),
                };
                blocks[i].iter().map(of).collect()
            }
            Frames::Plain(all) => {
                let first = (frame as usize).min(self.frames - 1);
                let next = (first + 1).min(self.frames - 1);
                let x = frame - first as f32;
                let row = |i: usize| all[i * self.tracks..][..self.tracks].iter();
                let of = |(a, b): (&Local, &Local)| mix(a, b, x);
                row(first).zip(row(next)).map(of).collect()
            }
        }
    }
}

fn mix(a: &Local, b: &Local, x: f32) -> Local {
    // The next frame may hold numbers that are none.
    if x == 0.0 {
        return *a;
    }
    let part = |a: f32, b: f32| a + (b - a) * x;
    let dot: f32 = a.rotation.iter().zip(b.rotation).map(|(a, b)| a * b).sum();
    // The short way.
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    Local {
        translation: [0, 1, 2].map(|i| part(a.translation[i], b.translation[i])),
        rotation: [0, 1, 2, 3].map(|i| part(a.rotation[i], sign * b.rotation[i])),
        scale: [0, 1, 2].map(|i| part(a.scale[i], b.scale[i])),
    }
}
