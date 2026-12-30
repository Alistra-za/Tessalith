//! What `sdc nif` asks for and what it is answered with (Notes KB, OA). Plain data, so that `sdc` needs neither the `nif`
//! crate nor the window's.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// One command. Paths are as they were written: one that is no file can be a game path below `meshes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NifRequest {
    /// The folder they count from.
    pub cwd: PathBuf,
    pub command: NifCommand,
    pub lookup: Lookup,
    /// Where a command that writes puts its files.
    pub to: WriteTo,
}

/// The files or folders of a command that takes many.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Inputs {
    pub paths: Vec<PathBuf>,
    /// The folders below a folder too.
    pub recursive: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NifCommand {
    Info(Inputs),
    Check {
        #[serde(flatten)]
        inputs: Inputs,
        /// Also list the textures that aren't found.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        textures: bool,
    },
    Diff {
        old: PathBuf,
        new: PathBuf,
    },
    Dump {
        file: PathBuf,
        block: Option<u32>,
        full: bool,
    },
    Set(SetRequest),
    SetClips {
        file: PathBuf,
        from: PathBuf,
    },
    Clips(Inputs),
    Export(Inputs),
    Render(Inputs, Box<RenderRequest>),
    Convert {
        inputs: Inputs,
        head_part: Option<bool>,
    },
    Remove {
        file: PathBuf,
        block: u32,
    },
    Copy {
        from: PathBuf,
        block: u32,
        into: PathBuf,
        under: String,
    },
    New {
        file: PathBuf,
        kind: String,
        name: String,
    },
    Node {
        file: PathBuf,
        node: NodeRequest,
    },
    Order {
        file: PathBuf,
        node: String,
        children: Vec<String>,
    },
    Collision {
        file: PathBuf,
        collision: CollisionRequest,
    },
    Move {
        file: PathBuf,
        moves: MoveRequest,
    },
    Shape {
        file: PathBuf,
        shape: ShapeRequest,
    },
}

/// The last word of a command. Its rows came before it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NifResult {
    pub exit_code: i32,
    /// None when it did not start.
    pub done: Option<Done>,
    /// Why it did not start (exit 2), or how it failed (exit 3).
    pub error: Option<Usage>,
}

/// The load order that a command looks in; the default is none.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lookup {
    /// Folders laid out like the game's Data folder, the one that wins first.
    pub data: Vec<PathBuf>,
    /// An MO2 instance, looked in after `data`.
    pub mo2: Option<PathBuf>,
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WriteTo {
    /// The output folder.
    pub out: PathBuf,
    pub dry_run: bool,
    /// Replace files that are at the output already.
    pub overwrite: bool,
    /// Write a file although the change adds an error.
    pub allow_errors: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SetRequest {
    pub inputs: Vec<PathBuf>,
    pub recursive: bool,
    pub lookup: Lookup,
    pub out: PathBuf,
    /// Exact names. Without these and `nodes` every shape is meant.
    pub shapes: Vec<String>,
    /// Exact names.
    pub nodes: Vec<String>,
    /// One block of one file; the assignments are `path=value` then, by the paths `dump` shows.
    pub block: Option<u32>,
    /// `name=value`, run in this order.
    pub assignments: Vec<String>,
    /// An npz with vertex colours or eye data for one file, in place of assignments (Note KR).
    pub npz: Option<PathBuf>,
    pub dry_run: bool,
    /// Replace files that are at the output already.
    pub overwrite: bool,
    /// Write a file although the change adds an error.
    pub allow_errors: bool,
}

/// Shapes and nodes by name, or `#` and a block number.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeRequest {
    /// `NiNode`, `NiBillboardNode` or `NiSwitchNode`.
    pub kind: String,
    pub name: String,
    /// The parent; empty for the root.
    pub under: String,
    /// The new node's place from its parent.
    pub at: [f32; 3],
    /// Children of the parent that go into the new node. Nothing in the world moves.
    pub holds: Vec<String>,
}

/// Nodes and shapes by name, or `#` and a block number.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MoveRequest {
    pub blocks: Vec<String>,
    /// The node they go under.
    pub under: String,
    /// Keep the numbers, not the place in the world.
    pub keep_local: bool,
    /// Every bone to where the mesh's animation skeleton has it, in place of `blocks` and `under`.
    pub as_skeleton: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CollisionRequest {
    /// By name, or `#` and a block number; empty for the root.
    pub node: String,
    /// `static`, `clutter`, `weapon` or `animated`.
    pub for_use: String,
    /// `box`, `sphere`, `capsule` or `hull`, and what it goes around: a render shape at or below the node by its name
    /// in an export or `#` and its block number, or `all` for one around each. Or `mesh` for the triangles themselves,
    /// all in one body with no other shape (Note KX). Without any the collision that is there gets the values of
    /// `for_use`.
    pub shapes: Vec<(String, String)>,
    /// Of a hull, at most; 32 when it isn't given.
    pub corners: Option<usize>,
    /// `WOOD`, or `<shape>=WOOD` for one of them.
    pub materials: Vec<String>,
    /// Of what physics moves; 10 when it isn't given.
    pub mass: Option<f32>,
    /// An npz whose `<name>_v` are the shapes instead, each at its `<name>_world` or in the space of the node.
    pub from: Option<PathBuf>,
    /// Take the collision away that the node has.
    pub replace: bool,
}

