//! What `render --pose` shows: a skeleton's bones as an animation file has them, and the nodes of a mesh that follow
//! them (Note KZ).
use super::files::{any_file, is_nif, Input};
use super::guarded;
use super::out::usage;
use super::rows::Usage;
use super::sources::Sources;
use nif::graph::{mul, read_graph, Mat3x4, NodeGraph, IDENTITY, MAX_DEPTH};
use nif::header::Header;
use nif::hkx::{self, Clip};
use nif::motion::Pose;
use nif::net::read_net;
use nif::text::label;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

struct Bone {
    name: String,
    /// Always before it.
    parent: Option<usize>,
    rest: Mat3x4,
}

/// A clip on its skeleton.
pub(super) struct Posed {
    clip: Clip,
    /// Those of the .hkx, which the clip counts, then those that the .nif alone has.
    bones: Vec<Bone>,
    /// By [`key`]; the first of two with one name.
    of_name: HashMap<String, usize>,
    /// The file name of the skeleton.
    pub skeleton: String,
    pub notes: Vec<String>,
}

/// The game compares names without their case.
fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn file_name(f: &Input) -> String {
    let name = f.path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Names for a message, the first ten of them.
fn listed(names: &[String]) -> String {
    let (first, more) = names.split_at(names.len().min(10));
    let first: Vec<_> = first.iter().map(|n| label(n)).collect();
    match more.len() {
        0 => first.join(", "),
        more => format!("{} and {more} more", first.join(", ")),
    }
}

/// What `of` finds in the file; the error names it.
fn read<T>(f: &Input, of: impl FnOnce(&[u8]) -> Result<T, String>) -> Result<T, Usage> {
    let read = f.read().and_then(|b| guarded(|| of(&b)));
    read.or_else(|e| usage(format!("{}: {e}", f.path.display())))
}

/// `n` and the nodes above it. They can form a ring.
fn upward(g: &NodeGraph, n: u32) -> impl Iterator<Item = u32> + '_ {
    std::iter::successors(Some(n), |n| g.parent.get(n).copied()).take(MAX_DEPTH + 1)
}

/// The names of the nodes that have one.
fn names(h: &Header, b: &[u8], g: &NodeGraph) -> BTreeMap<u32, String> {
    let name = |n: &u32| {
        let net = read_net(h, b, *n as usize).ok()?;
        let name = h.string(net.name).filter(|name| !name.is_empty())?;
        // Many nodes can share one text, which the file makes as long as it likes.
        let name = &name[..name.len().min(256)];
        Some((*n, String::from_utf8_lossy(name).into_owned()))
    };
    g.local.keys().filter_map(name).collect()
}

impl Posed {
    /// `at`: the times that are asked for.
    pub fn load(
        [clip, skeleton]: [&Path; 2],
        at: &[Option<f32>],
        sources: &Sources,
    ) -> Result<Posed, Usage> {
        if is_nif(skeleton) {
            return usage(format!(
                "{}: name the skeleton's .hkx; a .nif of the same name beside it is read too",
                skeleton.display()
            ));
        }
        let (own, from) = (any_file(clip, sources)?, any_file(skeleton, sources)?);
        let clip = read(&own, |b| hkx::clip(b).map_err(|e| e.to_string()))?;
        let tree = read(&from, |b| hkx::skeleton(b).map_err(|e| e.to_string()))?;
        let mut p = Posed {
            clip,
            bones: vec![],
            of_name: HashMap::new(),
            skeleton: file_name(&from),
            notes: vec![],
        };
        let mut nowhere = vec![];
        for b in tree.bones {
            let rest = b.rest.matrix();
            if rest.is_none() {
                nowhere.push(b.name.clone());
            }
            p.add(b.name, b.parent, rest.unwrap_or(IDENTITY));
        }
        let (tracks, bones) = (p.clip.tracks, p.bones.len());
        if (0..tracks).any(|t| p.clip.bone_of(t) >= bones) {
            return usage(format!(
                "{}: {tracks} tracks, but {} has {bones} bones: they belong to two creatures",
                own.path.display(),
                p.skeleton
            ));
        }
        let mut told = format!(
            "posed by {}: {:.3} s, {} frames, {tracks} tracks for the {bones} bones of {}",
            file_name(&own),
            p.clip.duration,
            p.clip.frames,
            p.skeleton
        );
        let beside = from.beside("nif", sources);
        if let Some(nif) = beside.or_else(|e| usage(format!("{}: {e}", from.path.display())))? {
            read(&nif, |b| p.join(b))?;
            let more = p.bones.len() - bones;
            told = format!("{told}, and {more} more of {}", nif.path.display());
        }
        p.notes.push(told);
        let (made, own) = (&p.clip.skeleton, &tree.name);
        if !made.is_empty() && !made.eq_ignore_ascii_case(own) {
            p.notes.push(format!(
                "the clip was made for a skeleton named {}, and this one is {}: if they are two creatures, the picture is \
                 wrong",
                label(made),
                label(own)
            ));
        }
        let (long, frames) = (p.clip.duration, p.clip.frames);
        let off = |held: &f32| (held - long).abs() * (frames - 1) as f32 > *held;
        if let Some(held) = p.clip.held.filter(off) {
            p.notes.push(format!(
                "its frames last {held:.3} s by their own time, and the clip {long:.3} s: they are spread over the clip, which \
                 the game may not do"
            ));
        }
        if p.clip.ground {
            let way =
                "a way over the ground is held apart from the bones and left out, if there is one";
            p.notes.push(way.into());
        }
        if !nowhere.is_empty() {
            p.notes.push(format!(
                "bones that have no place in {} itself, put where the bone above them is: {}",
                p.skeleton,
                listed(&nowhere)
            ));
        }
        let mut without: Vec<String> = vec![];
        for t in at {
            for (track, place) in p.clip.locals(t.unwrap_or(0.0)).iter().enumerate() {
                let name = &p.bones[p.clip.bone_of(track)].name;
                if place.matrix().is_none() && !without.contains(name) {
                    without.push(name.clone());
                }
            }
        }
        if !without.is_empty() {
            p.notes.push(format!(
                "bones left at rest, because their place in the clip is no number: {}",
                listed(&without)
            ));
        }
        Ok(p)
    }

