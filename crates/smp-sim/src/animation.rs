//! An animation file of the game, played on the skeleton.
use crate::place::{between, unit, Place, Spot, V3};
use crate::tree::{spot_of, Tree};
use nif::hkx::{clip, skeleton, Clip};

/// How long the actor takes from the rest pose into the animation.
const INTO: f32 = 0.3;

pub struct Animation {
    clip: Clip,
    /// By track, the node it moves. None: this skeleton has no such bone.
    nodes: Vec<Option<usize>>,
}

impl Animation {
    /// `pose`: the skeleton's .hkx, which tells the bones by their numbers.
    pub fn read(hkx: &[u8], pose: &[u8], tree: &Tree) -> Result<Animation, String> {
        let clip = clip(hkx).map_err(|e| e.to_string())?;
        let bones = skeleton(pose).map_err(|e| e.to_string())?.bones;
        let of = |t: usize| bones.get(clip.bone_of(t)).and_then(|b| tree.known(&b.name));
        let nodes: Vec<_> = (0..clip.tracks).map(of).collect();
        if nodes.iter().all(|n| n.is_none()) {
            return Err("it moves no bone of this skeleton".into());
        }
        Ok(Animation { clip, nodes })
    }

    pub fn seconds(&self) -> f32 {
        self.clip.duration
    }

    /// The nodes it moves, in their parents, `time` seconds after it began. Over and over.
    pub fn at(&self, tree: &Tree, time: f32) -> Result<Vec<(usize, Spot)>, String> {
        let t = if self.clip.duration > 0.0 {
            time % self.clip.duration
        } else {
            0.0
        };
        let share = (time / INTO).min(1.0);
        let moved = self
            .clip
            .locals(t)
            .into_iter()
            .zip(&self.nodes)
            .filter_map(|(l, n)| Some((l, (*n)?)));
        let one = |(mut l, n): (nif::hkx::Local, usize)| {
            let name = &tree.nodes[n].name;
            // The game takes a bone's size from the skeleton. Many clips have others, down to less than nothing.
            l.scale = [tree.nodes[n].local.scale; 3];
            let to = spot_of(l)
                .ok_or_else(|| format!("the animation has no place for {name} at {t:.2} s"))?;
            Ok((
                n,
                if share < 1.0 {
                    part(&tree.nodes[n].local, &to, share)
                } else {
                    to
                },
            ))
        };
        moved.map(one).collect()
    }
}

/// Between two places.
fn part(a: &Spot, b: &Spot, share: f32) -> Spot {
    let (a, b): (Place, Place) = (a.place(), b.place());
    let pos: V3 = std::array::from_fn(|i| a.at.pos[i] + (b.at.pos[i] - a.at.pos[i]) * share);
    let rot = unit(between(a.at.rot, b.at.rot, share));
    let m = crate::place::matrix(&crate::system::Frame { pos, rot });
    Spot {
        turn: m.map(|r| [r[0], r[1], r[2]]),
        pos,
        scale: b.scale,
    }
}
