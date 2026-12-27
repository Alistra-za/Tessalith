//! The search tree of a mesh or a long list, Havok's MOPP (Note KX): a compiler, and a prover that shares no code with it.
pub mod compile;
pub mod prove;

/// The code of a tree, and where its space lies: a place is `(p - origin) * w / 65536`, from 0 to 254.
#[derive(Debug, Clone, PartialEq)]
pub struct Code {
    pub origin: [f32; 3],
    pub w: f32,
    pub bytes: Vec<u8>,
}

/// How far around a triangle a mesh is touched, in Havok units.
pub const RADIUS: f32 = 0.005;

/// What was written isn't what was meant.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Fault {
    #[error("triangle {0} of the source is lost")]
    Lost(usize),
    #[error("the triangle with key {key} is {by} units off")]
    Moved { key: u32, by: f32 },
    #[error("the triangle with key {0} has another material")]
    Material(u32),
    #[error("the triangles are not the source's")]
    Order,
    #[error("the tree has no leaf for key {0}")]
    Missing(u32),
    #[error("the tree has two leaves for key {0}")]
    Twice(u32),
    #[error("the tree has key {0}, which the mesh lacks")]
    Unknown(u32),
    #[error("the test at byte {at} of the tree hides a part of key {key}")]
    Unreached { key: u32, at: usize },
    #[error("byte {at} of the tree, {byte:#04x}, is no instruction, or a ring")]
    Bad { at: usize, byte: u8 },
    #[error("the tree runs past its end at byte {0}")]
    End(usize),
    #[error("the tree scales too far at byte {at}")]
    Scale { at: usize },
    #[error("the tree is more than {0} deep")]
    Deep(usize),
    #[error("{0} isn't as it was meant")]
    Field(String),
}

#[cfg(test)]
mod tests;
