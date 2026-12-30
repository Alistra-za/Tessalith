//! Skyrim LE/SE NIF reader. Layer 0 (`scan`) reads only the header, shape heads and the small property blocks,
//! seeking by the header's block-size array (plan 01 Q1). Input is always `&[u8]`; loose files, BSA entries and
//! fixtures share one path. Layer 1 (`geom`) decodes SSE BSTriShape geometry for the 3D preview.
pub mod anim;
pub mod arrays;
pub mod blocks;
pub mod check;
pub mod clipfile;
pub mod clips;
pub mod collision;
pub mod convert;
pub mod ctrl;
pub mod cursor;
pub mod diff;
pub mod edit;
pub mod extra;
pub mod fields;
pub mod geom;
pub mod graph;
pub mod header;
pub mod hkx;
pub mod keys;
pub mod material;
pub mod model;
pub mod motion;
pub mod net;
pub mod nodes;
pub mod path;
pub mod props;
pub mod put_shape;
mod put_skin;
pub mod rename;
pub mod scan;
pub mod schema;
pub mod shape_head;
pub mod stored;
pub mod text;
mod vertices;
pub mod write;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum NifError {
    #[error("file ends early: needed {need} bytes at offset {at}")]
    Truncated { at: usize, need: usize },
    #[error("not a Skyrim LE/SE NIF (version {version:#x}, user {user}, BS version {bsver})")]
    NotSkyrim { version: u32, user: u32, bsver: u32 },
    #[error("implausible string count {0}")]
    TooManyStrings(u32),
    #[error("implausible block count {0}")]
    TooManyBlocks(u32),
    #[error("block {block} has type index {index} but the header lists {types} block types")]
    BadTypeIndex {
        block: u32,
        index: u16,
        types: usize,
    },
    #[error("big-endian NIF")]
    BadEndian,
    #[error("no Gamebryo header line")]
    BadHeaderLine,
    #[error("block sizes do not add up to the file length ({expected} vs {actual})")]
    FileLength { expected: usize, actual: usize },
    #[error("block {block} ({kind}) declared {declared} bytes but decodes as {consumed}")]
    BlockSize {
        block: u32,
        kind: String,
        declared: u32,
        consumed: u32,
    },
    #[error("block {block}: {msg}")]
    Geometry { block: u32, msg: String },
    /// An encoder was given a value the format cannot hold (a count past its field width, mismatched arrays).
    #[error("cannot encode: {0}")]
    Encode(String),
}
