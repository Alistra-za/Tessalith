//! What the NIF commands answer with. Plain data that uses serde alone, so that `sdc`, which prints it, needs neither
//! the `nif` crate nor this one (Note KB).
use serde::{Deserialize, Serialize};

/// The command can't start; nothing was written. `word` may be a misspelling of one of `known`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub text: String,
    pub word: String,
    pub known: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Done {
    /// 0 done; 1 a file failed or was kept, or the command was cancelled; 4 `check` found an error.
    pub exit_code: i32,
    /// Files looked at, failed ones included.
    pub files: usize,
    /// Files that failed or were refused.
    pub failed: usize,
    /// Files left alone because one is at the output already.
    pub kept: usize,
    pub cancelled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "row", rename_all = "snake_case")]
pub enum Row {
    Info(Box<InfoRow>),
    Check {
        path: String,
        findings: Vec<Finding>,
    },
    Diff {
        old: String,
        new: String,
        blocks: Vec<BlockRow>,
        strings_added: Vec<String>,
        strings_removed: Vec<String>,
    },
    Set {
        path: String,
        /// Where the changed file is, or would be.
        out: String,
        state: SetState,
        changes: Vec<BlockRow>,
        /// What a shape lacks, when other shapes of the file have it.
        skipped: Vec<String>,
        /// What the change can't take care of.
        notes: Vec<String>,
        /// The errors the change adds.
        findings: Vec<Finding>,
    },
    /// One block of `dump`.
    Block {
        path: String,
        block: u32,
        kind: String,
        /// Why the block can't be read field by field; `fields` is empty then.
        raw: Option<String>,
        fields: Vec<DumpField>,
    },
    /// Blocks removed or copied.
    Blocks {
        path: String,
        /// Where the changed file is, or would be.
        out: String,
        state: SetState,
        /// Numbers in the file as it was, and types.
        removed: Vec<(u32, String)>,
        /// Numbers in the changed file, and types.
        added: Vec<(u32, String)>,
        /// What a plugin or an animation may trip over.
        notes: Vec<String>,
        /// The errors the change adds.
        findings: Vec<Finding>,
    },
    /// One NIF as arrays.
    Export {
        path: String,
        out: String,
        state: SetState,
        shapes: Vec<ExportShape>,
        /// Shapes that are not in it, and why.
        skipped: Vec<String>,
    },
    /// The clips of one NIF as text.
    Clips {
        path: String,
        out: String,
        /// `Unchanged` for a file without clips: nothing is written.
        state: SetState,
        clips: Vec<ClipRow>,
    },
    /// An LE mesh as one for SE.
    Convert {
        path: String,
        out: String,
        /// `Unchanged` for a file that is for SE already: nothing is written.
        state: SetState,
        /// Whether its skinned shapes became head parts; none for a file without any.
        head_part: Option<bool>,
        /// What the file loses, and what the author must look at.
        notes: Vec<String>,
        /// The errors the change adds.
        findings: Vec<Finding>,
    },
    /// One picture of `render`.
    Picture(Box<PictureRow>),
    /// A file or folder that couldn't be done; the others go on.
    Failed {
        path: String,
        why: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportShape {
    /// What its arrays are called: `<name>_v` and so on.
    pub name: String,
    pub block: u32,
    pub vertices: usize,
    pub triangles: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipRow {
    pub name: String,
    /// Those that move a node, which are in the text.
    pub tracks: usize,
    /// Those for materials, visibility and emitters, which are not.
    pub other_tracks: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PictureRow {
    /// More than one when the files are drawn as one model.
    pub paths: Vec<String>,
    pub view: String,
    /// The time in the clip, seconds; none without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<f32>,
    pub out: String,
    pub state: SetState,
    /// `studio`, the HDRI file, or `none` for a picture that isn't lit.
    pub light: String,
    /// What drew it; none when the picture there was kept.
    pub adapter: Option<String>,
    pub missing_textures: Vec<String>,
    /// Why the picture is not what the game shows. Any of them makes the file count as failed.
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetState {
    Written,
    /// A dry run: the same run without it writes the file.
    WouldWrite,
    /// The file has every value already; nothing is written.
    Unchanged,
    /// What is at the output stays, and why.
    Kept(String),
    /// Not written, and why.
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DumpField {
    /// Empty for an element of an array.
    pub name: String,
    /// The type as nif.xml calls it; empty for a part of a bit field.
    pub kind: String,
    /// Offset in the block.
    pub at: u32,
    /// None for a struct, an array, and a link or string that names nothing.
    pub value: Option<String>,
    /// Elements of an array, of which `fields` may hold the first only.
    pub len: Option<u32>,
    pub fields: Vec<DumpField>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InfoRow {
    pub path: String,
    /// A Skyrim LE mesh.
    pub le: bool,
    /// The root block's type; empty without a root.
    pub root: String,
    pub blocks: usize,
    pub shapes: Vec<ShapeInfo>,
    /// The root and every other node.
    pub nodes: Vec<NodeInfo>,
    /// The root's extra data.
    pub extra: Vec<ExtraInfo>,
    /// Names of the animation clips.
    pub clips: Vec<String>,
    /// Parts of the file that could not be read.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeInfo {
    pub block: u32,
    /// PGPatcher's 3D index; none for a shape no node holds.
    pub index3d: Option<u32>,
    pub name: Option<String>,
    pub kind: String,
    pub skinned: bool,
    pub vertices: Option<u32>,
    pub triangles: Option<u32>,
    /// The shader block's type.
    pub shader: Option<String>,
    /// Each can be given back to `set` as `name=value`, except a stored value the editor refuses (Note KB1).
    pub fields: Vec<Named>,
    pub extra: Vec<ExtraInfo>,
    pub controllers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeInfo {
    pub block: u32,
    pub name: Option<String>,
    pub kind: String,
    /// Like a shape's.
    pub fields: Vec<Named>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Named {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtraInfo {
    pub kind: String,
    pub name: String,
    /// None for a type whose content isn't read.
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub error: bool,
    /// None for a part of the file that couldn't be read; the text names it.
    pub block: Option<u32>,
    pub shape: Option<String>,
    pub text: String,
    /// `name=value` for `set` where it has a name for it, else in words.
    pub fix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockRow {
    pub block: u32,
    pub kind: String,
    pub change: BlockChange,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockChange {
    Added,
    Removed,
    Kind { was: String },
    Fields(Vec<FieldRow>),
    Bytes { was: u32, now: u32 },
}

/// None where the file doesn't have the field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldRow {
    pub name: String,
    pub was: Option<String>,
    pub now: Option<String>,
}
