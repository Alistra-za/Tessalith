//! Command-line arguments (spec §8) and their translation into an engine `BatchRequest`.
use clap::{Args, Parser, Subcommand, ValueEnum};
use engine::api::{BatchRequest, OnExisting, PropertyGroup};
use engine::codes::Code;
use engine::config::Target;
use engine::overrides::{is_selector, parse_set, Scope, SetOverride, SUBTYPE_FIELD};
use engine::policy::AcceptSuggestions;
#[cfg(test)]
use engine::presets::PresetRegistry;
use engine::schemas::SchemaKind;
use std::path::PathBuf;

/// `sdc --version`: the engine version, then each vendored encoder's version, one per line.
fn long_version() -> &'static str {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| {
        let v = encoders_sys::versions();
        let mut lines = vec![
            env!("CARGO_PKG_VERSION").to_string(),
            format!("bc7enc_rdo {}", v.bc7enc_rdo),
            format!("ispc_texture_compressor {}", v.ispctc),
            format!("ispc {}", v.ispc),
        ];
        lines.extend(v.bc7e_patch.map(|p| format!("bc7e patch {p}")));
        lines.push(format!("bc7e fixes {}", v.bc7e_fixes.join(", ")));
        // Note NN5: the Max BC6H routes' names, as one revision and its route suffixes while they share one.
        let named: Vec<(&'static str, &str)> = [(v.bc6h_max_ir, "ir"), (v.bc6h_max_hdr, "hdr")]
            .into_iter()
            .filter_map(|(name, route)| Some((name?, route)))
            .collect();
        let stem = |&(name, route): &(&'static str, &str)| -> Option<&'static str> {
            name.strip_suffix(route)?.strip_suffix('-')
        };
        if let Some(first) = named.first() {
            let routes: Vec<&str> = named.iter().map(|&(_, route)| route).collect();
            let names: Vec<&str> = named.iter().map(|&(name, _)| name).collect();
            lines.push(match stem(first) {
                Some(s) if named.iter().all(|n| stem(n) == Some(s)) => {
                    format!("bc6h max {s} ({})", routes.join(", "))
                }
                _ => format!("bc6h max {}", names.join(", ")),
            });
        }
        lines.extend(v.rgbcx_patch.map(|p| format!("rgbcx patch {p}")));
        lines.join("\n")
    })
}

#[derive(Parser)]
#[command(
    name = "sdc",
    version,
    long_version = long_version(),
    about = "sdc — the Tessalith command line: Skyrim SE/AE DDS converter"
)]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Command,
}

pub const CONVERT_NOTICE: &str = "sdc convert will be removed in Tessalith 4.0. Use sdc export for a project, or sdc export --manual for single images.";
pub const INSPECT_NOTICE: &str = "sdc inspect will be removed in Tessalith 4.0. Use sdc status, or sdc export --dry-run to see what an export would write.";

#[derive(Subcommand)]
pub enum Command {
    /// Convert images or folders to DDS.
    #[command(before_help = CONVERT_NOTICE)]
    Convert(ConvertArgs),
    /// Export a project as the window's Export does: the DDS files, and the JSON files for PGPatcher and Community Shaders.
    ///
    /// A file selects whole sets, including the sets they borrow from. The nearest sdc.toml or
    /// sdc-project.toml names the project, otherwise the file's own folder does. With files, --set
    /// applies to the named files, and a shader applies to a set in this export. With files and
    /// no --save, --target and --preset leave the shared PGPatcher JSON untouched.
    ///
    /// With --manual, each file stands alone. Give files or folders and -o. No project is read.
    /// Use --set subtype=diffuse or --set file:<path>.subtype=normal to choose a type.
    ///
    /// It leaves sdc.toml and sdc-project.toml unchanged unless you pass --save. It needs the
    /// tessalith.exe of the same release beside sdc.exe, and opens no window.
    Export(ExportArgs),
    /// Show the project's sets, problems, questions and planned outputs without writing anything.
    Status(StatusArgs),
    /// Summarise what convert would do, and list the DDS files with a problem; writes nothing.
    ///
    /// A DDS file named on the command line gets its header and mip statistics. --verbose prints those for every DDS file,
    /// and the proposed sub-type, profile and warnings of each image.
    #[command(before_help = INSPECT_NOTICE)]
    Inspect(InspectArgs),
    /// Run the spec §5.8 checks on existing DDS files.
    Validate(ValidateArgs),
    /// List and show presets, and print schemas. User presets in %APPDATA%\sdc\presets\*.toml are always loaded.
    Presets(PresetsArgs),
    /// Write the 1x1 CS/ENB dynamic cubemap marker DDS (152 bytes).
    CubemapMarker(MarkerArgs),
    /// Write a UV-island image for each texture a pattern names: islands 255, padding 127, too close 191.
    Uv(UvArgs),
    /// Fill the texels outside a _matid or _uvmask mask by push-pull, keeping the masked texels as they are.
    Dilate(DilateArgs),
    /// Resize a DDS, add missing mips or replace the smaller levels.
    #[command(subcommand, after_help = "Example  sdc mip resize rock.dds --max 1024")]
    Mip(crate::mip::Mip),
    /// Write the picture in a DDS as a PNG (an EXR for a float format), to check it by eye.
    ///
    /// What compression lost stays lost: the file shows the DDS, not the image it was made from. An export reads every
    /// folder below its source, PNG and EXR alike, also where there is no sdc.toml, so give --out a folder outside your
    /// source folder.
    Png(PngArgs),
    /// Pack exported textures into Skyrim SE BSA archives.
    Pack(PackArgs),
    /// List, extract or create Skyrim SE BSA archives.
    Bsa(BsaArgs),
    /// Look at, check, change, convert and draw Skyrim meshes (.nif).
    ///
    /// It needs the tessalith.exe of the same release beside sdc.exe, and opens no window. A command that changes a mesh
    /// writes the new one into another folder; the input stays as it is.
    Nif(crate::nif_args::NifArgs),
}

