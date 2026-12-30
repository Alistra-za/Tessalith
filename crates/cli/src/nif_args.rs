//! The arguments of `sdc nif` (Note OA) and the request they make. What a value may be, the program that runs the
//! command says: here are only the names.
use clap::{Args, Subcommand, ValueEnum};
use engine::nif_wire::{
    CollisionRequest, Inputs, Lookup, MoveRequest, NifCommand, NifRequest, NodeRequest,
    RenderRequest, SetRequest, ShapeRequest, WriteTo,
};
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct NifArgs {
    #[command(subcommand)]
    pub cmd: NifCmd,
}

#[derive(Subcommand)]
pub enum NifCmd {
    /// Show what a mesh holds: shapes, shaders, flags, textures, nodes, extra data and clips.
    ///
    /// Give `sdc nif set` its `name=value` lines.
    Info {
        #[command(flatten)]
        files: Files,
        #[command(flatten)]
        common: Common,
    },
    /// List what is wrong with a mesh, each with its fix, if there is one. Exit 4 when one is an error.
    ///
    /// It looks for the textures only with --textures. For a mesh with a behaviour graph it also compares the bones
    /// with the skeleton. It looks for that in --mo2 or --data, then in the mesh's own data folder, or beside and in
    /// the archive that holds the mesh.
    Check {
        #[command(flatten)]
        files: Files,
        /// Also list the textures that --data or --mo2, or the mesh's own data folder, can't give.
        #[arg(long)]
        textures: bool,
        #[command(flatten)]
        common: Common,
    },
    /// Say in which blocks, fields and shape numbers two meshes differ.
    ///
    /// Blocks are paired by name, number and place in the tree, and only what is left under one parent by type and order.
    Diff {
        /// The .nif it was.
        old: PathBuf,
        /// The .nif it is now.
        new: PathBuf,
        #[command(flatten)]
        common: Common,
    },
    /// Print every field of every block, collision and animation included.
    Dump {
        /// A .nif file.
        file: PathBuf,
        /// Only the block of this number.
        #[arg(long)]
        block: Option<u32>,
        /// Long lists whole.
        #[arg(long)]
        full: bool,
        #[command(flatten)]
        common: Common,
    },
    /// Change values: textures, flags, shader and alpha values, names, places. The input files stay as they are.
    ///
    /// `sdc nif info` shows the names. Without --shape and --node every shape is meant.
    ///
    /// `animate.emissive_multiple=0:0.5,1:2` is a value that changes over the seconds, looping when new (a colour r/g/b);
    /// =none removes it. `alpha.flags` and `alpha.threshold` make the property on a shape named with --shape.
    ///
    /// --block with `sdc nif dump`'s paths also moves single vertices: `Vertex Data[12].Vertex=1,2,3` on an SE shape (on its
    /// NiSkinPartition block when skinned), `Vertices[12]=1,2,3` on an LE shape's data block. The bounding sphere stays.
    ///
    /// --npz takes the arrays <shape>_c and <shape>_eye of an export, beside its <shape>_v. --clips takes the text of
    /// `sdc nif clips`. The manual's page on `sdc nif` has the rest.
    Set(SetArgs),
    /// Write the clips that move nodes as text (<name>.clips.json). `sdc nif set --clips` takes them back.
    ///
    /// {"format": "tessalith-clips-1", "clips": [{"name", "stop", "text_keys": [[time, text]], "tracks": [{"node",
    /// "rotation", "translation", "scale"}]}]}. Times are seconds, turns degrees. The manual's page on `sdc nif` has an
    /// example.
    Clips(Many),
    /// Write the shapes as arrays (<name>.npz) for Python: vertices, triangles, normals, UVs, colours, weights.
    ///
    /// `sdc nif set --npz` takes vertex colours and eye data back.
    ///
    /// names lists the shapes, and each has <name>_v, _uv, _n, _tan (along the V of the UVs), _bit (along their U), _c,
    /// _eye, _t, _world, _tex and, when skinned, _W, _bones, _skin2bone, _root2skin, _part. The node tree is nodes,
    /// nodeparents (index into nodes, -1 for none) and nodeworld. The manual's page on `sdc nif` has the rest.
    Export(Many),
    /// Draw a mesh as Tessalith's 3D view does, lit by a studio: <name>_<view>.png.
    ///
    /// Views are in the mesh's own space: Z is up, and an actor faces +Y. At yaw 0, which is front, the camera stands on
    /// +Y and looks towards -Y; for furniture and other things that may be the back. A positive yaw moves the camera
    /// towards -X, the mesh's own left, and a positive pitch lifts it. Zoom 1 holds the whole model and 2 stands half as
    /// far away. The field of view is 50 degrees over the picture's height. The named views as yaw,pitch,zoom:
    /// three-quarter 35,15,1; front 0,5,1; back 180,5,1; left 90,5,1; right -90,5,1.
    ///
    /// --show draws the values that Community Shaders' shader works with: colours aren't the texture's bytes, and hair
    /// shows its strand direction as the normal and a darker colour. A normal's x, y and z in the mesh's space are red,
    /// green and blue.
    ///
    /// A Skyrim LE mesh isn't drawn: convert it first with `sdc nif convert`. A billboard doesn't turn to the camera.
    Render(Box<RenderArgs>),
    /// Make Skyrim SE meshes from Skyrim LE ones. SE meshes are left out.
    Convert {
        #[command(flatten)]
        files: Files,
        /// The skinned shapes are hair, brows, heads, eyes or mouths.
        #[arg(long, conflicts_with = "no_head_part")]
        head_part: bool,
        /// The skinned shapes are armour, clothes, creatures and the like.
        #[arg(long)]
        no_head_part: bool,
        #[command(flatten)]
        to: To,
        #[command(flatten)]
        common: Common,
    },
    /// Delete a block and all that only it used.
    Remove {
        /// A .nif file. It stays as it is.
        file: PathBuf,
        /// Its number in `sdc nif info` or `dump`.
        #[arg(long)]
        block: u32,
        #[command(flatten)]
        to: To,
        #[command(flatten)]
        common: Common,
    },
    /// Copy a block of one mesh, with all it uses, into another.
    Copy {
        /// The .nif that has the block.
        from: PathBuf,
        /// The .nif that gets it. It stays as it is; the new file has its name.
        into: PathBuf,
        /// Its number in `from`.
        #[arg(long)]
        block: u32,
        /// The node of `into` that gets it, by name or # and its number (default: the root).
        #[arg(long, default_value = "", hide_default_value = true)]
        under: String,
        #[command(flatten)]
        to: To,
        #[command(flatten)]
        common: Common,
    },
    /// Start a new mesh with nothing but its root. `copy` fills it.
    New {
        /// Its path below the output folder.
        file: PathBuf,
        /// BSFadeNode for buildings and clutter, NiNode for armour and hair.
        #[arg(long, default_value = "BSFadeNode")]
        root: String,
        /// The name of the root.
        #[arg(long)]
        name: String,
        #[command(flatten)]
        to: ToNew,
        /// Write a JSON line for each file to stdout, and the result as the last line.
        #[arg(long)]
        json: bool,
    },
    /// Add a node, for example as the hinge of a door. What it holds stays where it is.
    Node {
        /// A .nif file. It stays as it is.
        file: PathBuf,
        /// The name of the new node.
        #[arg(long)]
        name: String,
        /// The node above it, by name or # and its number (default: the root).
        #[arg(long, default_value = "", hide_default_value = true)]
        under: String,
        /// Its place from the node above it: x,y,z.
        #[arg(long, value_delimiter = ',', num_args = 1, allow_hyphen_values = true, value_parser = number)]
        at: Vec<f32>,
        /// A child of the node above that goes into the new one; may be given more than once.
        #[arg(long)]
        holds: Vec<String>,
        /// NiNode, NiBillboardNode or NiSwitchNode.
        #[arg(long, default_value = "NiNode")]
        kind: String,
        #[command(flatten)]
        to: To,
        #[command(flatten)]
        common: Common,
    },
    /// Put children of a node first, in the order given. A switch node shows them by their place.
    Order {
        /// A .nif file. It stays as it is.
        file: PathBuf,
        /// By name or # and their numbers.
        #[arg(required = true)]
        children: Vec<String>,
        /// The node, by name or # and its number (default: the root).
        #[arg(long, default_value = "", hide_default_value = true)]
        node: String,
        #[command(flatten)]
        to: To,
        #[command(flatten)]
        common: Common,
    },
    /// Put nodes or shapes under another node. They stay where they are in the world.
    Move {
        /// A .nif file. It stays as it is.
        file: PathBuf,
        /// A node or shape that moves, by name or # and its number; may be given more than once.
        #[arg(long, value_name = "NAME", required_unless_present = "as_skeleton")]
        block: Vec<String>,
        /// The node it goes under, by name or # and its number.
        #[arg(long, value_name = "NAME", required_unless_present = "as_skeleton")]
        under: Option<String>,
        /// Keep the numbers, not the place in the world.
        #[arg(long)]
        keep_local: bool,
        /// Every bone to where the mesh's own animation skeleton has it, as `check` asks.
        #[arg(long, conflicts_with_all = ["block", "under", "keep_local"])]
        as_skeleton: bool,
        #[command(flatten)]
        to: To,
        #[command(flatten)]
        common: Common,
    },
    /// Give a node collision, made from its shapes.
    ///
    /// SHAPE is a shape's name, # and its number, or `all` for one around each.
    Collision(CollisionArgs),
    /// Put a shape from a .npz into a mesh, in place of one or as a new one.
    ///
    /// The arrays are those of `sdc nif export`: <name>_v and _t, and _uv, _n, _c, _tan and _bit as far as there are
    /// any. _v, _n and _tan count from the shape itself (with --like: from its node), not from the root: <name>_world
    /// is not applied. UVs have V downwards, and a triangle's front is where its corners run counterclockwise.
    ///
    /// A skinned shape also takes _W and _bones, and _skin2bone, _root2skin and _part if there are any; else the shape
    /// it replaces or takes after says where its bones stand and which body parts it has.
    ///
    /// Tangents, bounding sphere and vertex layout are worked out. Collision stays. The manual's page on `sdc nif` has
    /// a Blender script that writes the .npz.
    Shape(ShapeArgs),
}