    fn add(&mut self, name: String, parent: Option<usize>, rest: Mat3x4) -> usize {
        let i = self.bones.len();
        self.of_name.entry(key(&name)).or_insert(i);
        self.bones.push(Bone { name, parent, rest });
        i
    }

    /// Adds the bones that the .nif `b` alone has, each below the bone it has there. Its root is the scene.
    fn join(&mut self, b: &[u8]) -> Result<(), String> {
        let h = Header::parse(b).map_err(|e| e.to_string())?;
        let g = read_graph(&h, b);
        let names = names(&h, b, &g);
        let mut bone_of: HashMap<u32, usize> = HashMap::new();
        // Parents first.
        let above = |n: &u32| upward(&g, *n).count();
        let mut nodes: Vec<(usize, u32)> = g.local.keys().map(|n| (above(n), *n)).collect();
        nodes.sort_unstable();
        for (_, n) in nodes.into_iter().filter(|(above, _)| *above > 1) {
            let name = names.get(&n).cloned().unwrap_or_default();
            let known = self.of_name.get(&key(&name)).copied();
            let i = known.filter(|_| !name.is_empty()).unwrap_or_else(|| {
                let parent = g.parent.get(&n).and_then(|p| bone_of.get(p)).copied();
                self.add(name, parent, g.local[&n])
            });
            bone_of.insert(n, i);
        }
        Ok(())
    }

    /// Seconds.
    pub fn stop(&self) -> f32 {
        self.clip.duration
    }

    /// Where each bone is at `t`, from the skeleton's root.
    fn bones(&self, t: f32) -> Vec<Mat3x4> {
        let mut own: Vec<Mat3x4> = self.bones.iter().map(|b| b.rest).collect();
        for (track, place) in self.clip.locals(t).iter().enumerate() {
            if let Some(m) = place.matrix() {
                own[self.clip.bone_of(track)] = m;
            }
        }
        for i in 0..own.len() {
            if let Some(p) = self.bones[i].parent {
                own[i] = mul(&own[p], &own[i]);
            }
        }
        own
    }

    /// Which nodes of a mesh are bones, and what to tell of those in `used` that aren't.
    pub fn follow(
        &self,
        h: &Header,
        b: &[u8],
        g: &NodeGraph,
        used: impl Iterator<Item = u32>,
    ) -> (Vec<(u32, usize)>, Vec<String>) {
        let names = names(h, b, g);
        let bone = |n: &u32| self.of_name.get(&key(names.get(n)?)).copied();
        let nodes: Vec<(u32, usize)> = g
            .local
            .keys()
            .filter_map(|n| Some((*n, bone(n)?)))
            .collect();
        let (mut along, mut still) = (vec![], vec![]);
        for n in used.filter(|n| bone(n).is_none()) {
            let to = if upward(g, n).any(|n| bone(&n).is_some()) {
                &mut along
            } else {
                &mut still
            };
            let name = names.get(&n).cloned().unwrap_or(format!("#{n}"));
            if !to.contains(&name) {
                to.push(name);
            }
        }
        let mut notes = vec![];
        if !along.is_empty() {
            notes.push(format!(
                "bones that {} lacks, moved with the bone above them: {}",
                self.skeleton,
                listed(&along)
            ));
        }
        if !still.is_empty() {
            notes.push(format!(
                "bones that {} lacks, left at rest, so what hangs on them isn't as in the game: {}",
                self.skeleton,
                listed(&still)
            ));
        }
        (nodes, notes)
    }

    /// The mesh with its `nodes` where their bones are at `t`.
    pub fn pose(&self, rest: &NodeGraph, nodes: &[(u32, usize)], t: f32) -> Pose {
        let bones = self.bones(t);
        let mut graph = rest.clone();
        for (node, bone) in nodes {
            graph.parent.remove(node);
            graph.local.insert(*node, bones[*bone]);
        }
        // A clip of a skeleton hides nothing, and what the file hides `Rig` knows.
        Pose {
            graph,
            hidden: BTreeSet::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_ends_after_ten() {
        let names: Vec<String> = (0..12).map(|i| i.to_string()).collect();
        assert_eq!(listed(&names[..2]), "0, 1");
        assert_eq!(listed(&names[..10]), "0, 1, 2, 3, 4, 5, 6, 7, 8, 9");
        assert!(listed(&names).ends_with("8, 9 and 2 more"));
    }
}
