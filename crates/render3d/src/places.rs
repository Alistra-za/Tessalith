//! Where the shapes of a mesh are while its nodes move (Note KU): one way for `render`, the app and an animation's pose.
use crate::material::BONES;
use crate::parse::{ParsedNif, ShapeId};
use crate::Place;
use nif::collision::Kind;
use nif::geom::{read_skin, Skin};
use nif::graph::{mul, place, read_graph, world, Mat3x4, NodeGraph};
use nif::header::Header;
use nif::motion::Pose;
use std::sync::Arc;

/// What a file says about the places of its shapes, read once.
pub struct Rig {
    /// The nodes at rest.
    pub graph: NodeGraph,
    parts: Vec<Part>,
    /// What stays at rest, one line each.
    pub notes: Vec<String>,
}

struct Part {
    id: ShapeId,
    /// The block that moves: the shape, or the node of a body.
    at: u32,
    /// Where it was loaded.
    rest: Mat3x4,
    /// Its own transform; None when it stays at rest.
    own: Option<Mat3x4>,
    skin: Option<Skin>,
    /// It never counts as hidden here. A shape that is so at rest: its material says so, and can be asked to show it.
    /// Collision: it is there all the same.
    hidden: bool,
}

impl Rig {
    /// `parsed` is of the same bytes.
    pub fn new(h: &Header, b: &[u8], parsed: &ParsedNif) -> Rig {
        let graph = read_graph(h, b);
        let mut notes = vec![];
        let lit = parsed.shapes.iter();
        let lit = lit.map(|s| (s.id, &s.name, s.world, s.material.skinned));
        let fx = parsed.effects.iter();
        let fx = fx.map(|e| (e.id, &e.name, e.world, e.state.skinned));
        let part = |(id, name, rest, skinned): (ShapeId, &Arc<str>, Mat3x4, bool)| {
            let mut part = Part {
                id,
                at: id.0,
                rest,
                own: None,
                skin: None,
                hidden: nif::graph::hidden(&graph, h, b, id.0),
            };
            if !skinned {
                // The place of a block without nodes is its own transform.
                let bare = NodeGraph::default();
                part.own = place(&bare, h, b, id.0);
                return part;
            }
            let why = match read_skin(h, b, id.0 as usize) {
                Ok(Some(s)) if s.bones.len() > BONES => "it has more than 80 bones".to_string(),
                Ok(Some(s)) if !s.bones.iter().all(|n| known(&graph, *n)) => {
                    "its bones are not in the mesh".into()
                }
                Ok(s) => {
                    part.skin = s;
                    return part;
                }
                Err(e) => e.to_string(),
            };
            let name = nif::text::label(name);
            notes.push(format!(
                "{name}: stays as it is while the mesh moves, {why}"
            ));
            part
        };
        let bodies = parsed.collision.iter().map(|c| Part {
            id: c.id,
            at: c.body.node,
            rest: c.world,
            // The others stand still, or go where physics takes them.
            own: (c.body.kind == Kind::Animated)
                .then(|| place(&NodeGraph::default(), h, b, c.body.node))
                .flatten(),
            skin: None,
            hidden: true,
        });
        let parts = lit.chain(fx).map(part).chain(bodies).collect();
        Rig {
            graph,
            parts,
            notes,
        }
    }

    /// The nodes that skins hang on.
    pub fn bones(&self) -> impl Iterator<Item = u32> + '_ {
        let skins = self.parts.iter().filter_map(|p| p.skin.as_ref());
        skins.flat_map(|s| s.bones.iter().map(|n| *n as u32))
    }

    /// Where every shape and body is in `pose`, a pose of [`Rig::graph`].
    pub fn places(&self, pose: &Pose) -> Vec<Place> {
        let g = &pose.graph;
        let of = |p: &Part| {
            let node = |n: &i32| *n as u32;
            let at = |(n, to_bone): (&i32, &Mat3x4)| {
                let place = g.local.get(&node(n)).map(|own| world(g, node(n), own));
                place.map_or(p.rest, |place| mul(&place, to_bone))
            };
            let bones = p.skin.as_ref();
            let bones = bones.map(|s| s.bones.iter().zip(&s.to_bone).map(at).collect());
            // Mods have tracks on shapes: the pose has those among its nodes.
            let own = p.own.map(|own| *g.local.get(&p.at).unwrap_or(&own));
            Place {
                id: p.id,
                world: own.map_or(p.rest, |own| world(g, p.at, &own)),
                hidden: pose.hides(p.at) && !p.hidden,
                bones: bones.map(|b: Vec<Mat3x4>| Arc::new(b)),
            }
        };
        self.parts.iter().map(of).collect()
    }
}

fn known(g: &NodeGraph, node: i32) -> bool {
    u32::try_from(node).is_ok_and(|n| g.local.contains_key(&n))
}
