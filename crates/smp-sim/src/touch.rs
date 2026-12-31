//! Collision meshes and contacts as plain data. The plugin's own code (`vendor/fsmp`) does the work.
use crate::system::Frame;
use std::ffi::c_int;

/// What touching needs to know of a body.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Touch {
    pub friction: f32,
    pub restitution: f32,
    pub rolling_friction: f32,
    /// Times the margin of the mesh.
    pub margin: f32,
    /// The node's size.
    pub scale: f32,
    /// From the node to the centre of mass.
    pub middle: Frame,
}

impl Default for Touch {
    fn default() -> Touch {
        Touch {
            friction: 0.5,
            restitution: 0.0,
            rolling_friction: 0.0,
            margin: 1.0,
            scale: 1.0,
            middle: Frame::default(),
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkinBone {
    pub body: c_int,
    /// From the mesh to the bone.
    pub to_bone: Frame,
    pub scale: f32,
    /// A ball around what it moves, in its own space.
    pub centre: [f32; 3],
    pub radius: f32,
    /// Points that it moves by this much or less don't push it.
    pub threshold: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point {
    pub pos: [f32; 3],
    pub weights: [f32; 4],
    /// In the mesh's list of bones.
    pub bones: [u32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shared {
    Public = 0,
    /// Only with what the same actor wears.
    Internal = 1,
    /// Only with other actors.
    External = 2,
    /// Only with meshes of its own physics file.
    Private = 3,
}

impl Shared {
    pub const NAMES: [(&'static str, Shared); 4] = [
        ("public", Shared::Public),
        ("internal", Shared::Internal),
        ("external", Shared::External),
        ("private", Shared::Private),
    ];

    pub fn named(name: &str) -> Option<Shared> {
        Shared::NAMES.iter().find(|n| n.0 == name).map(|n| n.1)
    }
}

/// One collision shape of a physics file.
#[derive(Debug, Clone)]
pub struct Mesh {
    pub name: String,
    /// Which physics file it belongs to.
    pub system: usize,
    pub shared: Shared,
    pub disabled: bool,
    /// Of all meshes with this word only the one with the highest priority touches anything, and none does when another
    /// mesh has it as a tag.
    pub disable_tag: String,
    pub disable_priority: i32,
    pub margin: f32,
    pub penetration: f32,
    pub bones: Vec<SkinBone>,
    pub points: Vec<Point>,
    /// None: its points touch, not its surface.
    pub triangles: Option<Vec<[u32; 3]>>,
    pub tags: Vec<String>,
    pub can_tags: Vec<String>,
    pub no_tags: Vec<String>,
    /// Bodies.
    pub can_bones: Vec<c_int>,
    pub no_bones: Vec<c_int>,
    /// Its points are put in place from outside before each step, instead of following the bones.
    pub posed: bool,
}

impl Mesh {
    /// Every body it names.
    pub fn bodies(&mut self) -> impl Iterator<Item = &mut c_int> {
        self.bones
            .iter_mut()
            .map(|b| &mut b.body)
            .chain(&mut self.can_bones)
            .chain(&mut self.no_bones)
    }

    /// Of both only one can be on.
    pub fn rivals(&self, o: &Mesh) -> bool {
        self.disable_tag.eq_ignore_ascii_case(&o.disable_tag)
    }
}

/// Switches off what `disable_tag` says, among all meshes of one actor: `SkyrimPhysicsWorld::updateActiveState`.
pub fn settle(meshes: &mut [Mesh]) {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let others: Vec<String> = meshes
        .iter()
        .filter(|m| m.disable_tag.is_empty())
        .flat_map(|m| m.tags.clone())
        .collect();
    for i in (0..meshes.len())
        .filter(|i| !meshes[*i].disable_tag.is_empty())
        .collect::<Vec<_>>()
    {
        let tag = &meshes[i].disable_tag;
        let rivals = (0..meshes.len()).filter(|k| meshes[*k].rivals(&meshes[i]));
        // Among equals the plugin takes the one that lies first in memory, which is chance.
        let first = rivals.min_by_key(|k| std::cmp::Reverse(meshes[*k].disable_priority));
        meshes[i].disabled = first != Some(i) || others.iter().any(|t| same(t, tag));
    }
}

/// One for each pair of bones that touch. In the order that the solver takes them.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Contact {
    pub a: c_int,
    pub b: c_int,
    pub on_a: [f32; 3],
    pub on_b: [f32; 3],
    pub normal: [f32; 3],
    /// Below 0: how deep.
    pub distance: f32,
    pub friction: f32,
}

/// A mesh as the plugin's code has arranged it for searching.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arranged {
    pub points: Vec<Point>,
    pub triangles: Vec<[u32; 3]>,
    /// The points that touch.
    pub touching: Vec<u32>,
    /// First, count, and 1 when all of it follows the skeleton.
    pub triangle_groups: Vec<[u32; 3]>,
    pub point_groups: Vec<[u32; 3]>,
}