/// The meshes of a command that takes many.
#[derive(Args)]
pub struct Files {
    /// .nif files, folders or archives. `Mod.bsa\meshes\a\*.nif` means files in an archive, and `meshes\a\b.nif` one that
    /// --mo2 or --data finds.
    #[arg(required = true, value_name = "FILE")]
    pub paths: Vec<PathBuf>,
    /// Take the folders below a folder too.
    #[arg(long)]
    pub recursive: bool,
}

impl From<Files> for Inputs {
    fn from(f: Files) -> Inputs {
        Inputs {
            paths: f.paths,
            recursive: f.recursive,
        }
    }
}

#[derive(Args, Default)]
pub struct Common {
    /// A folder like the game's Data folder to look in, its loose files only; may be given more than once, the first
    /// wins. For archives use --mo2.
    #[arg(long, value_name = "FOLDER")]
    pub data: Vec<PathBuf>,
    /// A Mod Organizer 2 instance to look in, as the game would load it.
    #[arg(long, value_name = "FOLDER")]
    pub mo2: Option<PathBuf>,
    /// The profile of the instance (default: the selected one).
    #[arg(long)]
    pub profile: Option<String>,
    /// Write a JSON line for each file to stdout, and the result as the last line.
    #[arg(long)]
    pub json: bool,
}

