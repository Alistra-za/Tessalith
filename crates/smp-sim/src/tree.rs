//! The actor's nodes: the skeleton in its rest pose, and what a mesh adds to it.
use crate::limits::{MESH_POINTS, SHAPE_BONES};
use crate::place::{Place, Spot};
use crate::touch::{Point, SkinBone};
use nif::cursor::Cursor;
use nif::extra::ExtraValue;
use nif::geom::{read_av_head, read_shape, read_skin, Skin};
use nif::graph::{hidden, read_graph, NodeGraph};
use nif::header::Header;
use nif::net::read_net;
use std::collections::HashMap;

/// `BSLightingShaderType` of skin that takes the actor's tint.
pub const SKIN: u32 = 5;

/// Physics hangs below this node; the skeleton file's own root is not looked at.
const TOP: &str = "NPC";

#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub local: Spot,
    /// A mesh brought it. The game puts a prefix before its name.
    pub added: bool,
}

#[derive(Clone)]
pub struct Tree {
    pub nodes: Vec<Node>,
    /// The skeleton's own nodes below "NPC" and itself. Names count without case, and the first one of a name wins.
    known: HashMap<String, usize>,
}

/// What a mesh is to its physics file.
#[derive(Default)]
pub struct Part {
    renamed: HashMap<String, usize>,
    /// By block of the mesh.
    blocks: HashMap<u32, usize>,
    /// By name.
    shapes: HashMap<String, Shape>,
    /// The physics file the mesh names.
    pub physics: Option<String>,
}

/// A skinned shape.
pub struct Shape {
    /// What moves it.
    pub nodes: Vec<usize>,
    pub touch: Result<Surface, String>,
}

/// A skinned shape that has a shader and isn't hidden.
pub struct Drawn {
    pub name: String,
    /// Its shader is the one for skin. Many outfits bring their own body.
    pub skin: bool,
    /// Why the game doesn't show it all the same: collision shapes are made that way.
    pub unseen: Option<&'static str>,
    pub shape: Shape,
}

/// What collision needs of it.
pub struct Surface {
    /// By `Shape::nodes`. Their bodies aren't known yet.
    pub bones: Vec<SkinBone>,
    pub points: Vec<Point>,
    pub triangles: Vec<[u32; 3]>,
}

/// A bone's place in a file of Havok's.
pub fn spot_of(mut l: nif::hkx::Local) -> Option<Spot> {
    // The plugin takes the first of the three.
    let scale = l.scale[0];
    l.scale = [1.0; 3];
    let spot = Spot {
        turn: l.matrix()?.map(|r| [r[0], r[1], r[2]]),
        pos: l.translation,
        scale,
    };
    (spot.is_finite() && scale > 1e-6).then_some(spot)
}

fn few_bones(skin: &Skin) -> Result<(), String> {
    if skin.bones.len() > SHAPE_BONES {
        return Err(format!(
            "a shape of it hangs on more than {SHAPE_BONES} bones"
        ));
    }
    Ok(())
}

fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

impl Part {
    /// None when the mesh has no such skinned shape.
    pub fn shape(&self, name: &str) -> Option<&Shape> {
        self.shapes.get(&key(name))
    }

    /// The node that the mesh's `block` became. Two nodes of one name are two here, while a name finds only the first.
    pub fn node(&self, block: u32) -> Option<usize> {
        self.blocks.get(&block).copied()
    }

    /// The nodes it brought, as physics finds them.
    pub fn brought(&self) -> impl Iterator<Item = usize> + '_ {
        self.renamed.values().copied()
    }
}

struct File<'a> {
    bytes: &'a [u8],
    header: Header,
    graph: NodeGraph,
    children: HashMap<Option<u32>, Vec<u32>>,
}