#[derive(Args)]
pub struct DilateArgs {
    /// Image files, folders (the images directly in them) or globs on disk (`*` and `?` match within one name).
    #[arg(required = true)]
    pub patterns: Vec<String>,
    /// Take the images below a folder too.
    #[arg(long)]
    pub recursive: bool,
    /// The mask for every input (default: `<base>_matid.*` or `<base>_uvmask.png` beside each input).
    #[arg(long)]
    pub mask: Option<PathBuf>,
    /// Where the images go (default: a `dilated` folder beside each input).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Replace an existing image (never an input of this run or the --mask file).
    #[arg(long)]
    pub overwrite: bool,
    /// How to fill every input, whatever its name says.
    #[arg(long, value_enum)]
    pub kind: Option<DilateKind>,
}

/// `sdc dilate --kind`: colour is filled in linear light, a normal map renormalised, data as stored.
#[derive(Clone, Copy, ValueEnum)]
pub enum DilateKind {
    Colour,
    Normal,
    Data,
}

#[derive(Args)]
pub struct PngArgs {
    /// DDS files, folders (the DDS files directly in them) or globs on disk (`*` and `?` match within one name).
    #[arg(required = true)]
    pub patterns: Vec<String>,
    /// Take the DDS files below a folder too.
    #[arg(long)]
    pub recursive: bool,
    /// `split` writes one grey image per channel the format stores, <name>.r.png and so on, instead of one picture.
    #[arg(long, value_enum)]
    pub channels: Option<ChannelsArg>,
    /// The mip level to write; 0 is the full size. Another level is named <name>.mip3.png.
    #[arg(long, value_name = "N", default_value_t = 0)]
    pub mip: usize,
    /// Write a BC6H or float DDS as an 8-bit PNG, with everything outside 0 to 1 cut off. Linear HDR values look
    /// darker than in the game, since no curve is applied.
    #[arg(long)]
    pub clip: bool,
    /// Where the images go, with the folders below the one you name (default: a `png` folder beside each DDS, which a
    /// DDS in a project folder, one with sdc.toml, does not get).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Replace an existing image (never an input of this run).
    #[arg(long)]
    pub overwrite: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ChannelsArg {
    Split,
}

#[derive(Args)]
pub struct PackArgs {
    /// The folder to pack (normally Tessalith's export folder).
    pub folder: PathBuf,
    /// Base name of the archives (default: the folder's name).
    #[arg(long)]
    pub name: Option<String>,
    /// Where the archives go.
    #[arg(long)]
    pub out: PathBuf,
    /// Largest archive, in bytes or with K/M/G (default 2115271393, 1.97 GiB).
    #[arg(long, value_parser = vfs::pack::parse_size)]
    pub max_size: Option<u64>,
    /// Never write <Name>.bsa (leave it for meshes and scripts).
    #[arg(long)]
    pub keep_main_bsa_free: bool,
    /// Also write a blank <Name>.esp that loads the archives.
    #[arg(long)]
    pub loader_plugin: bool,
}

#[derive(Args)]
pub struct BsaArgs {
    #[command(subcommand)]
    pub cmd: BsaCmd,
}

#[derive(Subcommand)]
pub enum BsaCmd {
    /// List the files in an archive.
    List {
        archive: PathBuf,
        /// Also print each file's SHA-256 (reads and decodes every file).
        #[arg(long)]
        sha256: bool,
    },
    /// Extract files from an archive.
    Extract {
        archive: PathBuf,
        /// The folder the files go into.
        #[arg(long)]
        out: PathBuf,
        /// Extract only this folder of the archive and everything below it.
        #[arg(long, conflicts_with = "file")]
        folder: Option<String>,
        /// Extract only this file, by its stored name; may be given more than once.
        #[arg(long)]
        file: Vec<String>,
        /// Replace files that are already there and differ.
        #[arg(long)]
        overwrite: bool,
    },
    /// Pack a folder of any files into archives: <Name>.bsa first, then <Name> - Textures.bsa, then numbered ones.
    Create {
        /// The folder to pack; its sub-folders become the archives' folders.
        folder: PathBuf,
        /// Base name of the archives (default: the folder's name).
        #[arg(long)]
        name: Option<String>,
        /// Where the archives go.
        #[arg(long)]
        out: PathBuf,
        /// Largest archive, in bytes or with K/M/G (default 2115271393, 1.97 GiB).
        #[arg(long, value_parser = vfs::pack::parse_size)]
        max_size: Option<u64>,
        /// Store every file as it is instead of LZ4.
        #[arg(long)]
        uncompressed: bool,
        /// Also write a blank <Name>.esp that loads the archives.
        #[arg(long)]
        loader_plugin: bool,
        /// Replace or remove archives that are already at the output names. Answers both questions in advance.
        #[arg(long)]
        overwrite: bool,
        /// Leave matching files out (repeatable): *.psd, source\**, or one path below the folder.
        #[arg(long)]
        exclude: Vec<String>,
        /// Pack matching files although an --exclude rule matches them (repeatable).
        #[arg(long = "except")]
        except: Vec<String>,
    },
}

#[derive(Args)]
pub struct UvArgs {
    /// A texture path, with or without `textures\` and `.dds`, `\` or `/`, any case; `*` and `?` match within one
    /// folder or file name. A folder names the textures directly in it (all below it with --recursive).
    pub pattern: String,
    #[arg(long)]
    pub recursive: bool,
    /// Texture size N x N (1..=16384).
    #[arg(long = "s", visible_alias = "size", value_name = "N", value_parser = clap::value_parser!(u32).range(1..=16384), required_unless_present = "w", conflicts_with_all = ["w", "l"])]
    pub s: Option<u32>,
    /// Texture width (with --l).
    #[arg(long = "w", visible_alias = "width", value_name = "W", value_parser = clap::value_parser!(u32).range(1..=16384), requires = "l")]
    pub w: Option<u32>,
    /// Texture length, its height (with --w).
    #[arg(long = "l", visible_alias = "length", value_name = "L", value_parser = clap::value_parser!(u32).range(1..=16384), requires = "w")]
    pub l: Option<u32>,
    /// Read every .nif below this folder instead of the GUI's scan.
    #[arg(long)]
    pub meshes: Option<PathBuf>,
    /// The scan database to read (default: the one the GUI's Meshes scan writes).
    #[arg(long, conflicts_with = "meshes")]
    pub scan: Option<PathBuf>,
    /// Where the images go (default: the current folder).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Replace an existing image.
    #[arg(long)]
    pub overwrite: bool,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum TargetArg {
    Cs,
    Vanilla,
}

impl From<TargetArg> for Target {
    fn from(t: TargetArg) -> Target {
        match t {
            TargetArg::Cs => Target::Cs,
            TargetArg::Vanilla => Target::Vanilla,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum AcceptArg {
    None,
    High,
}

impl From<AcceptArg> for AcceptSuggestions {
    fn from(a: AcceptArg) -> Self {
        match a {
            AcceptArg::None => Self::None,
            AcceptArg::High => Self::High,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum OnExistingArg {
    IfChanged,
    Skip,
    Overwrite,
}

impl OnExistingArg {
    /// Clap's requires cannot test a flag with a default value (Note JA7).
    pub fn checked(self, ev: bool, foreign: bool) -> Result<OnExisting, String> {
        if !matches!(self, Self::IfChanged) {
            if ev {
                return Err("--ev applies only with --on-existing if-changed".into());
            }
            if foreign {
                return Err(
                    "--overwrite-foreign applies only with --on-existing if-changed".into(),
                );
            }
        }
        Ok(self.into())
    }
}

impl From<OnExistingArg> for OnExisting {
    fn from(o: OnExistingArg) -> OnExisting {
        match o {
            OnExistingArg::IfChanged => OnExisting::IfChanged,
            OnExistingArg::Skip => OnExisting::Skip,
            OnExistingArg::Overwrite => OnExisting::Overwrite,
        }
    }
}

#[derive(Args, Clone, Default)]
pub struct ExtraPresets {
    /// Load a preset .toml without selecting it, after the user presets folder, e.g. one declaring suffix aliases
    /// (repeatable). An id that is already loaded is an error.
    #[arg(long = "preset-file")]
    pub preset_file: Vec<PathBuf>,
}

#[derive(Args, Clone, Default)]
pub struct AllowedWarnings {
    /// Acknowledge a blocking warning code (repeatable).
    #[arg(long)]
    pub allow: Vec<String>,
}

impl AllowedWarnings {
    pub fn codes(&self, bad: &mut Vec<String>) -> std::collections::BTreeSet<Code> {
        self.allow
            .iter()
            .filter_map(|a| match Code::parse_allow(a) {
                Ok(c) => Some(c),
                Err(e) => {
                    bad.push(e);
                    None
                }
            })
            .collect()
    }
}

#[derive(Args, Clone)]
pub struct BatchArgs {
    /// Image files or folders.
    #[arg(required = true)]
    pub inputs: Vec<PathBuf>,
    /// Target (default: from the configs or the selected preset, finally `cs`).
    #[arg(long, value_enum)]
    pub target: Option<TargetArg>,
    /// Preset id (built-in, or from %APPDATA%\sdc\presets\*.toml), or a path to a preset .toml file.
    #[arg(long)]
    pub preset: Option<String>,
    #[command(flatten)]
    pub extra: ExtraPresets,
    /// Project config (default: sdc.toml in the first input folder).
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// Field override: field=value, subtype:<id>.field=value, file:<glob>.field=value. `set:<id>.shader=<shader>`
    /// picks a set's shader (an id is the set's path below the input folder, such as textures/armor/iron).
    ///
    /// Use `--set channels.green_convention=opengl` for OpenGL normal maps.
    /// Use `--set encoder.effort=fast` (ultrafast, fast, default, max),
    /// `--set encoder.bc1_search=default` (fast, default),
    /// `--set encoder.bc45_search_radius=max` (fast, default, max).
    /// `--set subtype:rmaos.mips.bake_clamp=0.4` sets how strongly the normal bake can raise roughness (above 0, up to
    /// 1; default 0.25), and `--set subtype:rmaos.mips.variance_bake=false` turns that bake off (rmaos, skin_rfaos,
    /// coat_normal; for complex_material it is off, and `true` turns it on).
    #[arg(long = "set")]
    pub set: Vec<String>,
    /// none leaves suggested types waiting. high accepts only High-confidence types.
    #[arg(long, value_enum, default_value = "none")]
    pub accept_suggestions: AcceptArg,
    #[command(flatten)]
    pub warnings: AllowedWarnings,
    /// Include subfolders of each input folder.
    #[arg(long)]
    pub recursive: bool,
    /// Write every event to stdout as JSON Lines: about 4 KB per file, meant for scripts. Read stderr too: it has
    /// convert's summary, and says when a --set glob or a [files] pattern matches nothing.
    #[arg(long)]
    pub json: bool,
    /// Print a line per file, and all details, instead of the summary.
    #[arg(long)]
    pub verbose: bool,
}

#[derive(Args)]
pub struct ConvertArgs {
    #[command(flatten)]
    pub batch: BatchArgs,
    /// Output root (default: ./sdc-out). Keep _sdc with the output folder and out of the mod. With `[export] also` in `sdc.toml`, the folder the PBR, Vanilla and CM folders go in.
    #[arg(short = 'o', long)]
    pub output: Option<PathBuf>,
    /// Worker threads (0 = all cores).
    #[arg(long, default_value_t = 0)]
    pub jobs: usize,
    /// Memory budget, e.g. 8G or 512M (default 50% of RAM).
    #[arg(long)]
    pub mem_budget: Option<String>,
    /// What to do with an output that already exists: if-changed encodes it again when its sources or settings changed
    /// (a lowered quality target keeps it; see --ev), skip keeps it, overwrite encodes it again, even a file Tessalith
    /// has no record of.
    #[arg(long, value_enum, default_value = "if-changed")]
    pub on_existing: OnExistingArg,
    /// Also write each output this run finds is not Tessalith's (changed since written, or never recorded), not only
    /// the ones the last run listed. Each is checked again right before it is written. Needs --on-existing if-changed.
    #[arg(long)]
    pub overwrite_foreign: bool,
    /// With --on-existing if-changed, also re-encode an output written by an older encode version (a Tessalith update
    /// that changes that type of output). Without it such outputs are kept and counted.
    #[arg(long = "ev", visible_alias = "encoder-version")]
    pub ev: bool,
    /// With --ev, re-encode only outputs that have every listed property (comma-separated); repeat the flag for
    /// alternatives. Words: a format (bc1, bc3, bc7, ...), alpha, cutout, mips, or a texture type (as --set subtype=
    /// takes it).
    #[arg(long = "property", requires = "ev")]
    pub property: Vec<PropertyGroup>,
    /// Decode each output again after encoding and check it (the VAL-* codes; exit 4 when one is an error). With
    /// `--on-existing if-changed`, outputs an earlier run left unchecked are checked in place. Off by default, except for complex_material and complex_grass;
    /// `sdc validate` checks files afterwards.
    #[arg(long)]
    pub validate: bool,
    /// Plan the conversion without writing any output files.
    #[arg(long)]
    pub dry_run: bool,
}

fn checked_property(s: &str) -> Result<String, String> {
    s.parse::<PropertyGroup>()?;
    Ok(s.to_owned())
}

#[derive(Args, Default)]
pub struct ProjectArgs {
    /// Target (default: from the configs or the selected preset, finally `cs`).
    #[arg(long, value_enum)]
    pub target: Option<TargetArg>,
    /// Preset id (built-in, or from %APPDATA%\sdc\presets\*.toml), or a path to a preset .toml file.
    #[arg(long)]
    pub preset: Option<String>,
    /// Field override: field=value, subtype:<id>.field=value, file:<glob>.field=value. `set:<id>.shader=<shader>`
    /// picks a set's shader (an id is the set's path below the input folder, such as textures/armor/iron).
    ///
    /// Use `--set channels.green_convention=opengl` for OpenGL normal maps.
    /// Use `--set encoder.effort=fast` (ultrafast, fast, default, max),
    /// `--set encoder.bc1_search=default` (fast, default),
    /// `--set encoder.bc45_search_radius=max` (fast, default, max).
    /// `--set subtype:rmaos.mips.bake_clamp=0.4` sets how strongly the normal bake can raise roughness (above 0, up to
    /// 1; default 0.25), and `--set subtype:rmaos.mips.variance_bake=false` turns that bake off (rmaos, skin_rfaos,
    /// coat_normal; for complex_material it is off, and `true` turns it on).
    #[arg(long = "set")]
    pub set: Vec<String>,
    /// Use this file in place of the project's sdc.toml for this run. A file with [files] entries
    /// must be in the project folder.
    #[arg(long, value_name = "FILE")]
    pub config: Option<PathBuf>,
    #[command(flatten)]
    pub extra: ExtraPresets,
    #[command(flatten)]
    pub warnings: AllowedWarnings,
    /// Accept High-confidence types (default high), or leave all suggested types waiting (none).
    #[arg(long, value_enum)]
    pub accept_suggestions: Option<AcceptArg>,
}

#[derive(Args)]
pub struct StatusArgs {
    /// The first project option in command-line order, for DDS-only diagnostics.
    #[arg(skip)]
    pub first_project_flag: Option<String>,
    /// One folder, or files. Images select whole sets and their lenders in one project.
    /// Named DDS files get header and mip statistics. A folder gets a count and header problems.
    #[arg(required = true, value_name = "INPUT")]
    pub inputs: Vec<PathBuf>,
    #[command(flatten)]
    pub project: ProjectArgs,
    /// Show each texture, every problem and the full lists.
    #[arg(long, conflicts_with = "json")]
    pub verbose: bool,
    /// Print one JSON object.
    #[arg(long)]
    pub json: bool,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ExportExisting {
    IfChanged,
    Skip,
    Reencode,
}

impl ExportExisting {
    fn parse(value: &str) -> Result<Self, &'static str> {
        if value == "overwrite" {
            return Err("use --on-existing reencode to re-encode Tessalith's outputs and add --overwrite-foreign to replace other files");
        }
        Self::from_str(value, false).map_err(|_| "choose if-changed, skip or reencode")
    }

    pub fn checked(self, ev: bool, foreign: bool) -> Result<OnExisting, String> {
        match self {
            Self::IfChanged => Ok(OnExisting::IfChanged),
            _ if ev => Err("--ev applies only with --on-existing if-changed".into()),
            Self::Skip if foreign => Err(
                "--overwrite-foreign applies only with --on-existing if-changed or reencode".into(),
            ),
            Self::Skip => Ok(OnExisting::Skip),
            Self::Reencode => Ok(OnExisting::Reencode),
        }
    }
}

#[derive(Args, Default)]
pub struct ExportArgs {
    /// One project folder, or files in the same project. Files select whole sets and their lenders.
    /// With --manual, any mix of files and folders, including their subfolders.
    #[arg(required = true, value_name = "INPUT")]
    pub inputs: Vec<PathBuf>,
    /// Compress files and folders one image at a time. Requires -o. Ignores projects and sets.
    /// Unavailable with --config and --accept-suggestions.
    #[arg(long)]
    pub manual: bool,
    /// With --manual, ignore types and conventions from names and folders. Give a type with --set.
    #[arg(long)]
    pub ignore_suffixes: bool,
    /// Save --set, --target and --preset (id only) in the project before exporting. Unavailable with --config.
    /// They stay saved even if a question or block stops export. --dry-run only previews the edit.
    /// --on-existing, --allow, --preset-file and --accept-suggestions apply only to this run and are never saved.
    #[arg(long)]
    pub save: bool,
    /// Export folder for this run (default: export_folder in sdc-project.toml). With `[export] also` in `sdc.toml`, the
    /// folder the PBR, Vanilla and CM folders go in (default: also_location, else export_folder).
    #[arg(short = 'o', long)]
    pub output: Option<PathBuf>,
    #[command(flatten)]
    pub project: ProjectArgs,
    /// Choose from if-changed, skip, reencode. The default (if-changed) updates Tessalith's DDS outputs as needed.
    /// Use skip to keep existing DDS files or reencode to encode Tessalith's own DDS files again, even current ones.
    /// Unchanged Also copies stay current. All three modes apply to --manual.
    #[arg(long, value_parser = ExportExisting::parse)]
    pub on_existing: Option<ExportExisting>,
    /// Write nothing, and say what the export would do with each file.
    #[arg(long)]
    pub dry_run: bool,
    /// Export although questions are open. Leave out a texture without a decision and a
    /// PGPatcher entry that matches nothing. Otherwise open questions stop the export
    /// after any requested --save.
    #[arg(long)]
    pub accept_questions: bool,
    /// With if-changed or reencode, also replace edited or unrecorded files, including JSON and borrowed copies.
    /// Otherwise Tessalith keeps and lists them.
    #[arg(long)]
    pub overwrite_foreign: bool,
    /// With if-changed only, also re-encode outputs written by an older encode version.
    /// Without --ev, if-changed keeps and counts those files.
    #[arg(long, visible_alias = "encoder-version")]
    pub ev: bool,
    /// Worker threads (default 0 = all cores).
    #[arg(long)]
    pub jobs: Option<usize>,
    /// Memory budget, e.g. 8G or 512M (default 50% of RAM).
    #[arg(long)]
    pub mem_budget: Option<String>,
    /// With --ev, re-encode only outputs that have every listed property (comma-separated); repeat the flag for
    /// alternatives. Words: a format (bc1, bc3, bc7, ...), alpha, cutout, mips, or a texture type (as --set subtype=
    /// takes it).
    #[arg(long = "property", requires = "ev", value_parser = checked_property)]
    pub property: Vec<String>,
    /// Decode and check each DDS this run encodes, and check current outputs left unchecked (VAL-* codes,
    /// exit 4 on a validation error). Otherwise the Validate exported DDS setting applies.
    #[arg(long)]
    pub validate: bool,
    /// Print a line per file, and all details, instead of the summary.
    #[arg(long, conflicts_with = "json")]
    pub verbose: bool,
    /// Write every event to stdout as JSON Lines, and the whole result as the last line.
    #[arg(long)]
    pub json: bool,
}

#[derive(Args)]
pub struct InspectArgs {
    #[command(flatten)]
    pub batch: BatchArgs,
}

#[derive(Args)]
pub struct ValidateArgs {
    #[arg(required = true)]
    pub dds: Vec<PathBuf>,
    /// Target whose rules apply (cs, vanilla or a target file name without .toml, default cs).
    #[arg(long)]
    pub target: Option<engine::target_file::TargetId>,
    /// Sub-type the files are meant to be (default: inferred from the file name).
    #[arg(long)]
    pub subtype: Option<String>,
    /// Alpha policy the files are meant to follow (default: inferred from the stored alpha; `remove` if
    /// every mip-0 alpha is at least 254).
    #[arg(long, value_parser = ["remove", "cutout", "blend", "cutout_blend", "data"])]
    pub alpha_policy: Option<String>,
    /// Hold BC7 files under `remove` to sdc's exact-opaque guarantee (decoded alpha 255, not 254). Off by
    /// default: only sdc's own encoder promises it, so third-party files are not judged by it.
    #[arg(long)]
    pub exact_opaque: bool,
    /// Write one JSON object per file to stdout (the human report goes to stderr).
    #[arg(long)]
    pub json: bool,
}

/// The schema to print. Mirrors `engine::schemas::SchemaKind`, which stays free of clap.
#[derive(Clone, Copy, ValueEnum)]
pub enum SchemaArg {
    All,
    Profile,
    Preset,
    Config,
    Project,
    Event,
    Manifest,
    DdsInfo,
    DdsValidation,
}

impl From<SchemaArg> for SchemaKind {
    fn from(s: SchemaArg) -> SchemaKind {
        match s {
            SchemaArg::All => SchemaKind::All,
            SchemaArg::Profile => SchemaKind::Profile,
            SchemaArg::Preset => SchemaKind::Preset,
            SchemaArg::Config => SchemaKind::Config,
            SchemaArg::Project => SchemaKind::Project,
            SchemaArg::Event => SchemaKind::Event,
            SchemaArg::Manifest => SchemaKind::Manifest,
            SchemaArg::DdsInfo => SchemaKind::DdsInfo,
            SchemaArg::DdsValidation => SchemaKind::DdsValidation,
        }
    }
}

#[derive(Args)]
pub struct PresetsArgs {
    /// Load a preset .toml after the user presets folder (repeatable). An id that is already loaded is an error.
    #[arg(long = "preset-file", global = true)]
    pub preset_file: Vec<PathBuf>,
    #[command(subcommand)]
    pub cmd: PresetsCmd,
}

#[derive(Subcommand)]
pub enum PresetsCmd {
    /// List selectable presets, built-in and user (with their source file).
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show a preset's resolved profile(s) with provenance.
    Show {
        id: String,
        #[arg(long)]
        subtype: Option<String>,
        #[arg(long, value_enum)]
        target: Option<TargetArg>,
    },
    /// Print a JSON Schema (profile, preset, config, project, event, manifest, dds-info, dds-validation) or write all to a folder.
    Schema {
        #[arg(value_enum)]
        which: SchemaArg,
        #[arg(long)]
        out: Option<PathBuf>,
        /// With --out, replace a schema file that differs from the generated one (without it such a file is kept and
        /// listed).
        #[arg(long, requires = "out")]
        overwrite: bool,
    },
}

/// `--mem-budget`: plain bytes or a `G`/`M` suffix (binary multiples).
pub fn parse_bytes(s: &str) -> Result<u64, String> {
    let s = s.trim();
    let (num, mul) = match s.chars().last() {
        Some('G' | 'g') => (&s[..s.len() - 1], 1u64 << 30),
        Some('M' | 'm') => (&s[..s.len() - 1], 1u64 << 20),
        Some(c) if c.is_ascii_digit() => (s, 1),
        _ => return Err(format!("--mem-budget '{s}': use bytes or a G/M suffix")),
    };
    match num
        .trim()
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(mul))
    {
        // The engine reads 0 as "default", so an explicit 0 would silently mean 50% of RAM.
        Some(0) => Err(format!(
            "--mem-budget '{s}': must be greater than 0 (omit the flag for the default, 50% of RAM)"
        )),
        Some(n) => Ok(n),
        None => Err(format!("--mem-budget '{s}': not a valid size")),
    }
}

/// Whether a profile can hold `o`'s value. The engine makes the same test before a run, on every type, but stops at the
/// first bad value (Note PT); it includes this one, so nothing is refused that a run would accept.
fn check_value(o: &SetOverride) -> Result<(), String> {
    if o.field == SUBTYPE_FIELD || is_selector(&o.field) || matches!(o.scope, Scope::Set(_)) {
        return Ok(());
    }
    engine::config_clean::check_value(&o.field, &o.value)
}

/// The folder `[files]` keys are relative to. Without a config yet, the first input folder is where one would be read
/// from.
pub fn keys_root(req: &BatchRequest) -> Option<PathBuf> {
    engine::api::project_root(req).or_else(|| req.inputs.first().filter(|p| p.is_dir()).cloned())
}

pub fn overrides(set: &[String], bad: &mut Vec<String>) -> Vec<SetOverride> {
    let mut checked = vec![];
    for s in set {
        match parse_set(s) {
            Ok(o) => match check_value(&o) {
                Ok(()) => checked.push(o),
                Err(e) => bad.push(format!("--set '{s}': {e}")),
            },
            Err(e) => bad.push(e),
        }
    }
    checked
}

/// An explicit file can register successfully even if its chain or one of its rules is invalid.
pub fn check_selected_preset(
    given: &str,
    id: Option<&str>,
    files: &[PathBuf],
) -> Result<(), String> {
    use engine::presets::{user_presets_dir, PresetError, PresetRegistry};
    let why = |e: PresetError| format!("--preset {given}: {e}");
    let mut registry = PresetRegistry::builtin().map_err(why)?;
    registry
        .add_user(user_presets_dir().as_deref(), files)
        .map_err(why)?;
    let id = id.ok_or_else(|| format!("--preset {given}: no preset id"))?;
    registry
        .check_preset(id)
        .map_err(|e| why(registry.name_refused(e)))
}

/// Translate the shared batch flags into a `BatchRequest`. Errors are usage or configuration errors (exit 2).
pub fn build_request(b: &BatchArgs, output: PathBuf) -> Result<BatchRequest, String> {
    // `BatchRequest::new` takes a target; `--target` is optional, so reset it to "not given".
    let mut r = BatchRequest::new(b.inputs.clone(), output, Target::Cs);
    r.target = b.target.map(Target::from);
    match &b.preset {
        Some(p) if p.to_ascii_lowercase().ends_with(".toml") => {
            // `--preset <file.toml>` loads the file and selects the id it declares.
            r.preset = engine::presets::preset_file_id(p)?;
            r.preset_files.push(PathBuf::from(p));
        }
        Some(p) => r.preset = Some(p.clone()),
        None => {}
    }
    // `--preset-file` loads without selecting (spec §3.7, §8).
    r.preset_files.extend(b.extra.preset_file.iter().cloned());
    if let Some(p) = b.config.as_ref().filter(|p| p.is_dir()) {
        let path = p.display();
        return Err(format!("--config needs a file. {path} is a folder"));
    }
    r.project_config.clone_from(&b.config);
    r.user_config = engine::presets::user_config_path();
    r.user_presets = engine::presets::user_presets_dir();
    // Ruling FR-a: every bad `--set` and `--allow` in one error, so a pasted 1.x command is fixed in one pass.
    let mut bad = vec![];
    r.overrides = overrides(&b.set, &mut bad);
    r.allow = b.warnings.codes(&mut bad);
    if !bad.is_empty() {
        return Err(bad.join("\n"));
    }
    r.accept = b.accept_suggestions.into();
    r.recursive = b.recursive;
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::config::Subtype;
    use engine::overrides::FIELD_PATHS;
    use serde_json::Value;

    #[test]
    fn parse_bytes_units() {
        assert_eq!(parse_bytes("512"), Ok(512));
        assert_eq!(parse_bytes("512M"), Ok(512 << 20));
        assert_eq!(parse_bytes("8G"), Ok(8 << 30));
        assert_eq!(parse_bytes(" 2g "), Ok(2 << 30));
        for bad in [
            "",
            "G",
            "8Q",
            "-1",
            "1.5G",
            "99999999999999999999G",
            "0",
            "0G",
            "00M",
        ] {
            assert!(parse_bytes(bad).is_err(), "{bad}");
        }
        assert!(parse_bytes("0").unwrap_err().contains("greater than 0"));
    }

    /// The value check in `build_request` refuses nothing that a run would accept (Note PT).
    #[test]
    fn a_valid_value_of_every_field_passes() {
        // The fields the diffuse profile below leaves out or holds as null.
        const REST: [(&str, &str); 50] = [
            ("alpha.parallax", "true"),
            ("alpha.exr_straight", "true"),
            ("alpha.keep_hidden_color", "true"),
            ("channels.swizzle", "rrr1"),
            ("channels.green_convention", "opengl"),
            ("channels.msn_source", "swap_gb"),
            ("mips.edge", "auto"),
            ("mips.anti_ringing", "true"),
            ("mips.kaiser_width", "4"),
            ("mips.variance_bake", "true"),
            ("mips.coverage_rank", "box"),
            ("mips.coverage_target", "sampled"),
            ("resize", "half"),
            ("resize_floor", "256"),
            ("resize_relative_to", "slot1"),
            ("encoder.bc7_weights", "alpha4"),
            ("encoder.bc7_flat_tolerance", "default"),
            ("encoder.channel_guard.r", "true"),
            ("encoder.channel_guard.g", "true"),
            ("encoder.channel_guard.b", "true"),
            ("encoder.bc1_alpha", "true"),
            ("encoder.bc1_search", "fast"),
            ("encoder.rdo", "light"),
            ("encoder.bc1_weights", "channel"),
            ("validation.mips", "smallest"),
            ("packing.recipe", "rfaos"),
            ("packing.fill.roughness", "128"),
            ("packing.fill.metallic", "0"),
            ("packing.fill.ao", "255"),
            ("packing.fill.specular", "10"),
            ("packing.fill.glossiness", "128"),
            ("packing.fill.height", "128"),
            ("packing.fill.opacity", "255"),
            ("packing.fill.fuzz", "0"),
            ("cubemap.style", "room"),
            ("cubemap.layout", "hcross"),
            ("cubemap.face_size", "256"),
            ("cubemap.yaw", "90"),
            ("cubemap.mirror", "true"),
            ("cubemap.face_rotate", "[0,0,0,0,0,90]"),
            (
                "cubemap.face_flip",
                r#"["none","h","v","none","none","none"]"#,
            ),
            ("cubemap.vcross_negz_rotate", "true"),
            ("cubemap.blur", "0.5"),
            ("cubemap.exposure", "0.5"),
            ("cubemap.brightness", "0.1"),
            ("cubemap.contrast", "0.1"),
            ("cubemap.midtones", "1.1"),
            ("cubemap.saturation", "0.9"),
            ("cubemap.tint", "[1,1,1]"),
            ("cubemap.highlight_clamp", "4"),
        ];
        let profile = PresetRegistry::builtin()
            .unwrap()
            .profile("cs-quality", Target::Cs, Subtype::Diffuse)
            .unwrap();
        let profile = serde_json::to_value(profile).unwrap();
        let from_profile =
            |field: &str| match profile.pointer(&format!("/{}", field.replace('.', "/")))? {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                v => Some(v.to_string()),
            };
        let mut sets = vec!["encoder.channel_guard.a=true".to_string()];
        for field in FIELD_PATHS
            .iter()
            .filter(|f| **f != SUBTYPE_FIELD && !is_selector(f))
        {
            let value = from_profile(field)
                .or_else(|| {
                    REST.iter()
                        .find(|(f, _)| f == field)
                        .map(|(_, v)| (*v).to_string())
                })
                .unwrap_or_else(|| panic!("no value for {field}: add one to REST"));
            sets.push(format!("{field}={value}"));
        }
        let scoped: Vec<String> = sets.iter().map(|s| format!("file:**/x.png.{s}")).collect();
        for sets in [sets, scoped] {
            let cli = Cli::try_parse_from(
                ["sdc", "convert", "in"]
                    .into_iter()
                    .chain(sets.iter().flat_map(|s| ["--set", s.as_str()])),
            )
            .unwrap_or_else(|e| panic!("{e}"));
            let Command::Convert(a) = cli.cmd else {
                panic!("not convert")
            };
            let r = build_request(&a.batch, PathBuf::from("out")).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(r.overrides.len(), sets.len());
        }
    }
}

#[derive(Args)]
pub struct MarkerArgs {
    /// F0 colour as R,G,B code values 0..255, written as is. CS reads F0 as (code/255)^1.6 (GameGammaToLinear).
    #[arg(long, value_parser = parse_rgb, default_value = "0,0,0")]
    pub color: [u8; 3],
    /// Roughness 0..1 (stored in alpha). Omitted: alpha 255, CS's defaults (F0 1, roughness 1/7).
    #[arg(long)]
    pub roughness: Option<f64>,
    /// The DDS file to write.
    #[arg(short = 'o', long)]
    pub out: PathBuf,
    /// Replace the file even when it is not a marker Tessalith could have written.
    #[arg(long)]
    pub overwrite: bool,
}

fn parse_rgb(s: &str) -> Result<[u8; 3], String> {
    let v: Vec<u8> = s
        .split(',')
        .map(|x| {
            x.trim()
                .parse::<u8>()
                .map_err(|_| format!("{x:?} is not 0..255"))
        })
        .collect::<Result<_, _>>()?;
    <[u8; 3]>::try_from(v).map_err(|_| "expected R,G,B".to_string())
}