/// Where a command writes.
#[derive(Args)]
pub struct To {
    /// The folder the new files go into, laid out like the input.
    #[arg(short = 'o', long = "output", value_name = "FOLDER")]
    pub out: PathBuf,
    /// Write nothing, and say what would be written.
    #[arg(long)]
    pub dry_run: bool,
    /// Replace files that are in the output folder already. Without it they are kept and listed.
    #[arg(long)]
    pub overwrite: bool,
    /// Write a mesh although the change adds an error to it.
    #[arg(long)]
    pub allow_errors: bool,
}

/// Where a command writes that changes no mesh.
#[derive(Args)]
pub struct ToNew {
    /// The folder the new files go into, laid out like the input.
    #[arg(short = 'o', long = "output", value_name = "FOLDER")]
    pub out: PathBuf,
    /// Write nothing, and say what would be written.
    #[arg(long)]
    pub dry_run: bool,
    /// Replace files that are in the output folder already. Without it they are kept and listed.
    #[arg(long)]
    pub overwrite: bool,
}

impl From<To> for WriteTo {
    fn from(t: To) -> WriteTo {
        WriteTo {
            out: t.out,
            dry_run: t.dry_run,
            overwrite: t.overwrite,
            allow_errors: t.allow_errors,
        }
    }
}