impl<'a> File<'a> {
    fn read(bytes: &'a [u8]) -> Result<File<'a>, String> {
        let header = Header::parse(bytes).map_err(|e| e.to_string())?;
        let graph = read_graph(&header, bytes);
        if let Some(p) = graph.problems.first() {
            return Err(p.clone());
        }
        let mut children: HashMap<_, Vec<u32>> = HashMap::new();
        for n in graph.local.keys() {
            children
                .entry(graph.parent.get(n).copied())
                .or_default()
                .push(*n);
        }
        children.values_mut().for_each(|c| c.sort_unstable());
        Ok(File {
            bytes,
            header,
            graph,
            children,
        })
    }

    fn name(&self, block: u32) -> String {
        let net = read_net(&self.header, self.bytes, block as usize).ok();
        let name = net.and_then(|n| self.header.string(n.name));
        String::from_utf8_lossy(name.unwrap_or_default()).into_owned()
    }

    fn local(&self, block: u32) -> Result<Spot, String> {
        // `graph` has the size multiplied in; the plugin needs it by itself. Four bytes of flags stand before.
        let net = read_net(&self.header, self.bytes, block as usize).map_err(|e| e.to_string())?;
        let at = net.end + 4;
        let raw = self.bytes.get(at..at + 52).ok_or("a node is cut off")?;
        let v: Vec<f32> = raw
            .chunks(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let row = |i: usize| [v[i], v[i + 1], v[i + 2]];
        let spot = Spot {
            pos: row(0),
            turn: [row(3), row(6), row(9)],
            scale: v[12],
        };
        // A size of 0 or less only matters for a node that physics uses: see `build`.
        spot.is_finite()
            .then_some(spot)
            .ok_or_else(|| format!("node {} has a place that is no number", self.name(block)))
    }

    /// How a skinned shape hangs on its bones.
    fn hangs(&self, block: usize) -> Result<Vec<SkinBone>, String> {
        let told = |e: nif::NifError| e.to_string();
        let at = |b: usize| {
            self.header
                .offsets()
                .get(b)
                .map(|at| Cursor::new(self.bytes, *at))
                .ok_or("a block is missing")
        };
        let mut c = at(block)?;
        read_av_head(&mut c)
            .and_then(|_| c.skip(16))
            .map_err(told)?;
        let skin = c.i32().map_err(told)?;
        let data = at(skin as usize)?.i32().map_err(told)?;
        let mut c = at(data as usize)?;
        // The skin's own place, which the plugin doesn't look at.
        c.skip(52).map_err(told)?;
        let count = c.u32().map_err(told)?;
        let weights = c.u8().map_err(told)? != 0;
        let mut one = || {
            let (r, pos, scale) = (c.f32s::<9>()?, c.f32s::<3>()?, c.f32()?);
            let [x, y, z, radius] = c.f32s::<4>()?;
            let vertices = c.u16()? as usize;
            c.skip(if weights { 6 * vertices } else { 0 })?;
            let turn = [0, 3, 6].map(|i| [r[i], r[i + 1], r[i + 2]]);
            let to_bone = Spot { turn, pos, scale }.place();
            Ok(SkinBone {
                body: 0,
                to_bone: to_bone.at,
                scale,
                centre: [x, y, z],
                radius,
                threshold: 0.0,
            })
        };
        (0..count).map(|_| one().map_err(told)).collect()
    }

    /// The kind of a shape's shader, and why nobody sees the shape all the same. None without a shader.
    fn shader(&self, block: usize) -> Option<(u32, Option<&'static str>)> {
        let at = |b: usize| Some(Cursor::new(self.bytes, *self.header.offsets().get(b)?));
        let mut c = at(block)?;
        read_av_head(&mut c).and_then(|_| c.skip(20)).ok()?;
        let shader = usize::try_from(c.i32().ok()?).ok()?;
        match self.header.kind(shader) {
            b"BSLightingShaderProperty" => {
                let s = nif::props::decode_lighting(&self.header, self.bytes, shader).ok()?;
                // How many textures, then the first one's length.
                let set = usize::try_from(s.texture_set).ok().and_then(at);
                let texture = set.is_some_and(|mut c| {
                    c.u32().is_ok_and(|n| n > 0) && c.u32().is_ok_and(|n| n > 0)
                });
                let unseen = match (s.params.alpha > 0.0, texture) {
                    (false, _) => Some("alpha 0"),
                    (_, false) => Some("no texture"),
                    _ => None,
                };
                Some((s.shader_type, unseen))
            }
            _ => Some((0, None)),
        }
    }

    /// How many weights a point has: the plugin drops those beyond it, which are often leftovers.
    fn weights(&self, block: usize) -> Result<usize, String> {
        let told = |e: nif::NifError| e.to_string();
        let at = |b: i32| {
            self.header
                .offsets()
                .get(b as usize)
                .map(|at| Cursor::new(self.bytes, *at))
                .ok_or("a block is missing")
        };
        let mut c = at(block as i32)?;
        read_av_head(&mut c)
            .and_then(|_| c.skip(16))
            .map_err(told)?;
        let mut c = at(c.i32().map_err(told)?)?;
        c.skip(4).map_err(told)?;
        let mut c = at(c.i32().map_err(told)?)?;
        if c.u32().map_err(told)? == 0 {
            return Err("its skin has no partition".into());
        }
        let vertices = c.u32().map_err(told)? as usize;
        // The first partition begins with the numbers of its points, triangles, bones and strips.
        c.skip(12 + vertices + 8).map_err(told)?;
        Ok(c.u16().map_err(told)?.into())
    }

    fn surface(&self, block: usize, there: &[bool]) -> Result<Surface, String> {
        let mut bones = self.hangs(block)?;
        // The plugin leaves a bone without a node out, and the numbers of those behind it move up.
        let mut known = there.iter();
        bones.retain(|_| known.next() == Some(&true));
        if bones.is_empty() {
            return Err("its skin has no bones".into());
        }
        let whole = |b: &SkinBone| {
            b.to_bone
                .pos
                .iter()
                .chain(&b.to_bone.rot)
                .chain([&b.scale])
                .chain(&b.centre)
                .chain([&b.radius])
                .all(|v| v.is_finite())
        };
        if !bones.iter().all(whole) {
            return Err("a bone of its skin has a place that is no number".into());
        }
        let count = self.weights(block)?;
        let m = read_shape(&self.header, self.bytes, block).map_err(|e| e.to_string())?;
        if m.bone_weights.len() != m.positions.len() {
            return Err("its points have no weights".into());
        }
        let mut points = vec![];
        for ((pos, weights), of) in m.positions.iter().zip(&m.bone_weights).zip(&m.bone_indices) {
            let weights: [f32; 4] =
                std::array::from_fn(|i| if i < count { weights[i] } else { 0.0 });
            if !pos.iter().chain(&weights).all(|v| v.is_finite()) {
                return Err("a point is no number".into());
            }
            let held = |i: usize| usize::from(of[i]) < bones.len();
            if (0..4).any(|i| weights[i] != 0.0 && !held(i)) {
                return Err("a point hangs on a bone that isn't there".into());
            }
            points.push(Point {
                pos: *pos,
                weights,
                bones: std::array::from_fn(|i| {
                    if i < count && held(i) {
                        of[i].into()
                    } else {
                        0
                    }
                }),
            });
        }
        if points.iter().all(|p| p.weights == [0.0; 4]) {
            return Err("the file says that its points have no weights".into());
        }
        Ok(Surface {
            bones,
            points,
            triangles: m.triangles.iter().map(|t| t.map(u32::from)).collect(),
        })
    }

    /// The physics file that the mesh's root names, as `DefaultBBP::scanBBP` looks for it: what another node has isn't seen.
    fn physics(&self) -> Option<String> {
        let root = *self.header.roots(self.bytes).ok()?.first()?;
        let root = u32::try_from(root).ok()?;
        // A node, and not any other block with a name.
        self.graph.local.get(&root)?;
        let net = read_net(&self.header, self.bytes, root as usize).ok()?;
        net.extra.iter().find_map(|e| {
            let e = usize::try_from(*e).ok()?;
            let e = nif::extra::read_extra(&self.header, self.bytes, e).ok()?;
            let named = e
                .name?
                .eq_ignore_ascii_case(b"HDT Skinned Mesh Physics Object");
            match e.value? {
                // A string that isn't there reads as an empty one.
                ExtraValue::Str(s) if named && !s.is_empty() && &*e.kind == "NiStringExtraData" => {
                    Some(s.to_string())
                }
                _ => None,
            }
        })
    }

    fn below(&self, block: Option<u32>) -> &[u32] {
        self.children.get(&block).map_or(&[], |c| c)
    }
}

impl Tree {
    /// `pose`: the skeleton's .hkx. Its bones take their place from there; the others keep what the .nif says.
    pub fn read(nif: &[u8], pose: Option<&[u8]>) -> Result<Tree, String> {
        let f = File::read(nif)?;
        let mut t = Tree {
            nodes: vec![],
            known: HashMap::new(),
        };
        let top = (f
            .graph
            .local
            .keys()
            .copied()
            .filter(|n| f.name(*n) == TOP)
            .min())
        .ok_or("the skeleton has no node NPC")?;
        t.copy(&f, top, None, &mut |t, _, name, at| {
            t.known.entry(key(name)).or_insert(at);
        })?;
        if let Some(pose) = pose {
            for b in nif::hkx::skeleton(pose)
                .map_err(|e| format!("the rest pose: {e}"))?
                .bones
            {
                if let Some(n) = t.known.get(&key(&b.name)) {
                    t.nodes[*n].local = spot_of(b.rest)
                        .ok_or_else(|| format!("the rest pose of {} is no place", b.name))?;
                }
            }
        }
        Ok(t)
    }

    /// A node and all below it.
    fn copy(
        &mut self,
        f: &File,
        block: u32,
        parent: Option<usize>,
        met: &mut dyn FnMut(&mut Tree, u32, &str, usize),
    ) -> Result<(), String> {
        let mut todo = vec![(block, parent)];
        let mut been = std::collections::HashSet::new();
        while let Some((block, parent)) = todo.pop() {
            // Met twice, it would be copied without end.
            if !been.insert(block) {
                return Err("its nodes form a ring".into());
            }
            let at = self.nodes.len();
            let name = f.name(block);
            self.nodes.push(Node {
                name: name.clone(),
                parent,
                local: f.local(block)?,
                added: false,
            });
            if !name.is_empty() {
                met(self, block, &name, at);
            }
            todo.extend(f.below(Some(block)).iter().rev().map(|c| (*c, Some(at))));
        }
        Ok(())
    }

    /// Hangs the mesh's own nodes on the skeleton, as `ActorManager::doSkeletonMerge`.
    fn hang(&mut self, f: &File, part: &mut Part) -> Result<(), String> {
        // The file's root is not looked at, only what is below it.
        let tops = f.below(None).iter().flat_map(|r| f.below(Some(*r)));
        let mut todo: Vec<(u32, usize)> = tops.map(|n| (*n, 0)).collect();
        todo.reverse();
        while let Some((block, onto)) = todo.pop() {
            let name = f.name(block);
            if name == "BSFaceGenNiNodeSkinned" {
                continue;
            }
            let onto = match self.known.get(&key(&name)).copied() {
                _ if name.is_empty() => onto,
                Some(there) => {
                    part.blocks.insert(block, there);
                    there
                }
                None => {
                    self.copy(f, block, Some(onto), &mut |t, block, name, at| {
                        part.blocks.insert(block, at);
                        t.nodes[at].added = true;
                        part.renamed.entry(key(name)).or_insert(at);
                    })?;
                    continue;
                }
            };
            todo.extend(f.below(Some(block)).iter().rev().map(|c| (*c, onto)));
        }
        Ok(())
    }

    /// The mesh that brings the physics.
    pub fn merge(&mut self, nif: &[u8]) -> Result<Part, String> {
        let f = File::read(nif)?;
        let mut part = Part::default();
        self.hang(&f, &mut part)?;
        let mut points = 0;
        for block in 0..f.header.sizes.len() {
            // Not every block is a shape, and a shape without a skin moves with its node.
            if let Ok(Some(skin)) = read_skin(&f.header, nif, block) {
                few_bones(&skin)?;
                let shape = self.shape(&part, &f, &skin, block);
                points += shape.touch.as_ref().map_or(0, |s| s.points.len());
                if points > MESH_POINTS {
                    return Err(format!(
                        "its skinned shapes have more than {MESH_POINTS} points"
                    ));
                }
                part.shapes
                    .entry(key(&f.name(block as u32)))
                    .or_insert(shape);
            }
        }
        part.physics = f.physics();
        Ok(part)
    }

    /// A head part beside the hair's own mesh. The game names its shape after the head part, not as the mesh does.
    /// It brings its own nodes when it needs one that isn't there yet.
    pub fn head_part(&mut self, part: &mut Part, name: &str, nif: &[u8]) -> Result<(), String> {
        let f = File::read(nif)?;
        let mut skins = (0..f.header.sizes.len())
            .filter_map(|b| Some((b, read_skin(&f.header, nif, b).ok()??)));
        let (block, skin) = skins.next().ok_or("it has no skinned shape")?;
        few_bones(&skin)?;
        let mut shape = self.shape(part, &f, &skin, block);
        if shape.nodes.len() < skin.bones.len() {
            self.hang(&f, part)?;
            shape = self.shape(part, &f, &skin, block);
        }
        part.shapes.insert(key(name), shape);
        Ok(())
    }

    fn shape(&self, part: &Part, f: &File, skin: &Skin, block: usize) -> Shape {
        let nodes: Vec<_> = skin
            .bones
            .iter()
            .map(|b| self.find(part, &f.name(u32::try_from(*b).ok()?)))
            .collect();
        let there: Vec<bool> = nodes.iter().map(|n| n.is_some()).collect();
        Shape {
            nodes: nodes.into_iter().flatten().collect(),
            touch: f.surface(block, &there),
        }
    }

    pub fn find(&self, part: &Part, name: &str) -> Option<usize> {
        part.renamed
            .get(&key(name))
            .or_else(|| self.known.get(&key(name)))
            .copied()
    }

    /// A node of the skeleton itself.
    pub fn known(&self, name: &str) -> Option<usize> {
        self.known.get(&key(name)).copied()
    }

    /// With some nodes elsewhere in their parents.
    pub fn posed(&self, pose: &[(usize, Spot)]) -> Tree {
        let mut t = self.clone();
        pose.iter().for_each(|(n, s)| t.nodes[*n].local = *s);
        t
    }

    /// The skinned shapes of a mesh that have a shader and aren't hidden, by name. Most collision shapes have no shader.
    pub fn drawn(&self, part: &Part, nif: &[u8]) -> Result<Vec<Drawn>, String> {
        let f = File::read(nif)?;
        let skins = (0..f.header.sizes.len())
            .filter_map(|b| Some((b, read_skin(&f.header, nif, b).ok()??)));
        let seen = skins.filter(|(b, _)| !hidden(&f.graph, &f.header, nif, *b as u32));
        let one = |(b, skin): (usize, Skin)| {
            let (kind, unseen) = f.shader(b)?;
            Some(Drawn {
                name: f.name(b as u32),
                skin: kind == SKIN,
                unseen,
                shape: self.shape(part, &f, &skin, b),
            })
        };
        Ok(seen.filter_map(one).collect())
    }

    pub fn depth(&self, node: usize) -> usize {
        std::iter::successors(Some(node), |n| self.nodes[*n].parent).count()
    }

    /// Seen from the actor's own place, which has size `scale`.
    pub fn place(&self, node: usize, scale: f32) -> Place {
        self.spot(node, scale).place()
    }

    pub fn spot(&self, node: usize, scale: f32) -> Spot {
        let chain = std::iter::successors(Some(node), |n| self.nodes[*n].parent);
        // The topmost node is the actor's place itself.
        let own = chain
            .take_while(|n| self.nodes[*n].parent.is_some())
            .fold(Spot::sized(1.0), |at, n| self.nodes[n].local.then(&at));
        Spot::sized(scale).then(&own)
    }
}