/// Static geometry from an npz into a mesh (Note QC). `replace` or `like`, not both.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ShapeRequest {
    /// The npz, as `export` writes it.
    pub from: PathBuf,
    /// The shape of the npz; none when it has one.
    pub name: Option<String>,
    /// The shape that gets the arrays, by name or `#` and its number.
    pub replace: Option<String>,
    /// The shape whose shader and alpha a new shape gets copies of.
    pub like: Option<String>,
    /// The node of a new shape; empty for that of `like`.
    pub under: String,
}

/// Words are checked before anything is drawn.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RenderRequest {
    /// Names of [`VIEWS`], or `<name>=<yaw>,<pitch>,<zoom>`; none for the first of them.
    pub views: Vec<String>,
    /// The shapes of this name fill the picture.
    pub look_at: Option<String>,
    /// Shapes that are left out, by name or `#` and the number.
    pub hide: Vec<String>,
    /// The mesh as this clip of its own has it: an opening door.
    pub clip: Option<String>,
    /// The mesh as this animation file has the bones of `skeleton`, both .hkx. On disk, in an archive, or by game path.
    pub pose: Option<PathBuf>,
    pub skeleton: Option<PathBuf>,
    /// The times in the clip or the pose, seconds; none for its start.
    pub at: Vec<f32>,
    /// All files are one model.
    pub together: bool,
    /// Where textures, and meshes named by their game path, are looked for. None: textures beside each mesh.
    pub lookup: Lookup,
    /// A `.hdr` file in place of the built-in studio.
    pub hdri: Option<PathBuf>,
    /// Turns the light further than the camera, degrees.
    pub turn: f32,
    /// `rrggbb`, with or without `#`.
    pub background: Option<String>,
    /// One of [`SHOWS`] in place of the lit picture.
    pub show: Option<String>,
    /// `<width>x<height>`.
    pub size: Option<String>,
    /// Leaves out smoke, haze and other shapes with an effect shader.
    pub no_effects: bool,
    /// "over": what Havok has is drawn over the model; "only": in place of it.
    pub collision: Option<String>,
    /// A missing texture is told, but is no failure.
    pub allow_missing: bool,
    /// The folder of the compiled shaders. The program knows it.
    #[serde(skip)]
    pub cache: PathBuf,
}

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
        /// What wasn't checked, and why.
        notes: Vec<String>,
        /// The note says that a file the bones are checked with wasn't found.
        unfound: bool,
    },
    Diff {
        old: String,
        new: String,
        blocks: Vec<BlockRow>,
        strings_added: Vec<String>,
        strings_removed: Vec<String>,
        /// What was not compared.
        #[serde(default)]
        notes: Vec<String>,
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
        /// What the arrays of its shapes leave out, or pass on as the file has it.
        #[serde(default)]
        notes: Vec<String>,
    },
    /// The clips of one NIF as text.
    Clips {
        path: String,
        out: String,
        /// `Unchanged` for a file without clips: nothing is written.
        state: SetState,
        clips: Vec<ClipRow>,
        /// What the text lacks.
        notes: Vec<String>,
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
    /// Where the picture was taken from; none when the picture there was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<PictureCamera>,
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

/// In the model's own space: Z up, an actor faces +Y.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PictureCamera {
    pub position: [f32; 3],
    /// A unit vector towards what is looked at.
    pub direction: [f32; 3],
    /// Degrees, over the picture's height.
    pub fov_y: f32,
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
    /// The nodes and shapes that have Havok collision, by block.
    #[serde(default)]
    pub collision: Vec<u32>,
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
    /// The node above it; none for the root and a node that no node holds.
    #[serde(default)]
    pub parent: Option<u32>,
    /// The type of its collision object.
    #[serde(default)]
    pub collision: Option<String>,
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
    pub block: u32,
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
    Kind {
        was: String,
    },
    Fields(Vec<FieldRow>),
    Bytes {
        was: u32,
        now: u32,
    },
    /// The numbers of a shape that differ; the counts were and are.
    Geometry {
        vertices: [u32; 2],
        triangles: [u32; 2],
        arrays: Vec<ArrayRow>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrayRow {
    pub name: String,
    pub values: usize,
    /// None when the arrays are of other lengths, and for triangle corners.
    pub largest: Option<f32>,
}

/// None where the file doesn't have the field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldRow {
    pub name: String,
    pub was: Option<String>,
    pub now: Option<String>,
}