impl From<ToNew> for WriteTo {
    fn from(t: ToNew) -> WriteTo {
        WriteTo {
            out: t.out,
            dry_run: t.dry_run,
            overwrite: t.overwrite,
            allow_errors: false,
        }
    }
}

#[derive(Args)]
pub struct Many {
    #[command(flatten)]
    pub files: Files,
    #[command(flatten)]
    pub to: ToNew,
    #[command(flatten)]
    pub common: Common,
}

#[derive(Args)]
pub struct SetArgs {
    /// .nif files, folders or archives, and `name=value` for each value to change.
    #[arg(required = true, value_name = "FILE or NAME=VALUE")]
    pub args: Vec<String>,
    /// Take the folders below a folder too.
    #[arg(long, conflicts_with_all = ["npz", "clips", "block"])]
    pub recursive: bool,
    /// Only shapes of this name, or # and a number; may be given more than once.
    #[arg(long, value_name = "NAME")]
    pub shape: Vec<String>,
    /// Nodes of this name, or # and a number; may be given more than once.
    #[arg(long, value_name = "NAME")]
    pub node: Vec<String>,
    /// One block of one file: the names are then those of `sdc nif dump`.
    #[arg(long, value_name = "NUMBER")]
    pub block: Option<u32>,
    /// Vertex colours and eye data for one file, from a changed `sdc nif export`.
    #[arg(long, value_name = "FILE", conflicts_with = "clips")]
    pub npz: Option<PathBuf>,
    /// Clips for one file, from a changed `sdc nif clips` or written by hand.
    #[arg(long, value_name = "FILE", conflicts_with_all = ["shape", "node", "block"])]
    pub clips: Option<PathBuf>,
    #[command(flatten)]
    pub to: To,
    #[command(flatten)]
    pub common: Common,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum CollisionShown {
    /// Over the model.
    Over,
    /// In place of it.
    Only,
}

#[derive(Args)]
pub struct RenderArgs {
    #[command(flatten)]
    pub files: Files,
    /// three-quarter, front, back, left, right, or <name>=<yaw>,<pitch>,<zoom>; may be given more than once.
    #[arg(long, value_name = "VIEW")]
    pub view: Vec<String>,
    /// The shape that fills the picture, by name or # and its number.
    #[arg(long, value_name = "SHAPE")]
    pub look_at: Option<String>,
    /// A shape that is left out, by its whole name (case counts) or # and its number; may be given more than once. A
    /// name that no file has fails; a file without it is drawn. With --together a number means that block of every file.
    #[arg(long, value_name = "SHAPE")]
    pub hide: Vec<String>,
    /// All files are one model, for example a body and its armour.
    #[arg(long)]
    pub together: bool,
    /// The mesh as this clip of its own has it: an open door.
    #[arg(long, value_name = "NAME", conflicts_with = "pose")]
    pub clip: Option<String>,
    /// The mesh as an animation file (.hkx) has the bones of --skeleton. A mesh with an animation of its own (a bow, a
    /// door) keeps its own tree of nodes, as in the game, unless the skeleton is an actor's.
    #[arg(long, value_name = "FILE", requires = "skeleton")]
    pub pose: Option<PathBuf>,
    /// The skeleton.hkx of the creature. A .nif of its name beside it adds the bones of mods.
    #[arg(long, value_name = "FILE", requires = "pose")]
    pub skeleton: Option<PathBuf>,
    /// Times in the clip, in seconds: 0,0.5,1 (default: its start).
    #[arg(
        long,
        value_name = "SECONDS",
        value_delimiter = ',',
        value_parser = number,
        allow_hyphen_values = true
    )]
    pub at: Vec<f32>,
    /// Draw the collision too: blue stands still, orange follows its node, green is moved by physics, purple is a trigger.
    #[arg(long, value_enum)]
    pub collision: Option<CollisionShown>,
    /// A .hdr file for the light in place of the studio.
    #[arg(long, value_name = "FILE")]
    pub hdri: Option<PathBuf>,
    /// Turn the light, in degrees.
    #[arg(
        long,
        value_name = "DEGREES",
        default_value_t = 0.0,
        value_parser = number,
        allow_hyphen_values = true
    )]
    pub turn: f32,
    /// The colour behind the model: rrggbb.
    #[arg(long, value_name = "COLOUR")]
    pub background: Option<String>,
    /// lit, albedo, normal, roughness, metallic or ao (default: lit).
    #[arg(long, value_name = "WHAT")]
    pub show: Option<String>,
    /// <width>x<height> (default: 1024x1024).
    #[arg(long)]
    pub size: Option<String>,
    /// Leave out smoke, haze and other effects.
    #[arg(long)]
    pub no_effects: bool,
    /// A missing texture is no failure.
    #[arg(long)]
    pub allow_missing: bool,
    #[command(flatten)]
    pub to: ToNew,
    #[command(flatten)]
    pub common: Common,
}

#[derive(Args)]
pub struct CollisionArgs {
    /// A .nif file. It stays as it is.
    pub file: PathBuf,
    /// The node, by name or # and its number (default: the root).
    #[arg(long, default_value = "", hide_default_value = true)]
    pub node: String,
    /// static, clutter, weapon or animated (a door that follows its clip).
    #[arg(long = "use", value_name = "USE")]
    pub for_use: String,
    /// A box around a shape. This and the next three may be given more than once.
    #[arg(long = "box", value_name = "SHAPE")]
    pub boxes: Vec<String>,
    /// A sphere around a shape.
    #[arg(long, value_name = "SHAPE")]
    pub sphere: Vec<String>,
    /// A capsule around a shape: a rod with round ends.
    #[arg(long, value_name = "SHAPE")]
    pub capsule: Vec<String>,
    /// The convex form around a shape.
    #[arg(long, value_name = "SHAPE")]
    pub hull: Vec<String>,
    /// The triangles of a shape themselves, for what never moves by physics.
    #[arg(long, value_name = "SHAPE", conflicts_with_all = ["boxes", "sphere", "capsule", "hull"])]
    pub mesh: Vec<String>,
    /// The most corners of a hull (default: 32).
    #[arg(long, value_name = "NUMBER")]
    pub corners: Option<usize>,
    /// What it sounds like: WOOD, STONE, or <shape>=WOOD for one shape. May be given more than once.
    #[arg(long, value_name = "NAME")]
    pub material: Vec<String>,
    /// For what physics moves (default: 10).
    #[arg(long, value_parser = number)]
    pub mass: Option<f32>,
    /// Take the shapes from a .npz with <name>_v arrays instead.
    #[arg(long, value_name = "FILE")]
    pub from: Option<PathBuf>,
    /// Replace the collision the node has.
    #[arg(long)]
    pub replace: bool,
    #[command(flatten)]
    pub to: To,
    #[command(flatten)]
    pub common: Common,
}

#[derive(Args)]
#[command(group(clap::ArgGroup::new("target").required(true).args(["replace", "like"])))]
pub struct ShapeArgs {
    /// A .nif file. It stays as it is.
    pub file: PathBuf,
    /// The .npz with the arrays.
    #[arg(long, value_name = "FILE")]
    pub from: PathBuf,
    /// The shape of the .npz, when it has several.
    #[arg(long)]
    pub name: Option<String>,
    /// The shape that gets the arrays, by name or # and its number: name, place, shader, alpha, extra data and
    /// collision stay.
    #[arg(long, value_name = "SHAPE")]
    pub replace: Option<String>,
    /// A new shape, with copies of this one's shader, texture set and alpha, and the name it has in the .npz.
    #[arg(long, value_name = "SHAPE")]
    pub like: Option<String>,
    /// The node of the new shape, by name or # and its number (default: the node of --like).
    #[arg(long, value_name = "NODE", conflicts_with = "replace")]
    pub under: Option<String>,
    #[command(flatten)]
    pub to: To,
    #[command(flatten)]
    pub common: Common,
}

/// Without `nan` and `inf`, which a request can't hold.
fn number(text: &str) -> Result<f32, String> {
    let n = text.trim().parse().ok().filter(|n: &f32| n.is_finite());
    n.ok_or_else(|| "not a number like 0.5".into())
}

/// What is asked, and whether the answer is JSON. `cwd` is the folder `sdc` runs in.
pub fn request(cmd: NifCmd, cwd: PathBuf) -> Result<(NifRequest, bool), String> {
    let nothing = WriteTo::default;
    let (command, to, common) = match cmd {
        NifCmd::Info { files, common } => (NifCommand::Info(files.into()), nothing(), common),
        NifCmd::Check {
            files,
            textures,
            common,
        } => {
            let inputs = files.into();
            (NifCommand::Check { inputs, textures }, nothing(), common)
        }
        NifCmd::Diff { old, new, common } => (NifCommand::Diff { old, new }, nothing(), common),
        NifCmd::Dump {
            file,
            block,
            full,
            common,
        } => (NifCommand::Dump { file, block, full }, nothing(), common),
        NifCmd::Set(a) => {
            let command = set(&a)?;
            (command, a.to.into(), a.common)
        }
        NifCmd::Clips(a) => (NifCommand::Clips(a.files.into()), a.to.into(), a.common),
        NifCmd::Export(a) => (NifCommand::Export(a.files.into()), a.to.into(), a.common),
        NifCmd::Render(a) => {
            let asked = RenderRequest {
                views: a.view,
                look_at: a.look_at,
                hide: a.hide,
                clip: a.clip,
                pose: a.pose,
                skeleton: a.skeleton,
                at: a.at,
                together: a.together,
                hdri: a.hdri,
                turn: a.turn,
                background: a.background,
                show: a.show,
                size: a.size,
                no_effects: a.no_effects,
                collision: a.collision.map(|c| match c {
                    CollisionShown::Over => "over".into(),
                    CollisionShown::Only => "only".into(),
                }),
                allow_missing: a.allow_missing,
                ..RenderRequest::default()
            };
            let command = NifCommand::Render(a.files.into(), Box::new(asked));
            (command, a.to.into(), a.common)
        }
        NifCmd::Convert {
            files,
            head_part,
            no_head_part,
            to,
            common,
        } => {
            let command = NifCommand::Convert {
                inputs: files.into(),
                head_part: (head_part || no_head_part).then_some(head_part),
            };
            (command, to.into(), common)
        }
        NifCmd::Remove {
            file,
            block,
            to,
            common,
        } => (NifCommand::Remove { file, block }, to.into(), common),
        NifCmd::Copy {
            from,
            into,
            block,
            under,
            to,
            common,
        } => {
            let command = NifCommand::Copy {
                from,
                block,
                into,
                under,
            };
            (command, to.into(), common)
        }
        NifCmd::New {
            file,
            root: kind,
            name,
            to,
            json,
        } => {
            // It reads no mesh, so it has nothing to look for.
            let common = Common {
                json,
                ..Common::default()
            };
            (NifCommand::New { file, kind, name }, to.into(), common)
        }
        NifCmd::Node {
            file,
            name,
            under,
            at,
            holds,
            kind,
            to,
            common,
        } => {
            let at = match at[..] {
                [] => [0.0; 3],
                [x, y, z] => [x, y, z],
                _ => return Err("--at is the place of the node: x,y,z".into()),
            };
            let node = NodeRequest {
                kind,
                name,
                under,
                at,
                holds,
            };
            (NifCommand::Node { file, node }, to.into(), common)
        }
        NifCmd::Order {
            file,
            children,
            node,
            to,
            common,
        } => {
            let command = NifCommand::Order {
                file,
                node,
                children,
            };
            (command, to.into(), common)
        }
        NifCmd::Move {
            file,
            block,
            under,
            keep_local,
            as_skeleton,
            to,
            common,
        } => {
            let moves = MoveRequest {
                blocks: block,
                under: under.unwrap_or_default(),
                keep_local,
                as_skeleton,
            };
            (NifCommand::Move { file, moves }, to.into(), common)
        }
        NifCmd::Collision(a) => {
            let kinds = [
                ("box", a.boxes),
                ("sphere", a.sphere),
                ("capsule", a.capsule),
                ("hull", a.hull),
                ("mesh", a.mesh),
            ];
            let of = kinds
                .into_iter()
                .flat_map(|(kind, all)| all.into_iter().map(move |s| (kind.to_string(), s)));
            let collision = CollisionRequest {
                node: a.node,
                for_use: a.for_use,
                shapes: of.collect(),
                corners: a.corners,
                materials: a.material,
                mass: a.mass,
                from: a.from,
                replace: a.replace,
            };
            let file = a.file;
            let command = NifCommand::Collision { file, collision };
            (command, a.to.into(), a.common)
        }
        NifCmd::Shape(a) => {
            let shape = ShapeRequest {
                from: a.from,
                name: a.name,
                replace: a.replace,
                like: a.like,
                under: a.under.unwrap_or_default(),
            };
            let command = NifCommand::Shape {
                file: a.file,
                shape,
            };
            (command, a.to.into(), a.common)
        }
    };
    let json = common.json;
    let lookup = Lookup {
        data: common.data,
        mo2: common.mo2,
        profile: common.profile,
    };
    let request = NifRequest {
        cwd,
        command,
        lookup,
        to,
    };
    Ok((request, json))
}

/// Files and values stand together, as in `sdc nif set a.nif glossiness=30`.
fn set(a: &SetArgs) -> Result<NifCommand, String> {
    // A file may have a `=` in its name. No field has a folder in its own.
    let value = |s: &&String| {
        let name = s.split_once('=').map(|v| v.0);
        name.is_some_and(|n| !n.contains(['\\', '/'])) && !Path::new(s.as_str()).exists()
    };
    let (values, files): (Vec<_>, Vec<_>) = a.args.iter().partition(value);
    let inputs: Vec<PathBuf> = files.into_iter().map(PathBuf::from).collect();
    if inputs.is_empty() {
        let name = "Name a .nif file or a folder";
        return Err(match values.first() {
            Some(v) => format!("{name}. {v} is taken for a value"),
            None => name.into(),
        });
    }
    if let Some(from) = &a.clips {
        return match (&inputs[..], values.first()) {
            ([file], None) => Ok(NifCommand::SetClips {
                file: file.clone(),
                from: from.clone(),
            }),
            (_, Some(v)) => Err(format!("--clips takes no other change, and {v} is one")),
            _ => Err("--clips is for one file".into()),
        };
    }
    Ok(NifCommand::Set(SetRequest {
        inputs,
        recursive: a.recursive,
        shapes: a.shape.clone(),
        nodes: a.node.clone(),
        block: a.block,
        assignments: values.into_iter().cloned().collect(),
        npz: a.npz.clone(),
        ..SetRequest::default()
    }))
}
